//! RT-ARCH-1018: the boundary-summary engine against an independent flat union-find on the
//! expanded fixture, for the structures a parent can wire asymmetrically: a ring of identical
//! cells, cells on two different switches, a multi-homed cell, and a nested hierarchy. Every
//! single edge and vertex failure of every placement is compared.
use fabric_engine::term_graph::connectivity::{
    Addr, Counts, CutTarget, EdgeRun, Engine, LocalGraph, Placement, Target, Wire, WireRun,
};
use std::collections::BTreeMap;

fn leaf() -> LocalGraph {
    LocalGraph {
        vertices: 3,
        edges: vec![(1, 0, 0), (2, 0, 1)],
        weights: vec![(1, 0, 0, 1), (2, 0, 0, 1)],
        ports: vec![0],
        ranked_edges: vec![],
        edge_runs: vec![],
        weight_runs: vec![],
        units: vec![],
        children: vec![],
    }
}

/// One endpoint with two ports on it (multi-homed).
fn homed() -> LocalGraph {
    LocalGraph {
        vertices: 1,
        edges: vec![],
        weights: vec![(0, 0, 0, 1)],
        ports: vec![0, 0],
        ranked_edges: vec![],
        edge_runs: vec![],
        weight_runs: vec![],
        units: vec![],
        children: vec![],
    }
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

fn ring(n: u32) -> Vec<LocalGraph> {
    let parent = LocalGraph {
        vertices: n,
        edges: (0..n).map(|i| (i, (i + 1) % n, i)).collect(),
        weights: vec![],
        ports: vec![],
        ranked_edges: vec![],
        edge_runs: vec![],
        weight_runs: vec![],
        units: vec![],
        children: vec![Placement {
            term: 1,
            cells: u64::from(n),
            runs: vec![run(0, u64::from(n), &[(0, 1)])],
        }],
    };
    vec![parent, leaf()]
}

fn two_switches() -> Vec<LocalGraph> {
    let parent = LocalGraph {
        vertices: 2,
        edges: vec![],
        weights: vec![],
        ports: vec![],
        ranked_edges: vec![],
        edge_runs: vec![],
        weight_runs: vec![],
        units: vec![],
        children: vec![Placement {
            term: 1,
            cells: 4,
            runs: vec![run(0, 1, &[(0, 0)]), run(1, 3, &[(1, 0)])],
        }],
    };
    vec![parent, leaf()]
}

fn multi_homed() -> Vec<LocalGraph> {
    let parent = LocalGraph {
        vertices: 2,
        edges: vec![],
        weights: vec![],
        ports: vec![],
        ranked_edges: vec![],
        edge_runs: vec![],
        weight_runs: vec![],
        units: vec![],
        children: vec![
            Placement {
                term: 1,
                cells: 3,
                runs: vec![run(0, 3, &[(0, 0), (1, 0)])],
            },
            Placement {
                term: 2,
                cells: 2,
                runs: vec![run(0, 1, &[(0, 0)]), run(1, 1, &[(1, 0)])],
            },
        ],
    };
    vec![parent, homed(), leaf()]
}

/// top: two `mid` cells, each a ring of three leaves whose vertex 0 is the port, on one hub.
fn nested() -> Vec<LocalGraph> {
    let top = LocalGraph {
        vertices: 1,
        edges: vec![],
        weights: vec![],
        ports: vec![],
        ranked_edges: vec![],
        edge_runs: vec![],
        weight_runs: vec![],
        units: vec![],
        children: vec![Placement {
            term: 1,
            cells: 2,
            runs: vec![run(0, 2, &[(0, 0)])],
        }],
    };
    let mid = LocalGraph {
        vertices: 3,
        edges: (0..3).map(|i| (i, (i + 1) % 3, i)).collect(),
        weights: vec![],
        ports: vec![0],
        ranked_edges: vec![],
        edge_runs: vec![],
        weight_runs: vec![],
        units: vec![],
        children: vec![Placement {
            term: 2,
            cells: 3,
            runs: vec![run(0, 3, &[(0, 1)])],
        }],
    };
    vec![top, mid, leaf()]
}

/// The expanded graph: global vertices, edges (global ends, the address that fails it), weights.
struct Flat {
    vertices: usize,
    edges: Vec<(usize, usize, Option<Addr>)>,
    weights: Vec<(usize, u128)>,
    vertex_addr: Vec<Addr>,
}

fn expand(
    terms: &[LocalGraph],
    t: usize,
    path: &mut Vec<(usize, u64)>,
    flat: &mut Flat,
) -> Vec<usize> {
    let g = &terms[t];
    let base = flat.vertices;
    flat.vertices += g.vertices as usize;
    for v in 0..g.vertices {
        flat.vertex_addr.push(Addr {
            path: path.clone(),
            target: Target::Vertex(v),
        });
    }
    for (a, b, id) in g.all_edges() {
        flat.edges.push((
            base + a as usize,
            base + b as usize,
            Some(Addr {
                path: path.clone(),
                target: Target::Edge(id),
            }),
        ));
    }
    for (v, _, _, c) in g.all_weights() {
        flat.weights.push((base + v as usize, u128::from(c)));
    }
    for (pi, p) in g.children.iter().enumerate() {
        for r in &p.runs {
            for cell in r.start..r.start + r.len {
                path.push((pi, cell));
                let ports = expand(terms, p.term, path, flat);
                path.pop();
                for (i, gv) in ports.iter().enumerate() {
                    let Some(w) = r.wires[i] else { continue };
                    let v = (w.base + w.step * (cell - r.start) as i64) as usize;
                    flat.edges.push((*gv, base + v, None));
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

/// Connected pairs of weight-1 members under the failure, by plain union-find.
fn flat_pairs(flat: &Flat, failed: Option<&Addr>) -> u128 {
    let mut d: Vec<usize> = (0..flat.vertices).collect();
    let dead_vertex = failed.and_then(|a| match a.target {
        Target::Vertex(_) => flat.vertex_addr.iter().position(|x| x == a),
        Target::Edge(_) | Target::Probe(..) | Target::MarkSubtree(..) => None,
    });
    for (a, b, addr) in &flat.edges {
        if addr.is_some() && addr.as_ref() == failed {
            continue;
        }
        // Nothing connects through a removed vertex: its edges and wires are dropped.
        if Some(*a) == dead_vertex || Some(*b) == dead_vertex {
            continue;
        }
        let (ra, rb) = (find(&mut d, *a), find(&mut d, *b));
        d[ra.max(rb)] = ra.min(rb);
    }
    let mut count: BTreeMap<usize, u128> = BTreeMap::new();
    for (v, c) in &flat.weights {
        if Some(*v) == dead_vertex {
            continue;
        }
        *count.entry(find(&mut d, *v)).or_default() += c;
    }
    count.values().map(|m| m * (m - 1) / 2).sum()
}

fn check(name: &str, terms: &[LocalGraph]) {
    let mut flat = Flat {
        vertices: 0,
        edges: vec![],
        weights: vec![],
        vertex_addr: vec![],
    };
    expand(terms, 0, &mut Vec::new(), &mut flat);
    let mut engine = Engine::default();
    let mut cases: Vec<Option<Addr>> = vec![None];
    cases.extend(
        flat.edges
            .iter()
            .filter_map(|(_, _, a)| a.clone())
            .map(Some),
    );
    cases.extend(flat.vertex_addr.iter().cloned().map(Some));
    for case in &cases {
        let failed: Vec<Addr> = case.iter().cloned().collect();
        let got: Counts = engine.summarize(terms, 0, &failed).closed_pairs;
        let got: u128 = got.values().sum();
        assert_eq!(
            got,
            flat_pairs(&flat, case.as_ref()),
            "{name}: failing {case:?}"
        );
    }
}

#[test]
fn ring_of_identical_cells_matches_flat() {
    check("ring", &ring(5));
}

#[test]
fn cells_on_two_switches_match_flat() {
    check("two-switches", &two_switches());
}

#[test]
fn multi_homed_cell_matches_flat() {
    check("multi-homed", &multi_homed());
}

#[test]
fn nested_hierarchy_matches_flat() {
    check("nested", &nested());
}

#[test]
fn probes_observe_both_sides_of_an_edge_cut() {
    let terms = [leaf()];
    let vertices: &[(&[(usize, u64)], u32)] = &[(&[], 1), (&[], 2)];
    let cut = Addr {
        path: vec![],
        target: Target::Edge(0),
    };
    let mut engine = Engine::default();
    for (cuts, members) in [(&[][..], 2), (std::slice::from_ref(&cut), 1), (&[][..], 2)] {
        let observed = engine.probe_components(&terms, 0, cuts, vertices);
        assert_eq!(observed.len(), 2);
        for component in observed {
            assert_eq!(component.get(&(0, 0)), Some(&members));
        }
    }
}

#[test]
fn a_failure_recomputes_only_its_path() {
    let terms = nested();
    let mut engine = Engine::default();
    engine.summarize(&terms, 0, &[]);
    let base = engine.computed;
    let failed = Addr {
        path: vec![(0, 1), (0, 2)],
        target: Target::Edge(0),
    };
    engine.summarize(&terms, 0, &[failed]);
    // root, one mid, one leaf: the path; every other placement reuses its base summary.
    assert_eq!(engine.computed - base, 3);
}

#[test]
fn a_run_of_cells_on_one_vertex_is_entered_once() {
    let cells = 4096u64;
    let terms = vec![
        LocalGraph {
            vertices: 1,
            edges: vec![],
            weights: vec![],
            ports: vec![],
            ranked_edges: vec![],
            edge_runs: vec![],
            weight_runs: vec![],
            units: vec![],
            children: vec![Placement {
                term: 1,
                cells,
                runs: vec![run(0, cells, &[(0, 0)])],
            }],
        },
        leaf(),
    ];
    let mut engine = Engine::default();
    let n = u128::from(cells) * 2;
    let all: u128 = engine.summarize(&terms, 0, &[]).closed_pairs.values().sum();
    assert_eq!(all, n * (n - 1) / 2);
    // One endpoint of cell 17 loses its cable: it is alone, the rest stay connected.
    let failed = Addr {
        path: vec![(0, 17)],
        target: Target::Edge(0),
    };
    let after: u128 = engine
        .summarize(&terms, 0, &[failed])
        .closed_pairs
        .values()
        .sum();
    assert_eq!(after, (n - 1) * (n - 2) / 2);
    assert_eq!(engine.walked, 0, "no cell of the run was walked");
}

/// Walks are work on a term's own wiring rows, once per (term, context): they do not grow with
/// the placements of the parent (coordinator ruling 2026-11-22, law 1).
#[test]
fn walks_are_bounded_by_own_rows_and_do_not_scale_with_placements() {
    let mut seen = Vec::new();
    for placements in [4u64, 1200] {
        let mut terms = nested();
        terms[0].children[0] = Placement {
            term: 1,
            cells: placements,
            runs: vec![run(0, placements, &[(0, 0)])],
        };
        let mut engine = Engine::default();
        engine.summarize(&terms, 0, &[]);
        let base = engine.walked;
        // A failure in one leaf of one mid: that mid (3 own cells) is walked again.
        let failed = Addr {
            path: vec![(0, placements - 1), (0, 1)],
            target: Target::Edge(0),
        };
        engine.summarize(&terms, 0, &[failed]);
        seen.push((base, engine.walked - base));
    }
    // mid's cells step with its vertices, a shape the run path reads as stated: nothing is walked,
    // for the base or for the failure, whatever the parent's placement count (it was 3 and 2 when
    // the cells were walked; the law is that it never grows with the parent's placements).
    assert_eq!(seen, vec![(0, 0), (0, 0)]);
    let own_rows: u64 = nested()
        .iter()
        .map(|t| t.children.iter().map(|p| p.cells).sum::<u64>())
        .sum();
    assert!(seen[0].0 + seen[0].1 <= own_rows);
}

#[test]
fn an_unwired_port_leaves_its_class_closed() {
    // Cells 0..2 of a leaf run on one vertex; cell 1 has its port unwired.
    let mut r1 = run(0, 1, &[(0, 0)]);
    let mut r2 = run(1, 1, &[(0, 0)]);
    r2.wires = vec![None];
    r1.start = 0;
    let terms = vec![
        LocalGraph {
            vertices: 1,
            edges: vec![],
            weights: vec![],
            ports: vec![],
            ranked_edges: vec![],
            edge_runs: vec![],
            weight_runs: vec![],
            units: vec![],
            children: vec![Placement {
                term: 1,
                cells: 2,
                runs: vec![r1, r2],
            }],
        },
        leaf(),
    ];
    check("unwired", &terms);
}

#[test]
fn closed_components_are_a_size_histogram() {
    // Two switches: one leaf cell on A (2 endpoints), three on B (6 endpoints).
    let mut engine = Engine::default();
    let hist = engine.summarize(&two_switches(), 0, &[]).closed_components;
    let expected: std::collections::BTreeMap<_, _> = [((0u8, 0u32, 2u128), 1u128), ((0, 0, 6), 1)]
        .into_iter()
        .collect();
    assert_eq!(hist, expected);
    // The 4096-cell run on one vertex is one component of 8192, never listed per cell.
    let terms = vec![
        LocalGraph {
            vertices: 1,
            edges: vec![],
            weights: vec![],
            ports: vec![],
            ranked_edges: vec![],
            edge_runs: vec![],
            weight_runs: vec![],
            units: vec![],
            children: vec![Placement {
                term: 1,
                cells: 4096,
                runs: vec![run(0, 4096, &[(0, 0)])],
            }],
        },
        leaf(),
    ];
    let hist = Engine::default()
        .summarize(&terms, 0, &[])
        .closed_components;
    assert_eq!(hist.len(), 1);
    assert_eq!(hist[&(0, 0, 8192)], 1);
}

/// A path of `n` vertices (edges 0..n-1, plus one parallel copy of edge 0 when `parallel`) with
/// one leaf cell on each vertex.
fn line(n: u32, parallel: bool) -> Vec<LocalGraph> {
    let mut edges: Vec<(u32, u32, u32)> = (0..n - 1).map(|i| (i, i + 1, i)).collect();
    if parallel {
        edges.push((0, 1, 100));
    }
    let parent = LocalGraph {
        vertices: n,
        edges,
        weights: vec![],
        ports: vec![],
        ranked_edges: vec![],
        edge_runs: vec![],
        weight_runs: vec![],
        units: vec![],
        children: vec![Placement {
            term: 1,
            cells: u64::from(n),
            runs: vec![run(0, u64::from(n), &[(0, 1)])],
        }],
    };
    vec![parent, leaf()]
}

/// Piece weights (endpoint members) left when the root's `target` is removed from the expanded
/// graph, by union-find; weightless pieces are dropped.
fn flat_pieces(terms: &[LocalGraph], target: CutTarget) -> Vec<u128> {
    let mut flat = Flat {
        vertices: 0,
        edges: vec![],
        weights: vec![],
        vertex_addr: vec![],
    };
    expand(terms, 0, &mut Vec::new(), &mut flat);
    let dead = match target {
        CutTarget::Vertex(v) => Some(v as usize),
        CutTarget::Edge(_) | CutTarget::Unit(_) => None,
    };
    let is_root_edge = |a: &Option<Addr>, e: u32| matches!(a, Some(Addr { path, target: Target::Edge(id) }) if path.is_empty() && *id == e);
    let mut d: Vec<usize> = (0..flat.vertices).collect();
    for (a, b, addr) in &flat.edges {
        if let CutTarget::Edge(e) = target {
            if is_root_edge(addr, e) {
                continue;
            }
        }
        if Some(*a) == dead || Some(*b) == dead {
            continue;
        }
        let (ra, rb) = (find(&mut d, *a), find(&mut d, *b));
        d[ra.max(rb)] = ra.min(rb);
    }
    let site = match target {
        CutTarget::Vertex(v) => v as usize,
        CutTarget::Edge(e) => flat
            .edges
            .iter()
            .find(|(_, _, a)| is_root_edge(a, e))
            .map(|(a, _, _)| *a)
            .unwrap(),
        CutTarget::Unit(_) => unreachable!("the flat oracle judges vertices and single edges"),
    };
    let mut full: Vec<usize> = (0..flat.vertices).collect();
    for (a, b, _) in &flat.edges {
        let (ra, rb) = (find(&mut full, *a), find(&mut full, *b));
        full[ra.max(rb)] = ra.min(rb);
    }
    let comp = find(&mut full, site);
    let mut weight: BTreeMap<usize, u128> = BTreeMap::new();
    for (v, c) in &flat.weights {
        if Some(*v) != dead && find(&mut full, *v) == comp {
            *weight.entry(find(&mut d, *v)).or_default() += c;
        }
    }
    let mut out: Vec<u128> = weight.into_values().filter(|w| *w > 0).collect();
    out.sort_unstable();
    out
}

fn check_cuts(name: &str, terms: &[LocalGraph]) {
    let mut engine = Engine::default();
    let cuts = engine.cuts(terms, 0);
    let mut targets: Vec<CutTarget> = (0..terms[0].vertices).map(CutTarget::Vertex).collect();
    targets.extend(terms[0].all_edges().iter().map(|e| CutTarget::Edge(e.2)));
    for target in targets {
        let mut flat = flat_pieces(terms, target);
        let mut mine: Vec<u128> = cuts
            .iter()
            .find(|c| c.target == target)
            .map(|c| {
                c.parts
                    .iter()
                    .map(|p| p.counts.values().sum::<u128>())
                    .filter(|w| *w > 0)
                    .collect()
            })
            .unwrap_or_default();
        mine.sort_unstable();
        // A removal that leaves one weighted piece is no cut for the oracle.
        if flat.len() < 2 {
            flat.clear();
        }
        if mine.len() < 2 {
            mine.clear();
        }
        assert_eq!(mine, flat, "{name}: {target:?}");
    }
}

#[test]
fn cut_vertices_and_bridges_match_flat_on_a_line() {
    check_cuts("line", &line(4, false));
}

#[test]
fn a_parallel_edge_is_a_back_edge() {
    check_cuts("line-parallel", &line(4, true));
}

#[test]
fn a_ring_of_leaf_cells_cuts_only_at_its_leaves() {
    // The ring itself has no cut, but each ring vertex is a cut vertex of the whole graph: it
    // holds a leaf cell's endpoints, which its removal separates. No ring edge is a bridge.
    let mut engine = Engine::default();
    let cuts = engine.cuts(&ring(5), 0);
    assert_eq!(cuts.len(), 5);
    assert!(cuts
        .iter()
        .all(|c| matches!(c.target, CutTarget::Vertex(_))));
    check_cuts("ring", &ring(5));
}

/// Vertices 0..4 where only 0-1 and 1-2 are joined; vertex 3 stands alone; a leaf cell on each.
fn broken() -> Vec<LocalGraph> {
    let mut terms = line(4, false);
    terms[0].edges = vec![(0, 1, 0), (1, 2, 1)];
    terms
}

#[test]
fn contexts_group_cells_by_partition_and_booleans_not_counts() {
    let mut engine = Engine::default();
    let ctx = engine.contexts(&line(6, false), 0, 0, 0, &[]);
    // Every cell of the line sees the rest of the line: one signature, counts 2 * (n - 1).
    assert_eq!(ctx.groups.len(), 1);
    assert_eq!(ctx.groups[0].cells, (0..6).collect::<Vec<u64>>());
    for cell in 0..6u64 {
        assert_eq!(
            ctx.counts[&cell][0].values().sum::<u128>(),
            10,
            "cell {cell}"
        );
    }
    // A cell on a vertex alone sees nothing: a second signature without members.
    let ctx = Engine::default().contexts(&broken(), 0, 0, 0, &[]);
    assert_eq!(ctx.groups.len(), 2);
    let alone = ctx
        .groups
        .iter()
        .find(|g| g.cells == vec![3])
        .expect("the isolated cell");
    assert!(alone.signature.classes[0].has_members.is_empty());
    let joined = ctx
        .groups
        .iter()
        .find(|g| g.cells == vec![0, 1, 2])
        .expect("the joined cells");
    assert_eq!(joined.signature.classes[0].has_members, vec![(0, 0)]);
    assert_eq!(ctx.counts[&0][0].values().sum::<u128>(), 4);
}

#[test]
fn shared_run_context_is_one_entry() {
    let mut engine = Engine::default();
    // Three cells on switch B: each sees the other two (4 endpoints); the cell on A sees none.
    let b = engine.contexts(&two_switches(), 0, 0, 1, &[]);
    assert_eq!(b.groups.len(), 1);
    assert_eq!(b.counts[&1][0].values().sum::<u128>(), 4);
    let a = engine.contexts(&two_switches(), 0, 0, 0, &[]);
    assert!(a.groups[0].signature.classes[0].has_members.is_empty());
}

#[test]
fn a_line_of_a_thousand_cells_has_one_signature_and_a_log_walk() {
    let n = 1000u64;
    let mut engine = Engine::default();
    let ctx = engine.contexts(&line(n as u32, false), 0, 0, 0, &[]);
    assert_eq!(ctx.groups.len(), 1);
    let log = 64 - (n - 1).leading_zeros() as u64;
    assert!(
        engine.walked <= n * (log + 1),
        "walked {} for {n} cells",
        engine.walked
    );
}

/// Piece weights left when the flat vertex at `addr` is removed (weightless pieces dropped).
fn flat_pieces_at(terms: &[LocalGraph], addr: &Addr) -> Vec<u128> {
    let mut flat = Flat {
        vertices: 0,
        edges: vec![],
        weights: vec![],
        vertex_addr: vec![],
    };
    expand(terms, 0, &mut Vec::new(), &mut flat);
    let dead = flat
        .vertex_addr
        .iter()
        .position(|x| x == addr)
        .expect("a vertex at the address");
    let mut full: Vec<usize> = (0..flat.vertices).collect();
    let mut cut: Vec<usize> = (0..flat.vertices).collect();
    for (a, b, _) in &flat.edges {
        let (ra, rb) = (find(&mut full, *a), find(&mut full, *b));
        full[ra.max(rb)] = ra.min(rb);
        if *a != dead && *b != dead {
            let (ra, rb) = (find(&mut cut, *a), find(&mut cut, *b));
            cut[ra.max(rb)] = ra.min(rb);
        }
    }
    let comp = find(&mut full, dead);
    let mut weight: BTreeMap<usize, u128> = BTreeMap::new();
    for (v, c) in &flat.weights {
        if *v != dead && find(&mut full, *v) == comp {
            *weight.entry(find(&mut cut, *v)).or_default() += c;
        }
    }
    let mut out: Vec<u128> = weight.into_values().filter(|w| *w > 0).collect();
    out.sort_unstable();
    out
}

#[test]
fn a_childs_cut_vertex_under_its_context_matches_flat() {
    // The leaf switch (vertex 0 of a leaf cell) separates its two endpoints from the line.
    for terms in [line(5, false), broken(), ring(5)] {
        let n = terms[0].vertices as u64;
        let mut engine = Engine::default();
        let ctx = engine.contexts(&terms, 0, 0, 0, &[]);
        for group in &ctx.groups {
            for &cell in &group.cells {
                let cuts = engine.cuts_under(&terms, 1, &group.signature, &ctx.counts[&cell]);
                let mut mine: Vec<u128> = cuts
                    .iter()
                    .find(|c| c.target == CutTarget::Vertex(0))
                    .map(|c| {
                        c.parts
                            .iter()
                            .map(|p| p.counts.values().sum::<u128>())
                            .filter(|w| *w > 0)
                            .collect()
                    })
                    .unwrap_or_default();
                mine.sort_unstable();
                let addr = Addr {
                    path: vec![(0, cell)],
                    target: Target::Vertex(0),
                };
                let mut flat = flat_pieces_at(&terms, &addr);
                if flat.len() < 2 {
                    flat.clear();
                }
                if mine.len() < 2 {
                    mine.clear();
                }
                assert_eq!(mine, flat, "cell {cell} of {n}");
            }
        }
    }
}

#[test]
fn a_unit_of_two_parallel_edges_is_a_bridge_as_a_whole_only() {
    // Edges 0 and 100 both join vertices 0 and 1. As separate units they are parallel: no bridge.
    let mut engine = Engine::default();
    let apart = engine.cuts(&line(4, true), 0);
    assert!(apart
        .iter()
        .all(|c| !matches!(c.target, CutTarget::Edge(0) | CutTarget::Edge(100))));
    // As one unit their joint removal splits vertex 0's leaf (2 endpoints) from the rest (6).
    let mut terms = line(4, true);
    terms[0].units = vec![(0, 7), (100, 7)];
    let cuts = engine.cuts(&terms, 0);
    let unit = cuts
        .iter()
        .find(|c| c.target == CutTarget::Unit(7))
        .expect("the unit is a bridge");
    let mut weights: Vec<u128> = unit.parts.iter().map(|p| p.counts.values().sum()).collect();
    weights.sort_unstable();
    assert_eq!(weights, vec![2, 6]);
    assert!(cuts
        .iter()
        .all(|c| !matches!(c.target, CutTarget::Edge(0) | CutTarget::Edge(100))));
    // The unit fails as a whole: both addresses together equal the flat answer.
    let mut e2 = Engine::default();
    let failed = [
        Addr {
            path: vec![],
            target: Target::Edge(0),
        },
        Addr {
            path: vec![],
            target: Target::Edge(100),
        },
    ];
    let after: u128 = e2.summarize(&terms, 0, &failed).closed_pairs.values().sum();
    assert_eq!(after, 1 + 6 * 5 / 2); // 2 endpoints (1 pair) and 6 endpoints (15 pairs)
}

#[test]
fn closed_components_have_a_joint_sources_and_endpoints_histogram() {
    // Switch A holds one source and one leaf (2 endpoints); switch B holds three leaves.
    let mut terms = two_switches();
    terms[0].weights = vec![(0, 1, 0, 1)];
    let joint = Engine::default().summarize(&terms, 0, &[]).closed_joint;
    let expected: BTreeMap<_, _> = [((0u32, 1u128, 2u128), 1u128), ((0, 0, 6), 1)]
        .into_iter()
        .collect();
    assert_eq!(joint, expected);
    // Failing the leaf's cable on A leaves one endpoint with the source and one alone.
    let failed = Addr {
        path: vec![(0, 0)],
        target: Target::Edge(0),
    };
    let joint = Engine::default()
        .summarize(&terms, 0, &[failed])
        .closed_joint;
    let expected: BTreeMap<_, _> = [
        ((0u32, 1u128, 1u128), 1u128),
        ((0, 0, 1), 1),
        ((0, 0, 6), 1),
    ]
    .into_iter()
    .collect();
    assert_eq!(joint, expected);
}

fn chain_run(n: u32) -> EdgeRun {
    EdgeRun {
        count: u64::from(n - 1),
        outer: 1,
        a_base: 0,
        a_step: 1,
        a_outer: 0,
        b_base: 1,
        b_step: 1,
        b_outer: 0,
        id_base: 0,
        id_step: 1,
        id_outer: 0,
        unit: None,
    }
}

/// `leaves` leaf vertices 0..L and `spines` spine vertices L..L+S, every leaf on every spine.
fn bipartite_run(leaves: u32, spines: u32) -> EdgeRun {
    EdgeRun {
        count: u64::from(leaves),
        outer: u64::from(spines),
        a_base: 0,
        a_step: 1,
        a_outer: 0,
        b_base: i64::from(leaves),
        b_step: 0,
        b_outer: 1,
        id_base: 0,
        id_step: 1,
        id_outer: i64::from(leaves),
        unit: None,
    }
}

#[test]
fn edge_runs_expand_to_the_rows_they_state() {
    let rows: Vec<_> = chain_run(4).rows().collect();
    assert_eq!(rows, vec![(0, 1, 0), (1, 2, 1), (2, 3, 2)]);
    let rows: Vec<_> = bipartite_run(3, 2).rows().collect();
    assert_eq!(
        rows,
        vec![
            (0, 3, 0),
            (1, 3, 1),
            (2, 3, 2),
            (0, 4, 3),
            (1, 4, 4),
            (2, 4, 5)
        ]
    );
}

#[test]
fn a_run_stated_graph_equals_its_explicit_rows() {
    // A line stated as one run, against the explicit line: every failure gives the same pairs
    // and the same cuts.
    let explicit = line(6, false);
    let mut stated = line(6, false);
    stated[0].edges.clear();
    stated[0].edge_runs = vec![chain_run(6)];
    check("line-run", &stated);
    let (mut a, mut b) = (Engine::default(), Engine::default());
    assert_eq!(a.cuts(&explicit, 0), b.cuts(&stated, 0));
    // A complete bipartite of 3 leaves and 2 spines, one row, one leaf cell per leaf vertex.
    let clos = vec![
        LocalGraph {
            vertices: 5,
            edges: vec![],
            ranked_edges: vec![],
            edge_runs: vec![bipartite_run(3, 2)],
            weight_runs: vec![],
            weights: vec![],
            ports: vec![],
            units: vec![],
            children: vec![Placement {
                term: 1,
                cells: 3,
                runs: vec![run(0, 3, &[(0, 1)])],
            }],
        },
        leaf(),
    ];
    check("clos-run", &clos);
    // Losing one spine keeps everything connected; losing both separates every leaf.
    let mut e = Engine::default();
    let one = e.summarize(
        &clos,
        0,
        &[Addr {
            path: vec![],
            target: Target::Vertex(3),
        }],
    );
    assert_eq!(one.closed_pairs.values().sum::<u128>(), 6 * 5 / 2);
    let two = e.summarize(
        &clos,
        0,
        &[
            Addr {
                path: vec![],
                target: Target::Vertex(3),
            },
            Addr {
                path: vec![],
                target: Target::Vertex(4),
            },
        ],
    );
    assert_eq!(two.closed_pairs.values().sum::<u128>(), 3);
}

#[test]
fn closed_components_by_whole_counts() {
    // Two switches: A holds one leaf (2 endpoints), B three (6); the caller weights each parent
    // vertex with kind 2 (a switch).
    let mut terms = two_switches();
    terms[0].weights = vec![(0, 2, 0, 1), (1, 2, 0, 1)];
    let got = Engine::default().summarize(&terms, 0, &[]).closed_by_counts;
    let a: Counts = [((0u8, 0u32), 2u128), ((2, 0), 1)].into_iter().collect();
    let b: Counts = [((0u8, 0u32), 6u128), ((2, 0), 1)].into_iter().collect();
    assert_eq!(got, BTreeMap::from([(a, 1u128), (b, 1u128)]));
    // A run of 4096 leaves on one switch is one component, not 4096.
    let terms = vec![
        LocalGraph {
            vertices: 1,
            edges: vec![],
            ranked_edges: vec![],
            edge_runs: vec![],
            weight_runs: vec![],
            weights: vec![(0, 2, 0, 1)],
            ports: vec![],
            units: vec![],
            children: vec![Placement {
                term: 1,
                cells: 4096,
                runs: vec![run(0, 4096, &[(0, 0)])],
            }],
        },
        leaf(),
    ];
    let got = Engine::default().summarize(&terms, 0, &[]).closed_by_counts;
    assert_eq!(got.len(), 1);
    let one: Counts = [((0u8, 0u32), 8192u128), ((2, 0), 1)].into_iter().collect();
    assert_eq!(got[&one], 1);
}

// ---------------------------------------------------------------------------------------------
// Layer L1: stated runs read as stated.

fn weights_run(n: u64) -> fabric_engine::term_graph::connectivity::WeightRun {
    fabric_engine::term_graph::connectivity::WeightRun {
        base: 0,
        step: 1,
        count: n,
        kind: 2,
        domain: 0,
        each: 1,
        outer: vec![],
    }
}

/// A chain of `n` vertices stated as one run (plus the wrap row when `ring`), a leaf cell on each
/// vertex, a switch weight per vertex stated as one run.
fn stated_line(n: u32, ring: bool) -> Vec<LocalGraph> {
    let mut parent = LocalGraph {
        vertices: n,
        edges: if ring { vec![(n - 1, 0, 1000)] } else { vec![] },
        ranked_edges: vec![],
        edge_runs: vec![chain_run(n)],
        weights: vec![],
        weight_runs: vec![weights_run(u64::from(n))],
        ports: vec![],
        units: vec![],
        children: vec![Placement {
            term: 1,
            cells: u64::from(n),
            runs: vec![run(0, u64::from(n), &[(0, 1)])],
        }],
    };
    parent.units = vec![];
    vec![parent, leaf()]
}

/// The same chain with every cell also on one shared spine vertex `n`.
fn stated_line_on_a_spine(n: u32) -> Vec<LocalGraph> {
    let mut terms = stated_line(n, false);
    terms[0].vertices = n + 1;
    terms[0].children[0].runs = vec![run(0, u64::from(n), &[(0, 1), (i64::from(n), 0)])];
    terms[1] = LocalGraph {
        vertices: 1,
        edges: vec![],
        ranked_edges: vec![],
        edge_runs: vec![],
        weights: vec![(0, 0, 0, 1)],
        weight_runs: vec![],
        ports: vec![0, 0],
        units: vec![],
        children: vec![],
    };
    terms
}

fn over_rows() -> Engine {
    Engine::over_rows()
}

#[test]
fn the_run_path_equals_the_row_path() {
    let fixtures = [
        ("line", stated_line(6, false)),
        ("ring", stated_line(6, true)),
        ("spine", stated_line_on_a_spine(5)),
        ("one-cell", stated_line(1, false)),
    ];
    for (name, terms) in fixtures {
        let a = Engine::default().summarize(&terms, 0, &[]);
        let b = over_rows().summarize(&terms, 0, &[]);
        assert_eq!(a, b, "{name}");
        // A failure in one child cell is summarized on its own, the rest stay as stated.
        for cell in [0u64, 2] {
            let n = terms[0].children[0].cells;
            if cell >= n {
                continue;
            }
            let failed = Addr {
                path: vec![(0, cell)],
                target: Target::Edge(0),
            };
            let a = Engine::default().summarize(&terms, 0, &[failed.clone()]);
            let b = over_rows().summarize(&terms, 0, &[failed]);
            assert_eq!(a, b, "{name}, cell {cell}");
        }
    }
}

#[test]
fn a_million_cell_line_enters_as_many_segments_as_ten() {
    let mut seen = Vec::new();
    for n in [10u32, 1_000_000] {
        for ring in [false, true] {
            let mut engine = Engine::default();
            let s = engine.summarize(&stated_line(n, ring), 0, &[]);
            // One component: 2 endpoints and 1 switch per vertex.
            let want: Counts = [((0u8, 0u32), 2 * u128::from(n)), ((2, 0), u128::from(n))]
                .into_iter()
                .collect();
            assert_eq!(
                s.closed_by_counts,
                BTreeMap::from([(want, 1u128)]),
                "n={n} ring={ring}"
            );
            assert_eq!(engine.walked, 0, "no cell walked, n={n}");
            seen.push((ring, engine.segments));
        }
    }
    assert_eq!(seen[0], seen[2], "line: ten and a million cells");
    assert_eq!(seen[1], seen[3], "ring: ten and a million cells");
}

#[test]
fn a_million_cells_on_a_spine_are_one_component_in_a_few_segments() {
    let mut engine = Engine::default();
    let s = engine.summarize(&stated_line_on_a_spine(1_000_000), 0, &[]);
    assert_eq!(s.closed_by_counts.len(), 1);
    let ten = {
        let mut e = Engine::default();
        e.summarize(&stated_line_on_a_spine(10), 0, &[]);
        e.segments
    };
    assert_eq!(engine.segments, ten);
}

#[test]
fn a_run_states_its_unit_keys() {
    use fabric_engine::term_graph::connectivity::UnitKey;
    // Two parallel chains of one link each: edges 0 and 100 share unit 7 through a stated key.
    let mut terms = line(4, true);
    terms[0].units = vec![];
    let mut run = chain_run(2);
    run.count = 1;
    run.unit = Some(UnitKey {
        base: 7,
        step: 0,
        outer: 0,
    });
    // Edge 0 (0-1) as a run row of one edge with unit 7, the parallel edge 100 explicit in unit 7.
    terms[0].edges = vec![(1, 2, 1), (2, 3, 2), (0, 1, 100)];
    terms[0].units = vec![(100, 7)];
    terms[0].edge_runs = vec![run];
    let stated = Engine::default().cuts(&terms, 0);
    let mut explicit = terms.clone();
    explicit[0].edge_runs[0].unit = None;
    explicit[0].units = vec![(0, 7), (100, 7)];
    let by_hand = Engine::default().cuts(&explicit, 0);
    assert_eq!(stated, by_hand);
    assert!(stated.iter().any(|c| c.target == CutTarget::Unit(7)));
}

/// `leaves` leaf vertices 0..L (a leaf cell each) and `spines` spine vertices L..L+S, stated as
/// one complete-bipartite run.
fn stated_clos(leaves: u32, spines: u32) -> Vec<LocalGraph> {
    vec![
        LocalGraph {
            vertices: leaves + spines,
            edges: vec![],
            ranked_edges: vec![],
            edge_runs: vec![bipartite_run(leaves, spines)],
            weights: vec![],
            weight_runs: vec![],
            ports: vec![],
            units: vec![],
            children: vec![Placement {
                term: 1,
                cells: u64::from(leaves),
                runs: vec![run(0, u64::from(leaves), &[(0, 1)])],
            }],
        },
        leaf(),
    ]
}

#[test]
fn a_stated_clos_equals_the_row_path_and_is_not_a_fallback() {
    for (leaves, spines) in [(3, 2), (5, 1), (4, 4)] {
        let terms = stated_clos(leaves, spines);
        let mut engine = Engine::default();
        let a = engine.summarize(&terms, 0, &[]);
        let b = Engine::over_rows().summarize(&terms, 0, &[]);
        assert_eq!(a, b, "{leaves}x{spines}");
        assert_eq!(engine.row_fallbacks, 0, "{leaves}x{spines} read as stated");
    }
}

#[test]
fn a_million_leaf_clos_enters_as_many_segments_as_ten() {
    let mut seen = Vec::new();
    for leaves in [10u32, 1_000_000] {
        let mut engine = Engine::default();
        let s = engine.summarize(&stated_clos(leaves, 4), 0, &[]);
        let want: Counts = [((0u8, 0u32), 2 * u128::from(leaves))]
            .into_iter()
            .collect();
        assert_eq!(
            s.closed_by_counts,
            BTreeMap::from([(want, 1u128)]),
            "leaves {leaves}"
        );
        assert_eq!(engine.walked, 0);
        assert_eq!(engine.row_fallbacks, 0);
        seen.push(engine.segments);
    }
    assert_eq!(seen[0], seen[1]);
}

#[test]
fn what_the_run_path_does_not_cover_is_counted_as_a_fallback() {
    // Edges joining `i` and `i + 2` are no shape the run path reads: composed over rows, counted.
    let mut terms = stated_line(6, false);
    terms[0].edge_runs[0].count = 4;
    terms[0].edge_runs[0].b_base = 2;
    let mut engine = Engine::default();
    engine.summarize(&terms, 0, &[]);
    assert_eq!(engine.row_fallbacks, 1);
}

#[test]
fn every_failure_on_the_terms_own_rows_equals_the_row_path_without_a_fallback() {
    let fixtures = [
        ("line", stated_line(6, false)),
        ("ring", stated_line(6, true)),
        ("spine", stated_line_on_a_spine(5)),
        ("clos 3x2", stated_clos(3, 2)),
        ("clos 5x1", stated_clos(5, 1)),
    ];
    for (name, terms) in fixtures {
        let g = &terms[0];
        let mut targets: Vec<Target> = (0..g.vertices).map(Target::Vertex).collect();
        targets.extend(g.all_edges().iter().map(|e| Target::Edge(e.2)));
        let mut cases: Vec<Vec<Target>> = targets.iter().map(|t| vec![*t]).collect();
        // Every pair of two failures, too: a run minus two elements.
        for (i, a) in targets.iter().enumerate() {
            for b in &targets[i + 1..] {
                cases.push(vec![*a, *b]);
            }
        }
        for case in cases {
            let failed: Vec<Addr> = case
                .iter()
                .map(|t| Addr {
                    path: vec![],
                    target: *t,
                })
                .collect();
            let mut engine = Engine::default();
            let a = engine.summarize(&terms, 0, &failed);
            let b = Engine::over_rows().summarize(&terms, 0, &failed);
            assert_eq!(a, b, "{name}: failing {case:?}");
            assert_eq!(engine.row_fallbacks, 0, "{name}: {case:?} read as stated");
        }
    }
}

#[test]
fn a_placement_run_is_classified_by_the_rows_that_join_it() {
    use fabric_engine::term_graph::connectivity::{classify_run, RunShape};
    // The chain's cells are joined to their neighbours.
    match classify_run(&stated_line(6, false)[0], 0, 0) {
        RunShape::Chain {
            run,
            wires,
            stride,
            p,
            q,
        } => {
            assert_eq!((stride, p, q), (1, 0, 0));
            assert_eq!((run.a_step, run.b_step, run.count), (1, 1, 5));
            assert_eq!(wires.len(), 1);
        }
        other => panic!("{other:?}"),
    }
    // Leaf cells of a complete bipartite.
    assert!(matches!(
        classify_run(&stated_clos(3, 2)[0], 0, 0),
        RunShape::Bipartite { .. }
    ));
    // Cells on one shared vertex meet only through it.
    assert!(matches!(
        classify_run(&two_switches()[0], 0, 1),
        RunShape::Star { .. }
    ));
    // A vertex per cell and no edge run: stepping.
    let mut terms = stated_line(4, false);
    terms[0].edge_runs.clear();
    assert!(matches!(
        classify_run(&terms[0], 0, 0),
        RunShape::Stepping { .. }
    ));
    // Ports that step by different strides share no lattice: none of them.
    let mut terms = stated_line(4, false);
    terms[0].children[0].runs[0].wires = vec![
        Some(Wire { base: 0, step: 1 }),
        Some(Wire { base: 1, step: 2 }),
    ];
    assert!(matches!(
        classify_run(&terms[0], 0, 0),
        RunShape::Other { .. }
    ));
}

/// The way the reader builds a stored line of `n` cells: each link end its own vertex, cell `i`
/// on vertices `2i` (pin 0) and `2i + 1` (pin 1), link `i` joining `2i + 1` and `2i + 2`.
fn reader_line(n: u32) -> Vec<LocalGraph> {
    let cell = LocalGraph {
        vertices: 2,
        edges: vec![(0, 1, 0)],
        ranked_edges: vec![],
        edge_runs: vec![],
        weights: vec![(0, 2, 0, 1)],
        weight_runs: vec![],
        ports: vec![0, 1],
        units: vec![],
        children: vec![],
    };
    let parent = LocalGraph {
        vertices: 2 * n,
        edges: vec![],
        ranked_edges: vec![],
        edge_runs: vec![EdgeRun {
            count: u64::from(n - 1),
            outer: 1,
            a_base: 1,
            a_step: 2,
            a_outer: 0,
            b_base: 2,
            b_step: 2,
            b_outer: 0,
            id_base: 0,
            id_step: 1,
            id_outer: 0,
            unit: None,
        }],
        weights: vec![],
        weight_runs: vec![],
        ports: vec![],
        units: vec![],
        children: vec![Placement {
            term: 1,
            cells: u64::from(n),
            runs: vec![run(0, u64::from(n), &[(0, 2), (1, 2)])],
        }],
    };
    vec![parent, cell]
}

#[test]
fn the_readers_stride_two_line_is_a_chain() {
    use fabric_engine::term_graph::connectivity::{classify_run, RunShape};
    match classify_run(&reader_line(8)[0], 0, 0) {
        RunShape::Chain {
            stride, p, q, run, ..
        } => {
            // cell i port 1 (vertex 2i + 1) - edge - cell i + 1 port 0 (vertex 2i + 2).
            assert_eq!((stride, p, q), (2, 1, 0));
            assert_eq!((run.a_base, run.b_base, run.count), (1, 2, 7));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_multi_dimensional_weight_run_is_the_product_of_its_ranges() {
    use fabric_engine::term_graph::connectivity::WeightRun;
    // Rows x racks x servers: member (i, j, k) at 100*i + 10*j + k, i < 2, j < 3, k < 4.
    let g = LocalGraph {
        vertices: 200,
        weight_runs: vec![WeightRun {
            base: 0,
            step: 1,
            count: 4,
            kind: 0,
            domain: 7,
            each: 1,
            outer: vec![(3, 10), (2, 100)],
        }],
        ..LocalGraph::default()
    };
    let mut at: Vec<u32> = g.all_weights().iter().map(|w| w.0).collect();
    at.sort_unstable();
    let mut want: Vec<u32> = Vec::new();
    for i in 0..2u32 {
        for j in 0..3u32 {
            for k in 0..4u32 {
                want.push(100 * i + 10 * j + k);
            }
        }
    }
    want.sort_unstable();
    assert_eq!(at, want);
}

// ---------------------------------------------------------------------------------------------
// The periodic lattice: the reader's stride-2 form.

/// The reader's line with a switch weight per cell stated as a stride-2 run, and every cell's
/// first pin also on a shared spine vertex `2 n` (a persistent vertex).
fn reader_line_on_a_spine(n: u32) -> Vec<LocalGraph> {
    use fabric_engine::term_graph::connectivity::WeightRun;
    let mut terms = reader_line(n);
    terms[0].vertices = 2 * n + 2;
    terms[0].weight_runs = vec![WeightRun {
        base: 0,
        step: 2,
        count: u64::from(n),
        kind: 3,
        domain: 0,
        each: 1,
        outer: vec![],
    }];
    terms[1].ports = vec![0, 1, 0];
    terms[0].children[0].runs = vec![run(
        0,
        u64::from(n),
        &[(0, 2), (1, 2), (i64::from(2 * n), 0)],
    )];
    terms
}

#[test]
fn the_lattice_equals_the_row_path_on_the_readers_form() {
    for n in [2u32, 3, 4, 5, 8] {
        for (name, terms) in [
            ("line", reader_line(n)),
            ("line on a spine", reader_line_on_a_spine(n)),
        ] {
            let g = &terms[0];
            let mut cases: Vec<Vec<Addr>> = vec![vec![]];
            for v in 0..g.vertices {
                cases.push(vec![Addr {
                    path: vec![],
                    target: Target::Vertex(v),
                }]);
            }
            for e in 0..(n - 1) {
                cases.push(vec![Addr {
                    path: vec![],
                    target: Target::Edge(e),
                }]);
            }
            for c in 0..u64::from(n) {
                cases.push(vec![Addr {
                    path: vec![(0, c)],
                    target: Target::Edge(0),
                }]);
            }
            // A few pairs: an own vertex with a cell failure, two cell failures.
            cases.push(vec![
                Addr {
                    path: vec![],
                    target: Target::Vertex(1),
                },
                Addr {
                    path: vec![(0, u64::from(n) - 1)],
                    target: Target::Edge(0),
                },
            ]);
            cases.push(vec![
                Addr {
                    path: vec![(0, 0)],
                    target: Target::Edge(0),
                },
                Addr {
                    path: vec![(0, u64::from(n) - 1)],
                    target: Target::Edge(0),
                },
            ]);
            for failed in cases {
                let mut engine = Engine::default();
                let a = engine.summarize(&terms, 0, &failed);
                let b = Engine::over_rows().summarize(&terms, 0, &failed);
                assert_eq!(a, b, "{name} n={n}: failing {failed:?}");
                assert_eq!(
                    engine.row_fallbacks, 0,
                    "{name} n={n}: {failed:?} read as stated"
                );
            }
        }
    }
}

#[test]
fn a_million_cell_reader_line_enters_as_many_phases_as_ten() {
    let mut seen = Vec::new();
    for n in [10u32, 1_000_000] {
        let mut engine = Engine::default();
        let s = engine.summarize(&reader_line(n), 0, &[]);
        let want: Counts = [((2u8, 0u32), u128::from(n))].into_iter().collect();
        assert_eq!(s.closed_by_counts, BTreeMap::from([(want, 1u128)]), "n={n}");
        assert_eq!(engine.walked, 0);
        assert_eq!(engine.row_fallbacks, 0);
        seen.push(engine.segments);
    }
    assert_eq!(seen[0], seen[1], "ten and a million cells: the same phases");
}
