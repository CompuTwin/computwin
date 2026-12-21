#![cfg(feature = "verilog")]
//! The distinct greenfield-fill NVL72 machine, verified by analysis (RT-ARCH-809). Its dimensions
//! are `ROWS x RACKS_PER_ROW` racks of 18 compute trays; the leaf fabric follows the design's own
//! constraint arithmetic: `endpoints = ROWS * RACKS_PER_ROW * 36` NIC ports per plane, `leaves =
//! ceil(endpoints / 64)`, `positions = ceil(endpoints / leaves)` uplinks per leaf, `spines =
//! ceil(leaves * positions / 128)` per plane, striped by the rotating tier. Every rack carries
//! eight power shelves and one cooling manifold as typed rack equipment.
use crate::nvl_pod_analysis::{self as pods, Pod};
use fabric_model::RackEquipmentRole;
use serde_json::Value;
use std::{fs, path::PathBuf};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn greenfield(rows: usize, racks_per_row: usize) -> Pod {
    let racks = rows * racks_per_row;
    let endpoints = racks * 36;
    let leaves = endpoints.div_ceil(64);
    let positions = endpoints.div_ceil(leaves);
    Pod {
        computes: racks * 18,
        nic_group: 2,
        nics: 8,
        planes: 4,
        leaf_tier: "leaf",
        leaves_per_plane: leaves,
        leaf_uplinks: positions,
        uplink_mm: None,
        upper_tier: "spine",
        rotating: true,
        uplink_deal: None,
        uppers_per_plane: (leaves * positions).div_ceil(128),
        nvlink_racks: racks,
        trays_per_rack: 18,
        nvlink_trays_per_rack: 9,
        asics_per_tray: 1,
        gpus_per_compute: 4,
        links_per_gpu: 18,
    }
}

fn equipment_violations(f: &fabric_model::FabricDef, racks: usize) -> Vec<String> {
    let mut bad = Vec::new();
    let mut per_rack = std::collections::BTreeMap::<&str, (usize, usize)>::new();
    for item in &f.rack_equipment {
        let entry = per_rack.entry(&item.rack_path).or_default();
        match item.role {
            RackEquipmentRole::Power => entry.0 += 1,
            RackEquipmentRole::Cooling => entry.1 += 1,
            RackEquipmentRole::ModuleTray => {
                bad.push(format!("{}: unexpected module tray", item.path))
            }
        }
        if item.part.is_some() {
            bad.push(format!(
                "{}: source labels do not authorize vendor parts",
                item.path
            ));
        }
    }
    if per_rack.len() != racks || per_rack.values().any(|c| *c != (8, 1)) {
        bad.push(format!("rack equipment {per_rack:?}"));
    }
    bad
}

fn analyses(f: &fabric_model::FabricDef, pod: &Pod, racks: usize) -> Vec<String> {
    let mut bad = pods::all_violations(f, pod);
    bad.extend(equipment_violations(f, racks));
    bad
}

#[test]
fn greenfield_fill_satisfies_its_parameter_derived_structure() {
    let pod = greenfield(2, 4);
    let entry = root().join("examples/designs/nvl72-greenfield-fill/design.v");
    let archive = tempfile::tempdir().unwrap();
    let built = fabric_engine::model_store::physical::build_archive(
        &entry,
        archive.path(),
        Default::default(),
        false,
    )
    .expect("greenfield counterpart must compile");
    let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    let stored = fabric_engine::model_store::physical::load_primary(&db).unwrap();
    let fabric = stored.fabric().unwrap();
    let f = &fabric;
    assert_eq!(analyses(f, &pod, 8), Vec::<String>::new());
    assert_eq!(pods::graph_violations(f, &pod), Vec::<String>::new());
    assert_eq!(f.computes.len(), 144);
    assert!(f
        .computes
        .iter()
        .all(|c| (c.height_u, c.num_nics, c.num_nvlink_ports) == (Some(1), 8, 72)));
    let view = fabric_engine::materialization::materialize(f, Default::default()).unwrap();
    assert_eq!(
        view.cables.len(),
        f.connections
            .iter()
            .map(|c| c.segment_cable_ids.len().max(1))
            .sum::<usize>()
    );
    let failures = fabric_trust::validate_materialized(f, &view);
    assert!(failures.is_empty(), "{failures:?}");
    // Actual native hierarchy must carry panels; deliberately wrong hierarchies are rejected.
    for mutation in [
        "missing_panel",
        "panel_parent",
        "panel_kind",
        "duplicate_panel",
    ] {
        let mut altered = f.clone();
        let panel = altered.panels[0].id.clone();
        let index = altered
            .graph_hierarchy
            .iter()
            .position(|n| n.path == panel)
            .unwrap();
        match mutation {
            "missing_panel" => {
                altered.graph_hierarchy.remove(index);
            }
            "panel_parent" => {
                altered.graph_hierarchy[index].parent_path = Some("foreign/rack".into())
            }
            "panel_kind" => {
                altered.graph_hierarchy[index].kind = fabric_model::schema::NodeKind::Rack
            }
            "duplicate_panel" => {
                let duplicate = altered.graph_hierarchy[index].clone();
                altered.graph_hierarchy.push(duplicate);
            }
            _ => unreachable!(),
        }
        assert!(
            !pods::hierarchy_violations(&altered).is_empty(),
            "native {mutation} must be rejected"
        );
    }
    // Wrong rack equipment: a missing power shelf, a wrong role, a vendor part.
    let mut fewer = f.clone();
    fewer
        .rack_equipment
        .retain(|e| e.path != f.rack_equipment[0].path);
    assert!(
        !equipment_violations(&fewer, 8).is_empty(),
        "missing shelf must reject"
    );
    let mut role = f.clone();
    role.rack_equipment[0].role = match role.rack_equipment[0].role {
        RackEquipmentRole::Power => RackEquipmentRole::Cooling,
        RackEquipmentRole::Cooling | RackEquipmentRole::ModuleTray => RackEquipmentRole::Power,
    };
    assert!(
        !equipment_violations(&role, 8).is_empty(),
        "wrong role must reject"
    );
    pods::assert_wrong_pods_rejected(f, &pod, false);

    let rebuild = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::rebuild_matching(
        &entry,
        rebuild.path(),
        Default::default(),
        &built.seal,
    )
    .unwrap();
    let (_, rebuilt_db) =
        fabric_engine::model_store::physical::open_archive(rebuild.path()).unwrap();
    let restored_fabric = fabric_engine::model_store::physical::load_primary(&rebuilt_db)
        .unwrap()
        .fabric()
        .unwrap();
    assert_eq!(analyses(&restored_fabric, &pod, 8), Vec::<String>::new());
    drop(rebuilt_db);
    let tamper_conn = rusqlite::Connection::open(rebuild.path().join("model.sqlite")).unwrap();
    tamper_conn
        .execute(
            "DELETE FROM physical_fact WHERE (term, collection, key) = (SELECT term, collection, key FROM physical_fact LIMIT 1)",
            [],
        )
        .unwrap();
    drop(tamper_conn);
    assert!(fabric_engine::model_store::physical::open_archive(rebuild.path()).is_err());

    // A coherent six-rack specialization must preserve the entire independently
    // expanded fill result, not just an adjusted endpoint count. The public
    // default stays unchanged; exact fixed terminal bindings are resized here.
    let directory = tempfile::tempdir().unwrap();
    let private = directory.path();
    fs::create_dir(private.join("lib")).unwrap();
    let project = root().join("examples/designs/nvl72-greenfield-fill");
    let design = fs::read_to_string(project.join("design.v")).unwrap();
    assert!(design.contains("RACKS_PER_ROW(4)"));
    fs::write(
        private.join("design.v"),
        design.replace("RACKS_PER_ROW(4)", "RACKS_PER_ROW(3)"),
    )
    .unwrap();
    fs::copy(
        project.join("constraints.tcl"),
        private.join("constraints.tcl"),
    )
    .unwrap();
    for (from, to) in [
        ("libraries/devices/nvl72_greenfield.v", "greenfield.v"),
        ("libraries/topologies/full_bipartite.v", "full_bipartite.v"),
        ("libraries/topologies/rotating_tier.v", "rotating_tier.v"),
    ] {
        fs::copy(root().join(from), private.join("lib").join(to)).unwrap();
    }
    let mut specifications: Value =
        serde_json::from_slice(&fs::read(project.join("specifications.json")).unwrap()).unwrap();
    for spec in specifications["components"].as_array_mut().unwrap() {
        let id = spec["id"].as_str().unwrap().to_owned();
        // The leaf rack declares no terminals (its boundary is derived from the wiring).
        if id != "configured.greenfield.leaf_panel.v1" {
            continue;
        }
        for interface in spec["interfaces"].as_object_mut().unwrap().values_mut() {
            interface["binding"]["terminals"]
                .as_array_mut()
                .unwrap()
                .truncate(54);
        }
        let allowed: std::collections::BTreeSet<String> = spec["interfaces"]
            .as_object()
            .unwrap()
            .values()
            .flat_map(|i| i["binding"]["terminals"].as_array().unwrap().iter())
            .map(|id| id.as_str().unwrap().to_owned())
            .collect();
        let terminals = spec["terminals"].as_array_mut().unwrap();
        terminals.retain(|terminal| allowed.contains(terminal["id"].as_str().unwrap()));
        for (index, terminal) in terminals.iter_mut().enumerate() {
            terminal["logical_index"] = serde_json::json!(index);
        }
        if id == "configured.greenfield.leaf_panel.v1" {
            for face in ["front", "back"] {
                spec["panel"][face].as_array_mut().unwrap().truncate(54);
            }
        }
    }
    fs::write(
        private.join("specifications.json"),
        serde_json::to_vec(&specifications).unwrap(),
    )
    .unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(project.join("design.json")).unwrap()).unwrap();
    manifest["library_dirs"] = serde_json::json!(["lib"]);
    fs::write(
        private.join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    let smaller_archive = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::build_archive(
        &private.join("design.v"),
        smaller_archive.path(),
        Default::default(),
        false,
    )
    .unwrap();
    let (_, smaller_db) =
        fabric_engine::model_store::physical::open_archive(smaller_archive.path()).unwrap();
    let smaller_fabric = fabric_engine::model_store::physical::load_primary(&smaller_db)
        .unwrap()
        .fabric()
        .unwrap();
    drop(smaller_db);
    let smaller_pod = greenfield(2, 3);
    assert_eq!(
        smaller_fabric.computes.len(),
        108,
        "fill derives six whole 18-tray racks"
    );
    assert_eq!(
        analyses(&smaller_fabric, &smaller_pod, 6),
        Vec::<String>::new()
    );
    fs::remove_dir_all(private).unwrap();
    let (_, reopened_db) =
        fabric_engine::model_store::physical::open_archive(smaller_archive.path()).unwrap();
    let reopened_fabric = fabric_engine::model_store::physical::load_primary(&reopened_db)
        .unwrap()
        .fabric()
        .unwrap();
    assert_eq!(
        serde_json::to_value(&reopened_fabric).unwrap(),
        serde_json::to_value(&smaller_fabric).unwrap()
    );
}
