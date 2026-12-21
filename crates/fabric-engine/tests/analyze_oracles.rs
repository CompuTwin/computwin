//! RT-ARCH-1023 law 2: articulation vertices and bridges of the term path against the flat
//! answer on the expanded fixture: a line (lost pairs vary with the position in the run), a
//! ring, and cells on two different switches. The flat side is brute force (remove one vertex or
//! one addressed edge and count the components), independent of the term engine. The term-path
//! calls are red until the engine has its block structure.
use fabric_engine::term_graph::analyze::{
    articulation_count, articulation_summary, bridge_histogram, reachability_any, ReachAny,
};
use fabric_engine::term_graph::connectivity::{LocalGraph, Placement, Wire, WireRun};
use fabric_engine::term_graph::local_graph::{LocalGraphs, TermRows, VertexRow};
use std::collections::BTreeMap;

#[test]
fn a_child_vertex_whose_edges_are_in_its_parent_is_a_single_physical_cut() {
    use fabric_engine::term_graph::local_graph::{RunEnd, ScopedForwardingRun};

    let hub = TermRows {
        id: 1,
        vertices: vec![VertexRow::default()],
        ..Default::default()
    };
    let mut parent = TermRows {
        id: 0,
        vertices: (0..2)
            .map(|idx| VertexRow {
                idx,
                ..Default::default()
            })
            .collect(),
        cells: vec![1],
        cell_names: vec!["chip".into()],
        scoped_forwarding: vec![ScopedForwardingRun {
            n: 2,
            outer: 1,
            a: RunEnd {
                vstep: 1,
                ..Default::default()
            },
            b: RunEnd {
                path: vec![0],
                ..Default::default()
            },
        }],
        ..Default::default()
    };
    for bypass in [false, true] {
        if bypass {
            parent.forwarding.push((0, 1));
        }
        let graph = LocalGraphs::from_rows(&[parent.clone(), hub.clone()], 0).unwrap();
        let (count, hits) = articulation_summary(&graph, 10, &|_, _| "#hub".into());
        assert_eq!(count, u128::from(!bypass));
        assert_eq!(hits.len(), usize::from(!bypass));
        if let Some(hit) = hits.first() {
            assert_eq!(
                (graph.name_of(&hit.path), hit.term, hit.vertex),
                ("chip".into(), 1, 0)
            );
        }
    }
}

#[test]
fn articulation_sample_merges_held_vertices_and_descendant_paths() {
    let chain = |id| TermRows {
        id,
        vertices: (0..3)
            .map(|idx| VertexRow {
                idx,
                ..Default::default()
            })
            .collect(),
        forwarding: vec![(0, 1), (1, 2)],
        ..Default::default()
    };
    let mut root = chain(0);
    root.cells = vec![1, 1];
    root.cell_names = vec!["z_child".to_owned(), "a_child".to_owned()];
    let graph = LocalGraphs::from_rows(&[root, chain(1)], 0).unwrap();
    let name = |term, _| {
        if term == graph.root {
            "/m#net"
        } else {
            "/middle"
        }
        .to_owned()
    };

    // Removing the middle of each of the three disconnected three-vertex
    // chains splits that chain. Its two ends are never articulation vertices.
    assert_eq!(articulation_summary(&graph, 0, &name), (3, vec![]));
    let (count, hits) = articulation_summary(&graph, 2, &name);
    assert_eq!(count, 3);
    let addressed: Vec<_> = hits
        .into_iter()
        .map(|hit| (graph.name_of(&hit.path), hit.vertex))
        .collect();
    assert_eq!(addressed, [("a_child".to_owned(), 1), (String::new(), 1)]);
}

fn run(start: u64, len: u64, wires: &[(i64, i64)]) -> WireRun {
    WireRun {
        start,
        len,
        wires: wires
            .iter()
            .map(|&(base, step)| Some(Wire { base, step }))
            .collect(),
    }
}

/// A cell with an `in` and an `out` port and one member between them.
fn through() -> LocalGraph {
    LocalGraph {
        vertices: 3,
        edges: vec![(0, 2, 0), (2, 1, 1)],
        weights: vec![(2, 0, 0, 1)],
        ports: vec![0, 1],
        children: vec![],
        units: vec![],
        ranked_edges: vec![],
        edge_runs: vec![],
        weight_runs: vec![],
    }
}

/// A cell with one port and two members behind it.
fn leaf() -> LocalGraph {
    LocalGraph {
        vertices: 3,
        edges: vec![(1, 0, 0), (2, 0, 1)],
        weights: vec![(1, 0, 0, 1), (2, 0, 0, 1)],
        ports: vec![0],
        children: vec![],
        units: vec![],
        ranked_edges: vec![],
        edge_runs: vec![],
        weight_runs: vec![],
    }
}

fn parent(vertices: u32, edges: Vec<(u32, u32, u32)>, placement: Placement) -> LocalGraph {
    LocalGraph {
        vertices,
        edges,
        weights: vec![],
        ports: vec![],
        children: vec![placement],
        units: vec![],
        ranked_edges: vec![],
        edge_runs: vec![],
        weight_runs: vec![],
    }
}

/// n cells in a chain: cell i joins junction i to junction i + 1.
fn line(n: u64) -> Vec<LocalGraph> {
    let cells = Placement {
        term: 1,
        cells: n,
        runs: vec![run(0, n, &[(0, 1), (1, 1)])],
    };
    vec![parent(n as u32 + 1, vec![], cells), through()]
}

/// n cells in a ring: the last cell closes it.
fn ring(n: u64) -> Vec<LocalGraph> {
    let cells = Placement {
        term: 1,
        cells: n,
        runs: vec![
            run(0, n - 1, &[(0, 1), (1, 1)]),
            run(n - 1, 1, &[(n as i64 - 1, 0), (0, 0)]),
        ],
    };
    vec![parent(n as u32, vec![], cells), through()]
}

/// One cell on the first switch, three on the second, the switches joined by one cable.
fn two_switches() -> Vec<LocalGraph> {
    let cells = Placement {
        term: 1,
        cells: 4,
        runs: vec![run(0, 1, &[(0, 0)]), run(1, 3, &[(1, 0)])],
    };
    vec![parent(2, vec![(0, 1, 0)], cells), leaf()]
}

/// The expanded graph.
struct Flat {
    vertices: usize,
    /// (a, b, is a cable unit)
    edges: Vec<(usize, usize, bool)>,
    /// The unit key of each edge (edges that share one fail together).
    keys: Vec<Option<u64>>,
    weights: Vec<(usize, u128)>,
}

fn expand(terms: &[LocalGraph], t: usize, flat: &mut Flat) -> Vec<usize> {
    let g = &terms[t];
    let base = flat.vertices;
    flat.vertices += g.vertices as usize;
    for (a, b, id) in g.all_edges() {
        flat.edges
            .push((base + a as usize, base + b as usize, true));
        flat.keys
            .push(g.units.iter().find(|&&(e, _)| e == id).map(|&(_, k)| k));
    }
    for (v, _, _, c) in g.all_weights() {
        flat.weights.push((base + v as usize, u128::from(c)));
    }
    for p in &g.children {
        for r in &p.runs {
            for cell in r.start..r.start + r.len {
                let ports = expand(terms, p.term, flat);
                for (i, gv) in ports.iter().enumerate() {
                    let Some(w) = r.wires[i] else { continue };
                    let v = (w.base + w.step * (cell - r.start) as i64) as usize;
                    flat.edges.push((*gv, base + v, false));
                    flat.keys.push(None);
                }
            }
        }
    }
    g.ports.iter().map(|&v| base + v as usize).collect()
}

fn find(d: &mut [usize], mut x: usize) -> usize {
    while d[x] != x {
        d[x] = d[d[x]];
        x = d[x];
    }
    x
}

/// Components of the live graph: (count, member weight of each).
fn components(flat: &Flat, dead_vertex: Option<usize>, dead_edges: &[usize]) -> (usize, Vec<u128>) {
    let mut d: Vec<usize> = (0..flat.vertices).collect();
    for (i, &(a, b, _)) in flat.edges.iter().enumerate() {
        if dead_edges.contains(&i) || Some(a) == dead_vertex || Some(b) == dead_vertex {
            continue;
        }
        let (ra, rb) = (find(&mut d, a), find(&mut d, b));
        d[ra.max(rb)] = ra.min(rb);
    }
    let mut weight: BTreeMap<usize, u128> = BTreeMap::new();
    for v in 0..flat.vertices {
        if Some(v) != dead_vertex {
            let r = find(&mut d, v);
            weight.entry(r).or_default();
        }
    }
    for &(v, c) in &flat.weights {
        if Some(v) != dead_vertex {
            *weight.entry(find(&mut d, v)).or_default() += c;
        }
    }
    (weight.len(), weight.into_values().collect())
}

fn pairs(m: u128) -> u128 {
    m * m.saturating_sub(1) / 2
}

fn flat_articulation(terms: &[LocalGraph]) -> u128 {
    let mut flat = Flat {
        vertices: 0,
        edges: vec![],
        keys: vec![],
        weights: vec![],
    };
    expand(terms, 0, &mut flat);
    let (base, _) = components(&flat, None, &[]);
    (0..flat.vertices)
        .filter(|&v| components(&flat, Some(v), &[]).0 > base)
        .count() as u128
}

fn flat_bridges(terms: &[LocalGraph]) -> BTreeMap<u128, u128> {
    let mut flat = Flat {
        vertices: 0,
        edges: vec![],
        keys: vec![],
        weights: vec![],
    };
    expand(terms, 0, &mut flat);
    let (base, before) = components(&flat, None, &[]);
    let before: u128 = before.into_iter().map(pairs).sum();
    let mut histogram = BTreeMap::new();
    // A unit is every edge that shares a key (an edge with no key is its own unit).
    let mut units: Vec<Vec<usize>> = Vec::new();
    let mut by_key: BTreeMap<u64, usize> = BTreeMap::new();
    for (i, &(_, _, candidate)) in flat.edges.iter().enumerate() {
        if !candidate {
            continue;
        }
        match flat.keys[i] {
            Some(k) => match by_key.get(&k) {
                Some(&at) => units[at].push(i),
                None => {
                    by_key.insert(k, units.len());
                    units.push(vec![i]);
                }
            },
            None => units.push(vec![i]),
        }
    }
    for unit in &units {
        let (n, after) = components(&flat, None, unit);
        if n > base {
            let lost = before - after.into_iter().map(pairs).sum::<u128>();
            *histogram.entry(lost).or_default() += 1;
        }
    }
    histogram
}

#[test]
fn the_oracle_itself_is_sane() {
    // A line of 3 cells: junctions 1 and 2 are cut vertices; every cell vertex is one too
    // (each has two neighbours on a path), the end junctions are leaves.
    assert_eq!(flat_articulation(&line(3)), 2 + 3 * 3);
    // Every unit edge of a line is a bridge; the lost pairs depend on the position.
    let bridges = flat_bridges(&line(3));
    assert_eq!(bridges.values().sum::<u128>(), 6);
    assert!(
        bridges.len() > 1,
        "lost pairs vary along the run: {bridges:?}"
    );
    // A ring has no cut vertex among junctions or cells and no bridge.
    assert_eq!(flat_articulation(&ring(5)), 0);
    assert!(flat_bridges(&ring(5)).is_empty());
}

fn check_articulation(name: &str, terms: &[LocalGraph]) {
    assert_eq!(
        articulation_count(terms, 0, &|_, _| false),
        flat_articulation(terms),
        "{name}: articulation vertices"
    );
}

fn check_bridges(name: &str, terms: &[LocalGraph]) {
    assert_eq!(
        bridge_histogram(terms, 0),
        flat_bridges(terms),
        "{name}: bridges by pairs lost"
    );
}

#[test]
fn a_line_of_cells_matches_flat() {
    check_articulation("line", &line(7));
}

#[test]
fn a_ring_of_cells_matches_flat() {
    check_articulation("ring", &ring(6));
}

#[test]
fn cells_on_two_switches_match_flat() {
    check_articulation("two-switches", &two_switches());
}

#[test]
fn the_bridges_of_a_line_match_flat() {
    check_bridges("line", &line(7));
}

#[test]
fn the_bridges_of_a_ring_match_flat() {
    check_bridges("ring", &ring(6));
}

#[test]
fn the_bridges_of_cells_on_two_switches_match_flat() {
    check_bridges("two-switches", &two_switches());
}

/// A cable of two lanes between two switches, each with two computers: the two lanes are one
/// unit (RT-ARCH-1023, `cable_bridges` counts by unit), so the cable is one bridge, not two
/// parallel edges that are never bridges.
fn two_lane_cable() -> Vec<LocalGraph> {
    let cells = Placement {
        term: 1,
        cells: 2,
        runs: vec![run(0, 1, &[(0, 0)]), run(1, 1, &[(1, 0)])],
    };
    let mut root = parent(2, vec![(0, 1, 0), (0, 1, 1)], cells);
    root.units = vec![(0, 5), (1, 5)];
    vec![root, leaf()]
}

#[test]
fn a_two_lane_cable_is_one_bridge_with_its_lost_pairs() {
    let terms = two_lane_cable();
    // Four members, two on each side: 6 pairs, 1 inside each side, so the cable loses 4.
    let flat = flat_bridges(&terms);
    assert_eq!(
        flat,
        BTreeMap::from([(3u128, 4u128), (4, 1)]),
        "the cable is one bridge (4 lost); each member stub is a bridge losing 3"
    );
    check_bridges("two-lane cable", &terms);
}

#[test]
fn two_lanes_that_are_separate_units_are_parallel_and_no_bridge() {
    let mut terms = two_lane_cable();
    terms[0].units.clear();
    assert_eq!(
        flat_bridges(&terms),
        BTreeMap::from([(3u128, 4u128)]),
        "only the member stubs"
    );
    assert_eq!(bridge_histogram(&terms, 0), flat_bridges(&terms));
}

/// `analyze --reachability` under any routing, by the rules of the flat report, from the
/// component weights of the expanded graph.
fn flat_reach(terms: &[LocalGraph]) -> ReachAny {
    let mut flat = Flat {
        vertices: 0,
        edges: vec![],
        keys: vec![],
        weights: vec![],
    };
    expand(terms, 0, &mut flat);
    let (_, weights) = components(&flat, None, &[]);
    let weights: Vec<u128> = weights.into_iter().filter(|&w| w > 0).collect();
    let required: u128 = weights.iter().sum();
    let mut report = ReachAny {
        reachable_pairs: weights.iter().map(|&m| pairs(m)).sum(),
        required_pairs: pairs(required),
        compute: required,
        fully: 0,
        partial: 0,
        isolated: 0,
        average: 0.0,
    };
    let mut fraction = 0.0;
    for &m in &weights {
        let peers = if required > 1 {
            (m - 1) as f64 / (required - 1) as f64
        } else {
            1.0
        };
        fraction += m as f64 * peers;
        if m == required {
            report.fully += m;
        } else if m == 1 {
            report.isolated += m;
        } else {
            report.partial += m;
        }
    }
    report.average = fraction / required as f64;
    report
}

#[test]
fn reachability_counts_equal_flat_on_connected_and_split_graphs() {
    let mut split = two_switches();
    split[0].edges.clear();
    // Four cells that no cable joins: every member alone.
    let mut unwired = two_switches();
    unwired[0].edges.clear();
    unwired[0].children[0].runs = vec![run(0, 4, &[(0, 0)])];
    unwired[0].children[0].runs[0].wires = vec![None];
    for (name, terms) in [
        ("line", line(7)),
        ("ring", ring(6)),
        ("two switches", two_switches()),
        ("two switches, no cable", split),
        ("unwired cells", unwired),
    ] {
        assert_eq!(reachability_any(&terms, 0), flat_reach(&terms), "{name}");
    }
    assert_eq!(reachability_any(&two_switches(), 0).partial, 0);
}
