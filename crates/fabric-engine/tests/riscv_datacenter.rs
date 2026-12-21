#![cfg(feature = "verilog")]
use crate::riscv_datacenter_support::{check_host_paths, check_meshes, root};
use serde_json::{json, Value};

fn project(parameters: Value) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for name in ["design.v", "specifications.json", "constraints.tcl"] {
        std::fs::copy(
            root().join("examples/designs/riscv-datacenter").join(name),
            dir.path().join(name),
        )
        .unwrap();
    }
    for (from, to) in [
        ("libraries/devices/riscv_datacenter.v", "riscv_datacenter.v"),
        ("libraries/topologies/riscv_mesh.v", "riscv_mesh.v"),
    ] {
        std::fs::copy(root().join(from), dir.path().join(to)).unwrap();
    }
    std::fs::write(dir.path().join("design.json"), serde_json::to_vec(&json!({
        "format":"computwin.design.v1", "top":"design", "sources":["design.v", "riscv_datacenter.v", "riscv_mesh.v"],
        "specifications":["specifications.json"], "constraints":["constraints.tcl"], "parameters":parameters
    })).unwrap()).unwrap();
    dir
}

#[derive(Debug)]
struct RiscvDcModel {
    fabric: fabric_model::FabricDef,
}

fn build_riscv_dc(dir: &tempfile::TempDir) -> anyhow::Result<RiscvDcModel> {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;

    let archive = tempfile::tempdir()?;
    physical::build_archive(
        &dir.path().join("design.v"),
        archive.path(),
        ConstraintMode::Strict,
        false,
    )?;
    let (_, db) = physical::open_archive(archive.path())?;
    let stored = physical::load_primary(&db)?;
    Ok(RiscvDcModel {
        fabric: stored.fabric()?,
    })
}

#[test]
fn small_profile_keeps_all_128_cores_and_oracle_rejects_mutations() {
    let dir = project(json!({"RACKS":1,"TRAYS":1,"BOARDS":1,"CHIPS":1}));
    let model = build_riscv_dc(&dir).unwrap();
    let topology = serde_json::to_value(model.fabric.internal_topology.as_ref().unwrap()).unwrap();
    check_meshes(&topology, 1).unwrap();
    check_host_paths(&topology).unwrap();
    for kind in ["core", "memory_chip"] {
        let mut broken = topology.clone();
        let parts = broken["instances"][0]["topology"]["components"]
            .as_array_mut()
            .unwrap();
        let i = parts.iter().position(|c| c["kind"] == kind).unwrap();
        parts.remove(i);
        assert!(check_meshes(&broken, 1).is_err(), "missing {kind} accepted");
    }
    let mut broken = topology.clone();
    let links = broken["instances"][0]["topology"]["links"]
        .as_array_mut()
        .unwrap();
    let edge = links
        .iter_mut()
        .find(|l| l["to"]["port"] == "east")
        .unwrap();
    edge["to"]["port"] = json!("north");
    assert!(
        check_meshes(&broken, 1).is_err(),
        "wrong directional attachment accepted"
    );
}

#[test]
fn invalid_population_and_overlapping_placement_are_rejected() {
    let dir = project(json!({"RACKS":1,"TRAYS":1,"BOARDS":1,"CHIPS":0}));
    assert!(build_riscv_dc(&dir).is_err());
    let dir = project(json!({"RACKS":1,"TRAYS":1,"BOARDS":2,"CHIPS":1}));
    let p = dir.path().join("constraints.tcl");
    let text = std::fs::read_to_string(&p)
        .unwrap()
        .replace("incr u 2", "incr u 0");
    std::fs::write(p, text).unwrap();
    let error = build_riscv_dc(&dir).unwrap_err();
    assert!(format!("{error:#}").contains("overlap"), "{error:#}");
}

#[test]
fn duplicate_board_network_attachment_is_rejected() {
    let dir = project(json!({"RACKS":1,"TRAYS":1,"BOARDS":2,"CHIPS":1}));
    let path = dir.path().join("riscv_datacenter.v");
    let source = std::fs::read_to_string(&path).unwrap();
    assert!(source.contains(".b(switched[b])"));
    std::fs::write(path, source.replace(".b(switched[b])", ".b(switched[0])")).unwrap();
    let error = build_riscv_dc(&dir).unwrap_err();
    assert!(
        format!("{error:#}").contains("requires exactly one physical endpoint, got 2"),
        "{error:#}"
    );
}

#[test]
fn missing_chip_pcie_attachment_fails_the_execution_oracle() {
    let dir = project(json!({"RACKS":1,"TRAYS":1,"BOARDS":1,"CHIPS":1}));
    let path = dir.path().join("riscv_datacenter.v");
    let source = std::fs::read_to_string(&path).unwrap();
    let attachment = "rt_riscv_demo_pcie_link attachment(.a(root_chips[c]),.b(pcie));";
    assert!(source.contains(attachment));
    std::fs::write(path, source.replace(attachment, "")).unwrap();
    let model = build_riscv_dc(&dir).unwrap();
    let topology = serde_json::to_value(model.fabric.internal_topology.as_ref().unwrap()).unwrap();
    check_meshes(&topology, 1).expect("mesh-only guard deliberately misses this defect");
    assert_eq!(
        check_host_paths(&topology).unwrap_err(),
        "transport missing chip-to-root attachment"
    );
}
