//! Exact decimal currency amounts (RT-ARCH-043).
//!
//! A [`Money`] value is a non-negative integer count of currency minor units
//! together with its ISO 4217 code. The minor-unit exponent comes only from
//! the versioned [`CURRENCY_REGISTRY_VERSION`] table below; it is never assumed
//! from a symbol, locale or a two-decimal default. Authored decimals are parsed
//! lexically (never through binary floating point). Digits beyond the currency
//! exponent are rejected unless they are trailing zeros, so the only rounding
//! policy is [`MONEY_ROUNDING_POLICY`]: exact, reject anything inexact.
//! Arithmetic is checked and reports typed overflow.

use std::fmt;

/// The currency exponent registry; any other token is rejected.
pub const CURRENCY_REGISTRY_VERSION: &str = "computwin.iso4217-minor-units.v1";

/// Accept only the currency exponent registry.
pub fn admit_current_currency_registry(value: &str) -> bool {
    value == CURRENCY_REGISTRY_VERSION
}

/// The money rounding policy; any other token is rejected.
pub const MONEY_ROUNDING_POLICY: &str = "computwin.money-rounding.exact-reject.v1";

/// Accept only the money rounding policy.
pub fn admit_current_money_rounding_policy(value: &str) -> bool {
    value == MONEY_ROUNDING_POLICY
}

/// The money text format; any other token is rejected.
pub const MONEY_TEXT_FORMAT: &str = "computwin.money-decimal-text.v1";

/// Accept only the money text format.
pub fn admit_current_money_text_format(value: &str) -> bool {
    value == MONEY_TEXT_FORMAT
}

/// ISO 4217 active currencies and their minor-unit exponents. Codes whose
/// ISO minor unit is "N.A." (precious metals, SDR, testing and "no currency"
/// codes) are deliberately absent and therefore rejected.
const CURRENCY_EXPONENTS: &[(&str, u8)] = &[
    ("AED", 2),
    ("AFN", 2),
    ("ALL", 2),
    ("AMD", 2),
    ("ANG", 2),
    ("AOA", 2),
    ("ARS", 2),
    ("AUD", 2),
    ("AWG", 2),
    ("AZN", 2),
    ("BAM", 2),
    ("BBD", 2),
    ("BDT", 2),
    ("BGN", 2),
    ("BHD", 3),
    ("BIF", 0),
    ("BMD", 2),
    ("BND", 2),
    ("BOB", 2),
    ("BOV", 2),
    ("BRL", 2),
    ("BSD", 2),
    ("BTN", 2),
    ("BWP", 2),
    ("BYN", 2),
    ("BZD", 2),
    ("CAD", 2),
    ("CDF", 2),
    ("CHE", 2),
    ("CHF", 2),
    ("CHW", 2),
    ("CLF", 4),
    ("CLP", 0),
    ("CNY", 2),
    ("COP", 2),
    ("COU", 2),
    ("CRC", 2),
    ("CUC", 2),
    ("CUP", 2),
    ("CVE", 2),
    ("CZK", 2),
    ("DJF", 0),
    ("DKK", 2),
    ("DOP", 2),
    ("DZD", 2),
    ("EGP", 2),
    ("ERN", 2),
    ("ETB", 2),
    ("EUR", 2),
    ("FJD", 2),
    ("FKP", 2),
    ("GBP", 2),
    ("GEL", 2),
    ("GHS", 2),
    ("GIP", 2),
    ("GMD", 2),
    ("GNF", 0),
    ("GTQ", 2),
    ("GYD", 2),
    ("HKD", 2),
    ("HNL", 2),
    ("HRK", 2),
    ("HTG", 2),
    ("HUF", 2),
    ("IDR", 2),
    ("ILS", 2),
    ("INR", 2),
    ("IQD", 3),
    ("IRR", 2),
    ("ISK", 0),
    ("JMD", 2),
    ("JOD", 3),
    ("JPY", 0),
    ("KES", 2),
    ("KGS", 2),
    ("KHR", 2),
    ("KMF", 0),
    ("KPW", 2),
    ("KRW", 0),
    ("KWD", 3),
    ("KYD", 2),
    ("KZT", 2),
    ("LAK", 2),
    ("LBP", 2),
    ("LKR", 2),
    ("LRD", 2),
    ("LSL", 2),
    ("LYD", 3),
    ("MAD", 2),
    ("MDL", 2),
    ("MGA", 2),
    ("MKD", 2),
    ("MMK", 2),
    ("MNT", 2),
    ("MOP", 2),
    ("MRU", 2),
    ("MUR", 2),
    ("MVR", 2),
    ("MWK", 2),
    ("MXN", 2),
    ("MXV", 2),
    ("MYR", 2),
    ("MZN", 2),
    ("NAD", 2),
    ("NGN", 2),
    ("NIO", 2),
    ("NOK", 2),
    ("NPR", 2),
    ("NZD", 2),
    ("OMR", 3),
    ("PAB", 2),
    ("PEN", 2),
    ("PGK", 2),
    ("PHP", 2),
    ("PKR", 2),
    ("PLN", 2),
    ("PYG", 0),
    ("QAR", 2),
    ("RON", 2),
    ("RSD", 2),
    ("RUB", 2),
    ("RWF", 0),
    ("SAR", 2),
    ("SBD", 2),
    ("SCR", 2),
    ("SDG", 2),
    ("SEK", 2),
    ("SGD", 2),
    ("SHP", 2),
    ("SLE", 2),
    ("SLL", 2),
    ("SOS", 2),
    ("SRD", 2),
    ("SSP", 2),
    ("STN", 2),
    ("SVC", 2),
    ("SYP", 2),
    ("SZL", 2),
    ("THB", 2),
    ("TJS", 2),
    ("TMT", 2),
    ("TND", 3),
    ("TOP", 2),
    ("TRY", 2),
    ("TTD", 2),
    ("TWD", 2),
    ("TZS", 2),
    ("UAH", 2),
    ("UGX", 0),
    ("USD", 2),
    ("USN", 2),
    ("UYI", 0),
    ("UYU", 2),
    ("UYW", 4),
    ("UZS", 2),
    ("VED", 2),
    ("VES", 2),
    ("VND", 0),
    ("VUV", 0),
    ("WST", 2),
    ("XAF", 0),
    ("XCD", 2),
    ("XOF", 0),
    ("XPF", 0),
    ("YER", 2),
    ("ZAR", 2),
    ("ZMW", 2),
    ("ZWG", 2),
];

/// Typed failure for exact money parsing and arithmetic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MoneyError {
    /// The code is not an ISO 4217 currency in the versioned registry.
    UnknownCurrency(String),
    /// The text is not an unsigned plain decimal.
    Malformed(String),
    /// The value is negative.
    Negative(String),
    /// Non-zero digits exceed the currency exponent.
    ExcessPrecision {
        text: String,
        currency: String,
        exponent: u8,
    },
    /// The minor-unit count or a product/sum does not fit in `u64`.
    Overflow(String),
    /// Two amounts with different currencies were combined.
    CurrencyMismatch { left: String, right: String },
}

impl fmt::Display for MoneyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownCurrency(code) => write!(
                f,
                "currency '{code}' is not in registry {CURRENCY_REGISTRY_VERSION}"
            ),
            Self::Malformed(text) => {
                write!(f, "money amount '{text}' is not an unsigned plain decimal")
            }
            Self::Negative(text) => write!(f, "money amount '{text}' is negative"),
            Self::ExcessPrecision {
                text,
                currency,
                exponent,
            } => write!(
                f,
                "money amount '{text}' has excess precision for {currency} (exponent {exponent}); \
                 policy {MONEY_ROUNDING_POLICY} never rounds"
            ),
            Self::Overflow(context) => write!(f, "money overflow: {context}"),
            Self::CurrencyMismatch { left, right } => {
                write!(f, "money currency mismatch: {left} vs {right}")
            }
        }
    }
}

impl std::error::Error for MoneyError {}

/// A validated ISO 4217 currency code from the versioned registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CurrencyCode {
    code: [u8; 3],
    exponent: u8,
}

impl CurrencyCode {
    /// Resolve a currency code through the versioned registry.
    pub fn parse(code: &str) -> Result<Self, MoneyError> {
        CURRENCY_EXPONENTS
            .iter()
            .find(|(candidate, _)| *candidate == code)
            .map(|(candidate, exponent)| {
                let bytes = candidate.as_bytes();
                Self {
                    code: [bytes[0], bytes[1], bytes[2]],
                    exponent: *exponent,
                }
            })
            .ok_or_else(|| MoneyError::UnknownCurrency(code.to_string()))
    }

    /// The three-letter code.
    pub fn as_str(&self) -> &str {
        // Registry codes are ASCII uppercase.
        std::str::from_utf8(&self.code).expect("registry currency codes are ASCII")
    }

    /// Minor-unit exponent from the registry.
    pub fn exponent(&self) -> u8 {
        self.exponent
    }
}

impl fmt::Display for CurrencyCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// An exact, non-negative amount of one currency in integer minor units.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Money {
    minor_units: u64,
    currency: CurrencyCode,
}

impl Money {
    /// Zero of `currency`.
    pub fn zero(currency: CurrencyCode) -> Self {
        Self {
            minor_units: 0,
            currency,
        }
    }

    /// Construct from an exact minor-unit count.
    pub fn from_minor_units(minor_units: u64, currency: CurrencyCode) -> Self {
        Self {
            minor_units,
            currency,
        }
    }

    /// Parse an authored unsigned plain decimal (`digits[.digits]`) without
    /// any intermediate binary floating point.
    pub fn parse(text: &str, currency: CurrencyCode) -> Result<Self, MoneyError> {
        if let Some(rest) = text.strip_prefix('-') {
            if !rest.is_empty() {
                return Err(MoneyError::Negative(text.to_string()));
            }
        }
        let (integer, fraction) = match text.split_once('.') {
            Some((integer, fraction)) => (integer, Some(fraction)),
            None => (text, None),
        };
        let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
        if !digits(integer) || fraction.is_some_and(|fraction| !digits(fraction)) {
            return Err(MoneyError::Malformed(text.to_string()));
        }
        let fraction = fraction.unwrap_or("");
        let exponent = usize::from(currency.exponent);
        let (kept, excess) = if fraction.len() > exponent {
            fraction.split_at(exponent)
        } else {
            (fraction, "")
        };
        if excess.bytes().any(|byte| byte != b'0') {
            return Err(MoneyError::ExcessPrecision {
                text: text.to_string(),
                currency: currency.as_str().to_string(),
                exponent: currency.exponent,
            });
        }
        let overflow = || MoneyError::Overflow(format!("'{text}' {currency} minor units"));
        let mut minor: u64 = 0;
        for byte in integer.bytes().chain(kept.bytes()) {
            minor = minor
                .checked_mul(10)
                .and_then(|value| value.checked_add(u64::from(byte - b'0')))
                .ok_or_else(overflow)?;
        }
        for _ in kept.len()..exponent {
            minor = minor.checked_mul(10).ok_or_else(overflow)?;
        }
        Ok(Self {
            minor_units: minor,
            currency,
        })
    }

    /// Parse `text` in the currency named by `code`.
    pub fn parse_with_code(text: &str, code: &str) -> Result<Self, MoneyError> {
        Self::parse(text, CurrencyCode::parse(code)?)
    }

    /// Exact integer minor units.
    pub fn minor_units(&self) -> u64 {
        self.minor_units
    }

    /// The amount's currency.
    pub fn currency(&self) -> CurrencyCode {
        self.currency
    }

    /// Multiply by an integer quantity with typed overflow.
    pub fn checked_mul_quantity(&self, quantity: u64) -> Result<Self, MoneyError> {
        self.minor_units
            .checked_mul(quantity)
            .map(|minor_units| Self {
                minor_units,
                currency: self.currency,
            })
            .ok_or_else(|| MoneyError::Overflow(format!("{self} {} x {quantity}", self.currency)))
    }

    /// Add two amounts of the same currency with typed overflow.
    pub fn checked_add(&self, other: &Self) -> Result<Self, MoneyError> {
        if self.currency != other.currency {
            return Err(MoneyError::CurrencyMismatch {
                left: self.currency.as_str().to_string(),
                right: other.currency.as_str().to_string(),
            });
        }
        self.minor_units
            .checked_add(other.minor_units)
            .map(|minor_units| Self {
                minor_units,
                currency: self.currency,
            })
            .ok_or_else(|| MoneyError::Overflow(format!("{self} + {other} {}", self.currency)))
    }
}

/// Canonical decimal text with exactly the currency exponent's fraction
/// digits (no fraction for exponent zero), without the currency code.
impl fmt::Display for Money {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let exponent = u32::from(self.currency.exponent);
        if exponent == 0 {
            return write!(f, "{}", self.minor_units);
        }
        let scale = 10u64.pow(exponent);
        write!(
            f,
            "{}.{:0width$}",
            self.minor_units / scale,
            self.minor_units % scale,
            width = exponent as usize
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn money(text: &str, code: &str) -> Result<Money, MoneyError> {
        Money::parse_with_code(text, code)
    }

    #[test]
    fn each_money_format_is_v1_only() {
        let formats: [(&str, &str, fn(&str) -> bool); 3] = [
            (
                CURRENCY_REGISTRY_VERSION,
                "computwin.iso4217-minor-units.v1",
                admit_current_currency_registry,
            ),
            (
                MONEY_ROUNDING_POLICY,
                "computwin.money-rounding.exact-reject.v1",
                admit_current_money_rounding_policy,
            ),
            (
                MONEY_TEXT_FORMAT,
                "computwin.money-decimal-text.v1",
                admit_current_money_text_format,
            ),
        ];
        for (constant, v1, admit) in formats {
            assert_eq!(constant, v1);
            assert!(admit(v1));
            let (family, _) = v1.rsplit_once('.').unwrap();
            for other in [
                format!("{family}.v2"),
                format!("{family}.v0"),
                family.replace("computwin", "racktwin") + ".v1",
                String::new(),
            ] {
                assert!(!admit(&other), "{other}");
            }
        }
    }

    #[test]
    fn parse_and_format_vectors() {
        for (text, code, minor, canonical) in [
            ("0.1", "USD", 10, "0.10"),
            ("0.01", "USD", 1, "0.01"),
            ("19.99", "USD", 1999, "19.99"),
            ("1.500", "USD", 150, "1.50"),
            ("7", "USD", 700, "7.00"),
            ("1500", "JPY", 1500, "1500"),
            ("1500.0", "JPY", 1500, "1500"),
            ("1.234", "BHD", 1234, "1.234"),
            ("0.0001", "CLF", 1, "0.0001"),
            ("0", "EUR", 0, "0.00"),
        ] {
            let value = money(text, code).unwrap();
            assert_eq!(value.minor_units(), minor, "{text} {code}");
            assert_eq!(value.to_string(), canonical, "{text} {code}");
            assert_eq!(money(canonical, code).unwrap(), value, "round trip");
        }
    }

    #[test]
    fn rejects_inexact_or_malformed_inputs() {
        assert!(matches!(
            money("0.005", "USD"),
            Err(MoneyError::ExcessPrecision { .. })
        ));
        assert!(matches!(
            money("1.5", "JPY"),
            Err(MoneyError::ExcessPrecision { .. })
        ));
        assert!(matches!(
            money("-1.00", "USD"),
            Err(MoneyError::Negative(_))
        ));
        for malformed in [
            "", ".5", "5.", "1e3", "1,000", "+1", " 1", "NaN", "inf", "0x10",
        ] {
            assert!(
                matches!(money(malformed, "USD"), Err(MoneyError::Malformed(_))),
                "{malformed:?}"
            );
        }
        for unknown in ["ZZZ", "usd", "XAU", "XXX", "US", "USDD"] {
            assert!(matches!(
                money("1", unknown),
                Err(MoneyError::UnknownCurrency(_))
            ));
        }
        assert!(matches!(
            money("184467440737095516.16", "USD"),
            Err(MoneyError::Overflow(_))
        ));
        assert_eq!(
            money("184467440737095516.15", "USD").unwrap().minor_units(),
            u64::MAX
        );
    }

    #[test]
    fn arithmetic_is_exact_and_checked() {
        let tenth = money("0.1", "USD").unwrap();
        let mut total = Money::zero(tenth.currency());
        for _ in 0..10 {
            total = total.checked_add(&tenth).unwrap();
        }
        assert_eq!(total.to_string(), "1.00");
        assert_eq!(tenth.checked_mul_quantity(3).unwrap().to_string(), "0.30");
        assert!(matches!(
            Money::from_minor_units(u64::MAX, tenth.currency()).checked_mul_quantity(2),
            Err(MoneyError::Overflow(_))
        ));
        assert!(matches!(
            Money::from_minor_units(u64::MAX, tenth.currency()).checked_add(&tenth),
            Err(MoneyError::Overflow(_))
        ));
        assert!(matches!(
            tenth.checked_add(&money("1", "EUR").unwrap()),
            Err(MoneyError::CurrencyMismatch { .. })
        ));
    }
}
