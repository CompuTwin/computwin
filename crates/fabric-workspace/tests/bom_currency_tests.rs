//! Integration tests: currency-aware BOM totals (Review-ID: BOM-1).
//!
//! Costed BOM generation must never sum line items denominated in different
//! currencies into a single number — that silently mislabels EUR (or any
//! non-USD) spend as USD. These tests pin the decided semantics:
//!
//! 1. Totals are grouped by resolved currency (`BTreeMap<String, Money>`, exact
//!    minor units), not a single number. Every priced catalog row carries explicit currency.
//! 2. The costed CSV has a trailing `currency` column, empty on unpriced
//!    rows.
//! 3. Unpriced line items are counted and excluded from every total, rather
//!    than silently folded into a total tagged with a bare `*`.

use fabric_artifacts::{BomLine, Money, ResolvedCost};

fn money(text: &str, currency: &str) -> Money {
    Money::parse_with_code(text, currency).expect("exact fixture price")
}
use fabric_model::schema::NodeKind;
use fabric_model::GraphHierarchyNodeDef;
use fabric_model::{
    connector_id, ComputeDef, ConnectionDef, ConnectorDef, FabricDef, PartSpec, PortDef,
    PortDirection, Provenance, SwitchDef, Unverified,
};
use fabric_workspace::price_list::{PriceEntry, PriceList};

fn resolve_test_price(prices: &PriceList, item: &BomLine) -> anyhow::Result<ResolvedCost> {
    let resolved = prices.resolve(item.part.as_ref())?;
    Ok(ResolvedCost {
        part_key: resolved.part_key,
        part_number: resolved.part_number,
        unit_price: resolved.unit_price,
        currency: resolved.currency,
    })
}

type Row = std::collections::BTreeMap<String, String>;

/// Header-keyed rows of a costed BOM.
fn costed_rows(path: &std::path::Path) -> Vec<Row> {
    let mut reader = csv::Reader::from_path(path).expect("open costed BOM");
    let headers = reader.headers().expect("costed BOM header").clone();
    reader
        .records()
        .map(|record| {
            let record = record.expect("costed BOM record");
            headers
                .iter()
                .zip(record.iter())
                .map(|(key, value)| (key.to_owned(), value.to_owned()))
                .collect()
        })
        .collect()
}

/// (price_status, line_total, currency) of every summary row.
fn summary_rows(rows: &[Row]) -> Vec<(String, String, String)> {
    rows.iter()
        .filter(|row| row["category"].is_empty())
        .map(|row| {
            (
                row["price_status"].clone(),
                row["line_total"].clone(),
                row["currency"].clone(),
            )
        })
        .collect()
}

fn s3(a: &str, b: &str, c: &str) -> (String, String, String) {
    (a.to_owned(), b.to_owned(), c.to_owned())
}

fn generate_costed_bom(
    view: &fabric_artifacts::ValidatedMaterializedView,
    prices: &PriceList,
    output: &std::path::Path,
) -> anyhow::Result<fabric_artifacts::CostedBomSummary> {
    fabric_artifacts::generate_validated_costed_bom(
        view,
        |item| resolve_test_price(prices, item),
        output,
    )
}

fn trusted_view(fabric: &FabricDef) -> fabric_artifacts::ValidatedMaterializedView {
    let mut fabric = fabric.clone();
    add_explicit_device_hierarchy(&mut fabric);
    let view = fabric_engine::materialization::materialize(&fabric, Default::default())
        .expect("materialize");
    let trusted_fabric = fabric_trust::validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::bom_currency_tests::checked_connector_catalog(),
        Unverified::new(
            fabric,
            Provenance::with_source("bom currency tests", "fixture fabric"),
        ),
    )
    .expect("valid FabricDef root");
    fabric_trust::validate_materialized_view(
        &trusted_fabric,
        Unverified::new(
            view,
            Provenance::with_source("bom currency tests", "fixture view"),
        ),
    )
    .expect("validated materialized view")
}

fn add_explicit_device_hierarchy(fabric: &mut FabricDef) {
    assert!(fabric.graph_hierarchy.is_empty());
    let mut traversal_order = 0;
    for switch in &fabric.switches {
        fabric.graph_hierarchy.push(GraphHierarchyNodeDef {
            local_id: switch.name.clone(),
            path: switch.path.clone(),
            parent_path: None,
            kind: NodeKind::Switch,
            logical_plane_ordinal: None,
            sibling_order: traversal_order,
            traversal_order,
        });
        traversal_order += 1;
    }
    for compute in &fabric.computes {
        fabric.graph_hierarchy.push(GraphHierarchyNodeDef {
            local_id: compute.name.clone(),
            path: compute.path.clone(),
            parent_path: None,
            kind: NodeKind::Compute,
            logical_plane_ordinal: None,
            sibling_order: traversal_order,
            traversal_order,
        });
        traversal_order += 1;
    }
}

fn part_spec(part_number: &str) -> PartSpec {
    PartSpec {
        manufacturer: "".into(),
        part_number: part_number.into(),
        sku: None,
        vendor: None,
        model: None,
        description: None,
        uom: "each".into(),
        qty: 1,
        tags: vec![],
        unit_price: None,
        currency: None,
    }
}

/// A minimal fabric: one switch and one compute node, each carrying an
/// explicit part number so the price list resolves them by part-number
/// lookup regardless of category.
fn fabric_with_parts(switch_part: &str, compute_part: &str) -> FabricDef {
    let mut fabric = FabricDef::new("currency-test");

    let mut sw = SwitchDef {
        name: "sw0".into(),
        path: "dc/sw0".into(),
        tier: "leaf".into(),
        num_ports: 1,
        ports: vec![PortDef {
            index: 0,
            path: "dc/sw0/p0".into(),
            direction: PortDirection::Down,
        }],
        height_u: Some(1),
        ..Default::default()
    };
    sw.part = Some(part_spec(switch_part));
    fabric.add_switch(sw);

    let mut comp = ComputeDef {
        name: "n0".into(),
        path: "dc/n0".into(),
        num_nics: 1,
        ports: vec![PortDef {
            index: 0,
            path: "dc/n0/nic0".into(),
            direction: PortDirection::Up,
        }],
        height_u: Some(1),
        ..Default::default()
    };
    comp.part = Some(part_spec(compute_part));
    fabric.add_compute(comp);

    fabric
}

#[test]
fn mixed_currency_totals_are_kept_separate() {
    let parts = PriceList::from_entries(vec![
        PriceEntry {
            key: "SW-1".into(),
            manufacturer: "Example".into(),
            part_number: "SW-1".into(),
            description: Some("Leaf switch".into()),
            unit_price: Some(money("42000.0", "EUR")),
            currency: "EUR".into(),
            tags: vec!["switch".into()],
        },
        PriceEntry {
            key: "CBL-1".into(),
            manufacturer: "Example".into(),
            part_number: "CBL-1".into(),
            description: Some("Compute node".into()),
            unit_price: Some(money("55.99", "USD")),
            currency: "USD".into(),
            tags: vec!["compute".into()],
        },
    ])
    .expect("valid mixed-currency price list");
    let fabric = fabric_with_parts("SW-1", "CBL-1");

    let dir = tempfile::tempdir().unwrap();
    let costed = generate_costed_bom(&trusted_view(&fabric), &parts, dir.path()).unwrap();

    assert_eq!(costed.totals.len(), 2, "one total per currency");
    assert_eq!(costed.totals["EUR"].to_string(), "42000.00");
    assert_eq!(costed.totals["USD"].to_string(), "55.99");
    assert_eq!(costed.unpriced_count, 0);

    // CSV carries a trailing currency column on every priced row.
    let content = std::fs::read_to_string(&costed.path).unwrap();
    assert!(content.lines().next().unwrap().ends_with(",currency"));
    let rows = costed_rows(&costed.path);
    let priced = |part_number: &str| {
        rows.iter()
            .filter(|row| row["part_number"] == part_number)
            .map(|row| {
                (
                    row["price_status"].as_str(),
                    row["price_key"].as_str(),
                    row["unit_price"].as_str(),
                    row["quantity"].as_str(),
                    row["line_total"].as_str(),
                    row["currency"].as_str(),
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        priced("SW-1"),
        [("priced", "SW-1", "42000.00", "1", "42000.00", "EUR")]
    );
    assert_eq!(
        priced("CBL-1"),
        [("priced", "CBL-1", "55.99", "1", "55.99", "USD")]
    );

    // One grand_total row per currency, never a single summed number.
    assert_eq!(
        summary_rows(&rows),
        [
            s3("grand_total", "42000.00", "EUR"),
            s3("grand_total", "55.99", "USD")
        ]
    );
}

#[test]
fn uniform_currency_total_is_labeled() {
    let parts = PriceList::from_entries(vec![
        PriceEntry {
            key: "SW-1".into(),
            manufacturer: "Example".into(),
            part_number: "SW-1".into(),
            description: Some("Leaf switch".into()),
            unit_price: Some(money("8500.0", "USD")),
            currency: "USD".into(),
            tags: vec!["switch".into()],
        },
        PriceEntry {
            key: "CBL-1".into(),
            manufacturer: "Example".into(),
            part_number: "CBL-1".into(),
            description: Some("Compute node".into()),
            unit_price: Some(money("10000.0", "USD")),
            currency: "USD".into(),
            tags: vec!["compute".into()],
        },
    ])
    .expect("valid USD price list");
    let fabric = fabric_with_parts("SW-1", "CBL-1");

    let dir = tempfile::tempdir().unwrap();
    let costed = generate_costed_bom(&trusted_view(&fabric), &parts, dir.path()).unwrap();

    assert_eq!(costed.totals.len(), 1, "single currency -> single total");
    assert_eq!(costed.totals["USD"].to_string(), "18500.00");
    assert_eq!(costed.unpriced_count, 0);

    // Only one grand_total row is emitted when everything is one currency.
    assert_eq!(
        summary_rows(&costed_rows(&costed.path)),
        [s3("grand_total", "18500.00", "USD")]
    );
}

#[test]
fn priced_catalog_row_without_currency_is_rejected() {
    let csv = "part_number,price\nSW-1,42000\n";
    let error = PriceList::parse_csv(csv).expect_err("currency must be explicit");
    assert!(format!("{error:#}").contains("currency"));
}

#[test]
fn unpriced_line_items_are_counted_and_excluded_from_totals() {
    // SW-1 has a price; CBL-1 has no matching catalog entry at all.
    let parts = PriceList::from_entries(vec![PriceEntry {
        key: "SW-1".into(),
        manufacturer: "Example".into(),
        part_number: "SW-1".into(),
        description: Some("Leaf switch".into()),
        unit_price: Some(money("8500.0", "USD")),
        currency: "USD".into(),
        tags: vec!["switch".into()],
    }])
    .expect("valid partially priced list");
    let fabric = fabric_with_parts("SW-1", "CBL-1");

    let dir = tempfile::tempdir().unwrap();
    let costed = generate_costed_bom(&trusted_view(&fabric), &parts, dir.path()).unwrap();

    assert_eq!(costed.totals.len(), 1);
    assert_eq!(costed.totals["USD"].to_string(), "8500.00");
    assert_eq!(
        costed.unpriced_count, 1,
        "compute line item has no price match"
    );

    let content = std::fs::read_to_string(&costed.path).unwrap();
    let rows = costed_rows(&costed.path);
    // The unpriced row is marked by price_status; its price cells, including
    // the currency, are empty rather than defaulting to USD.
    let compute = rows
        .iter()
        .find(|row| row["category"] == "compute")
        .expect("compute row");
    assert_eq!(compute["part_number"], "CBL-1");
    assert_eq!(compute["price_status"], "unpriced");
    assert_eq!(compute["unit_price"], "");
    assert_eq!(compute["line_total"], "");
    assert_eq!(compute["currency"], "");
    // The partial sum is a priced subtotal plus an explicit unpriced count.
    assert_eq!(
        summary_rows(&rows),
        [
            s3("priced_subtotal", "8500.00", "USD"),
            s3("unpriced_lines", "", "")
        ]
    );
    // No bare `*` marker anywhere in the file — the warning is out-of-band.
    assert!(!content.contains('*'));
}

// ─── Strand-to-tag mapping tests (Review-ID: BOM-2) ───────────────────

/// A minimal fabric with a priced switch, compute, and a trunk cable of
/// specific strand count and length. An optional authored cable part proves
/// that purchasing resolution follows identity rather than connector shape.
fn fabric_with_trunk(
    strands: u16,
    length_m: f64,
    connector_type: &str,
    cable_part: Option<&str>,
) -> FabricDef {
    let mut fabric = FabricDef::new("strand-test");

    let mut sw = SwitchDef {
        name: "sw0".into(),
        path: "dc/sw0".into(),
        tier: "leaf".into(),
        num_ports: 2,
        ports: vec![
            PortDef {
                index: 0,
                path: "dc/sw0/p0".into(),
                direction: PortDirection::Down,
            },
            PortDef {
                index: 1,
                path: "dc/sw0/p1".into(),
                direction: PortDirection::Down,
            },
        ],
        height_u: Some(1),
        ..Default::default()
    };
    sw.part = Some(part_spec("SW-FIXTURE"));
    fabric.add_switch(sw);

    let mut comp = ComputeDef {
        name: "n0".into(),
        path: "dc/n0".into(),
        num_nics: 1,
        ports: vec![PortDef {
            index: 0,
            path: "dc/n0/nic0".into(),
            direction: PortDirection::Up,
        }],
        height_u: Some(1),
        ..Default::default()
    };
    comp.part = Some(part_spec("COMPUTE-FIXTURE"));
    fabric.add_compute(comp);

    // Add a trunk cable with specified strands and length
    fabric.add_connection(ConnectionDef {
        src_path: "dc/sw0/p0".into(),
        dst_path: "dc/n0/nic0".into(),
        positions: strands,
        length_nm: Some(fabric_model::numeric::positive_exact_length(length_m).unwrap()),
        length_unknown: None,
        cable_name: Some("TRUNK-001".into()),
        segment_cable_ids: Vec::new(),
        bundle_name: None,
        medium: fabric_model::CableMedium::Fiber,
        mate_key: None,
        polarity: None,
    });
    for (bind_port, peer) in [("dc/sw0/p0", "dc/n0/nic0"), ("dc/n0/nic0", "dc/sw0/p0")] {
        fabric.connectors.push(ConnectorDef {
            authored_cable_id: None,
            id: connector_id::direct(bind_port, peer),
            connector_type: connector_type.into(),
            bind_port: Some(bind_port.into()),
            parent: None,
            parent_index: None,
            position: None,
            mate_key: Some("TRUNK-001".into()),
            bundle_name: None,
            label: None,
            label_positions: None,
            length_m: Some(length_m),
            part: cable_part.map(part_spec),
            medium: Some(fabric_model::CableMedium::Fiber),
        });
    }

    fabric
}

#[test]
fn unknown_strand_count_does_not_price_as_lc() {
    // A 48-strand trunk cable with a price list containing priced fixtures
    // and an LC 3m part. The 48-strand trunk should NOT match the LC tag
    // and should remain unpriced (the bug was that it fell through to LC).
    let parts = PriceList::parse_csv(
        "part_number,price,currency,tags\nSW-FIXTURE,1000.00,USD,\"switch\"\nCOMPUTE-FIXTURE,500.00,USD,\"compute\"\nLC-3M,55.99,USD,\"lc,3m\"\n",
    ).unwrap();

    let fabric = fabric_with_trunk(48, 3.0, "Strands48", None);

    let dir = tempfile::tempdir().unwrap();
    let costed = generate_costed_bom(&trusted_view(&fabric), &parts, dir.path()).unwrap();

    // Before the fix, the trunk would match "lc" and be priced at $55.99,
    // giving unpriced_count=0 and totals["USD"]=1555.99.
    // After the fix, the trunk won't match any tag and will be unpriced,
    // giving unpriced_count=1 and totals["USD"]=1500.00.
    assert_eq!(
        costed.unpriced_count, 1,
        "48-strand trunk must not resolve to the LC patch part (should be unpriced)"
    );
    assert_eq!(
        costed.totals["USD"].to_string(),
        "1500.00",
        "total should only include switch and compute (no cable), since cable is unpriced"
    );

    // The cable line is unpriced since it doesn't match any entry.
    let rows = costed_rows(&costed.path);
    assert!(
        rows.iter()
            .any(|row| row["category"] == "cable" && row["price_status"] == "unpriced"),
        "cable line should be unpriced, not matched to LC: {rows:?}"
    );
}

#[test]
fn authored_mpo32_part_gets_exact_catalog_price() {
    // Connector geometry is not purchasing identity. The authored cable part
    // selects MPO32-3M exactly; an LC entry with matching length is irrelevant.
    let parts = PriceList::parse_csv(
        "part_number,price,currency,tags\nSW-FIXTURE,1000.00,USD,\"switch\"\nCOMPUTE-FIXTURE,500.00,USD,\"compute\"\nLC-3M,55.99,USD,\"lc,3m\"\nMPO32-3M,599.99,USD,\"mpo32,3m\"\n",
    ).unwrap();

    let fabric = fabric_with_trunk(32, 3.0, "Mpo32", Some("MPO32-3M"));

    let dir = tempfile::tempdir().unwrap();
    let costed = generate_costed_bom(&trusted_view(&fabric), &parts, dir.path()).unwrap();

    // All items should be priced from exact authored identities.
    assert_eq!(
        costed.unpriced_count, 0,
        "authored MPO32 cable part should match its exact catalog entry"
    );

    // The total should include the MPO32 cable price (599.99).
    // NOT the LC price (55.99).
    assert_eq!(
        costed.totals["USD"].to_string(),
        "2099.99",
        "switch(1000) + compute(500) + mpo32-cable(599.99)"
    );

    let content = std::fs::read_to_string(&costed.path).unwrap();
    // Verify the cable line has the correct MPO32 price, not LC price.
    assert!(
        content.contains("MPO32-3M") && content.contains("599.99"),
        "cable line should reference the MPO32 part at correct price, not LC"
    );
}

/// RT-ARCH-361: the explicitly constructed and checked built-in connector
/// catalog this test binds at every FabricDef trust root.
fn checked_connector_catalog() -> fabric_model::connector_geometry::CheckedConnectorCatalog {
    fabric_model::connector_geometry::CheckedConnectorCatalog::select_builtin()
        .expect("built-in connector catalog is checked")
}
