use fabric_model::PartSpec;
use fabric_workspace::price_list::{
    CatalogEntry, PriceAmount, PriceCatalog, PriceList, PriceSource,
};

/// An authored part whose description and tags name a listed catalog row but
/// whose part number is not listed: suggestion metadata, never identity.
fn unlisted_leaf_switch_part() -> PartSpec {
    PartSpec {
        manufacturer: String::new(),
        part_number: "UNLISTED-1".into(),
        sku: None,
        vendor: None,
        model: None,
        description: Some("leaf switch".into()),
        uom: "each".into(),
        qty: 1,
        tags: vec!["switch".into(), "leaf".into()],
        unit_price: None,
        currency: None,
    }
}
use uuid::Uuid;

fn load_price_json(json: &str) -> anyhow::Result<PriceList> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("prices.json");
    std::fs::write(&path, json)?;
    PriceList::load(&path)
}

#[test]
fn nonblank_invalid_prices_are_rejected_with_row_and_column() {
    for invalid in ["not-a-price", "NaN", "inf", "-0.01", "$1.00"] {
        let csv = format!("key,part_number,unit_price,currency\nPART-A,PART-A,{invalid},USD\n");
        let error =
            PriceList::parse_csv(&csv).expect_err("nonblank invalid price must not be unpriced");
        let message = format!("{error:#}");
        assert!(message.contains("row 2"), "{message}");
        assert!(message.contains("unit_price"), "{message}");
    }
}

#[test]
fn nonblank_rows_without_part_identity_are_not_silently_skipped() {
    let csv = "part_number,unit_price,currency\n,10.00,USD\n";
    let error = PriceList::parse_csv(csv)
        .expect_err("a nonblank price row without part identity must fail closed");
    let message = format!("{error:#}");
    assert!(message.contains("row 2"), "{message}");
    assert!(message.contains("part_number"), "{message}");
}

#[test]
fn blank_price_and_valid_zero_price_are_distinct() {
    let csv = "\
key,part_number,unit_price,currency
UNPRICED,UNPRICED,,
FREE,FREE,0,USD
";
    let prices = PriceList::parse_csv(csv).expect("blank and zero are both valid");

    assert_eq!(prices.entry("UNPRICED").unwrap().unit_price, None);
    assert_eq!(
        prices.entry("FREE").unwrap().unit_price,
        Some(fabric_model::money::Money::parse_with_code("0", "USD").unwrap())
    );
}

#[test]
fn priced_rows_require_explicit_known_currency() {
    for currency in ["", "ZZZ", "usd"] {
        let csv = format!("key,part_number,unit_price,currency\nPART-A,PART-A,10.00,{currency}\n");
        let error =
            PriceList::parse_csv(&csv).expect_err("priced row requires known explicit currency");
        let message = format!("{error:#}");
        assert!(message.contains("row 2"), "{message}");
        assert!(message.contains("currency"), "{message}");
    }
}

#[test]
fn duplicate_keys_and_part_numbers_are_rejected() {
    let duplicate_key = "\
key,part_number,unit_price,currency
SAME,PART-A,1,USD
SAME,PART-B,2,USD
";
    assert!(
        format!("{:#}", PriceList::parse_csv(duplicate_key).unwrap_err()).contains("duplicate key")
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
fn duplicate_tags_cannot_satisfy_missing_exact_requirements() {
    let csv = "\
key,part_number,unit_price,currency,tags
SW-A,SW-A,10,USD,switch;SWITCH
";
    let error = PriceList::parse_csv(csv).expect_err("duplicate semantic tags must be rejected");
    assert!(format!("{error:#}").contains("duplicate tag"));
}

#[test]
fn project_catalog_uses_the_same_strict_price_semantics() {
    let csv = "part_number,unit_price,currency\nPART-A,garbage,USD\n";
    let error = PriceCatalog::parse_csv(csv).expect_err("catalog price must be strict");
    let message = format!("{error:#}");
    assert!(message.contains("row 2"), "{message}");
    assert!(message.contains("unit_price"), "{message}");
}

#[test]
fn json_and_csv_share_finite_nonnegative_currency_validation() {
    for (price, currency) in [("NaN", "USD"), ("-1", "USD"), ("1", "")] {
        let json = format!(
            r#"{{"parts":[{{"key":"PART-A","manufacturer":"Vendor","part_number":"PART-A","unit_price":"{price}","currency":"{currency}"}}]}}"#
        );
        let error = load_price_json(&json).expect_err("invalid JSON price must fail closed");
        let message = format!("{error:#}");
        assert!(message.contains("price-list part 1"), "{message}");
        assert!(
            message.contains("unit_price") || message.contains("currency"),
            "{message}"
        );
    }
}

#[test]
fn json_price_typos_cannot_be_reinterpreted_as_unpriced() {
    let json = r#"{"parts":[{"key":"PART-A","manufacturer":"Vendor","part_number":"PART-A","unit_prcie":10,"currency":"USD"}]}"#;
    let error = load_price_json(json).expect_err("unknown price field must fail closed");
    let message = format!("{error:#}");
    assert!(message.contains("unit_prcie"), "{message}");
    assert!(message.contains("unknown field"), "{message}");
}

#[test]
fn json_prices_must_be_exact_decimals_not_binary_floats() {
    let float = r#"{"parts":[{"key":"PART-A","manufacturer":"Vendor","part_number":"PART-A","unit_price":55.99,"currency":"USD"}]}"#;
    let message = format!("{:#}", load_price_json(float).unwrap_err());
    assert!(message.contains("binary floating point"), "{message}");
    // RT-ARCH-771 (XIAO retest): the error shows the accepted form.
    assert!(message.contains(r#""unit_price": "55.99""#), "{message}");

    let exact = r#"{"parts":[{"key":"PART-A","manufacturer":"Vendor","part_number":"PART-A","unit_price":"55.99","currency":"USD"},{"key":"PART-B","manufacturer":"Vendor","part_number":"PART-B","unit_price":10,"currency":"USD"}]}"#;
    let list = load_price_json(exact).unwrap();
    assert_eq!(list.len(), 2);
}

#[test]
fn yaml_price_lists_are_not_accepted() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("prices.yaml");
    std::fs::write(
        &path,
        "parts:\n  - key: PART-A\n    manufacturer: Vendor\n    part_number: PART-A\n",
    )
    .unwrap();
    assert!(PriceList::load(&path).is_err());
}

#[test]
fn csv_unknown_or_duplicate_semantic_columns_fail_closed() {
    let typo = "part_number,unit_prcie,currency\nPART-A,10,USD\n";
    let error = PriceList::parse_csv(typo).expect_err("unknown price header must fail closed");
    assert!(format!("{error:#}").contains("unit_prcie"));

    let contradictory = "part_number,sku,unit_price,currency\nPART-A,PART-B,10,USD\n";
    let error = PriceList::parse_csv(contradictory)
        .expect_err("two part-number columns must not be selected by order");
    let message = format!("{error:#}");
    assert!(message.contains("contradictory columns"), "{message}");
    assert!(message.contains("part_number"), "{message}");
}

#[test]
fn json_rejects_duplicate_and_cross_namespace_part_identities() {
    let duplicate = r#"{"parts":[
        {"key":"KEY-A","manufacturer":"Vendor","part_number":"PART-A"},
        {"key":"key-a","manufacturer":"Vendor","part_number":"PART-B"}]}"#;
    assert!(format!("{:#}", load_price_json(duplicate).unwrap_err()).contains("duplicate key"));

    let contradictory = r#"{"parts":[
        {"key":"SHARED","manufacturer":"Vendor","part_number":"PART-A"},
        {"key":"KEY-B","manufacturer":"Vendor","part_number":"shared"}]}"#;
    assert!(format!("{:#}", load_price_json(contradictory).unwrap_err())
        .contains("contradicts identity"));
}

#[test]
fn json_parts_list_loads_with_exact_prices() {
    let json = r#"{"parts":[{"key":"LC-DUPLEX-3M","manufacturer":"CommScope","part_number":"760235074","unit_price":"55.99","currency":"USD","tags":["patch","lc"]}]}"#;
    let list = load_price_json(json).unwrap();
    assert!(list.contains_key("LC-DUPLEX-3M"));
}

#[test]
fn catalog_json_is_validated_on_read_and_write() {
    let id = Uuid::new_v4();
    let json = format!(
        r#"{{"entries":[{{"id":"{id}","part_number":"PART-A","manufacturer":"Vendor","description":"Part A","unit_price":"inf","currency":"USD","tags":[]}}]}}"#
    );
    assert!(format!("{:#}", PriceCatalog::from_json(&json).unwrap_err()).contains("unit_price"));

    let invalid = PriceCatalog {
        entries: vec![CatalogEntry {
            id,
            part_number: "PART-A".into(),
            manufacturer: "Vendor".into(),
            description: "Part A".into(),
            unit_price: Some(PriceAmount::new("10")),
            currency: String::new(),
            tags: vec![],
        }],
    };
    assert!(format!("{:#}", invalid.to_json().unwrap_err()).contains("currency"));
}

#[test]
fn catalog_upsert_rejects_invalid_batch_atomically() {
    let original = CatalogEntry {
        id: Uuid::new_v4(),
        part_number: "PART-A".into(),
        manufacturer: "Vendor".into(),
        description: "Original".into(),
        unit_price: Some(PriceAmount::new("1")),
        currency: "USD".into(),
        tags: vec![],
    };
    let mut catalog = PriceCatalog {
        entries: vec![original.clone()],
    };
    let duplicate_id = CatalogEntry {
        id: original.id,
        part_number: "PART-B".into(),
        manufacturer: "Vendor".into(),
        description: "Contradiction".into(),
        unit_price: Some(PriceAmount::new("2")),
        currency: "USD".into(),
        tags: vec![],
    };

    catalog
        .upsert(vec![
            CatalogEntry {
                description: "Would update".into(),
                ..original.clone()
            },
            duplicate_id,
        ])
        .expect_err("duplicate UUID must reject the entire update");
    assert_eq!(catalog.entries.len(), 1);
    assert_eq!(catalog.entries[0].description, "Original");
}

#[test]
fn exact_price_list_does_not_infer_tags_from_description() {
    let prices = PriceList::parse_csv(
        "part_number,description,unit_price,currency\nSW-A,leaf switch,10,USD\n",
    )
    .expect("valid catalog without explicit tags");
    let resolved = prices
        .resolve(Some(&unlisted_leaf_switch_part()))
        .expect("absence is not an error");
    assert_eq!(resolved.source, PriceSource::Unresolved);
    assert_eq!(resolved.unit_price, None);
    assert_eq!(resolved.part_number, None);
}

#[test]
fn authoritative_price_resolution_does_not_select_a_part_by_tags() {
    let prices =
        PriceList::parse_csv("part_number,unit_price,currency,tags\nSW-A,10,USD,switch;leaf\n")
            .expect("valid catalog with suggestion metadata");

    let resolved = prices
        .resolve(Some(&unlisted_leaf_switch_part()))
        .expect("unresolved authoritative identity is typed absence");

    assert_eq!(resolved.source, PriceSource::Unresolved);
    assert_eq!(resolved.unit_price, None);
    assert_eq!(resolved.part_number, None);
}
