//! Native Verilog fixtures shared by unit and integration tests.
#![allow(dead_code)]

use fabric_model::{FabricDef, MaterializedView};
use std::path::{Path, PathBuf};

pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

pub fn compile_entry(entry: &Path) -> FabricDef {
    let archive = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::build_archive(
        entry,
        archive.path(),
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )
    .unwrap_or_else(|e| panic!("compile {}: {e:#}", entry.display()));
    let (_seal, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    fabric_engine::model_store::physical::load_primary(&db)
        .unwrap()
        .fabric()
        .unwrap()
}

/// Compile a checked-in native project (`examples/designs/<name>` etc.).
pub fn compile(relative_design: &str) -> FabricDef {
    compile_entry(&repo_root().join(relative_design))
}

pub fn materialize(fabric: &FabricDef) -> MaterializedView {
    fabric_engine::materialization::materialize(
        fabric,
        fabric_model::MaterializeDefaults {
            skip_strands: true,
            skip_bom: true,
            ..Default::default()
        },
    )
    .unwrap()
}

/// Passive two-rack panel chains (`tests/fixtures/verilog/panels` with the
/// rack instantiated twice).
pub fn two_rack_panels() -> FabricDef {
    let directory = tempfile::tempdir().unwrap();
    let fixture = repo_root().join("tests/fixtures/verilog/panels");
    for file in ["design.v", "design.json", "devices.json"] {
        std::fs::copy(fixture.join(file), directory.path().join(file)).unwrap();
    }
    let source = std::fs::read_to_string(directory.path().join("design.v")).unwrap();
    std::fs::write(
        directory.path().join("design.v"),
        source.replace("rack rack();", "rack one(); rack two();"),
    )
    .unwrap();
    let manifest = std::fs::read_to_string(directory.path().join("design.json"))
        .unwrap()
        .replace(
            "\"constraints\": []",
            "\"constraints\": [\"constraints.tcl\"]",
        );
    std::fs::write(directory.path().join("design.json"), manifest).unwrap();
    std::fs::write(
        directory.path().join("constraints.tcl"),
        "foreach r {one two} {\n  for {set i 0} {$i < 3} {incr i} {\n    set_property RT_REACHABILITY_TERMINALS [concat [get_pins \"$r/pairs\\[$i\\]/left/uplink\"] [get_pins \"$r/pairs\\[$i\\]/right/uplink\"]] [create_network_domain \"${r}_$i\"]\n  }\n}\n",
    )
    .unwrap();
    compile_entry(&directory.path().join("design.v"))
}

/// Native breakout project: a leaf rack and a compute rack, each with a 1:4
/// MPO8-to-LC breakout panel (asymmetric faces), racks at authored positions.
/// Equipment and connector coordinates are test-supplied (see
/// [`place_connectors`]); use [`breakout_unplaced`] for the source as authored.
pub fn breakout() -> FabricDef {
    let mut fabric = breakout_unplaced();
    let mut mv = materialize(&fabric);
    place_connectors(&mut fabric, &mut mv);
    fabric
}

/// The breakout project exactly as compiled: no equipment or connector coordinates.
pub fn breakout_unplaced() -> FabricDef {
    compile("tests/fixtures/verilog/panel-breakout/design.v")
}

/// Native designs leave connector coordinates unknown (no coordinate is ever
/// inferred by the compiler). Tests that exercise cable routing supply
/// explicit test coordinates: each rack-owned connector is given a distinct
/// point inside its owning rack's authored footprint. Connectors without a
/// rack owner keep `None`.
pub fn place_connectors(fabric: &mut FabricDef, mv: &mut MaterializedView) {
    place_equipment(fabric, mv);
    place_connector_points(fabric, mv);
}

/// Give every rack-owned device and panel a distinct test coordinate inside
/// its rack (native sources only author rack-relative rack-unit placements).
pub fn place_equipment(fabric: &mut FabricDef, mv: &mut MaterializedView) {
    use fabric_model::PositionDef;
    let origin: std::collections::HashMap<String, PositionDef> = mv
        .racks
        .iter()
        .filter_map(|r| r.position_3d.map(|p| (r.id.clone(), p)))
        .collect();
    let mut per_rack: std::collections::HashMap<String, usize> = Default::default();
    let mut placed: std::collections::HashMap<String, PositionDef> = Default::default();
    let mut put = |rack: &str, path: &str| -> Option<PositionDef> {
        let o = origin.get(rack)?;
        let k = per_rack.entry(rack.to_owned()).or_default();
        let p = PositionDef {
            x: o.x,
            y: 0.1 + 0.05 * *k as f64,
            z: o.z,
        };
        *k += 1;
        placed.insert(path.to_owned(), p);
        Some(p)
    };
    for device in &mut mv.devices {
        if let Some(rack) = device.rack_id.clone() {
            device.position = put(&rack, &device.path);
        }
    }
    for panel in &mut mv.panels {
        panel.position_3d = put(&panel.rack_id.clone(), &panel.id);
    }
    for d in fabric
        .switches
        .iter_mut()
        .chain(fabric.groups.iter_mut().flat_map(|g| g.switches.iter_mut()))
    {
        d.position_3d = placed.get(&d.path).copied();
    }
    for d in fabric
        .computes
        .iter_mut()
        .chain(fabric.groups.iter_mut().flat_map(|g| g.computes.iter_mut()))
    {
        d.position_3d = placed.get(&d.path).copied();
    }
    for p in &mut fabric.panels {
        p.position_3d = placed.get(&p.id).copied();
    }
}

fn place_connector_points(fabric: &mut FabricDef, mv: &mut MaterializedView) {
    use fabric_model::PositionDef;
    use fabric_viewer_core::packed::{
        materialized_connector_rack_ownership, ConnectorRackOwnership,
    };
    let ownership = materialized_connector_rack_ownership(mv).unwrap();
    let mut per_rack = vec![0usize; mv.racks.len()];
    let mut placed = std::collections::HashMap::new();
    for (ordinal, owner) in ownership.iter().enumerate() {
        let ConnectorRackOwnership::Rack(rack) = *owner else {
            continue;
        };
        let Some(origin) = mv.racks[rack].position_3d else {
            continue;
        };
        let k = per_rack[rack];
        per_rack[rack] += 1;
        let position = PositionDef {
            x: origin.x + 0.05 + 0.0001 * (k % 4096) as f64,
            y: 0.5 + 0.001 * (k / 4096) as f64,
            z: origin.z + 0.3,
        };
        mv.connectors[ordinal].position = Some(position);
        placed.insert(mv.connectors[ordinal].id.clone(), position);
    }
    for connector in &mut fabric.connectors {
        connector.position = placed.get(&connector.id).copied();
    }
}

/// The native CM-2 corpus project (one rack per logical node, nodes grouped
/// into typed physical rows) at a reduced `DIMENSIONS`. `scope_role` replaces
/// the node-scope role label (`hypercube_node` or `torus_node`) so the same
/// physical rows/racks can be exercised under either logical scope role; only
/// the scope label differs, never the rack/row placement.
fn copy_dir(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

pub fn node_scoped(dimensions: u32, scope_role: &str) -> FabricDef {
    let root = repo_root();
    let source = root.join("examples/designs/showcase-cm-2");
    // Manifest paths must be relative, so the temporary project carries its
    // own copy of the libraries instead of writing beside the source tree.
    let directory = tempfile::tempdir().unwrap();
    for file in ["design.v", "constraints.tcl"] {
        std::fs::copy(source.join(file), directory.path().join(file)).unwrap();
    }
    for library in ["devices", "topologies"] {
        copy_dir(
            &root.join("libraries").join(library),
            &directory.path().join("libraries").join(library),
        );
    }
    let specification =
        std::fs::read_to_string(root.join("specifications/configured/showcase-cm-2.json")).unwrap();
    assert!(specification.contains("\"hypercube_node\""));
    std::fs::write(
        directory.path().join("specification.json"),
        specification.replace("\"hypercube_node\"", &format!("\"{scope_role}\"")),
    )
    .unwrap();
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(source.join("design.json")).unwrap()).unwrap();
    manifest["library_dirs"] = serde_json::json!(["libraries/devices", "libraries/topologies"]);
    manifest["specifications"] = serde_json::json!(["specification.json"]);
    manifest["parameters"]["DIMENSIONS"] = serde_json::json!(dimensions);
    std::fs::write(
        directory.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    compile_entry(&directory.path().join("design.v"))
}
