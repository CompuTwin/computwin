#![cfg(feature = "verilog")]

//! RT-ARCH-066 and RT-ARCH-809: the materialized views of the parity fixtures are verified by
//! analysis. Each fixture exercises one transformation; every row count of its full and
//! base-only views follows from the model it was built from, and the product's own
//! `validate_materialized` accepts it. No byte digest of the JSON is kept.

use std::path::{Path, PathBuf};

use fabric_model::{FabricDef, MaterializeDefaults};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

/// `(label, native project, transformation it exercises)`.
const FIXTURES: &[(&str, &str, &str)] = &[
    (
        "direct",
        "examples/designs/onboarding-leaf-spine/design.v",
        "direct leaf-spine cables, no panels",
    ),
    (
        "panel_trunked",
        "examples/designs/onboarding-structured-cabling/design.v",
        "panel-routed patch/trunk/drop segments",
    ),
    (
        "positioned_elevation",
        "examples/designs/onboarding-rack-elevation/design.v",
        "authored rack elevations and positions",
    ),
    (
        "weighted_trunks",
        "examples/designs/facility-evolution-04_weighted_trunks/design.v",
        "facility pathways, trunk weights and bundles",
    ),
];

fn build_fabric(path: &str) -> FabricDef {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;
    let archive = tempfile::tempdir().unwrap();
    let entry = workspace_root().join(path);
    physical::build_archive(&entry, archive.path(), ConstraintMode::Strict, false)
        .unwrap_or_else(|error| panic!("compile {path}: {error:#}"));
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    physical::load_primary(&db).unwrap().fabric().unwrap()
}

fn expand(path: &str) -> FabricDef {
    build_fabric(path)
}

/// Expanded fixtures carry no parts or declared bundles, so the BOM and
/// bundle projections are pinned on the direct fixture with one exact part per
/// device and one declared bundle around its first cable. Test input only;
/// these are never product defaults.
fn bundled_bom(mut fabric: FabricDef) -> FabricDef {
    let part = |part_number: &str| fabric_model::PartSpec {
        manufacturer: "RackTwin".to_string(),
        part_number: part_number.to_string(),
        sku: None,
        vendor: None,
        model: None,
        description: None,
        uom: "ea".to_string(),
        qty: 1,
        tags: Vec::new(),
        unit_price: None,
        currency: None,
    };
    for switch in &mut fabric.switches {
        switch.part = Some(part("TEST-SWITCH"));
    }
    for compute in &mut fabric.computes {
        compute.part = Some(part("TEST-NODE"));
    }
    let mate_key = fabric
        .connectors
        .iter()
        .filter_map(|connector| connector.mate_key.clone())
        .min()
        .expect("fixture has a cable");
    for connector in &mut fabric.connectors {
        if connector.mate_key.as_deref() == Some(mate_key.as_str()) {
            connector.bundle_name = Some("bundle-a".to_string());
        }
    }
    fabric.bundles.push(fabric_model::BundleDef {
        name: "bundle-a".to_string(),
        bundle_type: fabric_model::BundleTypeDef::CableTray,
        description: Some("parity fixture tray".to_string()),
        location: None,
    });
    fabric
}

/// Other fixtures carry no device rack placements; those come from native
/// Verilog designs. `rack-to-chip` places every rack unit explicitly.
const RACK_PLACED: &str = "examples/designs/rack-to-chip/design.v";

fn rack_placed() -> FabricDef {
    build_fabric(RACK_PLACED)
}

/// Every parity fixture: the expanded intents, the derived BOM/bundle fixture
/// and the rack-placed Verilog design.
fn parity_fixtures() -> Vec<(&'static str, &'static str, &'static str, FabricDef)> {
    FIXTURES
        .iter()
        .map(|&(label, path, exercises)| (label, path, exercises, expand(path)))
        .chain(std::iter::once((
            "bundled_bom",
            FIXTURES[0].1,
            "declared bundle and per-device parts (BOM) on the direct fixture",
            bundled_bom(expand(FIXTURES[0].1)),
        )))
        .chain(std::iter::once((
            "rack_placed",
            RACK_PLACED,
            "native Verilog design with explicit device rack placements",
            rack_placed(),
        )))
        .collect()
}

/// RT-ARCH-066 box 3: the integration owner alone constructs complete views.
/// Across the parity fixtures every projection is exercised: connectors,
/// cables, strands, bundles, trunk groups, BOM rows, panels, racks and rack
/// placements.
#[test]
fn integration_owner_constructs_complete_views() {
    let mut totals = [0usize; 9];
    for (label, _, _, fabric) in parity_fixtures() {
        let view =
            fabric_engine::materialization::materialize(&fabric, MaterializeDefaults::default())
                .unwrap_or_else(|error| panic!("materialize {label}: {error}"));
        for (total, rows) in totals.iter_mut().zip([
            view.connectors.len(),
            view.cables.len(),
            view.strands.len(),
            view.bundles.len(),
            view.trunk_groups.len(),
            view.bom.len(),
            view.panels.len(),
            view.racks.len(),
            view.device_rack_placements.len(),
        ]) {
            *total += rows;
        }
    }
    let names = [
        "connectors",
        "cables",
        "strands",
        "bundles",
        "trunk_groups",
        "bom",
        "panels",
        "racks",
        "rack_placements",
    ];
    let empty = names
        .iter()
        .zip(totals)
        .filter(|(_, total)| *total == 0)
        .map(|(name, _)| *name)
        .collect::<Vec<_>>();
    assert!(empty.is_empty(), "no fixture exercises {empty:?}");
}

/// Every row count of a materialized view follows from the model it was built from: a cable is a
/// pair of connectors, a position is a strand, panels, racks, bundles and placements are the
/// model's own, one BOM row per part-bearing device, and a trunk group per rack pair that cables
/// connect when the model authors cable classes. The base-only view keeps the racks, panels,
/// devices and placements and drops everything cabled.
fn row_violations(
    fabric: &FabricDef,
    view: &fabric_model::MaterializedView,
    base: &fabric_model::MaterializedView,
) -> Vec<String> {
    let mut bad = Vec::new();
    let mut note = |ok: bool, what: &str| {
        if !ok {
            bad.push(what.to_owned());
        }
    };
    note(
        view.connectors.len() == fabric.connectors.len(),
        "connectors = the model's connectors",
    );
    note(
        view.cables.len() * 2 == view.connectors.len(),
        "a cable is two connectors",
    );
    note(
        view.strands.len()
            == view
                .cables
                .iter()
                .map(|c| c.strand_count as usize)
                .sum::<usize>(),
        "strands = sum of cable strand counts",
    );
    note(view.panels.len() == fabric.panels.len(), "panels");
    note(view.racks.len() == fabric.racks.len(), "racks");
    note(view.bundles.len() == fabric.bundles.len(), "bundles");
    note(
        view.device_rack_placements.len() == fabric.device_rack_placements.len(),
        "rack placements",
    );
    let parts = fabric.computes.iter().filter(|d| d.part.is_some()).count()
        + fabric.switches.iter().filter(|d| d.part.is_some()).count();
    note(
        view.bom.len() == parts,
        "one BOM row per part-bearing device",
    );
    let rack_of = |port: &str| {
        let device = port.rsplit_once('/').map_or(port, |(d, _)| d);
        fabric
            .device_rack_placements
            .get(device)
            .map(|p| p.rack_path.clone())
    };
    let pairs: std::collections::BTreeSet<[String; 2]> = fabric
        .connections
        .iter()
        .filter_map(|c| {
            let mut ends = [rack_of(&c.src_path)?, rack_of(&c.dst_path)?];
            ends.sort();
            (ends[0] != ends[1]).then_some(ends)
        })
        .collect();
    let groups = if fabric.cable_classes.is_empty() {
        0
    } else {
        pairs.len()
    };
    note(
        view.trunk_groups.len() == groups,
        "one trunk group per cabled rack pair",
    );
    // The base-only projection holds only racks, devices and panels: no connectors, cables,
    // strands, bundles or BOM rows, and the same racks, panels and placements.
    note(
        base.connectors.is_empty() && base.cables.is_empty() && base.strands.is_empty(),
        "base-only has no connectors, cables or strands",
    );
    note(
        base.bundles.is_empty() && base.bom.is_empty(),
        "base-only has no bundles or BOM",
    );
    note(base.panels.len() == view.panels.len(), "base panels");
    note(base.racks.len() == view.racks.len(), "base racks");
    note(
        base.device_rack_placements.len() == view.device_rack_placements.len(),
        "base placements",
    );
    note(base.devices.len() == view.devices.len(), "base devices");
    bad
}

#[test]
fn materialized_view_rows_follow_the_model() {
    for (label, _, _, fabric) in parity_fixtures() {
        let materialize = || {
            fabric_engine::materialization::materialize(&fabric, MaterializeDefaults::default())
                .unwrap_or_else(|error| panic!("materialize {label}: {error}"))
        };
        let view = materialize();
        let base = fabric_engine::materialization::materialize_base_only(&fabric)
            .unwrap_or_else(|error| panic!("materialize_base_only {label}: {error}"));
        let bad = row_violations(&fabric, &view, &base);
        assert!(bad.is_empty(), "{label}: {bad:?}");
        assert_eq!(
            serde_json::to_vec(&view).unwrap(),
            serde_json::to_vec(&materialize()).unwrap(),
            "{label}: materialization is deterministic"
        );
        let failures = fabric_trust::validate_materialized(&fabric, &view);
        assert!(failures.is_empty(), "{label}: {failures:#?}");
        // A view that lost a cable, a connector or a strand row is reported.
        let mut short = view.clone();
        short.cables.pop();
        assert!(
            !row_violations(&fabric, &short, &base).is_empty(),
            "{label}: dropped cable"
        );
        let mut short = view.clone();
        short.connectors.pop();
        assert!(
            !row_violations(&fabric, &short, &base).is_empty(),
            "{label}: dropped connector"
        );
        let mut short = view.clone();
        short.racks.pop();
        assert!(
            !row_violations(&fabric, &short, &base).is_empty(),
            "{label}: dropped rack"
        );
    }
}
