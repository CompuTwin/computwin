//! RT-ARCH-1018: the joint summary (planes as layers, endpoint groups keyed by the tuple of
//! components) against brute force on the expanded fixture: every endpoint pair is checked in
//! every layer by plain union-find, for no failure and for every single edge and vertex failure.
use fabric_engine::term_graph::connectivity::{Addr, Placement, Target, Wire, WireRun};
use fabric_engine::term_graph::connectivity_joint::{
    JEdge, JTerm, JointEngine, Member, PairsByLayers, FAILED, NO_DEVICE, SOURCE,
};
use std::collections::BTreeMap;

const LAYERS: usize = 2;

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

/// Vertices 0 and 1 attach to plane A and plane B; endpoints 2 and 3 are on both.
fn leaf() -> JTerm {
    let e = |a, b, id, layer| JEdge { a, b, id, layer };
    JTerm {
        vertices: 4,
        edges: vec![e(2, 0, 0, 0), e(3, 0, 1, 0), e(2, 1, 2, 1), e(3, 1, 3, 1)],
        endpoints: vec![Member::endpoint(2, 1), Member::endpoint(3, 1)],
        ports: vec![0, 1],
        children: vec![],
    }
}

fn parent(vertices: u32, edges: Vec<JEdge>, runs: Vec<WireRun>, cells: u64) -> Vec<JTerm> {
    vec![
        JTerm {
            vertices,
            edges,
            endpoints: vec![],
            ports: vec![],
            children: vec![Placement {
                term: 1,
                cells,
                runs,
            }],
        },
        leaf(),
    ]
}

/// One spine per plane, every cell on both.
fn shared_spines(n: u64) -> Vec<JTerm> {
    parent(2, vec![], vec![run(0, n, &[(0, 0), (1, 0)])], n)
}

/// Plane A has two disconnected spines (cell 0 on the first, the rest on the second); plane B one.
fn split_plane(n: u64) -> Vec<JTerm> {
    parent(
        3,
        vec![],
        vec![
            run(0, 1, &[(0, 0), (2, 0)]),
            run(1, n - 1, &[(1, 0), (2, 0)]),
        ],
        n,
    )
}

/// Plane A is a line of leaf vertices (cell i on vertex i); plane B has one spine.
fn line_and_spine(n: u32) -> Vec<JTerm> {
    let edges = (0..n - 1)
        .map(|i| JEdge {
            a: i,
            b: i + 1,
            id: i,
            layer: 0,
        })
        .collect();
    parent(
        n + 1,
        edges,
        vec![run(0, u64::from(n), &[(0, 1), (i64::from(n), 0)])],
        u64::from(n),
    )
}

/// A ring in plane A; plane B one spine.
fn ring_and_spine(n: u32) -> Vec<JTerm> {
    let edges = (0..n)
        .map(|i| JEdge {
            a: i,
            b: (i + 1) % n,
            id: i,
            layer: 0,
        })
        .collect();
    parent(
        n + 1,
        edges,
        vec![run(0, u64::from(n), &[(0, 1), (i64::from(n), 0)])],
        u64::from(n),
    )
}

struct Flat {
    vertices: usize,
    edges: Vec<(usize, usize, usize, Option<Addr>)>, // (a, b, layer, address); layer == LAYERS: wire
    endpoints: Vec<usize>,
    sources: Vec<usize>,
    vertex_addr: Vec<Addr>,
}

fn expand(terms: &[JTerm], t: usize, path: &mut Vec<(usize, u64)>, flat: &mut Flat) -> Vec<usize> {
    let g = &terms[t];
    let base = flat.vertices;
    flat.vertices += g.vertices as usize;
    for v in 0..g.vertices {
        flat.vertex_addr.push(Addr {
            path: path.clone(),
            target: Target::Vertex(v),
        });
    }
    for e in &g.edges {
        flat.edges.push((
            base + e.a as usize,
            base + e.b as usize,
            e.layer,
            Some(Addr {
                path: path.clone(),
                target: Target::Edge(e.id),
            }),
        ));
    }
    for m in &g.endpoints {
        if m.flags & SOURCE != 0 {
            flat.sources.push(base + m.vertex as usize);
            continue;
        }
        for _ in 0..m.count {
            flat.endpoints.push(base + m.vertex as usize);
        }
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
                    flat.edges.push((*gv, base + v, LAYERS, None));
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

fn flat_pairs(flat: &Flat, failed: Option<&Addr>) -> PairsByLayers {
    let dead = failed.and_then(|a| match a.target {
        Target::Vertex(_) => flat.vertex_addr.iter().position(|x| x == a),
        Target::Edge(_) | Target::Probe(..) | Target::MarkSubtree(..) => None,
    });
    let mut comps: Vec<Vec<usize>> = Vec::new();
    for layer in 0..LAYERS {
        let mut d: Vec<usize> = (0..flat.vertices).collect();
        for (a, b, l, addr) in &flat.edges {
            if *l != LAYERS && *l != layer {
                continue;
            }
            if addr.is_some() && addr.as_ref() == failed {
                continue;
            }
            if Some(*a) == dead || Some(*b) == dead {
                continue;
            }
            let (ra, rb) = (find(&mut d, *a), find(&mut d, *b));
            d[ra.max(rb)] = ra.min(rb);
        }
        comps.push((0..flat.vertices).map(|v| find(&mut d, v)).collect());
    }
    let live: Vec<usize> = flat
        .endpoints
        .iter()
        .copied()
        .filter(|v| Some(*v) != dead)
        .collect();
    let mut out = PairsByLayers::new();
    for i in 0..live.len() {
        for j in i + 1..live.len() {
            let planes = (0..LAYERS)
                .filter(|&l| comps[l][live[i]] == comps[l][live[j]])
                .count();
            *out.entry(planes as u32).or_default() += 1;
        }
    }
    out
}

fn check(name: &str, terms: &[JTerm]) {
    let mut flat = Flat {
        vertices: 0,
        edges: vec![],
        endpoints: vec![],
        sources: vec![],
        vertex_addr: vec![],
    };
    expand(terms, 0, &mut Vec::new(), &mut flat);
    let mut cases: Vec<Option<Addr>> = vec![None];
    cases.extend(flat.edges.iter().filter_map(|e| e.3.clone()).map(Some));
    cases.extend(flat.vertex_addr.iter().cloned().map(Some));
    let mut engine = JointEngine::default();
    for case in &cases {
        let failed: Vec<Addr> = case.iter().cloned().collect();
        let got = engine
            .summarize(terms, LAYERS, 0, &failed)
            .pairs_by_layers();
        let want = flat_pairs(&flat, case.as_ref());
        // Layers with no pair are absent on both sides.
        assert_eq!(got, want, "{name}: failing {case:?}");
    }
}

#[test]
fn shared_spines_match_flat() {
    check("shared", &shared_spines(3));
}

#[test]
fn a_split_plane_matches_flat() {
    check("split", &split_plane(4));
}

#[test]
fn a_line_in_one_plane_matches_flat() {
    check("line", &line_and_spine(4));
}

#[test]
fn reversed_banked_landings_match_every_flat_failure() {
    let width = 12;
    let mut edges = Vec::new();
    for layer in 0..LAYERS {
        for vertex in 1..width {
            if vertex != [4, 9][layer] {
                edges.push(JEdge {
                    a: vertex - 1,
                    b: vertex,
                    id: vertex,
                    layer,
                });
            }
        }
    }
    let terms = parent(width, edges, vec![run(0, 6, &[(0, 2), (11, -2)])], 6);
    check("stepped bank", &terms);
}

#[test]
fn a_ring_in_one_plane_matches_flat() {
    check("ring", &ring_and_spine(4));
}

#[test]
fn pair_counts_of_a_split_plane_are_closed_forms() {
    // 3 leaf cells (6 endpoints): cell 0 is on its own spine in plane A, cells 1 and 2 share one.
    let want: BTreeMap<u32, u128> = BTreeMap::from([(2, 1 + 6), (1, 2 * 4)]);
    let got = JointEngine::default()
        .summarize(&split_plane(3), LAYERS, 0, &[])
        .pairs_by_layers();
    assert_eq!(got, want);
}

#[test]
fn a_thousand_cells_on_shared_spines_are_one_group() {
    let mut engine = JointEngine::default();
    let s = engine.summarize(&shared_spines(1000), LAYERS, 0, &[]);
    assert_eq!(s.groups.len(), 1);
    let n = 2000u128;
    assert_eq!(s.pairs_by_layers(), BTreeMap::from([(2, n * (n - 1) / 2)]));
}

/// Members that reached a source in layer 0 before and reach none after, by brute force.
fn flat_lost(flat: &Flat, sources: &[usize], failed: Option<&Addr>) -> u128 {
    let dead = failed.and_then(|a| match a.target {
        Target::Vertex(_) => flat.vertex_addr.iter().position(|x| x == a),
        Target::Edge(_) | Target::Probe(..) | Target::MarkSubtree(..) => None,
    });
    let comps = |after: bool| -> Vec<usize> {
        let mut d: Vec<usize> = (0..flat.vertices).collect();
        for (a, b, l, addr) in &flat.edges {
            if *l != LAYERS && *l != 0 {
                continue;
            }
            if after {
                if addr.is_some() && addr.as_ref() == failed {
                    continue;
                }
                if Some(*a) == dead || Some(*b) == dead {
                    continue;
                }
            }
            let (ra, rb) = (find(&mut d, *a), find(&mut d, *b));
            d[ra.max(rb)] = ra.min(rb);
        }
        (0..flat.vertices).map(|v| find(&mut d, v)).collect()
    };
    let (before, after) = (comps(false), comps(true));
    flat.endpoints
        .iter()
        .filter(|&&e| {
            let had = sources.iter().any(|&s| before[s] == before[e]);
            let has = sources.iter().any(|&s| after[s] == after[e]);
            had && !has
        })
        .count() as u128
}

#[test]
fn members_lost_by_every_single_failure_match_flat() {
    // A source on vertex 0 of the plane-A line; each failure of a line edge or vertex loses the
    // endpoints beyond it in plane A.
    for terms in [
        line_and_spine_source(4),
        ring_and_spine_source(4),
        split_plane_source(3),
    ] {
        let mut flat = Flat {
            vertices: 0,
            edges: vec![],
            endpoints: vec![],
            sources: vec![],
            vertex_addr: vec![],
        };
        expand(&terms, 0, &mut Vec::new(), &mut flat);
        let sources: Vec<usize> = flat.sources.clone();
        let mut cases: Vec<Option<Addr>> = vec![None];
        cases.extend(flat.edges.iter().filter_map(|e| e.3.clone()).map(Some));
        cases.extend(flat.vertex_addr.iter().cloned().map(Some));
        let mut engine = JointEngine::default();
        for case in &cases {
            let failed: Vec<Addr> = case.iter().cloned().collect();
            let s = engine.summarize_with_failure(&terms, LAYERS, 0, &failed);
            assert_eq!(
                s.members_lost(0, LAYERS),
                flat_lost(&flat, &sources, case.as_ref()),
                "failing {case:?}"
            );
        }
    }
}

fn line_and_spine_source(n: u32) -> Vec<JTerm> {
    let mut t = line_and_spine(n);
    t[0].endpoints = vec![Member::source(0, 1)];
    t
}

fn ring_and_spine_source(n: u32) -> Vec<JTerm> {
    let mut t = ring_and_spine(n);
    t[0].endpoints = vec![Member::source(0, 1)];
    t
}

fn split_plane_source(n: u64) -> Vec<JTerm> {
    let mut t = split_plane(n);
    t[0].endpoints = vec![Member::source(1, 1)];
    t
}

/// Per endpoint: did it reach a source in layer 0 before and reach none after?
fn flat_lost_each(flat: &Flat, sources: &[usize], failed: Option<&Addr>) -> Vec<bool> {
    let dead = failed.and_then(|a| match a.target {
        Target::Vertex(_) => flat.vertex_addr.iter().position(|x| x == a),
        Target::Edge(_) | Target::Probe(..) | Target::MarkSubtree(..) => None,
    });
    let comps = |after: bool| -> Vec<usize> {
        let mut d: Vec<usize> = (0..flat.vertices).collect();
        for (a, b, l, addr) in &flat.edges {
            if *l != LAYERS && *l != 0 {
                continue;
            }
            if after {
                if addr.is_some() && addr.as_ref() == failed {
                    continue;
                }
                if Some(*a) == dead || Some(*b) == dead {
                    continue;
                }
            }
            let (ra, rb) = (find(&mut d, *a), find(&mut d, *b));
            d[ra.max(rb)] = ra.min(rb);
        }
        (0..flat.vertices).map(|v| find(&mut d, v)).collect()
    };
    let (before, after) = (comps(false), comps(true));
    flat.endpoints
        .iter()
        .map(|&e| {
            sources.iter().any(|&s| before[s] == before[e])
                && !sources.iter().any(|&s| after[s] == after[e])
        })
        .collect()
}

/// The leaf's two endpoints are one device (id 0).
fn two_member_devices(mut terms: Vec<JTerm>) -> Vec<JTerm> {
    for m in &mut terms[1].endpoints {
        m.device = 0;
    }
    terms
}

#[test]
fn device_classes_by_every_single_failure_match_flat() {
    for terms in [
        two_member_devices(line_and_spine_source(4)),
        two_member_devices(ring_and_spine_source(4)),
        two_member_devices(split_plane_source(3)),
    ] {
        let mut flat = Flat {
            vertices: 0,
            edges: vec![],
            endpoints: vec![],
            sources: vec![],
            vertex_addr: vec![],
        };
        expand(&terms, 0, &mut Vec::new(), &mut flat);
        let mut cases: Vec<Option<Addr>> = vec![None];
        cases.extend(flat.edges.iter().filter_map(|e| e.3.clone()).map(Some));
        cases.extend(flat.vertex_addr.iter().cloned().map(Some));
        let mut engine = JointEngine::default();
        for case in &cases {
            let failed: Vec<Addr> = case.iter().cloned().collect();
            let s = engine.summarize_with_failure(&terms, LAYERS, 0, &failed);
            // (all lost, some lost) device counts from the engine.
            let (mut all, mut some, mut devices) = (0u128, 0u128, 0u128);
            for d in &s.devices {
                let lost = d
                    .members
                    .iter()
                    .filter(|(tuple, _, _)| s.member_lost(tuple, 0, LAYERS))
                    .count();
                devices += d.copies;
                if lost == d.members.len() {
                    all += d.copies;
                } else if lost > 0 {
                    some += d.copies;
                }
            }
            // The same from the flat expansion: device k holds endpoints 2k and 2k + 1.
            let each = flat_lost_each(&flat, &flat.sources, case.as_ref());
            let (mut fall, mut fsome) = (0u128, 0u128);
            for pair in each.chunks(2) {
                match pair.iter().filter(|b| **b).count() {
                    2 => fall += 1,
                    1 => fsome += 1,
                    _ => {}
                }
            }
            assert_eq!(
                devices,
                (each.len() / 2) as u128,
                "devices, failing {case:?}"
            );
            assert_eq!((all, some), (fall, fsome), "failing {case:?}");
        }
    }
}

#[test]
fn a_thousand_devices_are_one_entry_with_a_depth_first_witness() {
    let mut engine = JointEngine::default();
    let s = engine.summarize(&two_member_devices(shared_spines(1000)), LAYERS, 0, &[]);
    assert_eq!(s.devices.len(), 1);
    assert_eq!(s.devices[0].copies, 1000);
    assert_eq!(s.devices[0].members.len(), 2);
    // The first instance in depth-first order: placement 0, cell 0, then device 0 in the leaf.
    assert_eq!(s.devices[0].witness, vec![(0, 0)]);
    assert_eq!(s.devices[0].device, 0);
}

#[test]
fn pairs_with_a_failed_member_are_reported_apart() {
    // Three leaf cells on shared spines; endpoint 3 of every leaf is on a failed element.
    let mut terms = shared_spines(3);
    terms[1].endpoints[1].flags = FAILED;
    let s = JointEngine::default().summarize(&terms, LAYERS, 0, &[]);
    let (survivors, with_failed) = s.pairs_by_layers_split();
    assert_eq!(survivors, BTreeMap::from([(2, 3)])); // C(3, 2) among the endpoint-2 members
    assert_eq!(with_failed, BTreeMap::from([(2, 12)])); // 15 pairs in all, 3 between survivors
    assert_eq!(s.pairs_by_layers(), BTreeMap::from([(2, 15)]));
    let _ = (NO_DEVICE, SOURCE);
}

/// Pairs by (layers connecting them before, layers connecting them after), by brute force; an
/// endpoint on a failed vertex stays an endpoint and is isolated after.
fn flat_change(flat: &Flat, failed: &[Addr]) -> BTreeMap<(u32, u32), u128> {
    let dead: Vec<_> = flat
        .vertex_addr
        .iter()
        .map(|vertex| failed.contains(vertex))
        .collect();
    let comps = |after: bool| -> Vec<Vec<usize>> {
        (0..LAYERS)
            .map(|layer| {
                let mut d: Vec<usize> = (0..flat.vertices).collect();
                for (a, b, l, addr) in &flat.edges {
                    if *l != LAYERS && *l != layer {
                        continue;
                    }
                    if after {
                        if addr
                            .as_ref()
                            .is_some_and(|address| failed.contains(address))
                        {
                            continue;
                        }
                        if dead[*a] || dead[*b] {
                            continue;
                        }
                    }
                    let (ra, rb) = (find(&mut d, *a), find(&mut d, *b));
                    d[ra.max(rb)] = ra.min(rb);
                }
                (0..flat.vertices).map(|v| find(&mut d, v)).collect()
            })
            .collect()
    };
    let (before, after) = (comps(false), comps(true));
    let mut out = BTreeMap::new();
    for i in 0..flat.endpoints.len() {
        for j in i + 1..flat.endpoints.len() {
            let (a, b) = (flat.endpoints[i], flat.endpoints[j]);
            let was = (0..LAYERS)
                .filter(|&l| before[l][a] == before[l][b])
                .count() as u32;
            let now = (0..LAYERS).filter(|&l| after[l][a] == after[l][b]).count() as u32;
            *out.entry((was, now)).or_default() += 1u128;
        }
    }
    out
}

#[test]
fn pairs_by_change_match_flat_on_every_single_failure() {
    for (name, terms) in [
        ("shared", shared_spines(3)),
        ("split", split_plane(3)),
        ("line", line_and_spine(3)),
        ("ring", ring_and_spine(3)),
    ] {
        let mut flat = Flat {
            vertices: 0,
            edges: vec![],
            endpoints: vec![],
            sources: vec![],
            vertex_addr: vec![],
        };
        expand(&terms, 0, &mut Vec::new(), &mut flat);
        let mut cases: Vec<Option<Addr>> = vec![None];
        cases.extend(flat.edges.iter().filter_map(|e| e.3.clone()).map(Some));
        cases.extend(flat.vertex_addr.iter().cloned().map(Some));
        let mut engine = JointEngine::default();
        for case in &cases {
            let failed: Vec<Addr> = case.iter().cloned().collect();
            let got = engine
                .summarize_with_failure(&terms, LAYERS, 0, &failed)
                .pairs_by_change(LAYERS);
            assert_eq!(got, flat_change(&flat, &failed), "{name}: failing {case:?}");
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The contract fold against the flat plane-resilience analysis.

use fabric_engine::build::isolation::judge;
use fabric_engine::verilog_plane_resilience::{analyze, End, Failing, Link, Net, Params};

/// The flat network of an expanded fixture: wire edges contract vertices into switches, layer
/// edges are links of their plane, an endpoint is never a switch.
fn net_of(flat: &Flat) -> (Net, Vec<Option<u32>>) {
    let mut d: Vec<usize> = (0..flat.vertices).collect();
    for (a, b, l, _) in &flat.edges {
        if *l == LAYERS {
            let (ra, rb) = (find(&mut d, *a), find(&mut d, *b));
            d[ra.max(rb)] = ra.min(rb);
        }
    }
    let mut endpoint_of: BTreeMap<usize, u32> = BTreeMap::new();
    for (i, v) in flat.endpoints.iter().enumerate() {
        endpoint_of.insert(*v, i as u32);
    }
    let mut switch_of_root: BTreeMap<usize, u32> = BTreeMap::new();
    let mut switch_of: Vec<Option<u32>> = vec![None; flat.vertices];
    for v in 0..flat.vertices {
        if endpoint_of.contains_key(&v) {
            continue;
        }
        let root = find(&mut d, v);
        let next = switch_of_root.len() as u32;
        let id = *switch_of_root.entry(root).or_insert(next);
        switch_of[v] = Some(id);
    }
    let end = |v: usize| match endpoint_of.get(&v) {
        Some(e) => End::Endpoint(*e),
        None => End::Switch(switch_of[v].expect("a switch")),
    };
    let mut planes: Vec<Vec<Link>> = vec![Vec::new(); LAYERS];
    for (i, (a, b, l, _)) in flat.edges.iter().enumerate() {
        if *l < LAYERS {
            planes[*l].push(Link {
                a: end(*a),
                b: end(*b),
                elements: vec![i as u32],
            });
        }
    }
    let net = Net {
        switches: switch_of_root.len(),
        endpoints: flat.endpoints.len(),
        elements: flat.edges.len(),
        judged: vec![true; flat.endpoints.len()],
        planes,
    };
    (net, switch_of)
}

#[test]
fn the_contract_fold_equals_the_flat_resilience_analysis() {
    for (name, terms) in [
        ("shared", shared_spines(3)),
        ("split", split_plane(3)),
        ("line", line_and_spine(3)),
        ("ring", ring_and_spine(3)),
    ] {
        let mut flat = Flat {
            vertices: 0,
            edges: vec![],
            endpoints: vec![],
            sources: vec![],
            vertex_addr: vec![],
        };
        expand(&terms, 0, &mut Vec::new(), &mut flat);
        let (net, switch_of) = net_of(&flat);
        for min_planes in [1u32, 2] {
            let flat_result = analyze(
                &net,
                Params {
                    min_planes,
                    force_recompute: false,
                    broken_bridge_count: false,
                },
            );
            // The failing sets of every element: each plane link, each switch.
            let mut failing: Vec<(Failing, Vec<Addr>)> = Vec::new();
            for (i, e) in flat.edges.iter().enumerate() {
                if e.2 < LAYERS {
                    failing.push((
                        Failing::Element(i as u32),
                        vec![e.3.clone().expect("address")],
                    ));
                }
            }
            for s in 0..net.switches as u32 {
                let vs: Vec<Addr> = (0..flat.vertices)
                    .filter(|v| switch_of[*v] == Some(s))
                    .map(|v| flat.vertex_addr[v].clone())
                    .collect();
                failing.push((Failing::Switch(s), vs));
            }
            let sets: Vec<Vec<Addr>> = failing.iter().map(|(_, a)| a.clone()).collect();
            let mine = judge(&terms, LAYERS, 0, min_planes, &sets);
            let who = format!("{name} k={min_planes}");
            assert_eq!(mine.pairs, u128::from(flat_result.pairs), "{who}: pairs");
            assert_eq!(
                (mine.min_connected, mine.max_connected),
                (flat_result.min_connected, flat_result.max_connected),
                "{who}: connected range"
            );
            let below: BTreeMap<u32, u128> = flat_result
                .below_min
                .iter()
                .map(|g| (g.connected, u128::from(g.pairs)))
                .collect();
            assert_eq!(mine.below_min, below, "{who}: below the minimum");
            for ((which, _), cut) in failing.iter().zip(&mine.cuts) {
                let theirs = flat_result.cuts.iter().find(|c| c.failing == *which);
                let (affected, by_lost, below, max_lost) = match theirs {
                    Some(c) => (
                        u128::from(c.pairs_affected),
                        c.pairs_by_lost
                            .iter()
                            .map(|(k, v)| (*k, u128::from(*v)))
                            .collect::<BTreeMap<_, _>>(),
                        u128::from(c.pairs_below_min),
                        c.max_lost,
                    ),
                    None => (0, BTreeMap::new(), 0, 0),
                };
                assert_eq!(cut.pairs_affected, affected, "{who}: {which:?} affected");
                assert_eq!(cut.pairs_by_lost, by_lost, "{who}: {which:?} by lost");
                assert_eq!(cut.pairs_below_min, below, "{who}: {which:?} below min");
                assert_eq!(cut.max_lost, max_lost, "{who}: {which:?} max lost");
            }
        }
    }
}

#[test]
fn two_physical_failures_use_the_union_of_their_placed_addresses() {
    for (name, terms) in [
        ("shared", shared_spines(3)),
        ("split", split_plane(3)),
        ("line", line_and_spine(3)),
        ("ring", ring_and_spine(3)),
    ] {
        let mut flat = Flat {
            vertices: 0,
            edges: vec![],
            endpoints: vec![],
            sources: vec![],
            vertex_addr: vec![],
        };
        expand(&terms, 0, &mut Vec::new(), &mut flat);
        let (net, switch_of) = net_of(&flat);
        let mut elements: Vec<Vec<Addr>> = flat
            .edges
            .iter()
            .filter_map(|edge| edge.3.clone().map(|at| vec![at]))
            .collect();
        // A physical switch failure also disables the wired child port
        // vertices. Its address set may cross several placed terms.
        for switch in 0..net.switches as u32 {
            let addresses = switch_of
                .iter()
                .zip(&flat.vertex_addr)
                .filter_map(|(&owner, at)| (owner == Some(switch)).then(|| at.clone()))
                .collect();
            elements.push(addresses);
        }
        let mut failures = Vec::new();
        for (first, left) in elements.iter().enumerate() {
            for right in &elements[first..] {
                failures.push(left.iter().chain(right).cloned().collect::<Vec<_>>());
            }
        }
        let changes: Vec<_> = failures
            .iter()
            .map(|failed| flat_change(&flat, failed))
            .collect();
        for min in [1, 2] {
            let actual = judge(&terms, LAYERS, 0, min, &failures);
            assert_eq!(actual.cuts.len(), failures.len());
            for ((failed, observed), expected) in failures.iter().zip(actual.cuts).zip(&changes) {
                let mut lost = BTreeMap::new();
                let mut below = 0;
                for (&(before, after), &pairs) in expected {
                    if before > after {
                        *lost.entry(before - after).or_default() += pairs;
                    }
                    if before >= min && after < min {
                        below += pairs;
                    }
                }
                let context = format!("{name} minimum {min}, failed {failed:?}");
                assert_eq!(&observed.failing, failed, "{context}");
                assert_eq!(observed.pairs_affected, lost.values().sum(), "{context}");
                assert_eq!(observed.pairs_below_min, below, "{context}");
                assert_eq!(
                    observed.max_lost,
                    lost.keys().next_back().copied().unwrap_or(0),
                    "{context}"
                );
                assert_eq!(observed.pairs_by_lost, lost, "{context}");
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// A family of alike elements, one per cell of a run, judged from samples.

use fabric_engine::build::isolation::{judge_family, FamilyTotals};

fn explicit_total(
    terms: &[JTerm],
    min_planes: u32,
    cells: std::ops::Range<u64>,
    failing: &dyn Fn(u64) -> Vec<Addr>,
) -> FamilyTotals {
    let mut total = FamilyTotals::default();
    for k in cells {
        let cut = judge(terms, LAYERS, 0, min_planes, &[failing(k)])
            .cuts
            .remove(0);
        total.cells += 1;
        total.pairs_affected += cut.pairs_affected;
        for (l, p) in &cut.pairs_by_lost {
            *total.pairs_by_lost.entry(*l).or_default() += p;
        }
        total.pairs_below_min += cut.pairs_below_min;
        total.max_lost = total.max_lost.max(cut.max_lost);
    }
    total
}

#[test]
fn a_family_of_alike_elements_is_summed_from_samples_and_equals_the_cell_by_cell_total() {
    for n in 2u32..=40 {
        let fixtures: Vec<(&str, Vec<JTerm>)> = vec![
            ("shared", shared_spines(u64::from(n))),
            ("split", split_plane(u64::from(n.max(2)))),
            ("line", line_and_spine(n.max(2))),
            ("ring", ring_and_spine(n.max(3))),
        ];
        for (name, terms) in fixtures {
            let cells = u64::from(match name {
                "ring" => n.max(3),
                "line" | "split" => n.max(2),
                _ => n,
            });
            // The families: an edge, a vertex, both vertices of a leaf, a parent edge and a
            // parent vertex (for the line and the ring), each one per cell.
            let families: Vec<(String, Box<dyn Fn(u64) -> Vec<Addr>>)> = vec![
                (
                    "leaf edge 0".into(),
                    Box::new(|k| {
                        vec![Addr {
                            path: vec![(0, k)],
                            target: Target::Edge(0),
                        }]
                    }),
                ),
                (
                    "leaf vertex 0".into(),
                    Box::new(|k| {
                        vec![Addr {
                            path: vec![(0, k)],
                            target: Target::Vertex(0),
                        }]
                    }),
                ),
                (
                    "leaf vertices 0 and 1".into(),
                    Box::new(|k| {
                        vec![
                            Addr {
                                path: vec![(0, k)],
                                target: Target::Vertex(0),
                            },
                            Addr {
                                path: vec![(0, k)],
                                target: Target::Vertex(1),
                            },
                        ]
                    }),
                ),
                (
                    "parent vertex".into(),
                    Box::new(|k| {
                        vec![Addr {
                            path: vec![],
                            target: Target::Vertex(k as u32),
                        }]
                    }),
                ),
                (
                    "parent edge".into(),
                    Box::new(|k| {
                        vec![Addr {
                            path: vec![],
                            target: Target::Edge(k as u32),
                        }]
                    }),
                ),
            ];
            for (family, failing) in &families {
                // A parent edge exists only in the line and the ring, one per cell (the line has
                // one fewer).
                let range = match (family.as_str(), name) {
                    ("parent edge", "line") => 0..cells - 1,
                    ("parent edge", "ring") => 0..cells,
                    ("parent edge", _) => continue,
                    ("parent vertex", "shared") | ("parent vertex", "split") => continue,
                    _ => 0..cells,
                };
                for min_planes in [1u32, 2] {
                    let want = explicit_total(&terms, min_planes, range.clone(), &**failing);
                    let got = judge_family(
                        &terms,
                        LAYERS,
                        0,
                        min_planes,
                        (range.start, range.end),
                        1,
                        &**failing,
                    )
                    .unwrap_or_else(|e| panic!("{name} n={n} {family}: {e}"));
                    let who = format!("{name} n={n} {family} k={min_planes}");
                    assert_eq!(got.cells, want.cells, "{who}: cells");
                    assert_eq!(got.pairs_affected, want.pairs_affected, "{who}: affected");
                    assert_eq!(got.pairs_by_lost, want.pairs_by_lost, "{who}: by lost");
                    assert_eq!(got.pairs_below_min, want.pairs_below_min, "{who}: below");
                    assert_eq!(got.max_lost, want.max_lost, "{who}: max lost");
                    // Samples per family do not grow with the run: ends plus four.
                    assert!(
                        got.judged <= 6.max(range.end - range.start),
                        "{who}: judged"
                    );
                    if range.end - range.start >= 6 {
                        assert_eq!(got.judged, 6, "{who}: samples independent of n");
                    }
                }
            }
        }
    }
}
