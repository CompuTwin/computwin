#![cfg(feature = "verilog")]
//! The 128-GPU three-plane Clos source (`examples/designs/clos-source`) verified by analysis
//! (RT-ARCH-809). Counts, host attachment, uplink ports, cable lengths, the cable plant and the
//! NVLink incidence are written as formulas of the design's parameters
//! (`libraries/devices/clos_source.v`), checked with the shared tier analysis and the product's
//! validation and graph reachability; wrong designs are rejected. No saved expansion is read.
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
};

#[path = "support/tier_wiring.rs"]
mod tier_wiring;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

// Design parameters.
const ROWS: usize = 2;
const RACKS_PER_ROW: usize = 8;
const NODES_PER_RACK: usize = 8;
/// NICs per computer, one per plane.
const PLANES: usize = 4;
const LEAVES_PER_ROW_PLANE: usize = 4;
const SPINES_PER_PLANE: usize = 8;
const CORES_PER_PLANE: usize = 4;
const SWITCH_PORTS: usize = 32;
const UPLINKS: usize = 16;
const NVSWITCHES_PER_RACK: usize = 8;
const GPUS: usize = 8;

const HOSTS: usize = ROWS * RACKS_PER_ROW * NODES_PER_RACK;
const LEAVES: usize = PLANES * ROWS * LEAVES_PER_ROW_PLANE;
const SPINES: usize = PLANES * SPINES_PER_PLANE;
const CORES: usize = PLANES * CORES_PER_PLANE;
const NVLINK_SWITCHES: usize = ROWS * RACKS_PER_ROW * NVSWITCHES_PER_RACK;
const NVLINK_PORTS: usize = GPUS * NVSWITCHES_PER_RACK;

fn index_after(path: &str, marker: &str) -> usize {
    path.split(marker)
        .nth(1)
        .unwrap()
        .split(']')
        .next()
        .unwrap()
        .parse()
        .unwrap()
}

fn leaf_path(row: usize, plane: usize, l: usize) -> String {
    format!("DC/HALL/rows[{row}]/row/planes[{plane}]/plane/racks[{l}]/rack/leaf")
}
fn spine_path(plane: usize, s: usize) -> String {
    format!("DC/HALL/planes[{plane}]/plane/spine_row/racks[{s}]/rack/spine")
}
fn core_path(plane: usize, c: usize) -> String {
    format!("DC/HALL/planes[{plane}]/plane/core_row/racks[{c}]/rack/core")
}

/// Host (row `r`, rack `q`, node `n`) NIC `k` attaches to row `r`'s plane-`k` leaf `n % 4`.
fn host_rule(port: &str, leaf: &str) -> bool {
    let nic: usize = port.rsplit("/nic").next().unwrap().parse().unwrap();
    let node = index_after(port, "/nodes[");
    leaf.contains(&format!(
        "/planes[{nic}]/plane/racks[{}]/",
        node % LEAVES_PER_ROW_PLANE
    )) && leaf.split("/rows[").nth(1).unwrap().split(']').next()
        == port.split("/rows[").nth(1).unwrap().split(']').next()
}

/// Leaf (row `r`, plane `p`, `l`) uplink `k` (port `16 + k`) goes to plane `p` spine
/// `(r*4 + l + k) % 8`, port `(r*4 + l)*2 + k/8`; spine `s` uplink `k` (port `16 + k`) goes to
/// plane core `(s + k) % 4`, port `s*4 + k/4`.
fn uplink_violations(f: &fabric_model::FabricDef) -> Vec<String> {
    let have: BTreeSet<(String, String)> = f
        .connections
        .iter()
        .map(|c| {
            let mut e = [c.src_path.clone(), c.dst_path.clone()];
            e.sort();
            let [a, b] = e;
            (a, b)
        })
        .collect();
    let pair = |a: String, b: String| if a <= b { (a, b) } else { (b, a) };
    for p in 0..PLANES {
        for r in 0..ROWS {
            for l in 0..LEAVES_PER_ROW_PLANE {
                for k in 0..UPLINKS {
                    let a = format!("{}/p{}", leaf_path(r, p, l), UPLINKS + k);
                    let b = format!(
                        "{}/p{}",
                        spine_path(p, (r * LEAVES_PER_ROW_PLANE + l + k) % SPINES_PER_PLANE),
                        (r * LEAVES_PER_ROW_PLANE + l) * 2 + k / 8
                    );
                    if !have.contains(&pair(a.clone(), b.clone())) {
                        return vec![format!("missing leaf-spine {a} - {b}")];
                    }
                }
            }
        }
        for s in 0..SPINES_PER_PLANE {
            for k in 0..UPLINKS {
                let a = format!("{}/p{}", spine_path(p, s), UPLINKS + k);
                let b = format!(
                    "{}/p{}",
                    core_path(p, (s + k) % CORES_PER_PLANE),
                    s * 4 + k / 4
                );
                if !have.contains(&pair(a.clone(), b.clone())) {
                    return vec![format!("missing spine-core {a} - {b}")];
                }
            }
        }
    }
    Vec::new()
}

/// The structure variant (`rt_clos_structure_*`): leaf `p*4 + l` of row `r` is
/// `rows[r]/row/leaves[p*4 + l]`; its uplink `k` goes to flat spine `G = ((r*4 + l + k) % 8)*4 + p`
/// (plane `G/8`, rack `G%8`), port `(r*4 + l)*2 + k/8`; flat spine `X = p*8 + s` uplink `k` goes to
/// flat core `C = ((X/4 + k) % 4)*4 + X%4` (plane `C/4`, rack `C%4`), port `(X/4)*4 + k/4`.
fn structure_uplink_violations(f: &fabric_model::FabricDef) -> Vec<String> {
    let have: BTreeSet<(String, String)> = f
        .connections
        .iter()
        .map(|c| {
            let mut e = [c.src_path.clone(), c.dst_path.clone()];
            e.sort();
            let [a, b] = e;
            (a, b)
        })
        .collect();
    let pair = |a: String, b: String| if a <= b { (a, b) } else { (b, a) };
    for r in 0..ROWS {
        for p in 0..PLANES {
            for l in 0..LEAVES_PER_ROW_PLANE {
                for k in 0..UPLINKS {
                    let a = format!(
                        "DC/HALL/rows[{r}]/row/leaves[{}]/rack/leaf/p{}",
                        p * LEAVES_PER_ROW_PLANE + l,
                        UPLINKS + k
                    );
                    let g = ((r * LEAVES_PER_ROW_PLANE + l + k) % SPINES_PER_PLANE) * PLANES + p;
                    let b = format!(
                        "{}/p{}",
                        spine_path(g / SPINES_PER_PLANE, g % SPINES_PER_PLANE),
                        (r * LEAVES_PER_ROW_PLANE + l) * 2 + k / 8
                    );
                    if !have.contains(&pair(a.clone(), b.clone())) {
                        return vec![format!("missing leaf-spine {a} - {b}")];
                    }
                }
            }
        }
    }
    for x in 0..SPINES {
        for k in 0..UPLINKS {
            let a = format!(
                "{}/p{}",
                spine_path(x / SPINES_PER_PLANE, x % SPINES_PER_PLANE),
                UPLINKS + k
            );
            let c = (((x / 4 + k) % 4) * 4) + x % 4;
            let b = format!(
                "{}/p{}",
                core_path(c / CORES_PER_PLANE, c % CORES_PER_PLANE),
                (x / 4) * 4 + k / 4
            );
            if !have.contains(&pair(a.clone(), b.clone())) {
                return vec![format!("missing spine-core {a} - {b}")];
            }
        }
    }
    Vec::new()
}

/// Structure variant host rule: NIC `n` of node `i` reaches row leaf `n*4 + i % 4`.
fn structure_host_rule(port: &str, leaf: &str) -> bool {
    let nic: usize = port.rsplit("/nic").next().unwrap().parse().unwrap();
    let node = index_after(port, "/nodes[");
    leaf.contains(&format!(
        "/leaves[{}]/",
        nic * LEAVES_PER_ROW_PLANE + node % LEAVES_PER_ROW_PLANE
    )) && leaf.split("/rows[").nth(1).unwrap().split(']').next()
        == port.split("/rows[").nth(1).unwrap().split(']').next()
}

fn expect(structure: bool) -> tier_wiring::Expect {
    tier_wiring::Expect {
        hosts: HOSTS,
        switches: BTreeMap::from([
            ("leaf", LEAVES),
            ("spine", SPINES),
            ("core", CORES),
            ("nvlink", NVLINK_SWITCHES),
        ]),
        links: BTreeMap::from([
            (("host", "leaf"), HOSTS * PLANES),
            (("leaf", "spine"), LEAVES * UPLINKS),
            (("core", "spine"), SPINES * UPLINKS),
        ]),
        degree: BTreeMap::from([
            (("host", "leaf"), PLANES),
            (("leaf", "host"), HOSTS * PLANES / LEAVES),
            (("leaf", "spine"), UPLINKS),
            (("spine", "leaf"), UPLINKS),
            (("spine", "core"), UPLINKS),
            (("core", "spine"), SPINES * UPLINKS / CORES),
        ]),
        radix: BTreeMap::from([
            ("leaf", SWITCH_PORTS),
            ("spine", SWITCH_PORTS),
            ("core", SWITCH_PORTS),
            ("nvlink", NODES_PER_RACK * GPUS),
        ]),
        positions: Some(12),
        length_mm: BTreeMap::from([
            // trunk plus a 1 m patch at the compute rack and at the leaf rack.
            (
                ("host", "leaf"),
                if structure { 8000 } else { 15000 } + 2 * 1000,
            ),
            (("leaf", "spine"), if structure { 20000 } else { 27000 }),
            (("core", "spine"), if structure { 20000 } else { 22000 }),
        ]),
        // One panel per compute rack and per leaf rack.
        panels: Some(ROWS * RACKS_PER_ROW + LEAVES),
        host_rule: Some(if structure {
            structure_host_rule
        } else {
            host_rule
        }),
        host_direction: Some(fabric_model::PortDirection::Up),
        skip_placement: structure,
        ..Default::default()
    }
}

fn build_clos(
    entry: &std::path::Path,
) -> anyhow::Result<(tempfile::TempDir, fabric_engine::model_store::StoredModel)> {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;
    let archive = tempfile::tempdir()?;
    physical::build_archive(entry, archive.path(), ConstraintMode::Strict, false)?;
    let (_, db) = physical::open_archive(archive.path())?;
    let stored = physical::load_primary(&db)?;
    Ok((archive, stored))
}

fn compare(structure: bool) {
    let control = if structure {
        let path = root().join("tests/fixtures/verilog/clos-source-incomplete/design.v");
        let error = build_clos(&path)
            .err()
            .expect("incomplete clos must reject");
        assert!(
            format!("{error:#}").contains("no compatible physical protocol mode"),
            "{error:#}"
        );
        let control = rate_control();
        let spec_path = control.path().join("specs.json");
        let rate_only: Value = serde_json::from_slice(&fs::read(&spec_path).unwrap()).unwrap();
        let role = rate_only["components"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == "configured.clos.structure.plane.v1")
            .unwrap();
        assert_eq!(
            role["kind"], "hall",
            "rate completion must preserve original kind"
        );
        let error = build_clos(&control.path().join("design.v"))
            .err()
            .expect("nested hall must reject");
        assert!(
            format!("{error:#}")
                .contains("facility scope DC/HALL/planes[0]/plane has incompatible parent DC/HALL"),
            "{error:#}"
        );
        let mut corrected = rate_only;
        let role = corrected["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|c| c["id"] == "configured.clos.structure.plane.v1")
            .unwrap();
        role["kind"] = "plane".into();
        role["source"]["title"] =
            "Explicit test-only Plane role correction; original declares nested Hall".into();
        fs::write(&spec_path, serde_json::to_vec(&corrected).unwrap()).unwrap();
        Some(control)
    } else {
        None
    };
    let path = control
        .as_ref()
        .map(|t| t.path().join("design.v"))
        .unwrap_or_else(|| root().join("examples/designs/clos-source/design.v"));
    let (archive, stored) = build_clos(&path).unwrap_or_else(|e| {
        panic!("CLOS source must compile with explicitly provided required facts: {e:#}")
    });
    let view = stored.flat_view().unwrap();
    let f = &view.fabric;
    let mv = fabric_engine::materialization::materialize(f, Default::default()).unwrap();
    assert!(f
        .computes
        .iter()
        .all(|c| c.num_nics as usize == PLANES && c.num_nvlink_ports == 64));
    assert_eq!(
        (
            f.computes.len(),
            f.switches.len(),
            f.racks.len(),
            f.panels.len(),
            f.connections.len(),
            f.connectors.len(),
            f.transceivers.len()
        ),
        (
            HOSTS,
            LEAVES + SPINES + CORES + NVLINK_SWITCHES,
            // compute racks, leaf racks, spine racks, core racks
            ROWS * RACKS_PER_ROW + LEAVES + SPINES + CORES,
            ROWS * RACKS_PER_ROW + LEAVES,
            HOSTS * PLANES + LEAVES * UPLINKS + SPINES * UPLINKS,
            2 * (3 * HOSTS * PLANES + LEAVES * UPLINKS + SPINES * UPLINKS),
            // every fabric port (host NICs, leaf, spine, core) carries one optic; NVLink has none
            if structure {
                0
            } else {
                HOSTS * PLANES + (LEAVES + SPINES + CORES) * SWITCH_PORTS
            }
        )
    );
    if structure {
        for c in f
            .connections
            .iter()
            .filter(|c| c.src_path.contains("spine") || c.dst_path.contains("spine"))
            .step_by(61)
            .take(14)
        {
            println!("SC {} {}", c.src_path, c.dst_path);
        }
    }
    // Cable plant: host links are patch + trunk + patch, switch links direct.
    assert_eq!(
        mv.cables.len(),
        3 * HOSTS * PLANES + LEAVES * UPLINKS + SPINES * UPLINKS
    );
    // Structure, exact wiring, product analyses and the generic wrong designs rejected.
    let uplinks: &dyn Fn(&fabric_model::FabricDef) -> Vec<String> = if structure {
        &structure_uplink_violations
    } else {
        &uplink_violations
    };
    tier_wiring::assert_verified_with("clos source", &stored, &expect(structure), uplinks);
    // Every compute rack carries its eight nodes' NVSwitch trays, as the placement rack path says.
    for c in &f.computes {
        assert!(c.position_3d.is_none());
        if let Some(p) = f.device_rack_placements.get(&c.path) {
            assert_eq!(p.rack_path, c.path.rsplit_once("/nodes[").unwrap().0);
        }
    }
    for s in &f.switches {
        assert!(s.position_3d.is_none());
        if structure && s.tier != "nvlink" {
            assert!(!f.device_rack_placements.contains_key(&s.path));
        }
    }
    assert!(f.device_geometry.is_empty());
    for p in &f.panels {
        assert_eq!(
            p.front_ports.as_ref().unwrap(),
            &(0..p.positions)
                .map(|i| format!("{}/f{i}", p.id))
                .collect::<Vec<_>>()
        );
        assert_eq!(
            p.back_ports.as_ref().unwrap(),
            &(0..p.positions)
                .map(|i| format!("{}/b{i}", p.id))
                .collect::<Vec<_>>()
        );
        assert!(p.geometry.is_none() && p.position_3d.is_none() && p.part.is_none());
        if structure {
            assert!(!f.device_rack_placements.contains_key(&p.id));
        } else {
            assert!(f.device_rack_placements.contains_key(&p.id));
        }
    }
    // Panels: the intent source's compute racks have 32 positions (4 NICs x 8 nodes), leaf racks
    // 16; the structure variant uses 32-position panels in both.
    let wide = f.panels.iter().filter(|p| p.positions == 32).count();
    let narrow = f.panels.iter().filter(|p| p.positions == 16).count();
    if structure {
        assert_eq!((wide, narrow), (ROWS * RACKS_PER_ROW + LEAVES, 0));
    } else {
        assert_eq!((wide, narrow), (ROWS * RACKS_PER_ROW, LEAVES));
    }
    assert_eq!(f.required_reachability_domains.len(), PLANES);
    // The four plane scopes keep the original role: hall in the unrepaired source, plane after
    // the private role correction (structure control) or as authored (source design).
    for plane in 0..PLANES {
        let key = format!("DC/HALL/planes[{plane}]/plane");
        let node = f
            .graph_hierarchy
            .iter()
            .find(|n| n.path == key)
            .expect("plane scope");
        assert_eq!(node.parent_path.as_deref(), Some("DC/HALL"));
        assert_eq!(serde_json::to_string(&node.kind).unwrap(), "\"plane\"");
    }
    // Hierarchy identities are unique and each node's parent is a path prefix.
    let mut seen = BTreeSet::new();
    for n in &f.graph_hierarchy {
        assert!(
            seen.insert(n.path.clone()),
            "duplicate hierarchy identity {}",
            n.path
        );
        if let Some(parent) = &n.parent_path {
            assert!(n.path.starts_with(&format!("{parent}/")) || parent == "DC");
        }
    }
    // Eight declared GPUs per computer; no ASIC, GPU capacity or mode-rate invention.
    use fabric_model::internal_topology::{ComponentKind, InternalPhysicalRealization};
    let topology = f.internal_topology.as_ref().unwrap();
    assert_eq!(topology.instances.len(), HOSTS);
    for computer in &f.computes {
        let owner = computer.path.clone();
        assert_eq!(computer.num_nvlink_ports, 64);
        assert_eq!(
            f.device_hardware_facts[&owner].configured_gpu_count,
            Some(8)
        );
        let instance = topology
            .instances
            .iter()
            .find(|i| i.owner_path == owner)
            .unwrap();
        assert_eq!(instance.topology.components.len(), 8);
        assert!(instance.topology.links.is_empty() && instance.topology.resources.is_empty());
        let expected_components = (0..8)
            .map(|g| format!("gpus[{g}]/chip"))
            .collect::<BTreeSet<_>>();
        assert_eq!(
            instance
                .topology
                .components
                .iter()
                .map(|c| c.id.clone())
                .collect::<BTreeSet<_>>(),
            expected_components
        );
        for component in &instance.topology.components {
            assert_eq!(component.kind, ComponentKind::GpuPackage);
            assert!(component.capacity_bytes.is_none() && component.forwarding.is_none());
        }
        let expected_bindings = (0..64)
            .map(|v| {
                let g = v / 8;
                let port = v % 8;
                (
                    format!("gpus[{g}]/chip"),
                    Some(format!("n{port}")),
                    format!("{owner}/nvlink{v}"),
                )
            })
            .collect::<BTreeSet<_>>();
        assert_eq!(
            instance
                .bindings
                .iter()
                .map(|b| (
                    b.endpoint.component.clone(),
                    b.endpoint.port.clone(),
                    b.fabric_port_path.clone()
                ))
                .collect::<BTreeSet<_>>(),
            expected_bindings
        );
        // RT-ARCH-138: NVLink PortDef indices are bank-local ordinals: `nvlink{v}` has index `v`.
        for port in &computer.nvlink_ports {
            let v: u32 = port.path.rsplit("/nvlink").next().unwrap().parse().unwrap();
            assert_eq!(port.index, v);
            assert_eq!(port.direction, computer.nvlink_ports[0].direction);
        }
    }
    assert_eq!(topology.device_forwarding.len(), NVLINK_SWITCHES);
    for forwarding in &topology.device_forwarding {
        let switch = f
            .switches
            .iter()
            .find(|s| s.path == forwarding.owner_path)
            .unwrap();
        assert_eq!(switch.tier, "nvlink");
        assert_eq!(
            forwarding.forwarding,
            fabric_model::internal_topology::PortForwarding::AllPorts
        );
        assert_eq!(
            forwarding
                .port_modes
                .keys()
                .cloned()
                .collect::<BTreeSet<_>>(),
            switch.ports.iter().map(|p| p.path.clone()).collect()
        );
        assert!(forwarding
            .port_modes
            .values()
            .flatten()
            .all(|m| m.protocol == "nvlink" && m.rate_bps.is_none() && m.lanes.is_none()));
    }
    assert_eq!(nvlink_incidence_violations(f), Vec::<String>::new());
    // Wrong NVLink wiring in the built model is rejected by that analysis: two links trading
    // their switch ports, a removed link, and a link with the wrong cable length.
    let mutated = |edit: &dyn Fn(&mut fabric_model::internal_topology::LogicalLinks)| {
        let mut g = f.clone();
        edit(&mut g.internal_topology.as_mut().unwrap().logical_links);
        nvlink_incidence_violations(&g)
    };
    assert!(
        !mutated(&|links| {
            let last = links.len() - 1;
            let a = links.get(0).unwrap().to_port.to_string();
            let b = links.get(last).unwrap().to_port.to_string();
            links.get_mut(0).unwrap().to_port = b;
            links.get_mut(last).unwrap().to_port = a;
        })
        .is_empty(),
        "miswired NVLink pair must reject"
    );
    assert!(
        !mutated(&|links| {
            links.remove(0);
        })
        .is_empty(),
        "removed NVLink link must reject"
    );
    assert!(
        !mutated(&|links| {
            links
                .get_mut(0)
                .unwrap()
                .physical_intent
                .as_mut()
                .unwrap()
                .cable_length_mm = 301
        })
        .is_empty(),
        "wrong NVLink length must reject"
    );
    assert!(mv
        .cables
        .iter()
        .all(|c| c.medium == fabric_model::CableMedium::Fiber));
    let failures = fabric_trust::validate_materialized(f, &mv);
    assert!(failures.is_empty(), "{failures:#?}");
    assert!(stored.disclosures().unwrap().power_budgets.is_empty());
    for binding in view.component_bindings.values() {
        assert!(binding
            .get("facts")
            .and_then(Value::as_object)
            .is_none_or(|facts| !facts.contains_key("power")));
    }
    drop(control);
    let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    let restored = fabric_engine::model_store::physical::load_primary(&db).unwrap();
    assert_eq!(
        serde_json::to_value(restored.fabric().unwrap()).unwrap(),
        serde_json::to_value(f).unwrap()
    );
}

// Explicit test-only completion; never assert this rate about the source hardware.
fn rate_control() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let input = root().join("tests/fixtures/verilog/clos-source-incomplete");
    for name in ["design.v", "constraints.tcl"] {
        fs::copy(input.join(name), tmp.path().join(name)).unwrap();
    }
    fs::create_dir(tmp.path().join("lib")).unwrap();
    for file in [
        "libraries/devices/clos_source.v",
        "libraries/topologies/edge_enterprise.v",
        "libraries/topologies/full_bipartite.v",
    ] {
        fs::copy(
            root().join(file),
            tmp.path()
                .join("lib")
                .join(std::path::Path::new(file).file_name().unwrap()),
        )
        .unwrap();
    }
    let mut specifications: Value = serde_json::from_slice(
        &fs::read(root().join("specifications/configured/clos-structure.json")).unwrap(),
    )
    .unwrap();
    for c in specifications["components"].as_array_mut().unwrap() {
        let mut changed = false;
        if let Some(modes) = c.get_mut("modes").and_then(Value::as_array_mut) {
            for mode in modes {
                if mode["protocol"] == "ethernet" && mode["rate_bps"].is_null() {
                    mode["rate_bps"] = serde_json::json!({"literal":400_000_000_000_u64});
                    changed = true;
                }
            }
        }
        if changed {
            c["source"]["title"] =
                "Explicit test-only400G control, not original hardware evidence".into();
        }
    }
    fs::write(
        tmp.path().join("specs.json"),
        serde_json::to_vec(&specifications).unwrap(),
    )
    .unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(input.join("design.json")).unwrap()).unwrap();
    manifest["library_dirs"] = serde_json::json!(["lib"]);
    manifest["specifications"] = serde_json::json!(["specs.json"]);
    fs::write(
        tmp.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    tmp
}
#[test]
fn clos_intent_satisfies_its_parameter_derived_structure() {
    compare(false);
}
#[test]
fn clos_structure_rejects_missing_rates_and_nested_halls_before_private_corrected_control() {
    let files = [
        "specifications/configured/clos-structure.json",
        "libraries/devices/clos_source.v",
        "tests/fixtures/verilog/clos-source-incomplete/design.v",
        "tests/fixtures/verilog/clos-source-incomplete/constraints.tcl",
    ];
    let before: Vec<_> = files
        .iter()
        .map(|p| fs::read(root().join(p)).unwrap())
        .collect();
    compare(true);
    for (path, bytes) in files.into_iter().zip(before) {
        assert_eq!(
            fs::read(root().join(path)).unwrap(),
            bytes,
            "private control changed {path}"
        );
    }
}

#[test]
fn full_bipartite_helper_rejects_nonpositive_dimensions() {
    let tmp = tempfile::tempdir().unwrap();
    fs::create_dir(tmp.path().join("lib")).unwrap();
    fs::copy(
        root().join("libraries/topologies/full_bipartite.v"),
        tmp.path().join("lib/full_bipartite.v"),
    )
    .unwrap();
    fs::write(tmp.path().join("design.v"),"module design;wire a,b;rt_full_bipartite_ports #(.LEFT(0),.RIGHT(8)) matrix(.left(a),.right(b));endmodule").unwrap();
    fs::write(tmp.path().join("design.json"),r#"{"format":"computwin.design.v1","top":"design","sources":["design.v"],"library_dirs":["lib"],"specifications":[],"constraints":[]}"#).unwrap();
    let e = build_clos(&tmp.path().join("design.v"))
        .err()
        .expect("nonpositive bipartite dimension must reject");
    assert!(
        format!("{e:#}").contains("rt_error_full_bipartite_dimensions_must_be_positive"),
        "{e:#}"
    );
}

/// NVLink incidence of the built model against the formula: GPU `j` link `s` of node `n`
/// (computer port `nvlink{j*8 + s}`) goes to NVSwitch `s` of the same rack, switch port
/// `n*8 + j`, as a 300 mm NVLink with no invented rate or lane count.
fn nvlink_incidence_violations(f: &fabric_model::FabricDef) -> Vec<String> {
    use fabric_model::internal_topology::InternalPhysicalRealization;
    let topology = f.internal_topology.as_ref().unwrap();
    let expected = f
        .computes
        .iter()
        .flat_map(|c| {
            let rack = c.path.rsplit_once("/nodes[").unwrap().0.to_owned();
            let node = index_after(&c.path, "/nodes[");
            (0..NVLINK_PORTS).map(move |v| {
                let mut ends = [
                    format!("{}/nvlink{v}", c.path),
                    format!(
                        "{rack}/switches[{}]/switching/p{}",
                        v % NVSWITCHES_PER_RACK,
                        node * 8 + v / 8
                    ),
                ];
                ends.sort();
                ends
            })
        })
        .collect::<BTreeSet<_>>();
    let mut bad = Vec::new();
    let mut actual = BTreeSet::new();
    for l in &topology.logical_links {
        if l.physical_realization != InternalPhysicalRealization::Unknown
            || l.physical_intent.as_ref().map(|i| i.cable_length_mm) != Some(300)
            || l.mode.protocol != "nvlink"
            || l.mode.rate_bps.is_some()
            || l.mode.lanes.is_some()
            || !f.racks.iter().any(|r| r.id == l.owner_path)
        {
            bad.push(format!("NVLink {} - {} attributes", l.from_port, l.to_port));
        }
        let mut ends = [l.from_port.to_string(), l.to_port.to_string()];
        ends.sort();
        actual.insert(ends);
    }
    if topology.logical_links.len() != HOSTS * 64 {
        bad.push(format!("{} NVLink links", topology.logical_links.len()));
    }
    if actual != expected {
        bad.push("NVLink incidence differs from the formula".into());
    }
    bad
}
