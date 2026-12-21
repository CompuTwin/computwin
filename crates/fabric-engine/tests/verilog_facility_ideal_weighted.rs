#![cfg(feature = "verilog")]
//! Native-only diagnostic ideal weighted hall; frozen source evidence lives beside the project.
use serde_json::Value;
use std::{collections::BTreeMap, fs, path::PathBuf};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}
fn authored(actual: &Value, expected: &Value, path: &str) {
    match expected {
        Value::Object(fields) => {
            for (key, value) in fields {
                authored(&actual[key], value, &format!("{path}/{key}"));
            }
        }
        Value::Array(values) => {
            assert_eq!(actual.as_array().unwrap().len(), values.len(), "{path}");
            for (index, value) in values.iter().enumerate() {
                authored(&actual[index], value, &format!("{path}/{index}"));
            }
        }
        _ => assert_eq!(actual, expected, "authored {path}"),
    }
}

#[test]
fn ideal_weighted_hall_retains_source_constraints_and_effective_trunk_class() {
    let project = root().join("examples/designs/facility-evolution-ideal-weighted");
    let notes: Value =
        serde_json::from_slice(&fs::read(project.join("source-notes.json")).unwrap()).unwrap();
    // Compile a disposable self-contained source tree, then remove it before restoration.
    let temp = tempfile::tempdir().unwrap();
    for file in [
        "design.v",
        "facility.v",
        "constraints.tcl",
        "specifications.json",
    ] {
        fs::copy(project.join(file), temp.path().join(file)).unwrap();
    }
    fs::copy(
        root().join("libraries/topologies/edge_enterprise.v"),
        temp.path().join("edge_enterprise.v"),
    )
    .unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(project.join("design.json")).unwrap()).unwrap();
    manifest["library_dirs"] = serde_json::json!([]);
    manifest["sources"] = serde_json::json!(["design.v", "facility.v", "edge_enterprise.v"]);
    fs::write(
        temp.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    let native = crate::phys::build(&temp.path().join("design.v")).unwrap();
    let f = &native.fabric;
    let view = fabric_engine::materialization::materialize(f, Default::default()).unwrap();
    for (name, count) in [
        ("computes", f.computes.len()),
        ("switches", f.switches.len()),
        ("racks", f.racks.len()),
        ("panels", f.panels.len()),
        ("connections", f.connections.len()),
        ("connectors", f.connectors.len()),
        ("transceivers", f.transceivers.len()),
        ("cables", view.cables.len()),
    ] {
        assert_eq!(
            count,
            notes["inventory"][name].as_u64().unwrap() as usize,
            "source inventory {name}"
        );
    }
    let materialized = serde_json::to_value(&view).unwrap();
    for key in ["facility", "pathways", "route_policies", "cable_classes"] {
        authored(&materialized[key], &notes["expected"][key], key);
    }
    assert!(
        f.facility.as_ref().unwrap().obstacles.is_empty(),
        "ideal hall has no column or bypass"
    );
    assert_eq!(f.pathways.len(), 2);
    assert!(f.pathways.iter().all(|p| p.segments.len() == 1
        && p.segments
            .iter()
            .all(|s| !s.blocked && s.blocked_by.is_empty())));
    assert!(f.cable_route_assignments.is_empty());
    assert!(
        view.cable_routes.is_empty(),
        "descriptive pathways do not assign cable routes"
    );
    assert!(f.trunk_overrides.is_empty());
    // validate.py requires cable_classes and at least one weighted cable; check every cable.
    let mut stock_mm = BTreeMap::new();
    for cable in &view.cables {
        assert_eq!(cable.cable_class.as_deref(), Some("mpo8_400g_fiber"));
        assert_eq!(cable.weight_kg_per_m, Some(0.38));
        assert!((cable.total_weight_kg.unwrap() - cable.length_m.unwrap() * 0.38).abs() < 1e-9);
        assert_eq!(
            serde_json::to_value(&cable.weight_source).unwrap(),
            "cable_class"
        );
        *stock_mm
            .entry((cable.length_m.unwrap() * 1000.).round() as u64)
            .or_insert(0) += 1;
    }
    assert_eq!(stock_mm, BTreeMap::from([(1000, 64), (6000, 64)]));
    assert!(
        view.constraint_results
            .iter()
            .any(|c| c.constraint == "pathway_room_bounds"),
        "retain source uplink outside room bounds"
    );
    assert!(f.connectors.iter().all(|c| c.position.is_none()));
    assert!(f.device_geometry.is_empty());
    for bound in native.components.values() {
        for fact in [
            "width",
            "height",
            "depth",
            "power",
            "core_count",
            "gpu_count",
        ] {
            assert!(
                !bound.facts.contains_key(fact),
                "unknown hardware fact {fact}"
            );
        }
    }
    assert!(fabric_trust::validate_materialized(f, &view).is_empty());
    let expected = serde_json::to_value(f).unwrap();
    drop(temp);
    let (_stored, flat) = native.reopen().unwrap();
    assert_eq!(serde_json::to_value(&flat.fabric).unwrap(), expected);
    let restored_view =
        fabric_engine::materialization::materialize(&flat.fabric, Default::default()).unwrap();
    assert_eq!(serde_json::to_value(restored_view).unwrap(), materialized);
}
