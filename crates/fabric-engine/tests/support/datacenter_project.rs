//! The 200 MW datacenter project (`examples/designs/datacenter`) verified by analysis, not by
//! comparison with a saved expansion (RT-ARCH-809).
//!
//! The expected structure is a formula of the design's parameters (`COMPUTE_RACKS`, the 24 x 8
//! exact packing, 8 computers of 2 NICs per rack, 64-port leaf and spine planes), read from
//! `examples/designs/datacenter/{design.v,components.v,constraints.tcl}` and the authored
//! `specifications.json`: computer `8k + c` of a row attaches NIC `p` to leaf `(8k + c) % leaves`
//! of plane `p` at port `(8k + c) / leaves`; leaf `L` port `64 + i` of plane `p` goes to spine
//! `(L + i) % leaves`; racks sit on a 600 mm by 2400 mm grid; optics, port directions and the
//! facility containment follow the specification and the module hierarchy.
use fabric_model::{FabricDef, MaterializedView};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

#[path = "fabric_analysis.rs"]
mod fa;

pub(crate) fn source() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/designs/datacenter")
}

// The authored exact packing: the fewest-row exact rectangle within 24 x 8 slots.
fn row_width(racks: usize) -> usize {
    ((racks + 23) / 24..=8)
        .find(|rows| racks % rows == 0)
        .map(|rows| racks / rows)
        .unwrap_or(24)
}
fn rows_of(racks: usize) -> usize {
    (racks + row_width(racks) - 1) / row_width(racks)
}
fn racks_in_row(racks: usize, row: usize) -> usize {
    (racks - row * row_width(racks)).min(row_width(racks))
}
fn leaf_count(racks: usize) -> usize {
    (0..rows_of(racks))
        .map(|row| (racks_in_row(racks, row) + 7) / 8)
        .sum()
}

const ROW_PITCH_MM: usize = 2400;
const RACK_PITCH_MM: usize = 600;
const COMPUTERS_PER_RACK: usize = 8;
const LEAF_PORTS: usize = 128;
const SPINE_PORTS: usize = 64;
const PATCH_MM: usize = 1000;
const TRUNK_MM: usize = 3000;
const UPLINK_MM: usize = 6000;
const NS_PER_MM: u64 = 1_000_000;

fn row_path(row: usize) -> String {
    format!("DC/HALL/compute_budget/rows[{row}]/row")
}
fn compute_rack(row: usize, k: usize) -> String {
    format!("{}/computes[{k}]/unit", row_path(row))
}
fn computer(row: usize, k: usize, c: usize) -> String {
    format!("{}/computers[{c}]/unit", compute_rack(row, k))
}
fn leaf_rack(row: usize, plane: usize, l: usize) -> String {
    format!("{}/planes[{plane}]/plane/leaves[{l}]/unit", row_path(row))
}
fn spine_row(plane: usize) -> String {
    format!("DC/HALL/planes[{plane}]/plane/spine_row")
}
fn spine_rack(plane: usize, s: usize) -> String {
    format!("{}/spines[{s}]/unit", spine_row(plane))
}

fn pair(a: &str, b: &str) -> [String; 2] {
    let mut e = [a.to_owned(), b.to_owned()];
    e.sort();
    e
}

/// Leaf racks in global order: (row, local index).
fn leaf_order(racks: usize) -> Vec<(usize, usize)> {
    (0..rows_of(racks))
        .flat_map(|row| (0..(racks_in_row(racks, row) + 7) / 8).map(move |l| (row, l)))
        .collect()
}

/// The logical links: end pair -> length in nanometres. NIC `p` of a computer reaches its plane's
/// leaf through the rack panel, the trunk and the leaf panel (1 + 3 + 1 m); leaf uplinks go to
/// the spines directly (6 m), each spine port used once, slots handed out in leaf order.
fn expected_links(racks: usize) -> BTreeMap<[String; 2], u64> {
    let mut links = BTreeMap::new();
    for row in 0..rows_of(racks) {
        let row_leaves = (racks_in_row(racks, row) + 7) / 8;
        for k in 0..racks_in_row(racks, row) {
            for c in 0..COMPUTERS_PER_RACK {
                let ordinal = k * COMPUTERS_PER_RACK + c;
                for plane in 0..2 {
                    links.insert(
                        pair(
                            &format!("{}/nic{plane}", computer(row, k, c)),
                            &format!(
                                "{}/switching/p{}",
                                leaf_rack(row, plane, ordinal % row_leaves),
                                ordinal / row_leaves
                            ),
                        ),
                        ((PATCH_MM + TRUNK_MM + PATCH_MM) as u64) * NS_PER_MM,
                    );
                }
            }
        }
    }
    let leaves = leaf_count(racks);
    for plane in 0..2 {
        let mut cursors = vec![0usize; leaves];
        for (leaf, (row, l)) in leaf_order(racks).into_iter().enumerate() {
            for port in 0..SPINE_PORTS {
                let spine = (leaf + port) % leaves;
                links.insert(
                    pair(
                        &format!(
                            "{}/switching/p{}",
                            leaf_rack(row, plane, l),
                            SPINE_PORTS + port
                        ),
                        &format!("{}/switching/p{}", spine_rack(plane, spine), cursors[spine]),
                    ),
                    (UPLINK_MM as u64) * NS_PER_MM,
                );
                cursors[spine] += 1;
            }
        }
        assert!(cursors.iter().all(|n| *n == SPINE_PORTS));
    }
    links
}

/// Expected placements: device -> (rack, start U, height U). Compute racks: computer `c` at
/// `1 + 2c` (2U), NVLink switch at 17, panel at 18; leaf racks: panel at 1 (3U), switch at 4;
/// spines at 1.
fn expected_placements(racks: usize) -> BTreeMap<String, (String, u32, u32)> {
    let mut p = BTreeMap::new();
    for row in 0..rows_of(racks) {
        for k in 0..racks_in_row(racks, row) {
            let rack = compute_rack(row, k);
            p.insert(format!("{rack}/switching"), (rack.clone(), 17, 1));
            p.insert(format!("{rack}/panel"), (rack.clone(), 18, 1));
            for c in 0..COMPUTERS_PER_RACK {
                p.insert(computer(row, k, c), (rack.clone(), 1 + 2 * c as u32, 2));
            }
        }
        for plane in 0..2 {
            for l in 0..(racks_in_row(racks, row) + 7) / 8 {
                let rack = leaf_rack(row, plane, l);
                p.insert(format!("{rack}/panel"), (rack.clone(), 1, 3));
                p.insert(format!("{rack}/switching"), (rack.clone(), 4, 1));
            }
        }
    }
    for plane in 0..2 {
        for s in 0..leaf_count(racks) {
            let rack = spine_rack(plane, s);
            p.insert(format!("{rack}/switching"), (rack.clone(), 1, 1));
        }
    }
    p
}

/// Expected racks: id -> (row, x mm, z mm). Leaf racks follow the compute racks of their row,
/// plane by plane; the spine rows follow the compute rows, one row per plane.
fn expected_racks(racks: usize) -> BTreeMap<String, (String, usize, usize)> {
    let mut m = BTreeMap::new();
    let (width, rows) = (row_width(racks), rows_of(racks));
    for row in 0..rows {
        let leaves = (racks_in_row(racks, row) + 7) / 8;
        for k in 0..racks_in_row(racks, row) {
            m.insert(
                compute_rack(row, k),
                (row_path(row), k * RACK_PITCH_MM, row * ROW_PITCH_MM),
            );
        }
        for plane in 0..2 {
            for l in 0..leaves {
                m.insert(
                    leaf_rack(row, plane, l),
                    (
                        row_path(row),
                        (width + plane * leaves + l) * RACK_PITCH_MM,
                        row * ROW_PITCH_MM,
                    ),
                );
            }
        }
    }
    for plane in 0..2 {
        for s in 0..leaf_count(racks) {
            m.insert(
                spine_rack(plane, s),
                (
                    spine_row(plane),
                    s * RACK_PITCH_MM,
                    (rows + plane) * ROW_PITCH_MM,
                ),
            );
        }
    }
    m
}

/// The facility containment: path -> (kind, local id, plane ordinal, parent).
type Node = (&'static str, String, Option<u32>, Option<String>);
fn expected_facility(racks: usize) -> BTreeMap<String, Node> {
    let mut m: BTreeMap<String, Node> = BTreeMap::new();
    let local = |path: &str| {
        let mut parts = path.rsplit('/');
        let (last, before) = (parts.next().unwrap(), parts.next());
        match before {
            Some(b) if b.ends_with(']') => format!("{b}.{last}"),
            _ => last.to_owned(),
        }
    };
    let mut put = |path: String, kind: &'static str, plane: Option<u32>, parent: Option<&str>| {
        let id = local(&path);
        m.insert(path, (kind, id, plane, parent.map(str::to_owned)));
    };
    put("DC".into(), "Datacenter", None, None);
    put("DC/HALL".into(), "Hall", None, Some("DC"));
    for row in 0..rows_of(racks) {
        put(row_path(row), "Row", None, Some("DC/HALL"));
        for k in 0..racks_in_row(racks, row) {
            put(compute_rack(row, k), "Rack", None, Some(&row_path(row)));
        }
        for plane in 0..2 {
            let scope = format!("{}/planes[{plane}]/plane", row_path(row));
            put(
                scope.clone(),
                "Plane",
                Some(plane as u32),
                Some(&row_path(row)),
            );
            for l in 0..(racks_in_row(racks, row) + 7) / 8 {
                put(leaf_rack(row, plane, l), "Rack", None, Some(&scope));
            }
        }
    }
    for plane in 0..2 {
        let scope = format!("DC/HALL/planes[{plane}]/plane");
        put(scope.clone(), "Plane", Some(plane as u32), Some("DC/HALL"));
        put(spine_row(plane), "Row", None, Some(&scope));
        for s in 0..leaf_count(racks) {
            put(spine_rack(plane, s), "Rack", None, Some(&spine_row(plane)));
        }
    }
    m
}

fn spec() -> Value {
    serde_json::from_slice(&std::fs::read(source().join("specifications.json")).unwrap()).unwrap()
}
fn component<'a>(spec: &'a Value, id: &str) -> &'a Value {
    spec["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == id)
        .unwrap_or_else(|| panic!("no component {id}"))
}

/// The devices of the hall with their specification: (device path, spec id).
fn devices(racks: usize) -> Vec<(String, &'static str)> {
    let mut d = Vec::new();
    for row in 0..rows_of(racks) {
        for k in 0..racks_in_row(racks, row) {
            for c in 0..COMPUTERS_PER_RACK {
                d.push((computer(row, k, c), "datacenter.computer.v1"));
            }
            d.push((
                format!("{}/switching", compute_rack(row, k)),
                "datacenter.nvswitch_tray.v1",
            ));
        }
        for plane in 0..2 {
            for l in 0..(racks_in_row(racks, row) + 7) / 8 {
                d.push((
                    format!("{}/switching", leaf_rack(row, plane, l)),
                    "datacenter.leaf.v1",
                ));
            }
        }
    }
    for plane in 0..2 {
        for s in 0..leaf_count(racks) {
            d.push((
                format!("{}/switching", spine_rack(plane, s)),
                "datacenter.spine.v1",
            ));
        }
    }
    d
}

/// Every way the built model differs from the formulas. Empty means the model is right.
pub(crate) fn violations(f: &FabricDef, racks: usize) -> Vec<String> {
    let mut bad = Vec::new();
    macro_rules! note {
        ($ok:expr, $what:expr $(,)?) => {
            if !$ok {
                bad.push($what);
            }
        };
    }
    let leaves = leaf_count(racks);
    note!(
        f.computes.len() == racks * COMPUTERS_PER_RACK,
        format!("computes {}", f.computes.len())
    );
    note!(
        f.switches.len() == racks + 4 * leaves,
        format!("switches {}", f.switches.len())
    );
    note!(
        f.racks.len() == racks + 4 * leaves,
        format!("racks {}", f.racks.len())
    );
    note!(
        f.panels.len() == racks + 2 * leaves,
        format!("panels {}", f.panels.len())
    );
    note!(
        f.connections.len() == racks * 16 + 2 * leaves * 64,
        format!("connections {}", f.connections.len())
    );
    // Wiring with end-to-end lengths.
    let links = expected_links(racks);
    let actual: BTreeMap<[String; 2], u64> = f
        .connections
        .iter()
        .map(|c| (fa::ends(c), c.length_nm.map_or(0, |l| l.nm())))
        .collect();
    note!(
        actual.len() == f.connections.len(),
        "a link is cabled twice".into()
    );
    note!(
        actual == links,
        "the connections differ from the wiring formulas".into()
    );
    note!(
        f.connections.iter().all(|c| c.positions == 8),
        "strand count of a link".into()
    );
    bad.extend(fa::port_use_violations(f));
    // Placement and rack grid.
    let want = expected_placements(racks);
    let got: BTreeMap<String, (String, u32, u32)> = f
        .device_rack_placements
        .iter()
        .map(|(d, p)| (d.clone(), (p.rack_path.clone(), p.start_u, p.height_u)))
        .collect();
    note!(
        got == want,
        "rack-unit placements differ from the formulas".into()
    );
    bad.extend(fa::placement_violations(f));
    let grid = expected_racks(racks);
    for r in &f.racks {
        let ok = grid.get(&r.id).is_some_and(|(row, x, z)| {
            r.row.as_deref() == Some(row.as_str())
                && r.position_3d.is_some_and(|p| {
                    (p.x - *x as f64 / 1000.0).abs() < 1e-9
                        && p.y == 0.0
                        && (p.z - *z as f64 / 1000.0).abs() < 1e-9
                })
        });
        if !ok {
            bad.push(format!("rack {}", r.id));
        }
    }
    // Facility containment: datacenter, hall, rows, planes and racks, with plane ordinals.
    let is_facility = |kind: &str| matches!(kind, "Datacenter" | "Hall" | "Row" | "Plane" | "Rack");
    let facility: BTreeMap<String, Node> = f
        .graph_hierarchy
        .iter()
        .filter(|n| is_facility(&format!("{:?}", n.kind)))
        .map(|n| {
            let kind: &'static str = ["Datacenter", "Hall", "Row", "Plane", "Rack"]
                .into_iter()
                .find(|k| *k == format!("{:?}", n.kind))
                .unwrap();
            (
                n.path.clone(),
                (
                    kind,
                    n.local_id.clone(),
                    n.logical_plane_ordinal,
                    n.parent_path.clone(),
                ),
            )
        })
        .collect();
    note!(
        facility == expected_facility(racks),
        "facility containment differs".into()
    );
    // Panels: 16 positions in a compute rack, 64 in a leaf rack.
    for p in &f.panels {
        let want = if p.id.contains("/leaves[") { 64 } else { 16 };
        note!(
            p.positions as usize == want && p.rack_id == p.id.trim_end_matches("/panel"),
            format!("panel {}", p.id)
        );
    }
    // Port directions come from the authored terminals.
    let spec = spec();
    let mut want_dirs = BTreeMap::new();
    for (device, id) in devices(racks) {
        for t in component(&spec, id)["terminals"].as_array().unwrap() {
            if let Some(dir) = t["topology_direction"].as_str() {
                want_dirs.insert(
                    format!("{device}/{}", t["id"].as_str().unwrap()),
                    dir.to_owned(),
                );
            }
        }
    }
    let got_dirs: BTreeMap<String, String> = f
        .computes
        .iter()
        .flat_map(|c| c.ports.iter().chain(&c.nvlink_ports))
        .chain(f.switches.iter().flat_map(|s| s.ports.iter()))
        .map(|p| (p.path.clone(), format!("{:?}", p.direction).to_lowercase()))
        .collect();
    note!(
        got_dirs == want_dirs,
        "port directions differ from the authored terminals".into()
    );
    // Optics: one installed transceiver per authored cage of every computer, leaf and spine.
    let mut want_optics = BTreeMap::new();
    for (device, id) in devices(racks) {
        let component = component(&spec, id);
        let Some(optics) = component["transceivers"].as_array() else {
            continue;
        };
        for x in optics {
            let partition = component["port_capacity_partitions"]
                .as_array()
                .unwrap()
                .iter()
                .find(|p| p["id"] == x["partition"])
                .unwrap();
            let faces: Vec<String> = partition["slices"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| format!("{device}/{}", s["terminal"].as_str().unwrap()))
                .collect();
            want_optics.insert(
                format!("{device}/{}", x["id"].as_str().unwrap()),
                json!({
                    "catalog_ref": x["catalog_ref"],
                    "form_factor": partition["form_factor"],
                    "capacity_bps": partition["capacity_bps"],
                    "bind_port": faces[0],
                    "connector_ids": faces,
                    "device_path": device,
                    "port_index": x["port_index"],
                    "port_label": x["port_label"],
                }),
            );
        }
    }
    let got_optics: BTreeMap<String, Value> = f
        .transceivers
        .iter()
        .map(|t| {
            let v = serde_json::to_value(t).unwrap();
            assert!(
                v["part"].is_null(),
                "a generic source must not gain a vendor part"
            );
            let pick = |k: &str| v[k].clone();
            (
                t.id.clone(),
                json!({
                    "catalog_ref": pick("catalog_ref"),
                    "form_factor": pick("form_factor"),
                    "capacity_bps": pick("capacity_bps"),
                    "bind_port": pick("bind_port"),
                    "connector_ids": pick("connector_ids"),
                    "device_path": pick("device_path"),
                    "port_index": pick("port_index"),
                    "port_label": pick("port_label"),
                }),
            )
        })
        .collect();
    note!(
        got_optics == want_optics,
        "installed optics differ from the authored cages".into()
    );
    note!(
        f.transceivers
            .iter()
            .all(|optic| optic.connector_lane_ports.is_empty()),
        "generic optics have unauthored connector lane assignments".into()
    );
    note!(
        got_optics.len() == racks * 16 + 2 * leaves * (64 + 32),
        "optic count".into()
    );
    // Reachability domains: every computer NIC of a plane, and nothing else.
    for plane in 0..2 {
        let want: BTreeSet<String> = (0..rows_of(racks))
            .flat_map(|row| {
                (0..racks_in_row(racks, row)).flat_map(move |k| {
                    (0..COMPUTERS_PER_RACK)
                        .map(move |c| format!("{}/nic{plane}", computer(row, k, c)))
                })
            })
            .collect();
        let got: BTreeSet<String> = f
            .required_reachability_domains
            .get(&format!("domain:plane{plane}"))
            .map(|m| m.iter().cloned().collect())
            .unwrap_or_default();
        note!(got == want, format!("reachability domain of plane {plane}"));
    }
    bad
}

/// The view's racks agree with the model: each rack is in the hall, in its row, at its position.
pub(crate) fn view_violations(f: &FabricDef, view: &MaterializedView) -> Vec<String> {
    let mut bad = Vec::new();
    let model: BTreeMap<&str, _> = f.racks.iter().map(|r| (r.id.as_str(), r)).collect();
    if view.racks.len() != f.racks.len() {
        bad.push(format!("view racks {}", view.racks.len()));
    }
    for r in &view.racks {
        let ok = model.get(r.id.as_str()).is_some_and(|m| {
            r.hall_id.as_deref() == Some("DC/HALL")
                && r.row == m.row
                && match (r.position_3d, m.position_3d) {
                    (Some(a), Some(b)) => a.x == b.x && a.y == b.y && a.z == b.z,
                    (None, None) => true,
                    _ => false,
                }
        });
        if !ok {
            bad.push(format!("view rack {}", r.id));
        }
    }
    bad
}

pub(crate) fn assert_source_facility_ownership(
    actual: &FabricDef,
    view: &MaterializedView,
    racks: usize,
) {
    let bad = violations(actual, racks);
    assert!(bad.is_empty(), "{:#?}", &bad[..bad.len().min(12)]);
    let bad = view_violations(actual, view);
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Deliberately wrong models: each must be reported by [`violations`] or [`view_violations`].
pub(crate) fn assert_mutations_rejected(racks: usize) {
    let dir = variant(racks);
    let archive = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::build_archive(
        &dir.path().join("design.v"),
        archive.path(),
        Default::default(),
        false,
    )
    .unwrap();
    let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    let stored = fabric_engine::model_store::physical::load_primary(&db).unwrap();
    let f = &stored.fabric().unwrap();
    let view = fabric_engine::materialization::materialize(f, Default::default()).unwrap();
    assert_source_facility_ownership(f, &view, racks);
    let rejected = |what: &str, edit: &dyn Fn(&mut FabricDef)| {
        let mut m = f.clone();
        edit(&mut m);
        assert!(!violations(&m, racks).is_empty(), "{what} must be rejected");
    };
    rejected("a removed link", &|m| {
        m.connections.pop();
    });
    rejected("two swapped endpoints", &|m| {
        let (a, b) = (
            m.connections[0].dst_path.clone(),
            m.connections[1].dst_path.clone(),
        );
        m.connections[0].dst_path = b;
        m.connections[1].dst_path = a;
    });
    rejected("a wrong cable length", &|m| {
        m.connections[0].length_nm = Some(fabric_model::Length::from_nm(1_234_000_000));
    });
    rejected("a spine uplink moved to another spine", &|m| {
        let at = m
            .connections
            .iter()
            .position(|c| c.dst_path.contains("/spines[") || c.src_path.contains("/spines["))
            .unwrap();
        let c = &mut m.connections[at];
        let end = if c.dst_path.contains("/spines[") {
            &mut c.dst_path
        } else {
            &mut c.src_path
        };
        *end = end.replace("/spines[0]/", "/spines[1]/");
    });
    rejected("overlapping rack units", &|m| {
        let key = m
            .device_rack_placements
            .keys()
            .find(|k| k.ends_with("computers[1]/unit"))
            .cloned()
            .unwrap();
        m.device_rack_placements.get_mut(&key).unwrap().start_u -= 1;
    });
    rejected("a rack off the grid", &|m| {
        m.racks
            .iter_mut()
            .find(|r| r.id.contains("computes[1]/unit"))
            .unwrap()
            .position_3d
            .as_mut()
            .unwrap()
            .x += 0.6;
    });
    rejected("a wrong plane ordinal", &|m| {
        m.graph_hierarchy
            .iter_mut()
            .find(|n| n.logical_plane_ordinal == Some(1))
            .unwrap()
            .logical_plane_ordinal = Some(0);
    });
    rejected("a rack under the wrong row", &|m| {
        m.graph_hierarchy
            .iter_mut()
            .find(|n| n.path.ends_with("computes[0]/unit"))
            .unwrap()
            .parent_path = Some("DC/HALL".into());
    });
    rejected("a removed optic", &|m| {
        m.transceivers.pop();
    });
    rejected("an optic with the wrong faces", &|m| {
        let t = m
            .transceivers
            .iter_mut()
            .find(|t| t.connector_ids.len() == 2)
            .unwrap();
        t.connector_ids.swap(0, 1);
    });
    rejected("an invented optic lane assignment", &|m| {
        let t = &mut m.transceivers[0];
        t.connector_lane_ports
            .push(vec![t.connector_ids[0].clone()]);
    });
    rejected("a wrong port direction", &|m| {
        m.computes[0].ports[0].direction = fabric_model::PortDirection::Fabric;
    });
    rejected("a computer missing from a reachability domain", &|m| {
        m.required_reachability_domains
            .get_mut("domain:plane0")
            .unwrap()
            .pop();
    });
    // The view's rack facts are checked against the model.
    let mut moved = view.clone();
    moved.racks[0].hall_id = None;
    assert!(!view_violations(f, &moved).is_empty());
}

pub(crate) fn variant(racks: usize) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for file in [
        "design.v",
        "design.json",
        "components.v",
        "specifications.json",
        "constraints.tcl",
    ] {
        std::fs::copy(source().join(file), dir.path().join(file)).unwrap();
    }
    let path = dir.path().join("design.json");
    let mut value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    std::fs::create_dir(dir.path().join("library")).unwrap();
    std::fs::copy(
        source().join("../../../libraries/topologies/rotated_balanced.v"),
        dir.path().join("library/rotated_balanced.v"),
    )
    .unwrap();
    std::fs::copy(
        source().join("../../../libraries/topologies/exact_packing.vh"),
        dir.path().join("library/exact_packing.vh"),
    )
    .unwrap();
    value["library_dirs"] = serde_json::json!(["library"]);
    value["include_dirs"] = serde_json::json!(["library"]);
    value["parameters"] = serde_json::json!({"COMPUTE_RACKS": racks});
    std::fs::write(path, value.to_string()).unwrap();
    dir
}

pub(crate) fn assert_model(racks: usize) {
    let started = std::time::Instant::now();
    eprintln!("datacenter {racks}: compile started");
    let dir = variant(racks);
    let archive = tempfile::tempdir().unwrap();
    let built = fabric_engine::model_store::physical::build_archive(
        &dir.path().join("design.v"),
        archive.path(),
        Default::default(),
        false,
    )
    .unwrap();
    let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    let stored = fabric_engine::model_store::physical::load_primary(&db).unwrap();
    let fabric = stored.fabric().unwrap();
    let disclosures = stored.disclosures().unwrap();
    let constraints = stored.constraint_declarations().unwrap().unwrap();
    eprintln!("datacenter {racks}: compiled after {:?}", started.elapsed());
    let leaves = leaf_count(racks);
    let power_budgets: fabric_engine::verilog_power::PowerBudgets =
        serde_json::from_value(stored.producer["power_budgets"].clone()).unwrap();
    assert_eq!(power_budgets.assessments.len(), 1);
    let power = &power_budgets.assessments[0];
    // The racks share one specification and one power fact: one group with a count
    // (RT-ARCH-1019), never one row per rack.
    assert_eq!(power.members.len(), 1);
    assert_eq!(power.members[0].count, racks as u64);
    assert_eq!(power.members[0].power_milliwatts, 1_100_000_000);
    assert_eq!(
        power.members.iter().map(|m| m.count).sum::<u64>(),
        racks as u64
    );
    assert_eq!(
        power.used_milliwatts,
        power.members[0].count * power.members[0].power_milliwatts
    );
    assert_eq!(power.used_milliwatts, racks as u64 * 1_100_000_000);
    assert_eq!(power.effective_cap_milliwatts, 200_000_000_000);
    assert_eq!(
        power.basis,
        fabric_verilog::specification::PowerBasis::Configured
    );
    assert_eq!(constraints.domains.len(), 2);
    assert_eq!(
        fabric
            .required_reachability_domains
            .values()
            .map(Vec::len)
            .sum::<usize>(),
        racks * 16
    );
    assert!(disclosures.isolation_findings.is_empty());
    let hop_caps: Vec<_> = constraints
        .obligations
        .iter()
        .filter(|c| c.property == fabric_verilog::constraints::ConstraintProperty::MaxHopCount)
        .collect();
    assert_eq!(hop_caps.len(), 2);
    assert!(hop_caps
        .iter()
        .all(|c| c.value == fabric_verilog::constraints::ConstraintValue::Unsigned(12)));
    let mut lengths = std::collections::BTreeMap::new();
    for config in fabric_engine::term_graph::link_configurations(&stored).unwrap() {
        assert_eq!(config.mode, "eth400");
        assert_eq!(config.rate_bps, Some(400_000_000_000));
        *lengths
            .entry(config.length_nm.unwrap() / 1_000_000)
            .or_insert(0usize) += config.cables as usize;
    }
    assert_eq!(
        lengths,
        [
            (1000, racks * 32),
            (3000, racks * 16),
            (6000, 2 * leaves * 64)
        ]
        .into_iter()
        .collect()
    );

    assert_eq!(fabric.computes.len(), racks * 8);
    assert_eq!(fabric.switches.len(), racks + 4 * leaves);
    assert_eq!(fabric.racks.len(), racks + 4 * leaves);
    assert_eq!(fabric.panels.len(), racks + 2 * leaves);
    assert_eq!(fabric.connections.len(), racks * 16 + 2 * leaves * 64);
    let topology = fabric.internal_topology.as_ref().unwrap();
    assert_eq!(topology.logical_links.len(), racks * 64);
    assert_eq!(topology.device_forwarding.len(), racks);
    assert_eq!(
        topology
            .instances
            .iter()
            .flat_map(|i| &i.topology.components)
            .filter(|c| c.kind == fabric_model::internal_topology::ComponentKind::GpuPackage)
            .count(),
        racks * 64
    );
    assert!(topology
        .logical_links
        .iter()
        .all(|l| l.physical_intent.unwrap().cable_length_mm == 1000));
    for connection in &fabric.connections {
        assert_eq!(connection.positions, 8);
    }
    // The wiring, lengths, placement, rack grid, facility containment, optics, port directions
    // and reachability domains are checked against the formulas by `violations`, below.
    // Plane contract: one plane per reachability domain, one contract over both.
    for plane in 0..2 {
        assert!(constraints.obligations.iter().any(|o| {
            o.target == format!("plane{plane}")
                && o.property == fabric_verilog::constraints::ConstraintProperty::PlaneFromDomain
        }));
    }
    assert!(constraints.obligations.iter().any(|o| {
        o.target == "independent_planes"
            && o.property == fabric_verilog::constraints::ConstraintProperty::ContractPlanes
    }));
    let computers: std::collections::BTreeSet<_> =
        fabric.computes.iter().map(|c| c.path.as_str()).collect();
    assert!(fabric
        .computes
        .iter()
        .all(|c| c.num_nics == 2 && c.num_nvlink_ports == 8));
    let mut parent_count = 0;
    for (owner, facts) in &fabric.device_hardware_facts {
        let is_computer = computers.contains(owner.as_str());
        if is_computer {
            assert_eq!(facts.port_capacity_partitions.len(), 2);
        }
        for partition in &facts.port_capacity_partitions {
            parent_count += 1;
            assert_eq!(
                partition.capacity_bps,
                if is_computer {
                    400_000_000_000
                } else {
                    800_000_000_000
                }
            );
            assert_eq!(
                partition.form_factor,
                if is_computer { "OSFP" } else { "OSFP-XD" }
            );
            assert_eq!(partition.slices.len(), if is_computer { 1 } else { 2 });
            assert!(partition
                .slices
                .iter()
                .all(|s| s.capacity_bps == 400_000_000_000));
            assert!(!partition.lane_mapping_unknown.is_empty());
        }
    }
    assert_eq!(parent_count, racks * 16 + 2 * leaves * (64 + 32));
    eprintln!(
        "datacenter {racks}: independent oracle passed after {:?}",
        started.elapsed()
    );
    let view = fabric_engine::materialization::materialize(&fabric, Default::default()).unwrap();
    assert_eq!(view.cables.len(), racks * 16 * 3 + 2 * leaves * 64);
    for panel in &view.panels {
        assert_eq!(panel.row_layout.as_ref().unwrap().positions_per_row, 24);
        assert_eq!(panel.row_layout.as_ref().unwrap().row_height_u, 1);
        assert!(panel.geometry.is_none());
    }

    assert_source_facility_ownership(&fabric, &view, racks);
    let unmet = fabric_trust::validate_materialized(&fabric, &view);
    assert!(unmet.is_empty(), "{unmet:?}");
    let rebuild = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::rebuild_matching(
        &dir.path().join("design.v"),
        rebuild.path(),
        Default::default(),
        &built.seal,
    )
    .unwrap();
    eprintln!(
        "datacenter {racks}: materialized trust and persisted reload passed after {:?}",
        started.elapsed()
    );
}
