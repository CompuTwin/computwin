//! RT-ARCH-034 positive corpus: direct, breakout, panel-routed and
//! mixed-medium native Verilog examples compile, materialize with every family (strands and
//! BOM included), mint the `FabricDef -> MaterializedView` witness, and emit
//! validated artifacts whose bound BOM rows are exactly the trust contract's
//! rows and whose unbound rows list the part-less purchasable components
//! (RT-ARCH-757).

use std::collections::BTreeSet;

use fabric_engine::materialization::materialize;
use fabric_model::{CableMedium, FabricDef, MaterializeDefaults, Provenance, Unverified};

use crate::support;

fn workspace_root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn unverified<T>(value: T, source: &str) -> Unverified<T> {
    Unverified::new(
        value,
        Provenance::with_source("rt034-positive-corpus", source),
    )
}

/// Compile the native Verilog project `examples/designs/<name>`.
fn native_fabric(name: &str) -> FabricDef {
    let archive = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::build_archive(
        &workspace_root().join(format!("examples/designs/{name}/design.v")),
        archive.path(),
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )
    .unwrap_or_else(|error| panic!("{name}: native compile: {error:#}"));
    let (_seal, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    fabric_engine::model_store::physical::load_primary(&db)
        .unwrap()
        .fabric()
        .unwrap()
}

/// Compile, materialize with the complete default policy, and mint.
fn mint(path: &str) -> (FabricDef, fabric_artifacts::ValidatedMaterializedView) {
    mint_fabric(path, native_fabric(path))
}

fn mint_fabric(
    path: &str,
    mut fabric: FabricDef,
) -> (FabricDef, fabric_artifacts::ValidatedMaterializedView) {
    let view = materialize(&fabric, MaterializeDefaults::default()).expect("materialize");
    fabric_model::cable_naming::stamp_cable_names(&mut fabric, &view).expect("stamp cable names");
    assert_eq!(
        fabric_trust::validate_materialized(&fabric, &view),
        Vec::new(),
        "{path}: faithful projection has unmet obligations"
    );
    let trusted_fabric = fabric_trust::validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_positive_corpus::checked_connector_catalog(),
        unverified(fabric.clone(), path),
    )
    .unwrap_or_else(|error| panic!("{path}: FabricDef root: {error:?}"));
    let witness = fabric_trust::validate_materialized_view(&trusted_fabric, unverified(view, path))
        .unwrap_or_else(|error| panic!("{path}: materialized witness: {error:?}"));
    (fabric, witness)
}

fn assert_artifacts_emit_contract_bom(
    path: &str,
    fabric: &FabricDef,
    witness: &fabric_artifacts::ValidatedMaterializedView,
) {
    let contract = fabric_trust::fabric_materialized_contract(fabric);
    let observed = fabric_trust::materialized_view_contract(witness.get());
    assert_eq!(contract.bom_contracts(), observed.bom_contracts(), "{path}");
    assert_eq!(
        contract.bundle_contracts(),
        observed.bundle_contracts(),
        "{path}"
    );
    let dir = tempfile::tempdir().expect("temp output");
    let bom = fabric_artifacts::generate_validated_materialized_bom(witness, dir.path())
        .expect("validated BOM");
    let rows = support::csv_maps(&bom);
    // One CSV row per (category, component, printed identity) group of
    // purchasable components; only panel modules and accessories can share
    // a component and category.
    let view = witness.get();
    let component_groups = view
        .bom
        .iter()
        .filter(|row| {
            matches!(
                row.category.as_str(),
                "patch_panel_module" | "patch_panel_accessory"
            )
        })
        .map(|row| {
            let part = &row.part;
            (
                row.category.clone(),
                row.component.clone(),
                serde_json::to_string(&(
                    &part.manufacturer,
                    &part.part_number,
                    &part.model,
                    &part.vendor,
                    &part.sku,
                    &part.uom,
                ))
                .unwrap(),
            )
        })
        .collect::<BTreeSet<_>>()
        .len();
    let groups = view.devices.len()
        + view.racks.len()
        + view.rack_equipment.len()
        + view.panels.len()
        + component_groups
        + view.cables.len()
        + view.cable_assemblies.len()
        + view.transceivers.len();
    assert_eq!(
        rows.len(),
        groups,
        "{path}: one CSV row per purchasable component group"
    );
    // The bound non-transceiver rows are exactly the contract BOM rows on
    // component, part and quantity.
    let mut bound = std::collections::BTreeMap::<(String, String, String), u64>::new();
    for row in rows
        .iter()
        .filter(|row| row["part_status"] == "bound" && row["category"] != "transceiver")
    {
        *bound
            .entry((
                row["component"].clone(),
                row["manufacturer"].clone(),
                row["part_number"].clone(),
            ))
            .or_default() += row["quantity"].parse::<u64>().unwrap();
    }
    let mut contract_rows = std::collections::BTreeMap::<(String, String, String), u64>::new();
    for row in contract.bom_contracts().values() {
        *contract_rows
            .entry((
                row.component.clone(),
                row.part.manufacturer.clone(),
                row.part.part_number.clone(),
            ))
            .or_default() += u64::from(row.part.qty);
    }
    assert_eq!(bound, contract_rows, "{path}");
    fabric_artifacts::generate_validated_cable_schedule(witness, dir.path())
        .expect("validated cable schedule");
}

fn cable_media(witness: &fabric_artifacts::ValidatedMaterializedView) -> BTreeSet<String> {
    witness
        .get()
        .cables
        .iter()
        .map(|cable| format!("{:?}", cable.medium))
        .collect()
}

#[test]
fn direct_fiber_example_mints_and_emits() {
    let path = "minimal-leaf-spine";
    let (fabric, witness) = mint(path);
    let view = witness.get();
    assert!(view.panels.is_empty(), "direct example has no panels");
    assert!(!view.cables.is_empty() && !view.strands.is_empty());
    assert!(view
        .cables
        .iter()
        .all(|cable| cable.medium == CableMedium::Fiber));
    assert_artifacts_emit_contract_bom(path, &fabric, &witness);
}

#[test]
fn breakout_example_mints_and_emits() {
    let path = "lane-diversity-breakout-2xmpo8";
    let (fabric, witness) = mint(path);
    assert!(
        witness
            .get()
            .transceivers
            .iter()
            .any(|tx| tx.connectors.len() > 1),
        "breakout example must carry a multi-face transceiver"
    );
    assert_artifacts_emit_contract_bom(path, &fabric, &witness);
}

#[test]
fn panel_routed_example_mints_and_emits() {
    let path = "onboarding-structured-cabling";
    let (fabric, witness) = mint(path);
    let view = witness.get();
    assert!(!view.panels.is_empty(), "panel-routed example has panels");
    let panel_ports: BTreeSet<&str> = view
        .panels
        .iter()
        .flat_map(|panel| panel.ports_front.iter().chain(&panel.ports_back))
        .map(String::as_str)
        .collect();
    let on_panel = |id: &fabric_model::connector_id::ConnectorId| {
        view.connectors
            .iter()
            .find(|connector| &connector.id == id)
            .and_then(|connector| connector.bind_port.as_deref())
            .is_some_and(|port| {
                panel_ports.contains(port) || view.panels.iter().any(|p| port.starts_with(&p.id))
            })
    };
    let panel_cables = view
        .cables
        .iter()
        .filter(|cable| on_panel(&cable.connector_a) || on_panel(&cable.connector_b))
        .count();
    assert!(panel_cables > 0, "cables terminate on panel faces");
    assert_artifacts_emit_contract_bom(path, &fabric, &witness);
}

#[test]
fn mixed_medium_example_mints_and_emits() {
    // The native Verilog cable library models fiber only, so the mixed-medium
    // fixture is the shared programmatic fabric (fiber plus copper DAC).
    let path = "mixed-media-fabric";
    let (fabric, witness) = mint_fabric(path, support::mixed_media_fabric());
    let media = cable_media(&witness);
    assert!(
        media.len() >= 2,
        "mixed-medium example must carry several media: {media:?}"
    );
    assert_artifacts_emit_contract_bom(path, &fabric, &witness);
}

/// RT-ARCH-757: designer-shuffle's two optic models, its scheduled patch
/// panel and its fanout assembly each print their own typed procurement row.
#[test]
fn designer_shuffle_bom_splits_optics_and_names_panel_and_assembly_parts() {
    let (_, witness) = mint("designer-shuffle");
    let dir = tempfile::tempdir().expect("temp output");
    let path = fabric_artifacts::generate_validated_bom(&witness, dir.path()).expect("bom");
    assert_eq!(support::csv_header(&path), support::BOM_V3_COLUMNS);
    let rows = support::csv_maps(&path);
    let pick = |category: &str| {
        rows.iter()
            .filter(|row| row["category"] == category)
            .collect::<Vec<_>>()
    };
    let optics = pick("transceiver")
        .iter()
        .map(|row| {
            (
                row["specification"].as_str(),
                row["form_factor"].as_str(),
                row["capacity_gbps"].as_str(),
                row["connector_a"].as_str(),
                row["quantity"].as_str(),
            )
        })
        .collect::<BTreeSet<_>>();
    assert_eq!(
        optics,
        [
            ("configured_100g_lc", "SFP", "100", "1xLcDuplex", "2"),
            ("fixture_400g_4x100g", "QSFP-DD", "400", "1xMpo8", "2"),
        ]
        .into_iter()
        .collect(),
        "{rows:?}"
    );
    let panels = pick("patch_panel_chassis");
    assert_eq!(panels.len(), 1, "{rows:?}");
    assert_eq!(panels[0]["part_number"], "CONFIGURED-CYCLE3-PANEL");
    assert_eq!(panels[0]["quantity"], "2");
    let assemblies = pick("cable_assembly");
    assert_eq!(assemblies.len(), 1, "{rows:?}");
    assert_eq!(assemblies[0]["part_number"], "CONFIGURED-MPO8-LC4-CYCLE");
    assert_eq!(assemblies[0]["connector_a"], "1xMpo8");
    assert_eq!(assemblies[0]["connector_b"], "4xLcDuplex");
    assert_eq!(assemblies[0]["quantity"], "2");
}

/// Per-category quantities computed independently from the view: devices by
/// node kind, racks and panel chassis with their engine BOM part quantity,
/// rack equipment, module and accessory quantities from view.bom, cables
/// minus members of part-bearing assemblies, assemblies and transceivers.
fn oracle_category_totals(
    view: &fabric_model::MaterializedView,
) -> std::collections::BTreeMap<String, u64> {
    use fabric_model::schema::NodeKind;
    let units = |part: Option<&fabric_model::PartSpec>| part.map_or(1, |part| u64::from(part.qty));
    let bom_part = |category: &str, component: &str| {
        view.bom
            .iter()
            .find(|row| row.category == category && row.component == component)
            .map(|row| &row.part)
    };
    let mut totals = std::collections::BTreeMap::<String, u64>::new();
    let mut add = |category: &str, quantity: u64| {
        *totals.entry(category.to_owned()).or_default() += quantity;
    };
    for device in &view.devices {
        let category = match device.node_kind {
            NodeKind::Switch => "switch",
            NodeKind::Gpu => "gpu",
            NodeKind::NvSwitch => "nvswitch",
            NodeKind::Compute => "compute",
            ref other => panic!("oracle has no category for {other:?}"),
        };
        add(category, units(device.part.as_ref()));
    }
    for rack in &view.racks {
        add("rack", units(bom_part("rack", &rack.id)));
    }
    for equipment in &view.rack_equipment {
        add("rack_equipment", units(equipment.part.as_ref()));
    }
    for panel in &view.panels {
        add(
            "patch_panel_chassis",
            units(bom_part("patch_panel_chassis", &panel.id)),
        );
    }
    for row in &view.bom {
        if row.category == "patch_panel_module" || row.category == "patch_panel_accessory" {
            add(&row.category, u64::from(row.part.qty));
        }
    }
    let members: BTreeSet<&str> = view
        .cable_assemblies
        .iter()
        .filter(|assembly| assembly.part.is_some())
        .flat_map(|assembly| &assembly.members)
        .map(|member| member.segment_cable_id.as_str())
        .collect();
    for cable in &view.cables {
        if !members.contains(cable.id.as_str()) {
            add("cable", units(cable.part.as_ref()));
        }
    }
    for assembly in &view.cable_assemblies {
        add("cable_assembly", units(assembly.part.as_ref()));
    }
    for transceiver in &view.transceivers {
        add("transceiver", units(transceiver.part.as_ref()));
    }
    totals
}

fn csv_category_totals(
    rows: &[std::collections::BTreeMap<String, String>],
) -> std::collections::BTreeMap<String, u64> {
    let mut totals = std::collections::BTreeMap::<String, u64>::new();
    for row in rows.iter().filter(|row| !row["category"].is_empty()) {
        *totals.entry(row["category"].clone()).or_default() +=
            row["quantity"].parse::<u64>().expect("integer quantity");
    }
    totals
}

/// RT-ARCH-757: bom.csv, the costed item rows and the validated BOM agree with
/// an independent per-category oracle over the view.
#[test]
fn bom_category_totals_agree_across_bom_costed_validated_and_view() {
    let mut fixtures = Vec::new();
    for path in [
        "minimal-leaf-spine",
        "lane-diversity-breakout-2xmpo8",
        "onboarding-structured-cabling",
        "designer-shuffle",
    ] {
        fixtures.push((path, mint(path).1));
    }
    fixtures.push((
        "mixed-media-fabric",
        mint_fabric("mixed-media-fabric", support::mixed_media_fabric()).1,
    ));
    for (path, witness) in fixtures {
        let oracle = oracle_category_totals(witness.get());
        assert!(oracle.values().sum::<u64>() > 0, "{path}");
        let dir = tempfile::tempdir().expect("temp output");
        let bom = fabric_artifacts::generate_validated_bom(&witness, dir.path()).expect("bom");
        let bom_totals = csv_category_totals(&support::csv_maps(&bom));
        assert_eq!(bom_totals, oracle, "{path}: bom.csv");
        let costed = fabric_artifacts::generate_validated_costed_bom(
            &witness,
            |_| {
                Ok(fabric_artifacts::ResolvedCost {
                    part_key: None,
                    part_number: None,
                    unit_price: None,
                    currency: String::new(),
                })
            },
            dir.path(),
        )
        .expect("costed bom");
        let costed_items = support::csv_maps(&costed.path)
            .into_iter()
            .filter(|row| row["price_status"] == "unpriced")
            .collect::<Vec<_>>();
        assert_eq!(
            csv_category_totals(&costed_items),
            oracle,
            "{path}: costed_bom.csv"
        );
        let validated = fabric_artifacts::generate_validated_materialized_bom(&witness, dir.path())
            .expect("validated bom");
        assert_eq!(
            csv_category_totals(&support::csv_maps(&validated)),
            oracle,
            "{path}: validated_materialized_bom.csv"
        );

        // Negative control: one cable fewer in the BOM is caught.
        if let Some(cables) = oracle.get("cable") {
            let mut short = bom_totals.clone();
            short.insert("cable".into(), cables - 1);
            assert_ne!(
                short, oracle,
                "{path}: the comparison must detect a miscount"
            );
        }
    }
}

/// One strand row as an independent oracle sees it (RT-ARCH-034 box 2).
#[derive(Debug, PartialEq, Eq)]
struct OracleStrand {
    id: String,
    cable_id: String,
    index: u8,
    connector_a: String,
    position_a: u8,
    connector_b: String,
    position_b: Option<u16>,
    length_bits: u64,
}

/// Catalogued position counts, written out here rather than read from the
/// connector catalog the derivation uses.
fn oracle_positions(connector_type: &str) -> u8 {
    match connector_type {
        "Simplex" => 1,
        "LcDuplex" | "Cs" | "Mdc" | "Sn" => 2,
        "Mpo8" => 8,
        "Mpo12" => 12,
        "Mpo16" | "Mmc16" => 16,
        "Mpo24" => 24,
        "Mpo32" => 32,
        other => panic!("oracle has no position count for connector type {other:?}"),
    }
}

/// Authored length when either end carries one, otherwise the default
/// policy's Euclidean endpoint reach rounded up to whole nanometers.
fn oracle_length_bits(a: &fabric_model::ConnectorDef, b: &fabric_model::ConnectorDef) -> u64 {
    let length = match fabric_model::cable_geometry::exact_authored_pair_length(a, b)
        .expect("authored pair lengths agree")
    {
        Some(length) => length,
        None => {
            let (p, q) = (a.position.unwrap(), b.position.unwrap());
            let distance = ((p.x - q.x).powi(2) + (p.y - q.y).powi(2) + (p.z - q.z).powi(2)).sqrt();
            fabric_model::cable_geometry::minimum_reach_for_distance(distance).unwrap()
        }
    };
    length.meters().to_bits()
}

/// Strand rows built only from authored connector, mate-key and binary
/// position-map facts. The public cable identity is the cable-naming
/// policy's output, not a connector fact, so it is read from the minted
/// witness's cable row for the same mate key.
fn oracle_strands(
    fabric: &FabricDef,
    view: &fabric_model::MaterializedView,
) -> std::collections::BTreeMap<String, Vec<OracleStrand>> {
    let mut pairs = std::collections::BTreeMap::<&str, Vec<&fabric_model::ConnectorDef>>::new();
    for connector in &fabric.connectors {
        if let Some(mate_key) = connector.mate_key.as_deref() {
            pairs.entry(mate_key).or_default().push(connector);
        }
    }
    let public_ids = view
        .cables
        .iter()
        .map(|cable| (cable.mate_key.as_str(), cable.id.as_str()))
        .collect::<std::collections::BTreeMap<_, _>>();
    pairs
        .into_iter()
        .map(|(mate_key, pair)| {
            let [a, b] = pair[..] else {
                panic!("{mate_key}: oracle expects exactly one mated pair");
            };
            let count = oracle_positions(&a.connector_type);
            assert_eq!(count, oracle_positions(&b.connector_type), "{mate_key}");
            let near = a.id.to_string();
            let far = a
                .authored_cable_id
                .as_ref()
                .and_then(|owner| fabric.binary_cable_position_maps.get(owner))
                .map(|record| {
                    let mut far = std::collections::BTreeMap::new();
                    for strand in &record.strands {
                        if strand.a.terminal == near {
                            far.insert(strand.a.position, strand.b.position);
                        }
                        if strand.b.terminal == near {
                            far.insert(strand.b.position, strand.a.position);
                        }
                    }
                    far
                });
            let cable_id = public_ids[mate_key].to_string();
            let length_bits = oracle_length_bits(a, b);
            let rows = (0..count)
                .map(|index| OracleStrand {
                    id: format!("{cable_id}:{index}"),
                    cable_id: cable_id.clone(),
                    index,
                    connector_a: near.clone(),
                    position_a: index,
                    connector_b: b.id.to_string(),
                    position_b: match &far {
                        None => Some(u16::from(index)),
                        Some(far) => far.get(&u16::from(index)).copied(),
                    },
                    length_bits,
                })
                .collect();
            (mate_key.to_string(), rows)
        })
        .collect()
}

fn assert_contract_strands_match_oracle(
    label: &str,
    fabric: &FabricDef,
    view: &fabric_model::MaterializedView,
) {
    let contract = fabric_trust::fabric_materialized_contract(fabric);
    let oracle = oracle_strands(fabric, view);
    assert!(!oracle.is_empty(), "{label}: fixture has cables");
    assert_eq!(
        contract.strand_bases().keys().collect::<Vec<_>>(),
        oracle.keys().collect::<Vec<_>>(),
        "{label}: the derivation is total over source cables"
    );
    for (mate_key, expected) in &oracle {
        let derived = contract
            .expected_strands(mate_key)
            .expect("derivation for every source cable")
            .map(|fact| OracleStrand {
                id: fact.id(),
                cable_id: fact.cable_id.to_string(),
                index: fact.index,
                connector_a: fact.connector_a.to_string(),
                position_a: fact.position_a,
                connector_b: fact.connector_b.to_string(),
                position_b: fact.position_b,
                length_bits: fact.length_bits.unwrap(),
            })
            .collect::<Vec<_>>();
        assert_eq!(&derived, expected, "{label}: {mate_key}");
    }
    assert!(contract.expected_strands("no-such-mate-key").is_none());
    assert_eq!(
        oracle.values().map(Vec::len).sum::<usize>(),
        view.strands.len(),
        "{label}: the minted view carries exactly the derived rows"
    );
    assert!(
        fabric_trust::materialized_view_contract(view)
            .strand_bases()
            .is_empty(),
        "an observed contract carries no source derivation"
    );
}

#[test]
fn strand_derivation_matches_an_independent_oracle_on_every_fixture() {
    for path in [
        "minimal-leaf-spine",
        "lane-diversity-breakout-2xmpo8",
        "onboarding-structured-cabling",
        "onboarding-rack-elevation",
    ] {
        let (fabric, witness) = mint(path);
        assert_contract_strands_match_oracle(path, &fabric, witness.get());
    }
    // An authored binary position map permutes far-end positions.
    let mut value: serde_json::Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/trust/binary-cable-map.json"
    ))
    .unwrap();
    value["format"] = serde_json::json!("computwin.fabric-def.v1");
    for connection in value["connections"].as_array_mut().unwrap() {
        let positions = connection
            .as_object_mut()
            .unwrap()
            .remove("strands")
            .unwrap();
        connection["positions"] = positions;
    }
    let mapped: FabricDef = serde_json::from_value(value).expect("current mapped fixture");
    let view = materialize(&mapped, MaterializeDefaults::default()).expect("materialize mapped");
    assert_eq!(
        fabric_trust::validate_materialized(&mapped, &view),
        Vec::new()
    );
    let oracle = oracle_strands(&mapped, &view);
    assert!(
        oracle
            .values()
            .flatten()
            .any(|row| row.position_b != Some(u16::from(row.position_a))),
        "the mapped fixture must exercise a non-identity permutation"
    );
    assert_contract_strands_match_oracle("binary-cable-map", &mapped, &view);
}

/// RT-ARCH-361: the explicitly constructed and checked built-in connector
/// catalog this test binds at every FabricDef trust root.
fn checked_connector_catalog() -> fabric_model::connector_geometry::CheckedConnectorCatalog {
    fabric_model::connector_geometry::CheckedConnectorCatalog::select_builtin()
        .expect("built-in connector catalog is checked")
}
