#![cfg(all(feature = "verilog", feature = "graph-lowering"))]
//! The 4x4 reference torus (`tests/fixtures/verilog/ref-torus-4x4`) is verified by analysis
//! (RT-ARCH-809): the wiring is the torus formula of its dimensions, and the product's graph
//! distances between node NICs are an affine image of the torus (Lee) distance.
//!
//! Node `(x, y)` has its NIC on switch port 0 and torus attachments `+x, -x, +y, -y` on ports
//! 12..15. The `+x` attachment of `(x, y)` mates the `-x` attachment of `((x + 1) % X, y)`, and
//! likewise in `y`, so a torus of `X * Y` nodes has `2 * X * Y` links plus one patch per node.
use fabric_model::{FabricDef, PortDirection};
use std::collections::BTreeMap;
use std::path::PathBuf;

const X: usize = 4;
const Y: usize = 4;
const SWITCH_PORTS: usize = 16;
const NIC_PORT: usize = 0;
const FIRST_ATTACHMENT: usize = 12;
const PATCH_NM: u64 = 1_000_000_000;
const LINK_NM: u64 = 2_000_000_000;
const RACK_PITCH_M: f64 = 0.6;
const ROW_PITCH_M: f64 = 2.4;

fn switch(x: usize, y: usize) -> String {
    format!("DC/HALL/rows[{y}]/row/nodes[{x}]/SWITCH_RACK_0/torus_sw")
}
fn nic(x: usize, y: usize) -> String {
    format!("DC/HALL/rows[{y}]/row/nodes[{x}]/RACK_0/node0/nic0")
}
fn pair(a: String, b: String) -> [String; 2] {
    let mut e = [a, b];
    e.sort();
    e
}

/// The cables the torus must have, with their lengths.
fn expected_cables() -> BTreeMap<[String; 2], u64> {
    let mut cables = BTreeMap::new();
    for y in 0..Y {
        for x in 0..X {
            cables.insert(
                pair(nic(x, y), format!("{}/p{NIC_PORT}", switch(x, y))),
                PATCH_NM,
            );
            let (east, north) = ((x + 1) % X, (y + 1) % Y);
            cables.insert(
                pair(
                    format!("{}/p{}", switch(x, y), FIRST_ATTACHMENT),
                    format!("{}/p{}", switch(east, y), FIRST_ATTACHMENT + 1),
                ),
                LINK_NM,
            );
            cables.insert(
                pair(
                    format!("{}/p{}", switch(x, y), FIRST_ATTACHMENT + 2),
                    format!("{}/p{}", switch(x, north), FIRST_ATTACHMENT + 3),
                ),
                LINK_NM,
            );
        }
    }
    cables
}

/// Every violation of the torus structure.
fn violations(f: &FabricDef) -> Vec<String> {
    let mut bad = Vec::new();
    let mut note = |ok: bool, what: String| {
        if !ok {
            bad.push(what);
        }
    };
    let nodes = X * Y;
    note(
        f.computes.len() == nodes,
        format!("endpoints {}", f.computes.len()),
    );
    note(
        f.switches.len() == nodes,
        format!("switches {}", f.switches.len()),
    );
    note(
        f.racks.len() == 2 * nodes,
        "one compute and one switch rack per node".into(),
    );
    note(
        f.switches
            .iter()
            .all(|s| s.ports.len() == SWITCH_PORTS && s.height_u == Some(1)),
        "switch radix or height".into(),
    );
    note(
        f.computes
            .iter()
            .all(|c| c.height_u == Some(1) && c.num_nics == 1),
        "endpoint height or NIC count".into(),
    );
    note(
        f.computes
            .iter()
            .flat_map(|c| &c.ports)
            .all(|p| p.direction == PortDirection::Up),
        "endpoint port role".into(),
    );
    let want = expected_cables();
    note(want.len() == nodes + 2 * nodes, "formula count".into());
    let got: BTreeMap<[String; 2], u64> = f
        .connections
        .iter()
        .map(|c| {
            (
                pair(c.src_path.clone(), c.dst_path.clone()),
                c.length_nm.map_or(0, |l| l.nm()),
            )
        })
        .collect();
    note(
        f.connections.len() == want.len(),
        format!("connections {}", f.connections.len()),
    );
    for (ends, len) in &want {
        note(
            got.get(ends) == Some(len),
            format!("cable {ends:?}: {:?}, want {len}", got.get(ends)),
        );
    }
    note(
        got.len() == want.len() && got.keys().all(|e| want.contains_key(e)),
        "extra cable".into(),
    );
    let mut used = std::collections::BTreeSet::new();
    for c in &f.connections {
        note(
            used.insert(c.src_path.clone()) && used.insert(c.dst_path.clone()),
            "port reuse".into(),
        );
    }
    // Sparse layout: each node is a compute rack and a switch rack, 3 rack pitches apart.
    for y in 0..Y {
        for x in 0..X {
            for (name, offset) in [("RACK_0", 0.0), ("SWITCH_RACK_0", 1.0)] {
                let id = format!("DC/HALL/rows[{y}]/row/nodes[{x}]/{name}");
                let pos = f
                    .racks
                    .iter()
                    .find(|r| r.id == id)
                    .and_then(|r| r.position_3d);
                let row = f
                    .racks
                    .iter()
                    .find(|r| r.id == id)
                    .and_then(|r| r.row.as_deref());
                note(
                    row == Some(format!("DC/HALL/rows[{y}]/row").as_str()),
                    format!("row of {id}"),
                );
                note(
                    pos.is_some_and(|p| {
                        (p.x - (x as f64 * 3.0 + offset) * RACK_PITCH_M).abs() < 1e-9
                            && p.y == 0.0
                            && (p.z - y as f64 * ROW_PITCH_M).abs() < 1e-9
                    }),
                    format!("position of {id}"),
                );
            }
        }
    }
    bad
}

/// Every cable end is an `Mpo8` connector (the fixture's switch and endpoint specifications
/// declare one), and the two ends of a cable agree.
fn connector_violations(f: &FabricDef, view: &fabric_model::MaterializedView) -> Vec<String> {
    let mut bad = Vec::new();
    let by_id: BTreeMap<String, &fabric_model::materialized::MvConnector> = view
        .connectors
        .iter()
        .map(|c| (c.id.to_string(), c))
        .collect();
    if view.cables.len() != f.connections.len() {
        bad.push("cable count".into());
    }
    for cable in &view.cables {
        let (a, b) = (
            by_id[&cable.connector_a.to_string()],
            by_id[&cable.connector_b.to_string()],
        );
        if a.connector_type != "Mpo8" || b.connector_type != "Mpo8" {
            bad.push(format!(
                "connector type {} / {}",
                a.connector_type, b.connector_type
            ));
        }
    }
    bad
}

fn lee(a: (usize, usize), b: (usize, usize)) -> usize {
    let d = |p: usize, q: usize, n: usize| {
        let diff = p.abs_diff(q);
        diff.min(n - diff)
    };
    d(a.0, b.0, X) + d(a.1, b.1, Y)
}

/// The graph distance between node NICs is `base + step * lee`, with `base` and `step` measured on
/// two adjacent-node pairs and then required for every pair; every NIC reaches every other.
fn graph_violations(f: &FabricDef) -> Vec<String> {
    use fabric_graph::EdgeSink;
    let out = tempfile::tempdir().unwrap();
    let Ok(count) = fabric_engine::graph_lowering_cardinality(f) else {
        return vec!["graph lowering cardinality".into()];
    };
    let mut builder = fabric_graph::GraphBuilder::new_with_exact_lowering_capacity(
        out.path(),
        fabric_graph::TopologyMetadata {
            name: f.name.clone(),
            num_vertices: count.num_vertices,
            estimated_edges: count.num_edges,
        },
        count.num_cables,
    )
    .unwrap();
    if fabric_engine::lower_fabric_to_graph(
        f,
        fabric_graph::ReachabilityScopeContract::Global,
        &mut builder,
    )
    .is_err()
    {
        return vec!["graph lowering".into()];
    }
    builder.finish().unwrap();
    let graph = fabric_graph::FabricGraph::open(out.path()).unwrap();
    let mut bad = Vec::new();
    let nodes: Vec<(usize, usize)> = (0..Y).flat_map(|y| (0..X).map(move |x| (x, y))).collect();
    let dist_from = |a: (usize, usize)| {
        let v = graph.vertex_by_path(&nic(a.0, a.1))?.index();
        fabric_analysis::reachability::bfs_reachable_with_distances(
            &graph,
            v,
            &fabric_graph::FailureSet::new(),
        )
        .distances
    };
    let to = |d: &Vec<u32>, b: (usize, usize)| {
        graph
            .vertex_by_path(&nic(b.0, b.1))
            .map(|v| d[v.index() as usize])
    };
    let Some(d0) = dist_from((0, 0)) else {
        return vec!["no vertex for the first NIC".into()];
    };
    let (Some(d1), Some(d2)) = (to(&d0, (1, 0)), to(&d0, (2, 0))) else {
        return vec!["no vertex for a NIC".into()];
    };
    if d1 == u32::MAX || d2 == u32::MAX || d2 <= d1 {
        return vec![format!("adjacent distances {d1} {d2}")];
    }
    let step = i64::from(d2 as i32) - i64::from(d1 as i32);
    let base = i64::from(d1 as i32) - step;
    for &a in &nodes {
        let Some(dist) = dist_from(a) else {
            bad.push(format!("no vertex for NIC {a:?}"));
            continue;
        };
        for &b in &nodes {
            if a == b {
                continue;
            }
            let want = base + step * lee(a, b) as i64;
            match to(&dist, b) {
                Some(d) if d != u32::MAX && i64::from(d as i32) == want => {}
                other => bad.push(format!("distance {a:?}->{b:?}: {other:?}, want {want}")),
            }
        }
    }
    bad
}

fn compile() -> crate::phys::PhysicalTestBuild {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/ref-torus-4x4");
    crate::phys::build(&fixture.join("design.v")).unwrap_or_else(|e| panic!("native torus: {e:#}"))
}

#[test]
fn reference_torus_satisfies_its_dimension_formulas() {
    let model = compile();
    let f = &model.fabric;
    let bad = violations(f);
    assert!(bad.is_empty(), "{bad:#?}");
    let bad = graph_violations(f);
    assert!(bad.is_empty(), "{bad:#?}");
    let view = fabric_engine::materialization::materialize(f, Default::default()).unwrap();
    assert_eq!(connector_violations(f, &view), Vec::<String>::new());
    // Every cable is a mated pair: no connector is left unpaired.
    assert_eq!(view.connectors.len(), 2 * view.cables.len());
    let failures = fabric_trust::validate_materialized(f, &view);
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn wrong_tori_are_rejected() {
    let f = compile().fabric;
    let rejected = |what: &str, edit: &dyn Fn(&mut FabricDef)| {
        let mut m = f.clone();
        edit(&mut m);
        assert!(
            !violations(&m).is_empty() || !graph_violations(&m).is_empty(),
            "{what} must be rejected"
        );
    };
    rejected("a removed wrap link", &|m| {
        let i = m
            .connections
            .iter()
            .position(|c| c.src_path.contains("nodes[3]") && c.dst_path.contains("nodes[0]"))
            .or_else(|| {
                m.connections.iter().position(|c| {
                    c.src_path.contains("nodes[0]") && c.dst_path.contains("nodes[3]")
                })
            })
            .unwrap();
        m.connections.remove(i);
    });
    rejected("a wrong arity (a switch missing a port)", &|m| {
        m.switches[0].ports.pop();
    });
    rejected("two swapped torus attachments", &|m| {
        let torus: Vec<usize> = (0..m.connections.len())
            .filter(|&i| m.connections[i].src_path.contains("/p1"))
            .collect();
        let (a, b) = (
            m.connections[torus[0]].dst_path.clone(),
            m.connections[torus[5]].dst_path.clone(),
        );
        m.connections[torus[0]].dst_path = b;
        m.connections[torus[5]].dst_path = a;
    });
    rejected("a wrong cable length", &|m| {
        m.connections[0].length_nm = Some(fabric_model::Length::from_nm(1_000_000));
    });
    rejected("a wrong endpoint role", &|m| {
        m.computes[0].ports[0].direction = PortDirection::Fabric;
    });
    rejected("a wrong rack spacing", &|m| {
        m.racks[0].position_3d.as_mut().unwrap().x += 0.1;
    });
}

#[test]
fn wrong_rack_row_and_connector_are_rejected() {
    let f = compile().fabric;
    let mut m = f.clone();
    m.racks[0].row = Some("DC/HALL/rows[3]/row".into());
    assert!(
        !violations(&m).is_empty(),
        "a rack in the wrong row must be rejected"
    );
    let mut view = fabric_engine::materialization::materialize(&f, Default::default()).unwrap();
    view.connectors[0].connector_type = "LcDuplex".into();
    assert!(
        !connector_violations(&f, &view).is_empty(),
        "a wrong connector type must be rejected"
    );
}
