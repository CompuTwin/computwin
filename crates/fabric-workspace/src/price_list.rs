//! Price list loading and BOM item matching.
//!
//! Loads a parts reference JSON or CSV file and resolves BOM line items using
//! explicit price facts or exact authored part identities. No fuzzy matching
//! or automatic approval surface is exposed from the production workspace.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use fabric_model::money::Money;
use fabric_model::PartSpec;

// ─── Price list types ───────────────────────────────────────────

/// A loaded price reference library, indexed for fast lookup.
#[derive(Debug, Clone)]
pub struct PriceList {
    /// Key-based lookup (e.g., "LC-DUPLEX-3M" → entry)
    by_key: HashMap<String, PriceEntry>,
}

/// A single entry from a parts reference file.
#[derive(Debug, Clone)]
pub struct PriceEntry {
    pub key: String,
    pub manufacturer: String,
    pub part_number: String,
    pub description: Option<String>,
    /// Exact unit price (RT-ARCH-043); its currency must equal `currency`.
    pub unit_price: Option<Money>,
    pub currency: String,
    pub tags: Vec<String>,
}

/// Exact authored decimal price text, kept lexical so no binary floating
/// point ever enters pricing. JSON strings (`"55.99"`) and integers are read
/// as their exact text; JSON non-integer numbers are rejected; it is resolved to [`Money`] only
/// together with an explicit currency.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriceAmount(String);

impl PriceAmount {
    /// Wrap exact decimal text (validated when bound to a currency).
    pub fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    /// The exact authored text.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Resolve against an explicit currency code.
    pub fn to_money(
        &self,
        currency: &str,
    ) -> std::result::Result<Money, fabric_model::money::MoneyError> {
        Money::parse_with_code(&self.0, currency)
    }
}

impl Serialize for PriceAmount {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for PriceAmount {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        struct Visitor;
        impl serde::de::Visitor<'_> for Visitor {
            type Value = PriceAmount;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("an exact decimal price")
            }
            fn visit_str<E: serde::de::Error>(
                self,
                value: &str,
            ) -> std::result::Result<PriceAmount, E> {
                Ok(PriceAmount(value.to_string()))
            }
            fn visit_u64<E: serde::de::Error>(
                self,
                value: u64,
            ) -> std::result::Result<PriceAmount, E> {
                Ok(PriceAmount(value.to_string()))
            }
            fn visit_i64<E: serde::de::Error>(
                self,
                value: i64,
            ) -> std::result::Result<PriceAmount, E> {
                Ok(PriceAmount(value.to_string()))
            }
            fn visit_f64<E: serde::de::Error>(
                self,
                value: f64,
            ) -> std::result::Result<PriceAmount, E> {
                Err(E::custom(format!(
                    "unit_price {value} arrived as binary floating point; author it as an exact decimal string, for example \"unit_price\": \"{value}\" (whole numbers may stay JSON integers)"
                )))
            }
        }
        deserializer.deserialize_any(Visitor)
    }
}

/// Result of resolving a BOM item against the price list.
#[derive(Debug, Clone)]
pub struct ResolvedPrice {
    pub part_key: Option<String>,
    pub part_number: Option<String>,
    pub unit_price: Option<Money>,
    pub currency: String,
    pub source: PriceSource,
}

/// Where the price came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PriceSource {
    /// From the PartSpec embedded in the design.
    ExplicitPartSpec,
    /// Matched by part_number in the reference.
    ReferenceByPartNumber,
    /// No price resolved.
    Unresolved,
}

// ─── Deserialization ────────────────────────────────────────────

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PartsFile {
    parts: Vec<RawPartEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct RawPartEntry {
    key: String,
    manufacturer: String,
    part_number: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    unit_price: Option<PriceAmount>,
    #[serde(default)]
    currency: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    // Ignored fields we don't need for pricing:
    #[serde(default)]
    sku: Option<String>,
    #[serde(default)]
    vendor: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    uom: Option<String>,
    #[serde(default)]
    qty: Option<u32>,
}

const ISO_4217_CODES: &str = " AED AFN ALL AMD ANG AOA ARS AUD AWG AZN BAM BBD BDT BGN BHD BIF BMD BND BOB BOV BRL BSD BTN BWP BYN BZD CAD CDF CHE CHF CHW CLF CLP CNY COP COU CRC CUC CUP CVE CZK DJF DKK DOP DZD EGP ERN ETB EUR FJD FKP GBP GEL GHS GIP GMD GNF GTQ GYD HKD HNL HRK HTG HUF IDR ILS INR IQD IRR ISK JMD JOD JPY KES KGS KHR KMF KPW KRW KWD KYD KZT LAK LBP LKR LRD LSL LYD MAD MDL MGA MKD MMK MNT MOP MRU MUR MVR MWK MXN MXV MYR MZN NAD NGN NIO NOK NPR NZD OMR PAB PEN PGK PHP PKR PLN PYG QAR RON RSD RUB RWF SAR SBD SCR SDG SEK SGD SHP SLE SLL SOS SRD SSP STN SVC SYP SZL THB TJS TMT TND TOP TRY TTD TWD TZS UAH UGX USD USN UYI UYU UYW UZS VED VES VND VUV WST XAF XAG XAU XBA XBB XBC XBD XCD XDR XOF XPD XPF XPT XSU XTS XUA XXX YER ZAR ZMW ZWG ";

fn validate_currency(currency: &str, location: &str) -> Result<()> {
    if currency.len() != 3
        || !currency.bytes().all(|byte| byte.is_ascii_uppercase())
        || !ISO_4217_CODES.contains(&format!(" {currency} "))
    {
        anyhow::bail!("{location} column 'currency' has unknown ISO 4217 code '{currency}'");
    }
    Ok(())
}

fn validate_price_fields(unit_price: Option<&Money>, currency: &str, location: &str) -> Result<()> {
    if let Some(price) = unit_price {
        if currency.is_empty() {
            anyhow::bail!("{location} column 'currency' is required when unit_price is supplied");
        }
        validate_currency(currency, location)?;
        if price.currency().as_str() != currency {
            anyhow::bail!(
                "{location} has conflicting currency semantics: unit_price is {} but currency is '{currency}'",
                price.currency()
            );
        }
    } else if !currency.is_empty() {
        validate_currency(currency, location)?;
    }
    Ok(())
}

/// Bind exact authored price text to its explicit currency.
fn exact_price(text: Option<&str>, currency: &str, location: &str) -> Result<Option<Money>> {
    let Some(text) = text else {
        return Ok(None);
    };
    if currency.is_empty() {
        anyhow::bail!("{location} column 'currency' is required when unit_price is supplied");
    }
    validate_currency(currency, location)?;
    Money::parse_with_code(text, currency)
        .map(Some)
        .map_err(|error| anyhow::anyhow!("{location} column 'unit_price': {error}"))
}

/// Explicit `PartSpec.unit_price` is still an authored `f64` in the shared
/// model contract. Its boundary conversion uses the shortest round-trip
/// decimal text of that value (Rust `Display`, never scientific notation) and
/// then the exact lexical parser, so excess precision still fails closed.
const PARTSPEC_PRICE_BOUNDARY: &str = "computwin.partspec-price-f64-shortest-decimal.v1";

fn partspec_price(price: f64, currency: &str, location: &str) -> Result<Money> {
    if !price.is_finite() || price < 0.0 {
        anyhow::bail!("{location} unit_price must be finite and non-negative, got {price}");
    }
    exact_price(Some(&price.to_string()), currency, location)?
        .with_context(|| format!("{location} unit_price via {PARTSPEC_PRICE_BOUNDARY}"))
}

fn parse_price_cell(raw: &str, row: usize, source: &str) -> Result<Option<String>> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    // Currency is a separate required field. Accepting a symbol here would
    // introduce an ambiguous second currency source (`$` is used by multiple
    // ISO currencies), so the numeric cell is deliberately symbol-free.
    let numeric = raw;

    let (integer, fraction) = numeric.split_once('.').unwrap_or((numeric, ""));
    if numeric.matches('.').count() > 1 {
        anyhow::bail!(
            "{source} row {row} column 'unit_price' has invalid value '{raw}': multiple decimal points"
        );
    }
    if integer.contains(',') {
        let unsigned_integer = integer
            .strip_prefix('-')
            .or_else(|| integer.strip_prefix('+'))
            .unwrap_or(integer);
        let groups = unsigned_integer.split(',').collect::<Vec<_>>();
        if groups.first().map_or(true, |group| {
            group.is_empty() || group.len() > 3 || !group.bytes().all(|byte| byte.is_ascii_digit())
        }) || groups
            .iter()
            .skip(1)
            .any(|group| group.len() != 3 || !group.bytes().all(|byte| byte.is_ascii_digit()))
        {
            anyhow::bail!(
                "{source} row {row} column 'unit_price' has invalid thousands separators in '{raw}'"
            );
        }
    }
    if !fraction.is_empty() && !fraction.bytes().all(|byte| byte.is_ascii_digit()) {
        anyhow::bail!(
            "{source} row {row} column 'unit_price' has invalid fractional digits in '{raw}'"
        );
    }
    let cleaned = numeric.replace(',', "");
    if cleaned.starts_with('-') {
        anyhow::bail!(
            "{source} row {row} column 'unit_price' must be finite and non-negative, got '{raw}'"
        );
    }
    let cleaned = cleaned.strip_prefix('+').unwrap_or(&cleaned).to_string();
    // Lexical validation only: the exact decimal is bound to its currency by
    // `exact_price`; no binary floating point is involved.
    if cleaned.is_empty()
        || !cleaned
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'.')
        || cleaned.starts_with('.')
        || cleaned.ends_with('.')
    {
        anyhow::bail!("{source} row {row} column 'unit_price' has invalid value '{raw}'");
    }
    Ok(Some(cleaned))
}

fn validate_csv_headers(
    normalized: &[String],
    column_specs: &[(&str, &[&str])],
    source: &str,
) -> Result<()> {
    for (index, header) in normalized.iter().enumerate() {
        if !column_specs
            .iter()
            .any(|(_, aliases)| aliases.contains(&header.as_str()))
        {
            anyhow::bail!(
                "{source} column {} has unknown header '{}'; exact import does not ignore fields",
                index + 1,
                header
            );
        }
    }
    Ok(())
}

fn find_unique_csv_column(
    normalized: &[String],
    field: &str,
    aliases: &[&str],
    source: &str,
) -> Result<Option<usize>> {
    let matches = normalized
        .iter()
        .enumerate()
        .filter(|(_, header)| aliases.contains(&header.as_str()))
        .collect::<Vec<_>>();
    match matches.as_slice() {
        [] => Ok(None),
        [(index, _)] => Ok(Some(*index)),
        _ => anyhow::bail!(
            "{source} has contradictory columns for '{field}': {}",
            matches
                .iter()
                .map(|(index, header)| format!("{} ('{}')", index + 1, header))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

fn sha256_digest(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("sha256:{:x}", Sha256::digest(bytes))
}

/// `sha256:<hex>` digest of a file's exact bytes.
pub fn sha256_file_digest(path: &Path) -> Result<String> {
    let bytes =
        std::fs::read(path).with_context(|| format!("Failed to read {}", path.display()))?;
    Ok(sha256_digest(&bytes))
}

// ─── PriceList implementation ───────────────────────────────────

impl PriceList {
    /// Load a price list from a JSON or CSV file.
    ///
    /// Expects the JSON format (prices are exact decimal strings):
    /// ```json
    /// {"parts": [
    ///   {"key": "LC-DUPLEX-3M", "manufacturer": "CommScope",
    ///    "part_number": "760235074", "unit_price": "55.99", "currency": "USD",
    ///    "tags": ["patch", "lc", "om4", "3m"]}
    /// ]}
    /// ```
    /// The loader is format-aware: a file with a `.csv` extension is parsed as
    /// a vendor-catalog CSV export (see [`PriceList::parse_csv`]); anything
    /// else is parsed as the parts-reference JSON format. YAML is not accepted.
    pub fn load(path: &Path) -> Result<Self> {
        Ok(Self::load_with_digest(path)?.0)
    }

    /// Load a price list and return the `sha256:<hex>` digest of exactly the
    /// bytes it was parsed from, for binding into artifact-set manifests.
    pub fn load_with_digest(path: &Path) -> Result<(Self, String)> {
        let bytes = std::fs::read(path)
            .with_context(|| format!("Failed to read price list: {}", path.display()))?;
        let digest = sha256_digest(&bytes);
        let content = String::from_utf8(bytes)
            .with_context(|| format!("Price list is not UTF-8: {}", path.display()))?;
        Ok((Self::load_text(path, &content)?, digest))
    }

    fn load_text(path: &Path, content: &str) -> Result<Self> {
        let is_csv = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("csv"))
            .unwrap_or(false);

        if is_csv {
            return Self::parse_csv(content)
                .with_context(|| format!("Failed to parse parts CSV: {}", path.display()));
        }

        let file: PartsFile = serde_json::from_str(content)
            .with_context(|| format!("Failed to parse price list: {}", path.display()))?;

        let entries = file
            .parts
            .into_iter()
            .enumerate()
            .map(|(index, raw)| {
                let currency = raw.currency.unwrap_or_default();
                let unit_price = exact_price(
                    raw.unit_price.as_ref().map(PriceAmount::as_str),
                    &currency,
                    &format!("price-list part {}", index + 1),
                )?;
                Ok(PriceEntry {
                    key: raw.key,
                    manufacturer: raw.manufacturer,
                    part_number: raw.part_number,
                    description: raw.description,
                    unit_price,
                    currency,
                    tags: raw.tags,
                })
            })
            .collect::<Result<Vec<_>>>()?;

        Self::from_entries_with_source(entries, "price-list part")
    }

    /// Parse a vendor-catalog CSV export into a [`PriceList`].
    ///
    /// This is the import path that lets customers supply real vendor pricing
    /// instead of the illustrative sample reference data. The expected schema
    /// (header names are case-insensitive and several common aliases are
    /// accepted):
    ///
    /// | Field        | Required | Aliases                                  |
    /// |--------------|----------|------------------------------------------|
    /// | part_number  | yes      | `part_no`, `partnumber`, `sku`, `mpn`    |
    /// | key          | no       | `id`, `item`, `catalog_key` (→ part_number if absent) |
    /// | manufacturer | no       | `mfr`, `vendor`, `make`, `brand`         |
    /// | description  | no       | `desc`, `name`, `product`                |
    /// | unit_price   | no       | `price`, `cost`, `unit_cost`, `list_price` |
    /// | currency     | required when priced | `cur`, `ccy`                 |
    /// | tags         | no       | `categories`, `keywords`                 |
    ///
    /// Prices may include valid `,` thousands separators. Currency symbols are
    /// rejected because currency is carried by the explicit currency column.
    /// Tags may be `;`, `,`, or `|`-delimited within a correctly quoted tags
    /// column. Tags are never inferred from descriptions or trailing fields.
    pub fn parse_csv(csv_text: &str) -> Result<Self> {
        let mut reader = csv::ReaderBuilder::new()
            .flexible(false)
            .trim(csv::Trim::All)
            .from_reader(csv_text.as_bytes());

        let headers = reader
            .headers()
            .context("Failed to read parts CSV headers")?
            .clone();
        let normalized: Vec<String> = headers.iter().map(|h| h.trim().to_lowercase()).collect();

        let column_specs: &[(&str, &[&str])] = &[
            (
                "part_number",
                &[
                    "part_number",
                    "part_no",
                    "partnumber",
                    "part number",
                    "sku",
                    "mpn",
                ],
            ),
            ("key", &["key", "id", "item", "catalog_key"]),
            (
                "manufacturer",
                &["manufacturer", "mfr", "vendor", "make", "brand"],
            ),
            ("description", &["description", "desc", "name", "product"]),
            (
                "unit_price",
                &["unit_price", "price", "cost", "unit_cost", "list_price"],
            ),
            ("currency", &["currency", "cur", "ccy"]),
            ("tags", &["tags", "categories", "keywords"]),
        ];
        validate_csv_headers(&normalized, column_specs, "parts CSV")?;
        let find_col = |field: &str, aliases: &[&str]| {
            find_unique_csv_column(&normalized, field, aliases, "parts CSV")
        };

        let part_number_col = find_col(
            "part_number",
            &[
                "part_number",
                "part_no",
                "partnumber",
                "part number",
                "sku",
                "mpn",
            ],
        )?
        .context(
            "Parts CSV is missing the required part_number column \
             (accepted aliases: part_no, partnumber, sku, mpn)",
        )?;
        let key_col = find_col("key", &["key", "id", "item", "catalog_key"])?;
        let manufacturer_col = find_col(
            "manufacturer",
            &["manufacturer", "mfr", "vendor", "make", "brand"],
        )?;
        let description_col = find_col("description", &["description", "desc", "name", "product"])?;
        let unit_price_col = find_col(
            "unit_price",
            &["unit_price", "price", "cost", "unit_cost", "list_price"],
        )?;
        let currency_col = find_col("currency", &["currency", "cur", "ccy"])?;
        let tags_col = find_col("tags", &["tags", "categories", "keywords"])?;

        let mut entries: Vec<PriceEntry> = Vec::new();

        for (row_idx, result) in reader.records().enumerate() {
            let record =
                result.with_context(|| format!("Failed to read parts CSV row {}", row_idx + 2))?;

            let get_field = |col: Option<usize>| -> Option<String> {
                col.and_then(|i| record.get(i))
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            };

            let part_number = match get_field(Some(part_number_col)) {
                Some(pn) => pn,
                None if record.iter().all(|field| field.trim().is_empty()) => continue,
                None => anyhow::bail!(
                    "parts CSV row {} column 'part_number' is required for a nonblank row",
                    row_idx + 2
                ),
            };
            let key = get_field(key_col).unwrap_or_else(|| part_number.clone());
            let manufacturer = get_field(manufacturer_col).unwrap_or_default();
            let description = get_field(description_col);
            let currency = get_field(currency_col).unwrap_or_default();
            let unit_price = parse_price_cell(
                unit_price_col
                    .and_then(|column| record.get(column))
                    .unwrap_or_default(),
                row_idx + 2,
                "parts CSV",
            )?;
            let location = format!("parts CSV row {}", row_idx + 2);
            let unit_price = exact_price(unit_price.as_deref(), &currency, &location)?;
            validate_price_fields(unit_price.as_ref(), &currency, &location)?;

            let mut tags: Vec<String> = Vec::new();
            if let Some(raw_tags) = get_field(tags_col) {
                tags.extend(
                    raw_tags
                        .split([';', ',', '|'])
                        .map(|t| t.trim().to_lowercase())
                        .filter(|t| !t.is_empty()),
                );
            }
            entries.push(PriceEntry {
                key,
                manufacturer,
                part_number,
                description,
                unit_price,
                currency,
                tags,
            });
        }

        Self::from_entries_with_source(entries, "parts CSV row")
    }

    /// Build a PriceList from a vec of entries (for testing).
    pub fn from_entries(entries: Vec<PriceEntry>) -> Result<Self> {
        Self::from_entries_with_source(entries, "price entry")
    }

    fn from_entries_with_source(entries: Vec<PriceEntry>, source: &str) -> Result<Self> {
        let mut by_key = HashMap::new();
        let mut folded_keys = HashMap::<String, String>::new();
        let mut part_numbers = HashMap::<String, String>::new();
        let mut identities = HashMap::<String, (usize, String)>::new();

        for (index, entry) in entries.into_iter().enumerate() {
            let location = format!("{source} {}", index + 1);
            if entry.key.trim().is_empty() || entry.key.trim() != entry.key {
                anyhow::bail!("{location} has missing or non-canonical key");
            }
            if entry.part_number.trim().is_empty() || entry.part_number.trim() != entry.part_number
            {
                anyhow::bail!("{location} has missing or non-canonical part_number");
            }
            validate_price_fields(entry.unit_price.as_ref(), &entry.currency, &location)?;

            let folded_key = entry.key.to_ascii_lowercase();
            if let Some(previous) = folded_keys.insert(folded_key.clone(), entry.key.clone()) {
                anyhow::bail!(
                    "{location} has duplicate key '{}' (already declared as '{}')",
                    entry.key,
                    previous
                );
            }
            let folded_part = entry.part_number.to_ascii_lowercase();
            if let Some(previous) = part_numbers.insert(folded_part, entry.part_number.clone()) {
                anyhow::bail!(
                    "{location} has duplicate part_number '{}' (already declared as '{}')",
                    entry.part_number,
                    previous
                );
            }
            for (kind, folded, value) in [
                ("key", folded_key, entry.key.as_str()),
                (
                    "part_number",
                    entry.part_number.to_ascii_lowercase(),
                    entry.part_number.as_str(),
                ),
            ] {
                if let Some((previous_index, previous)) = identities.get(&folded) {
                    if *previous_index != index {
                        anyhow::bail!(
                            "{location} {kind} '{value}' contradicts identity '{previous}' from {source} {}",
                            previous_index + 1
                        );
                    }
                } else {
                    identities.insert(folded, (index, format!("{kind} '{value}'")));
                }
            }
            let mut folded_tags = std::collections::HashSet::new();
            for tag in &entry.tags {
                if tag.trim().is_empty() || tag.trim() != tag {
                    anyhow::bail!("{location} has empty or non-canonical tag '{tag}'");
                }
                let folded_tag = tag.to_ascii_lowercase();
                if !folded_tags.insert(folded_tag.clone()) {
                    anyhow::bail!("{location} has duplicate tag '{tag}'");
                }
            }
            by_key.insert(entry.key.clone(), entry);
        }

        Ok(PriceList { by_key })
    }

    /// Number of validated price entries.
    pub fn len(&self) -> usize {
        self.by_key.len()
    }

    /// Whether the validated price list is empty.
    pub fn is_empty(&self) -> bool {
        self.by_key.is_empty()
    }

    /// Look up a validated price entry by its exact catalog key.
    pub fn entry(&self, key: &str) -> Option<&PriceEntry> {
        self.by_key.get(key)
    }

    /// Whether an exact validated catalog key exists.
    pub fn contains_key(&self, key: &str) -> bool {
        self.by_key.contains_key(key)
    }

    /// Resolve the bound part of one BOM line to a price; an unbound line
    /// (`None`) is unresolved.
    ///
    /// Priority:
    /// 1. Explicit PartSpec with unit_price
    /// 2. Exact authored PartSpec part_number or catalog key matched in reference
    /// 3. Unresolved
    ///
    /// Tags and descriptions are suggestion metadata. They are deliberately
    /// excluded here so costed BOM egress cannot purchase a merely similar
    /// part without an authored identity.
    pub fn resolve(&self, part: Option<&PartSpec>) -> Result<ResolvedPrice> {
        // 1. Explicit PartSpec with price
        if let Some(part) = part {
            if let Some(price) = part.unit_price {
                let currency = part.currency.clone().unwrap_or_default();
                let price = partspec_price(
                    price,
                    &currency,
                    &format!("explicit PartSpec '{}'", part.part_number),
                )?;
                return Ok(ResolvedPrice {
                    part_key: None,
                    part_number: Some(part.part_number.clone()),
                    unit_price: Some(price),
                    currency,
                    source: PriceSource::ExplicitPartSpec,
                });
            } else if let Some(currency) = part.currency.as_deref() {
                validate_price_fields(
                    None,
                    currency,
                    &format!("explicit PartSpec '{}'", part.part_number),
                )?;
            }

            // 2. Match by part_number in reference
            if let Some(entry) = self.by_key.values().find(|e| {
                e.part_number.eq_ignore_ascii_case(&part.part_number)
                    || e.key.eq_ignore_ascii_case(&part.part_number)
            }) {
                return Ok(ResolvedPrice {
                    part_key: Some(entry.key.clone()),
                    part_number: Some(entry.part_number.clone()),
                    unit_price: entry.unit_price,
                    currency: entry.currency.clone(),
                    source: PriceSource::ReferenceByPartNumber,
                });
            }
        }

        // 3. Unresolved
        Ok(ResolvedPrice {
            part_key: None,
            part_number: None,
            unit_price: None,
            currency: String::new(),
            source: PriceSource::Unresolved,
        })
    }
}

// ─── Pricing Catalog ──────────────────────────────────────────────

/// A single entry in a project-scoped pricing catalog.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CatalogEntry {
    pub id: Uuid,
    pub part_number: String,
    pub manufacturer: String,
    pub description: String,
    /// Exact authored decimal text, serialized as a string.
    pub unit_price: Option<PriceAmount>,
    pub currency: String,
    pub tags: Vec<String>,
}

/// A project-scoped pricing catalog with UUID-keyed entries.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PriceCatalog {
    pub entries: Vec<CatalogEntry>,
}

impl PriceCatalog {
    /// Create an empty catalog.
    pub fn new() -> Self {
        PriceCatalog {
            entries: Vec::new(),
        }
    }

    /// Deserialize a catalog from JSON.
    pub fn from_json(json: &str) -> Result<Self> {
        let catalog: Self =
            serde_json::from_str(json).context("Failed to parse PriceCatalog JSON")?;
        validate_catalog_entries(&catalog.entries, "PriceCatalog JSON entry")?;
        Ok(catalog)
    }

    /// Serialize the catalog to JSON.
    pub fn to_json(&self) -> Result<String> {
        validate_catalog_entries(&self.entries, "PriceCatalog entry")?;
        serde_json::to_string_pretty(self).context("Failed to serialize PriceCatalog to JSON")
    }

    /// Find an entry by part number (case-insensitive match).
    pub fn find_by_part_number(&self, part_number: &str) -> Option<&CatalogEntry> {
        self.entries
            .iter()
            .find(|e| e.part_number.eq_ignore_ascii_case(part_number))
    }

    /// Find an entry by UUID.
    pub fn find_by_id(&self, id: Uuid) -> Option<&CatalogEntry> {
        self.entries.iter().find(|e| e.id == id)
    }

    /// Upsert entries into the catalog.
    ///
    /// Entries with a matching `part_number` are updated (preserving the existing UUID).
    /// New entries are appended. Returns `(new_count, updated_count)`.
    pub fn upsert(&mut self, incoming: Vec<CatalogEntry>) -> Result<(usize, usize)> {
        validate_catalog_entries(&self.entries, "existing PriceCatalog entry")?;
        validate_catalog_entries(&incoming, "incoming PriceCatalog entry")?;

        // Apply to a clone so validation failures cannot leave a partially
        // updated catalog in memory.
        let mut next = self.clone();
        let mut new_count = 0usize;
        let mut updated_count = 0usize;

        for entry in incoming {
            if let Some(existing) = next
                .entries
                .iter_mut()
                .find(|e| e.part_number.eq_ignore_ascii_case(&entry.part_number))
            {
                // Update in place, preserving the existing UUID
                let preserved_id = existing.id;
                existing.manufacturer = entry.manufacturer;
                existing.description = entry.description;
                existing.unit_price = entry.unit_price;
                existing.currency = entry.currency;
                existing.tags = entry.tags;
                existing.id = preserved_id;
                updated_count += 1;
            } else {
                next.entries.push(entry);
                new_count += 1;
            }
        }

        validate_catalog_entries(&next.entries, "updated PriceCatalog entry")?;
        *self = next;
        Ok((new_count, updated_count))
    }

    /// Parse a CSV string into catalog entries.
    ///
    /// Expected columns: `part_number` (required), `manufacturer`, `description`,
    /// `unit_price`, and an explicit `currency` for priced rows. Accepts valid
    /// `,` thousands separators in prices. Currency symbols are rejected
    /// because the explicit currency column is authoritative. This exact import
    /// does not derive tags from description text.
    pub fn parse_csv(csv_text: &str) -> Result<Vec<CatalogEntry>> {
        let mut reader = csv::Reader::from_reader(csv_text.as_bytes());
        let headers = reader
            .headers()
            .context("Failed to read CSV headers")?
            .clone();

        // Normalize headers: lowercase + trim
        let normalized_headers: Vec<String> =
            headers.iter().map(|h| h.trim().to_lowercase()).collect();

        let column_specs: &[(&str, &[&str])] = &[
            (
                "part_number",
                &["part_number", "part_no", "partnumber", "sku"],
            ),
            ("manufacturer", &["manufacturer", "mfr", "vendor"]),
            ("description", &["description", "desc", "name"]),
            ("unit_price", &["unit_price", "price", "cost", "unit_cost"]),
            ("currency", &["currency", "cur"]),
        ];
        validate_csv_headers(&normalized_headers, column_specs, "catalog CSV")?;
        let find_col = |field: &str, aliases: &[&str]| {
            find_unique_csv_column(&normalized_headers, field, aliases, "catalog CSV")
        };

        let part_number_col = find_col(
            "part_number",
            &["part_number", "part_no", "partnumber", "sku"],
        )?;
        let manufacturer_col = find_col("manufacturer", &["manufacturer", "mfr", "vendor"])?;
        let description_col = find_col("description", &["description", "desc", "name"])?;
        let unit_price_col = find_col("unit_price", &["unit_price", "price", "cost", "unit_cost"])?;
        let currency_col = find_col("currency", &["currency", "cur"])?;

        let part_number_col = part_number_col
            .context("Missing required part_number column (or alias: part_no, partnumber, sku)")?;

        let mut entries = Vec::new();

        for (row_index, result) in reader.records().enumerate() {
            let row = row_index + 2;
            let record = result.with_context(|| format!("Failed to read catalog CSV row {row}"))?;

            let get_field = |col: Option<usize>| -> Option<String> {
                col.and_then(|i| record.get(i))
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            };

            let part_number = match get_field(Some(part_number_col)) {
                Some(pn) => pn,
                None if record.iter().all(|field| field.trim().is_empty()) => continue,
                None => anyhow::bail!(
                    "catalog CSV row {row} column 'part_number' is required for a nonblank row"
                ),
            };
            let manufacturer = get_field(manufacturer_col).unwrap_or_default();
            let description = get_field(description_col).unwrap_or_default();
            let currency = get_field(currency_col).unwrap_or_default();
            let unit_price = parse_price_cell(
                unit_price_col
                    .and_then(|column| record.get(column))
                    .unwrap_or_default(),
                row,
                "catalog CSV",
            )?;
            let location = format!("catalog CSV row {row}");
            exact_price(unit_price.as_deref(), &currency, &location)?;
            let unit_price = unit_price.map(PriceAmount::new);

            entries.push(CatalogEntry {
                id: Uuid::new_v4(),
                part_number,
                manufacturer,
                description,
                unit_price,
                currency,
                tags: Vec::new(),
            });
        }

        validate_catalog_entries(&entries, "catalog CSV row")?;
        Ok(entries)
    }
}

fn validate_catalog_entries(entries: &[CatalogEntry], source: &str) -> Result<()> {
    let mut ids = HashMap::<Uuid, usize>::new();
    let mut part_numbers = HashMap::<String, (usize, String)>::new();

    for (index, entry) in entries.iter().enumerate() {
        let location = format!("{source} {}", index + 1);
        if entry.part_number.trim().is_empty() || entry.part_number.trim() != entry.part_number {
            anyhow::bail!("{location} has missing or non-canonical part_number");
        }
        let price = exact_price(
            entry.unit_price.as_ref().map(PriceAmount::as_str),
            &entry.currency,
            &location,
        )?;
        validate_price_fields(price.as_ref(), &entry.currency, &location)?;

        if let Some(previous) = ids.insert(entry.id, index) {
            anyhow::bail!(
                "{location} has duplicate id '{}' (already declared at {source} {})",
                entry.id,
                previous + 1
            );
        }
        let folded = entry.part_number.to_ascii_lowercase();
        if let Some((previous_index, previous)) =
            part_numbers.insert(folded, (index, entry.part_number.clone()))
        {
            anyhow::bail!(
                "{location} has duplicate part_number '{}' (already declared as '{}' at {source} {})",
                entry.part_number,
                previous,
                previous_index + 1
            );
        }
    }
    Ok(())
}

impl Default for PriceCatalog {
    fn default() -> Self {
        Self::new()
    }
}

// ─── Tests ───────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn usd(text: &str) -> Money {
        Money::parse_with_code(text, "USD").expect("exact USD")
    }

    fn sample_price_list() -> PriceList {
        PriceList::from_entries(vec![
            PriceEntry {
                key: "LC-DUPLEX-3M".into(),
                manufacturer: "CommScope".into(),
                part_number: "FEXLCLC42-MXM003".into(),
                description: Some("LC duplex 3m".into()),
                unit_price: Some(usd("55.99")),
                currency: "USD".into(),
                tags: vec!["patch".into(), "lc".into(), "om4".into(), "3m".into()],
            },
            PriceEntry {
                key: "MPO12-15M".into(),
                manufacturer: "Proline".into(),
                part_number: "PRO-MPOMPO-15M5OM4".into(),
                description: Some("MPO12 15m".into()),
                unit_price: Some(usd("247.99")),
                currency: "USD".into(),
                tags: vec!["patch".into(), "mpo12".into(), "om4".into(), "15m".into()],
            },
            PriceEntry {
                key: "SPINE-32x100G".into(),
                manufacturer: "Generic".into(),
                part_number: "SPINE-32x100G".into(),
                description: Some("Spine switch 32x100G".into()),
                unit_price: None,
                currency: "USD".into(),
                tags: vec!["switch".into(), "spine".into(), "100g".into()],
            },
            PriceEntry {
                key: "LEAF-48x25G".into(),
                manufacturer: "Generic".into(),
                part_number: "LEAF-48x25G".into(),
                description: Some("Leaf switch 48x25G".into()),
                unit_price: Some(usd("8500.00")),
                currency: "USD".into(),
                tags: vec!["switch".into(), "leaf".into(), "25g".into()],
            },
            PriceEntry {
                key: "MPO12-12M".into(),
                manufacturer: "Add-On".into(),
                part_number: "ADDMPOMPO12M5OM4".into(),
                description: Some("MPO12 12m".into()),
                unit_price: Some(usd("257.80")),
                currency: "USD".into(),
                tags: vec!["patch".into(), "mpo12".into(), "om4".into(), "12m".into()],
            },
        ])
        .expect("valid sample price list")
    }

    #[test]
    fn test_load_from_file() {
        // Resolve path relative to workspace root
        let candidates = [
            std::path::PathBuf::from("examples/references/parts/parts_reference.json"),
            std::path::PathBuf::from("../../examples/references/parts/parts_reference.json"),
        ];
        let path = candidates.iter().find(|p| p.exists());
        if let Some(path) = path {
            let pl = PriceList::load(path).unwrap();
            assert!(pl.by_key.len() > 10);
            assert!(pl.by_key.contains_key("LC-DUPLEX-3M"));
            assert!(pl.by_key.contains_key("SPINE-32x100G"));
        }
    }

    #[test]
    fn test_resolve_explicit_part_with_price() {
        let pl = sample_price_list();
        let desc = PartSpec {
            manufacturer: "Custom".into(),
            part_number: "CUSTOM-SW".into(),
            sku: None,
            vendor: None,
            model: None,
            description: None,
            uom: "each".into(),
            qty: 1,
            tags: vec![],
            unit_price: Some(12000.0),
            currency: Some("USD".into()),
        };
        let resolved = pl.resolve(Some(&desc)).expect("resolve price");
        assert_eq!(resolved.source, PriceSource::ExplicitPartSpec);
        assert_eq!(resolved.unit_price, Some(usd("12000.0")));
        assert_eq!(resolved.part_number, Some("CUSTOM-SW".into()));
    }

    #[test]
    fn tag_only_cable_metadata_is_not_authoritative_price_identity() {
        let pl = sample_price_list();
        // Category, tier and cable facts survive only as suggestion
        // metadata on an authored part whose identity is not listed.
        let desc = PartSpec {
            manufacturer: String::new(),
            part_number: "UNLISTED-CABLE".into(),
            sku: None,
            vendor: None,
            model: None,
            description: Some("MPO12 15m".into()),
            uom: "each".into(),
            qty: 1,
            tags: vec!["patch".into(), "mpo12".into(), "om4".into(), "15m".into()],
            unit_price: None,
            currency: None,
        };
        let resolved = pl.resolve(Some(&desc)).expect("resolve price");
        assert_eq!(resolved.source, PriceSource::Unresolved);
        assert_eq!(resolved.unit_price, None);
        assert_eq!(resolved.part_key, None);
    }

    #[test]
    fn tag_only_switch_metadata_is_not_authoritative_price_identity() {
        let pl = sample_price_list();
        // Category, tier and cable facts survive only as suggestion
        // metadata on an authored part whose identity is not listed.
        let desc = PartSpec {
            manufacturer: String::new(),
            part_number: "UNLISTED-SWITCH".into(),
            sku: None,
            vendor: None,
            model: None,
            description: Some("Spine switch 32x100G".into()),
            uom: "each".into(),
            qty: 1,
            tags: vec!["switch".into(), "spine".into(), "100g".into()],
            unit_price: None,
            currency: None,
        };
        let resolved = pl.resolve(Some(&desc)).expect("resolve price");
        assert_eq!(resolved.source, PriceSource::Unresolved);
        assert_eq!(resolved.part_key, None);
        assert_eq!(resolved.unit_price, None);
    }

    #[test]
    fn test_resolve_part_identity_by_part_number() {
        let pl = sample_price_list();
        let desc = PartSpec {
            manufacturer: "".into(),
            part_number: "leaf-48x25g".into(),
            sku: None,
            vendor: None,
            model: Some("leaf-48x25g".into()),
            description: None,
            uom: "each".into(),
            qty: 1,
            tags: vec![],
            unit_price: None,
            currency: None,
        };
        let resolved = pl.resolve(Some(&desc)).expect("resolve price");
        assert_eq!(resolved.source, PriceSource::ReferenceByPartNumber);
        assert_eq!(resolved.part_key, Some("LEAF-48x25G".to_string()));
        assert_eq!(resolved.unit_price, Some(usd("8500.0")));
    }

    #[test]
    fn test_resolve_part_identity_by_catalog_key() {
        let pl = PriceList::from_entries(vec![PriceEntry {
            key: "ARIA-SW-800G-64-TH5-ACF".into(),
            manufacturer: "Aria Networks".into(),
            part_number: "SW-800G-64-TH5-ACF".into(),
            description: Some("Aria Switch 800G TH5".into()),
            unit_price: Some(usd("42000.0")),
            currency: "USD".into(),
            tags: vec!["switch".into(), "800g".into(), "aria".into()],
        }])
        .expect("valid exact price list");
        let desc = PartSpec {
            manufacturer: "".into(),
            part_number: "aria-sw-800g-64-th5-acf".into(),
            sku: None,
            vendor: None,
            model: Some("aria-sw-800g-64-th5-acf".into()),
            description: None,
            uom: "each".into(),
            qty: 1,
            tags: vec![],
            unit_price: None,
            currency: None,
        };
        let resolved = pl.resolve(Some(&desc)).expect("resolve price");
        assert_eq!(resolved.source, PriceSource::ReferenceByPartNumber);
        assert_eq!(
            resolved.part_key,
            Some("ARIA-SW-800G-64-TH5-ACF".to_string())
        );
        assert_eq!(resolved.part_number, Some("SW-800G-64-TH5-ACF".to_string()));
        assert_eq!(resolved.unit_price, Some(usd("42000.0")));
    }

    #[test]
    fn test_resolve_unresolved() {
        let pl = sample_price_list();
        // An unbound BOM line has no authored part identity to price.
        let resolved = pl.resolve(None).expect("resolve price");
        assert_eq!(resolved.source, PriceSource::Unresolved);
        assert_eq!(resolved.unit_price, None);
    }

    #[test]
    fn test_resolve_null_price_still_matches() {
        let pl = sample_price_list();
        let desc = PartSpec {
            manufacturer: String::new(),
            part_number: "SPINE-32x100G".into(),
            sku: None,
            vendor: None,
            model: None,
            description: None,
            uom: "each".into(),
            qty: 1,
            tags: vec![],
            unit_price: None,
            currency: None,
        };
        let resolved = pl.resolve(Some(&desc)).expect("resolve price");
        // Exact authored identity matches SPINE-32x100G, whose price is null.
        assert_eq!(resolved.source, PriceSource::ReferenceByPartNumber);
        assert_eq!(resolved.part_key, Some("SPINE-32x100G".into()));
        assert_eq!(resolved.unit_price, None);
        assert_eq!(resolved.part_number, Some("SPINE-32x100G".into()));
    }

    #[test]
    fn test_catalog_csv_parse() {
        let csv_text = "\
part_number,manufacturer,description,unit_price,currency
MPO12-15M-OM4,Proline,MPO-12 OM4 trunk cable 15m,247.99,USD
LC-3M,CommScope,LC duplex 3m,\"1,055.00\",EUR
";
        let entries = PriceCatalog::parse_csv(csv_text).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].part_number, "MPO12-15M-OM4");
        assert_eq!(entries[0].unit_price, Some(PriceAmount::new("247.99")));
        assert_eq!(entries[0].currency, "USD");
        assert_eq!(entries[1].part_number, "LC-3M");
        assert_eq!(entries[1].unit_price, Some(PriceAmount::new("1055.00")));
        assert_eq!(entries[1].currency, "EUR");
        // Descriptions do not create inferred matching identities.
        assert!(entries[0].tags.is_empty());
    }

    #[test]
    fn test_catalog_upsert() {
        let mut catalog = PriceCatalog::new();

        let entry1 = CatalogEntry {
            id: Uuid::new_v4(),
            part_number: "PART-A".into(),
            manufacturer: "Vendor1".into(),
            description: "Part A original".into(),
            unit_price: Some(PriceAmount::new("100")),
            currency: "USD".into(),
            tags: vec!["a".into()],
        };
        let entry2 = CatalogEntry {
            id: Uuid::new_v4(),
            part_number: "PART-B".into(),
            manufacturer: "Vendor2".into(),
            description: "Part B".into(),
            unit_price: Some(PriceAmount::new("200")),
            currency: "USD".into(),
            tags: vec!["b".into()],
        };

        let (new, updated) = catalog
            .upsert(vec![entry1.clone(), entry2.clone()])
            .expect("valid catalog entries");
        assert_eq!(new, 2);
        assert_eq!(updated, 0);
        assert_eq!(catalog.entries.len(), 2);

        let original_id = catalog.find_by_part_number("PART-A").unwrap().id;

        // Update PART-A, add PART-C
        let entry_a_updated = CatalogEntry {
            id: Uuid::new_v4(), // different UUID — should be ignored in favor of original
            part_number: "PART-A".into(),
            manufacturer: "Vendor1-Updated".into(),
            description: "Part A updated".into(),
            unit_price: Some(PriceAmount::new("150")),
            currency: "USD".into(),
            tags: vec!["a".into(), "updated".into()],
        };
        let entry_c = CatalogEntry {
            id: Uuid::new_v4(),
            part_number: "PART-C".into(),
            manufacturer: "Vendor3".into(),
            description: "Part C".into(),
            unit_price: Some(PriceAmount::new("300")),
            currency: "USD".into(),
            tags: vec!["c".into()],
        };

        let (new, updated) = catalog
            .upsert(vec![entry_a_updated, entry_c])
            .expect("valid catalog update");
        assert_eq!(new, 1);
        assert_eq!(updated, 1);
        assert_eq!(catalog.entries.len(), 3);

        // UUID should be preserved on update
        let refreshed = catalog.find_by_part_number("PART-A").unwrap();
        assert_eq!(refreshed.id, original_id);
        assert_eq!(refreshed.manufacturer, "Vendor1-Updated");
        assert_eq!(refreshed.unit_price, Some(PriceAmount::new("150")));
    }

    // ─── Vendor-catalog CSV import into PriceList ───────────────────

    #[test]
    fn test_price_list_parse_csv_basic() {
        // A typical vendor CSV export with explicit tags.
        let csv_text = "\
key,manufacturer,part_number,description,unit_price,currency,tags
LC-DUPLEX-3M,CommScope,760235074,LC duplex OM4 3m patch,55.99,USD,patch;lc;om4;3m
SPINE-32x100G,Acme,SP-32X100,Spine switch 32x100G,\"12,500.00\",USD,switch;spine;100g
NO-PRICE-RACK,Generic,RACK-42U,EIA 19in 42U rack,,USD,rack;eia;42u
";
        let pl = PriceList::parse_csv(csv_text).unwrap();
        assert_eq!(pl.by_key.len(), 3);

        let lc = pl.by_key.get("LC-DUPLEX-3M").expect("LC entry present");
        assert_eq!(lc.part_number, "760235074");
        assert_eq!(lc.manufacturer, "CommScope");
        assert_eq!(lc.unit_price, Some(usd("55.99")));
        assert_eq!(lc.currency, "USD");
        assert!(lc.tags.contains(&"om4".to_string()));

        // Valid thousands separators are normalized after syntax validation.
        let spine = pl.by_key.get("SPINE-32x100G").unwrap();
        assert_eq!(spine.unit_price, Some(usd("12500.0")));

        // Empty price is allowed (matches existing YAML null-price behavior).
        let rack = pl.by_key.get("NO-PRICE-RACK").unwrap();
        assert_eq!(rack.unit_price, None);
    }

    #[test]
    fn test_price_list_parse_csv_column_aliases_and_derived_key() {
        // Vendor export without a `key` column and using common aliases.
        let csv_text = r#"
SKU,Vendor,Description,Price,Currency,Tags
PRO-MPOMPO-15M5OM4,Proline,MPO12 OM4 trunk 15m,247.99,USD,"patch,mpo12,om4,15m"
"#;
        let pl = PriceList::parse_csv(csv_text).unwrap();
        assert_eq!(pl.by_key.len(), 1);
        // With no explicit key column, the part number becomes the key.
        let e = pl.by_key.get("PRO-MPOMPO-15M5OM4").unwrap();
        assert_eq!(e.part_number, "PRO-MPOMPO-15M5OM4");
        assert_eq!(e.manufacturer, "Proline");
        assert_eq!(e.unit_price, Some(usd("247.99")));
        // Comma-delimited tags are accepted when kept in the declared column.
        assert!(e.tags.contains(&"mpo12".to_string()));
        assert!(e.tags.contains(&"15m".to_string()));
    }

    #[test]
    fn test_price_list_parse_csv_missing_required_column() {
        // No part_number / sku column at all — must be a clear error.
        let csv_text = "manufacturer,description,price\nAcme,Some part,10.0\n";
        let err = PriceList::parse_csv(csv_text).unwrap_err();
        let msg = format!("{err:#}");
        assert!(
            msg.contains("part_number"),
            "error should mention the missing required column, got: {msg}"
        );
    }

    #[test]
    fn price_list_csv_rejects_malformed_nonblank_prices() {
        for invalid in ["not-a-price", "NaN", "inf", "-0.01", "$1.00"] {
            let csv = format!("key,part_number,unit_price,currency\nPART-A,PART-A,{invalid},USD\n");
            let error = PriceList::parse_csv(&csv)
                .expect_err("nonblank invalid price must not become unpriced");
            let message = format!("{error:#}");
            assert!(message.contains("row 2"), "{message}");
            assert!(message.contains("unit_price"), "{message}");
        }
    }

    #[test]
    fn price_list_csv_distinguishes_blank_and_zero_price() {
        let csv = "\
key,part_number,unit_price,currency
UNPRICED,UNPRICED,,
FREE,FREE,0,USD
";
        let prices = PriceList::parse_csv(csv).expect("blank and zero are both valid");

        assert_eq!(prices.by_key["UNPRICED"].unit_price, None);
        assert_eq!(prices.by_key["FREE"].unit_price, Some(usd("0.0")));
    }

    #[test]
    fn price_list_csv_requires_known_currency_for_priced_rows() {
        for currency in ["", "ZZZ", "usd"] {
            let csv =
                format!("key,part_number,unit_price,currency\nPART-A,PART-A,10.00,{currency}\n");
            let error = PriceList::parse_csv(&csv)
                .expect_err("priced row requires explicit known currency");
            let message = format!("{error:#}");
            assert!(message.contains("row 2"), "{message}");
            assert!(message.contains("currency"), "{message}");
        }
    }

    #[test]
    fn price_list_csv_rejects_duplicate_keys_and_part_numbers() {
        let duplicate_key = "\
key,part_number,unit_price,currency
SAME,PART-A,1,USD
SAME,PART-B,2,USD
";
        assert!(
            format!("{:#}", PriceList::parse_csv(duplicate_key).unwrap_err())
                .contains("duplicate key")
        );

        let duplicate_part = "\
key,part_number,unit_price,currency
KEY-A,SAME,1,USD
KEY-B,SAME,2,USD
";
        assert!(
            format!("{:#}", PriceList::parse_csv(duplicate_part).unwrap_err())
                .contains("duplicate part_number")
        );
    }

    #[test]
    fn project_catalog_csv_uses_the_same_strict_price_semantics() {
        let csv = "part_number,unit_price,currency\nPART-A,garbage,USD\n";
        let error = PriceCatalog::parse_csv(csv).expect_err("catalog price must be strict");
        let message = format!("{error:#}");
        assert!(message.contains("row 2"), "{message}");
        assert!(message.contains("unit_price"), "{message}");
    }

    #[test]
    fn test_price_list_load_csv_by_extension() {
        // PriceList::load() must accept a .csv file transparently, so the
        // existing `computwin costed-bom --parts <file>` entry point works.
        let dir = std::env::temp_dir().join(format!("rt-parts-csv-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let csv_path = dir.join("vendor_parts.csv");
        std::fs::write(
            &csv_path,
            "key,manufacturer,part_number,description,unit_price,currency,tags\n\
SPINE-32x100G,Acme,SP-32X100,Spine switch 32x100G,12500.00,USD,switch;spine;100g\n",
        )
        .unwrap();

        let pl = PriceList::load(&csv_path).unwrap();
        assert!(pl.by_key.contains_key("SPINE-32x100G"));

        // Result is usable by the exact authored-part BOM matching path.
        let desc = PartSpec {
            manufacturer: String::new(),
            part_number: "SP-32X100".into(),
            sku: None,
            vendor: None,
            model: None,
            description: None,
            uom: "each".into(),
            qty: 1,
            tags: vec![],
            unit_price: None,
            currency: None,
        };
        let resolved = pl.resolve(Some(&desc)).expect("resolve price");
        assert_eq!(resolved.source, PriceSource::ReferenceByPartNumber);
        assert_eq!(resolved.part_key, Some("SPINE-32x100G".to_string()));
        assert_eq!(resolved.unit_price, Some(usd("12500.0")));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_price_list_load_csv_fixture_round_trip() {
        // A committed fixture CSV exercises the full CSV → PriceList → BOM path.
        let candidates = [
            std::path::PathBuf::from("crates/fabric-workspace/tests/fixtures/vendor_parts.csv"),
            std::path::PathBuf::from("tests/fixtures/vendor_parts.csv"),
        ];
        let path = candidates
            .iter()
            .find(|p| p.exists())
            .expect("vendor_parts.csv fixture must exist");
        let pl = PriceList::load(path).unwrap();
        assert!(pl.by_key.len() >= 3);
        assert!(pl.by_key.contains_key("LC-DUPLEX-3M"));

        let cable = PartSpec {
            manufacturer: String::new(),
            part_number: "PRO-MPOMPO-15M5OM4".into(),
            sku: None,
            vendor: None,
            model: None,
            description: None,
            uom: "each".into(),
            qty: 1,
            tags: vec![],
            unit_price: None,
            currency: None,
        };
        let resolved = pl.resolve(Some(&cable)).expect("resolve cable price");
        assert_eq!(resolved.source, PriceSource::ReferenceByPartNumber);
        assert!(resolved.unit_price.is_some());
    }
}
