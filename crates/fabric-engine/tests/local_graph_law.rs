//! RT-ARCH-1023: the adapter's `LocalGraph`s, unfolded in this test only, equal the flat graph as
//! sets: every vertex by name, every forwarding edge by its two names, every closed link by its two
//! names and its unit, every weight by name. Fixtures: a line, a ring, cells on two switches and
//! a nested rack row whose link ends lie two cells deep.
use fabric_engine::term_graph::analyze::{cable_bridges, BridgeReport};
use fabric_engine::term_graph::connectivity::{LocalGraph, Wire};
use fabric_engine::term_graph::local_graph::{
    require_domains, require_no_connector_panels, rows_from_graph, rows_from_graph_with_variants,
    BoundarySlot, ChainRow, ChainRun, DomainRow, End, LinkName, LocalGraphs, RunEnd, TermRows,
    VertexRow, KIND_ENDPOINT, KIND_SWITCH,
};
use fabric_engine::term_graph::runs::name_row;
use fabric_engine::term_graph::{TermGraphs, Val};
use std::collections::{BTreeMap, BTreeSet};

fn end(path: &[u32], pin: u32) -> End {
    End {
        path: path.to_vec(),
        pin,
    }
}

/// A two-port switch: ports on pins 0 and 1 and a crossbar.
fn switch(id: i64) -> TermRows {
    TermRows {
        id,
        vertices: vec![
            VertexRow {
                idx: 0,
                pin: Some(0),
                ..VertexRow::default()
            },
            VertexRow {
                idx: 1,
                pin: Some(1),
                ..VertexRow::default()
            },
            VertexRow {
                idx: 2,
                pin: None,
                physical_kind: fabric_engine::term_graph::local_graph::PhysicalKind::Crossbar,
                switching: true,
                class: fabric_engine::term_graph::local_graph::VClass::Switching,
                ..VertexRow::default()
            },
        ],
        forwarding: vec![(0, 2), (1, 2)],
        ..TermRows::default()
    }
}

/// A computer: one port.
fn computer(id: i64) -> TermRows {
    TermRows {
        id,
        vertices: vec![VertexRow {
            idx: 0,
            pin: Some(0),
            ..VertexRow::default()
        }],
        ..TermRows::default()
    }
}

fn chain(link: u64, a: End, b: End) -> ChainRow {
    ChainRow {
        link,
        lane: 0,
        a,
        b,
        ..ChainRow::default()
    }
}

fn line(n: u32) -> (Vec<TermRows>, i64) {
    let root = TermRows {
        id: 0,
        cells: vec![1; n as usize],
        chains: (0..n - 1)
            .map(|i| chain(u64::from(i), end(&[i], 1), end(&[i + 1], 0)))
            .collect(),
        domains: vec![DomainRow::run(
            end(&[0], 0),
            n - 1,
            0,
            KIND_ENDPOINT,
            1,
            String::new(),
        )],
        ..TermRows::default()
    };
    (vec![root, switch(1)], 0)
}

fn ring(n: u32) -> (Vec<TermRows>, i64) {
    let (mut rows, root) = line(n);
    rows[0]
        .chains
        .push(chain(u64::from(n), end(&[n - 1], 1), end(&[0], 0)));
    (rows, root)
}

fn two_switches() -> (Vec<TermRows>, i64) {
    // cells 0, 1: switches; cells 2..=5: computers, the first on switch 0, the rest on switch 1.
    let mut root = TermRows {
        id: 0,
        cells: vec![1, 1, 2, 2, 2, 2],
        ..TermRows::default()
    };
    root.chains.push(chain(0, end(&[0], 1), end(&[1], 1)));
    root.chains.push(chain(1, end(&[2], 0), end(&[0], 0)));
    for c in 3..=5u32 {
        root.chains
            .push(chain(u64::from(c) - 1, end(&[c], 0), end(&[1], 0)));
    }
    root.domains.push(DomainRow::run(
        end(&[2], 0),
        5,
        0,
        KIND_ENDPOINT,
        1,
        String::new(),
    ));
    (vec![root, switch(1), computer(2)], 0)
}

/// Two racks of two switches in a chain; the racks' last and first switches are cabled at the
/// root, so the link ends lie two cells deep.
fn nested() -> (Vec<TermRows>, i64) {
    let rack = TermRows {
        id: 1,
        cells: vec![2, 2],
        chains: vec![chain(0, end(&[0], 1), end(&[1], 0))],
        domains: vec![DomainRow::run(end(&[0], 0), 1, 3, KIND_ENDPOINT, 1, "rdma")],
        cell_names: vec!["sw[0]".into(), "sw[1]".into()],
        link_names: vec![LinkName {
            link: 0,
            name: "cab".into(),
            passive: false,
        }],
        ..TermRows::default()
    };
    let root = TermRows {
        id: 0,
        cells: vec![1, 1],
        chains: vec![chain(7, end(&[0, 1], 1), end(&[1, 0], 0))],
        cell_names: vec!["rack[0]".into(), "rack[1]".into()],
        link_names: vec![LinkName {
            link: 7,
            name: "trunk".into(),
            passive: true,
        }],
        ..TermRows::default()
    };
    (vec![root, rack, switch(2)], 0)
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Sets {
    vertices: BTreeSet<String>,
    forwarding: BTreeSet<(String, String)>,
    links: BTreeSet<(String, String, u64)>,
    weights: BTreeMap<String, Vec<(u8, u32, u64)>>,
}

fn pair(a: String, b: String) -> (String, String) {
    if a <= b {
        (a, b)
    } else {
        (b, a)
    }
}

/// The flat sets straight from the rows: names are the cell indices down to a device and `#pin`
/// (or `#x` for a crossbar).
fn expected(rows: &[TermRows], root: i64) -> Sets {
    let by_id: BTreeMap<i64, &TermRows> = rows.iter().map(|r| (r.id, r)).collect();
    let mut sets = Sets::default();
    let mut stack = vec![(by_id[&root], String::new())];
    while let Some((term, at)) = stack.pop() {
        let name = |path: &[u32], pin: u32| -> String {
            let mut here = term;
            let mut s = at.clone();
            for &c in path {
                s.push_str(&format!("/{c}"));
                here = by_id[&here.cells[c as usize]];
            }
            let _ = here;
            format!("{s}#{pin}")
        };
        for v in &term.vertices {
            let n = |idx: u32| match term.vertices[idx as usize].pin {
                Some(p) => format!("{at}#{p}"),
                None => format!("{at}#x"),
            };
            sets.vertices.insert(n(v.idx));
            if v.switching {
                sets.weights
                    .entry(n(v.idx))
                    .or_default()
                    .push((KIND_SWITCH, 0, 1));
            }
        }
        for &(a, b) in &term.forwarding {
            let n = |idx: u32| match term.vertices[idx as usize].pin {
                Some(p) => format!("{at}#{p}"),
                None => format!("{at}#x"),
            };
            sets.forwarding.insert((n(a), n(b)));
        }
        for c in &term.chains {
            let (a, b) = pair(name(&c.a.path, c.a.pin), name(&c.b.path, c.b.pin));
            sets.links.insert((a, b, c.link));
        }
        for d in &term.domains {
            // The members of a row: the product of a cell range per level and the pin range.
            let mut paths: Vec<Vec<u32>> = vec![Vec::new()];
            for (&first, &last) in d.first.iter().zip(&d.last) {
                paths = paths
                    .into_iter()
                    .flat_map(|p| {
                        (first..=last).map(move |c| {
                            let mut q = p.clone();
                            q.push(c);
                            q
                        })
                    })
                    .collect();
            }
            for path in paths {
                for pin in d.pin..=d.pin_last {
                    sets.weights
                        .entry(name(&path, pin))
                        .or_default()
                        .push((d.kind, d.domain, d.weight));
                }
            }
        }
        for (i, child) in term.cells.iter().enumerate() {
            stack.push((by_id[child], format!("{at}/{i}")));
        }
    }
    for w in sets.weights.values_mut() {
        w.sort_unstable();
    }
    sets
}

struct Unfolder<'a> {
    graphs: &'a LocalGraphs,
    /// Union-find over global vertices: the wires.
    uf: Vec<usize>,
    /// Global vertex -> its name when it is a real vertex.
    name: Vec<Option<String>>,
    /// (a, b, unit, term path name) of every chain edge and forwarding edge.
    chain_edges: Vec<(usize, usize, u64)>,
    forwarding: Vec<(usize, usize)>,
    weights: Vec<(usize, u8, u32, u64)>,
}

impl Unfolder<'_> {
    fn find(&mut self, mut x: usize) -> usize {
        while self.uf[x] != x {
            self.uf[x] = self.uf[self.uf[x]];
            x = self.uf[x];
        }
        x
    }

    /// Unfold term `t` at `at`; returns the global vertex of each port.
    fn unfold(&mut self, t: usize, at: &str, cell_names: &[String]) -> Vec<usize> {
        let g: &LocalGraph = &self.graphs.terms[t];
        let info = &self.graphs.info[t];
        let base = self.uf.len();
        for v in 0..g.vertices as usize {
            self.uf.push(base + v);
            self.name.push(if self.graphs.is_proxy(t, v as u32) {
                None
            } else {
                Some(match info[v].pin {
                    Some(p) => format!("{at}#{p}"),
                    None => format!("{at}#x"),
                })
            });
        }
        for (a, b, id) in g.all_edges() {
            let (a, b) = (base + a as usize, base + b as usize);
            match self.graphs.unit_of(t, id) {
                Some(unit) => self.chain_edges.push((a, b, unit)),
                None => self.forwarding.push((a, b)),
            }
        }
        for (v, kind, domain, count) in g.all_weights() {
            self.weights.push((base + v as usize, kind, domain, count));
        }
        for (p, placement) in g.children.iter().enumerate() {
            for run in &placement.runs {
                for cell in run.start..run.start + run.len {
                    // The cell index in this term of the k-th cell of this placement.
                    let cell_index = self.graphs.cell_at[t]
                        .iter()
                        .position(|&(pp, k)| pp == p && k == cell)
                        .unwrap();
                    let child_at = format!("{at}/{cell_index}");
                    let ports = self.unfold(placement.term, &child_at, cell_names);
                    for (i, gv) in ports.iter().enumerate() {
                        let Some(Wire { base: wb, step }) = run.wires[i] else {
                            continue;
                        };
                        let v = base + (wb + step * (cell - run.start) as i64) as usize;
                        let (ra, rb) = (self.find(*gv), self.find(v));
                        self.uf[ra.max(rb)] = ra.min(rb);
                    }
                }
            }
        }
        g.ports.iter().map(|&v| base + v as usize).collect()
    }
}

fn unfolded(graphs: &LocalGraphs) -> Sets {
    let mut u = Unfolder {
        graphs,
        uf: vec![],
        name: vec![],
        chain_edges: vec![],
        forwarding: vec![],
        weights: vec![],
    };
    u.unfold(graphs.root, "", &[]);
    // Every class holds exactly one real vertex: name it.
    let mut class_name: BTreeMap<usize, String> = BTreeMap::new();
    for v in 0..u.uf.len() {
        if let Some(n) = u.name[v].clone() {
            let r = u.find(v);
            assert!(
                class_name.insert(r, n.clone()).is_none(),
                "two real vertices in one class at {n}"
            );
        }
    }
    let mut sets = Sets::default();
    sets.vertices = class_name.values().cloned().collect();
    let mut named = |u: &mut Unfolder, v: usize| -> String {
        let r = u.find(v);
        class_name
            .get(&r)
            .cloned()
            .unwrap_or_else(|| panic!("a vertex joins no device"))
    };
    for (a, b) in std::mem::take(&mut u.forwarding) {
        let (a, b) = (named(&mut u, a), named(&mut u, b));
        sets.forwarding.insert((a, b));
    }
    for (a, b, unit) in std::mem::take(&mut u.chain_edges) {
        let (a, b) = pair(named(&mut u, a), named(&mut u, b));
        sets.links.insert((a, b, unit));
    }
    for (v, kind, domain, count) in std::mem::take(&mut u.weights) {
        let n = named(&mut u, v);
        sets.weights
            .entry(n)
            .or_default()
            .push((kind, domain, count));
    }
    for w in sets.weights.values_mut() {
        w.sort_unstable();
    }
    sets
}

/// Enumerate the stored forward wires and check their inverse at every local
/// vertex, including the unconnected positions inside sparse proxy boxes.
fn check_wired_children(graphs: &LocalGraphs) {
    for (term, local) in graphs.terms.iter().enumerate() {
        let mut children = vec![None; local.vertices as usize];
        for (placement, child) in local.children.iter().enumerate() {
            let ports = &graphs.terms[child.term].ports;
            for run in &child.runs {
                for offset in 0..run.len {
                    for (&port, &wire) in ports.iter().zip(&run.wires) {
                        if let Some(wire) = wire {
                            let parent = (wire.base + wire.step * offset as i64) as usize;
                            let expected = (placement, run.start + offset, port);
                            assert!(children[parent].replace(expected).is_none());
                        }
                    }
                }
            }
        }
        for (vertex, expected) in children.into_iter().enumerate() {
            assert_eq!(graphs.wired_child(term, vertex as u32), expected);
        }
    }
}

fn check(name: &str, (rows, root): (Vec<TermRows>, i64)) {
    let graphs = LocalGraphs::from_rows(&rows, root).unwrap();
    assert_eq!(unfolded(&graphs), expected(&rows, root), "{name}");
    check_wired_children(&graphs);
}

#[test]
fn a_line_unfolds_to_the_flat_sets() {
    check("line", line(5));
}

#[test]
fn a_ring_unfolds_to_the_flat_sets() {
    check("ring", ring(5));
}

#[test]
fn cells_on_two_switches_unfold_to_the_flat_sets() {
    check("two-switches", two_switches());
}

#[test]
fn link_ends_two_cells_deep_unfold_to_the_flat_sets() {
    check("nested", nested());
}

#[test]
fn deep_boundaries_under_one_cell_follow_their_occupied_suffixes() {
    let depth = 16;
    let chains = (0..depth).flat_map(|rack| {
        [0, depth - 1]
            .into_iter()
            .enumerate()
            .map(move |(i, slot)| {
                chain(
                    u64::from(rack) * 2 + i as u64,
                    end(&[0, rack, slot], 0),
                    end(&[0, rack, slot], 1),
                )
            })
    });
    let mut root = TermRows {
        id: 0,
        cells: vec![1],
        chains: chains.collect(),
        ..TermRows::default()
    };
    root.link_names.push(LinkName {
        name: "last".into(),
        link: u64::from(2 * depth - 1),
        passive: false,
    });
    let rows = [
        root,
        TermRows {
            id: 1,
            cells: vec![2; depth as usize],
            ..TermRows::default()
        },
        TermRows {
            id: 2,
            cells: vec![3; depth as usize],
            ..TermRows::default()
        },
        switch(3),
    ];
    let graphs = LocalGraphs::from_rows(&rows, 0).unwrap();
    assert_eq!(unfolded(&graphs), expected(&rows, 0));
    let cable = graphs.resolve_cable("last").unwrap();
    assert_eq!(
        (cable.unit, cable.edges.len()),
        (u64::from(2 * depth - 1), 1)
    );

    let degrees = graphs.physical_degrees(&[Some(1); 4]).unwrap();
    assert_eq!(
        degrees.histogram,
        BTreeMap::from([
            (1, u128::from(2 * (depth * depth - 2 * depth))),
            (2, u128::from(depth * depth + 4 * depth))
        ])
    );
    assert_eq!(graphs.port_keys[graphs.ids[&1]].len(), (depth * 4) as usize);

    // The two switch slots also appear as a descending affine axis in one packed chain.
    let expected = expected(&rows, 0);
    let mut packed = rows;
    packed[0].chains.clear();
    let endpoint = |pin| RunEnd {
        path: vec![0, 0, i64::from(depth - 1)],
        pstep: vec![0, 1, 0],
        pouter: vec![0, 0, -i64::from(depth - 1)],
        pin,
        ..RunEnd::default()
    };
    packed[0].chain_runs.push(ChainRun {
        n: i64::from(depth),
        outer: 2,
        link: 1,
        l_step: 2,
        l_outer: -1,
        a: endpoint(0),
        b: endpoint(1),
        ..ChainRun::default()
    });
    let held = LocalGraphs::from_rows(&packed, 0).unwrap();
    check_wired_children(&held);
    assert_eq!(unfolded(&held), expected);
    assert_eq!(
        held.physical_degrees(&[Some(1); 4]).unwrap().histogram,
        degrees.histogram
    );
    assert_eq!(held.terms[held.root].edge_runs.len(), 1);
    assert!(held.terms[held.root].edges.is_empty());
    assert_eq!(held.port_keys[held.ids[&1]].len(), (depth * 4) as usize);
    let last = held.resolve_cable("last").unwrap();
    let (_, _, edge) = held.terms[held.root]
        .all_edges()
        .into_iter()
        .find(|edge| edge.2 == last.edges[0])
        .unwrap();
    assert_eq!(
        held.unit_of(held.root, edge),
        Some(u64::from(2 * depth - 1))
    );
}

#[test]
fn a_run_of_cells_wired_in_order_is_one_run() {
    let (rows, root) = line(64);
    let graphs = LocalGraphs::from_rows(&rows, root).unwrap();
    let runs: usize = graphs.terms[graphs.root]
        .children
        .iter()
        .map(|p| p.runs.len())
        .sum();
    // Each cell has its own in and out proxies on consecutive vertices, so one run per port
    // pattern; never one per cell.
    assert!(runs <= 3, "{runs} runs for 64 cells");
}

#[test]
fn a_cable_resolves_by_its_public_name_to_its_unit() {
    let (rows, root) = nested();
    let g = LocalGraphs::from_rows(&rows, root).unwrap();
    // A link of the root: no placement path, passive, its lane edge after the forwarding edges.
    let trunk = g.resolve_cable("trunk").unwrap();
    assert_eq!(
        (trunk.path.clone(), trunk.unit, trunk.passive),
        (vec![], 7, true)
    );
    assert_eq!(trunk.edges, vec![0]);
    assert_eq!(g.unit_of(trunk.term, trunk.edges[0]), Some(7));
    // A link of the second rack: the path names the placement and the cell number.
    let cab = g.resolve_cable("rack[1]/cab").unwrap();
    assert_eq!(
        (cab.path.clone(), cab.unit, cab.passive),
        (vec![(0, 1)], 0, false)
    );
    assert_eq!(g.name_of(&cab.path), "rack[1]");
    assert!(g.resolve_cable("rack[1]/nope").is_err());
    assert!(g.resolve_cable("rack[1]").is_err(), "a cell is not a cable");
}

#[test]
fn a_device_resolves_to_its_vertex_range_and_a_scope_to_a_path() {
    let (rows, root) = nested();
    let g = LocalGraphs::from_rows(&rows, root).unwrap();
    let device = g.resolve_device("rack[1]/sw[0]").unwrap();
    assert_eq!(device.path, vec![(0, 1), (0, 0)]);
    assert_eq!(device.vertices, Some(0..3));
    assert_eq!(g.name_of(&device.path), "rack[1]/sw[0]");
    // A rack is no part: the whole subtree under its path.
    let rack = g.resolve_device("rack[0]").unwrap();
    assert_eq!((rack.path, rack.vertices), (vec![(0, 0)], None));
    let scope = g.resolve_scope("rack[0]").unwrap();
    assert_eq!(scope.path, vec![(0, 0)]);
    assert_eq!(g.resolve_scope("").unwrap().path, vec![]);
    assert!(g.resolve_scope("rack[2]").is_err());
}

#[test]
fn a_source_member_keeps_its_protocol() {
    let (rows, root) = nested();
    let g = LocalGraphs::from_rows(&rows, root).unwrap();
    // The rack term (id 1) names its two switches' pin 0 as members of domain 3: their proxies.
    let rack = g.ids[&1];
    let with: Vec<u32> = (0..g.terms[rack].vertices)
        .filter(|&v| !g.protocol_of(rack, v).is_empty())
        .collect();
    assert_eq!(with.len(), 2);
    for v in with {
        assert_eq!(g.protocol_of(rack, v), "rdma");
        assert!(g.is_proxy(rack, v));
    }
    assert_eq!(g.protocol_of(g.root, 0), "");
}

fn i(n: i64) -> Val {
    Val::Int(n)
}

fn s(t: &str) -> Val {
    Val::text(t)
}

/// The rows with every stored run unpacked into explicit edges and links: tests and oracles
/// unfold, the reader never does.
fn explicit(mut r: TermRows) -> TermRows {
    let mut edges: Vec<(u32, u32, u32)> = r.forwarding_runs.iter().flat_map(|e| e.rows()).collect();
    edges.sort_by_key(|e| e.2);
    r.forwarding.extend(edges.iter().map(|&(a, b, _)| (a, b)));
    r.forwarding_runs.clear();
    for run in std::mem::take(&mut r.chain_runs) {
        r.chains.extend(run.expand());
    }
    r
}

/// A stored `tg_edge` row of one edge between own vertices (a run of one, `n = outer = 1`).
fn edge_row(term: i64, idx: i64, a: i64, b: i64, kind: &str) -> Vec<Val> {
    vec![
        i(term),
        i(idx),
        s(""),
        i(a),
        s(""),
        i(b),
        s(kind),
        Val::Null,
        i(1),
        i(1),
        s(""),
        i(0),
        s(""),
        i(0),
        s(""),
        i(0),
        s(""),
        i(0),
        i(0),
        i(0),
    ]
}

/// A stored `tg_chain` row of one link (a run of one).
fn chain_row(
    term: i64,
    link: i64,
    lane: i64,
    a_path: &str,
    a_pin: i64,
    b_path: &str,
    b_pin: i64,
) -> Vec<Val> {
    vec![
        i(term),
        i(link),
        i(lane),
        s(a_path),
        i(a_pin),
        s(b_path),
        i(b_pin),
        i(1),
        i(1),
        i(0),
        i(0),
        i(0),
        i(0),
        s(""),
        i(0),
        s(""),
        i(0),
        s(""),
        i(0),
        s(""),
        i(0),
    ]
}

/// The stored tables of `nested()`, as rows in the shapes the reader takes.
#[test]
fn the_stored_tables_read_into_the_rows_the_adapter_takes() {
    let mut graph = TermGraphs::default();
    // The switch (term 2): ports on pins 0 and 1 and a switching crossbar.
    graph.push(
        "tg_vertex",
        vec![i(2), i(0), s("port"), i(0), i(0), s(""), i(0)],
    );
    graph.push(
        "tg_vertex",
        vec![i(2), i(1), s("port"), i(0), i(1), s(""), i(0)],
    );
    graph.push(
        "tg_vertex",
        vec![i(2), i(2), s("forwarding"), i(0), Val::Null, s(""), i(4)],
    );
    graph.push("tg_edge", edge_row(2, 0, 0, 2, "forwarding"));
    graph.push("tg_edge", edge_row(2, 1, 1, 2, "forwarding"));
    // A cable row is not a forwarding edge: the reader leaves it to tg_chain.
    graph.push("tg_edge", edge_row(1, 0, 1, 0, "cable"));
    graph.push("tg_name", name_row(1, "cab", "link", 0));
    graph.push("tg_name", name_row(0, "trunk", "conductor", 7));
    graph.push("tg_name", name_row(0, "rack[0]", "cell", 0));
    graph.push("tg_chain", chain_row(1, 0, 0, "0", 1, "1", 0));
    graph.push("tg_chain", chain_row(0, 7, 0, "0/1", 1, "1/0", 0));
    graph.push(
        "tg_domain",
        vec![
            i(1),
            i(3),
            i(0), // ord: the box number of the domain row
            i(0),
            i(0),
            s("0"),
            s("1"),
            i(0),
            i(0),
            i(1),
            s("rdma"),
        ],
    );
    let terms = vec![
        (
            0,
            vec![("rack[0]".to_owned(), 1), ("rack[1]".to_owned(), 1)],
        ),
        (1, vec![("sw[0]".to_owned(), 2), ("sw[1]".to_owned(), 2)]),
        (2, vec![]),
    ];
    let read: Vec<TermRows> = rows_from_graph(&graph, &terms)
        .unwrap()
        .into_iter()
        .map(explicit)
        .collect();
    let (want, _) = nested();
    assert_eq!(read, want);
    // The same rows build the same graphs.
    assert!(LocalGraphs::from_rows(&read, 0).is_ok());
    // A malformed row is named, never skipped.
    graph.push("tg_chain", chain_row(1, 1, 0, "x", 1, "1", 0));
    assert!(rows_from_graph(&graph, &terms).is_err());
}

/// A variant term has no cells and no rows of its own where it overrides nothing: the reader
/// gives it the base's, and its own rows where it overrides. Here term 4 is a variant of the
/// rack (term 1) that overrides only the domain of its members (a `set` clause on one rack).
#[test]
fn a_variant_term_inherits_the_cells_and_rows_it_does_not_override() {
    let mut graph = TermGraphs::default();
    graph.push(
        "tg_vertex",
        vec![i(2), i(0), s("port"), i(0), i(0), s(""), i(0)],
    );
    graph.push(
        "tg_vertex",
        vec![i(2), i(1), s("port"), i(0), i(1), s(""), i(0)],
    );
    graph.push(
        "tg_vertex",
        vec![i(2), i(2), s("forwarding"), i(0), Val::Null, s(""), i(4)],
    );
    graph.push("tg_edge", edge_row(2, 0, 0, 2, "forwarding"));
    graph.push("tg_edge", edge_row(2, 1, 1, 2, "forwarding"));
    graph.push("tg_name", name_row(1, "cab", "link", 0));
    graph.push("tg_name", name_row(0, "trunk", "conductor", 7));
    // The base rack: a cable between its switches, members in domain 3.
    graph.push("tg_chain", chain_row(1, 0, 0, "0", 1, "1", 0));
    graph.push(
        "tg_domain",
        vec![
            i(1),
            i(3),
            i(0), // ord: the box number of the domain row
            i(0),
            i(0),
            s("0"),
            s("1"),
            i(0),
            i(0),
            i(1),
            s(""),
        ],
    );
    // The variant states only its own domain row: the override.
    graph.push(
        "tg_domain",
        vec![
            i(4),
            i(9),
            i(0), // ord: the box number of the domain row
            i(0),
            i(0),
            s("0"),
            s("1"),
            i(0),
            i(0),
            i(1),
            s(""),
        ],
    );
    graph.push("tg_chain", chain_row(0, 7, 0, "0/1", 1, "1/0", 0));
    let rack_cells = vec![("sw[0]".to_owned(), 2), ("sw[1]".to_owned(), 2)];
    // The root places the base rack and the variant; the variant has no cells of its own, so
    // the model reader hands the caller the base's (`Model::cells_of`).
    let terms = vec![
        (
            0,
            vec![("rack[0]".to_owned(), 1), ("rack[1]".to_owned(), 4)],
        ),
        (1, rack_cells.clone()),
        (2, vec![]),
        (4, rack_cells),
    ];
    let variants = std::collections::BTreeMap::from([(4, 1)]);
    let read: Vec<TermRows> = rows_from_graph_with_variants(&graph, &terms, &variants, &|_, c| {
        c.iter().map(i64::to_string).collect::<Vec<_>>().join("/")
    })
    .unwrap()
    .into_iter()
    .map(explicit)
    .collect();
    let by_id = |id: i64| read.iter().find(|r| r.id == id).unwrap();
    let (base, variant) = (by_id(1), by_id(4));
    assert_eq!(variant.cells, base.cells, "its cells are the base's");
    assert_eq!(variant.chains, base.chains, "its cable is the base's");
    assert_eq!(variant.link_names, base.link_names);
    assert_eq!(variant.domains.len(), 1);
    assert_eq!(variant.domains[0].domain, 9, "its override stands");
    assert_eq!(base.domains[0].domain, 3);
    // Without the variant map the variant reads empty: the gap this closes.
    let plain = rows_from_graph(&graph, &terms).unwrap();
    assert!(plain.iter().find(|r| r.id == 4).unwrap().chains.is_empty());
    // The rows of the variant unfold to the flat sets, like a rack spelled out.
    let g = LocalGraphs::from_rows(&read, 0).unwrap();
    assert_eq!(unfolded(&g), expected(&read, 0));
    // Two racks of the same structure: four switches and the cables, none lost.
    assert_eq!(unfolded(&g).links.len(), 3);
}

/// A computer, two switches and a computer in a row, cables between them (C3f's repro): the
/// forwarding edges inside the switches are not bridges, only the three cables are, and the
/// cable between the switches is a fabric bridge while the two attachments are not.
#[test]
fn only_cables_are_bridges_and_attachments_are_told_from_fabric() {
    let root = TermRows {
        id: 0,
        cells: vec![2, 1, 1, 2],
        chains: vec![
            chain(0, end(&[0], 0), end(&[1], 0)),
            chain(1, end(&[1], 1), end(&[2], 0)),
            chain(2, end(&[2], 1), end(&[3], 0)),
        ],
        domains: vec![
            DomainRow::run(end(&[0], 0), 0, 0, KIND_ENDPOINT, 1, String::new()),
            DomainRow::run(end(&[3], 0), 3, 0, KIND_ENDPOINT, 1, String::new()),
        ],
        ..TermRows::default()
    };
    let rows = vec![root, switch(1), computer(2)];
    let g = LocalGraphs::from_rows(&rows, 0).unwrap();
    let report = cable_bridges(&g.terms, g.root, &|t, id| g.is_cable(t, id));
    let one_pair = std::collections::BTreeMap::from([(1u128, 1u128)]);
    assert_eq!(report.fabric, one_pair, "the cable between the switches");
    assert_eq!(
        report.attachment,
        std::collections::BTreeMap::from([(1u128, 2u128)]),
        "the two computer attachments"
    );
    assert_eq!(
        (
            report.fabric_total(),
            report.attachment_total(),
            report.losing_total()
        ),
        (1, 2, 3)
    );
    assert_eq!(BridgeReport::default().losing_total(), 0);
}

/// The same with the switches closed into a ring: no cable of the ring is a bridge; only the two
/// computer attachments are.
#[test]
fn a_ring_of_switches_has_only_its_attachments_as_bridges() {
    let member =
        |cell: u32| DomainRow::run(end(&[cell], 0), cell, 0, KIND_ENDPOINT, 1, String::new());
    let root = TermRows {
        id: 0,
        // computer, three switches, computer
        cells: vec![2, 1, 1, 1, 2],
        chains: vec![
            chain(0, end(&[0], 0), end(&[1], 0)),
            chain(1, end(&[1], 1), end(&[2], 0)),
            chain(2, end(&[2], 1), end(&[3], 0)),
            chain(3, end(&[3], 1), end(&[1], 1)),
            chain(4, end(&[4], 0), end(&[3], 0)),
        ],
        domains: vec![member(0), member(4)],
        ..TermRows::default()
    };
    let rows = vec![root, switch(1), computer(2)];
    let g = LocalGraphs::from_rows(&rows, 0).unwrap();
    let report = cable_bridges(&g.terms, g.root, &|t, id| g.is_cable(t, id));
    assert!(report.fabric.is_empty(), "{report:?}");
    assert_eq!(report.attachment_total(), 2);
}

#[test]
fn a_ranked_stored_chain_keeps_endpoint_ownership_and_unit_keys() {
    let mut graph = TermGraphs::default();
    for pin in 0..8 {
        graph.push(
            "tg_vertex",
            vec![i(2), i(pin), s("port"), i(0), i(pin), s(""), i(0)],
        );
    }
    let mut row = chain_row(0, 0, 2, "0/0", 0, "2/0", 4);
    row[7] = s(
        r#"{"dim":[2,4,4],"steps":[[1,8,2],[0,0,0],[0,0,0],[0,0,1],[0,1,0],[1,0,0],[0,0,1],[0,1,0]]}"#,
    );
    graph.push("tg_chain", row);
    let terms = vec![
        (0, (0..4).map(|n| (format!("rack[{n}]"), 1)).collect()),
        (1, (0..4).map(|n| (format!("switch[{n}]"), 2)).collect()),
        (2, vec![]),
    ];
    let rows = rows_from_graph(&graph, &terms).unwrap();
    assert_eq!(rows[0].ranked_chains.len(), 1);
    let built = LocalGraphs::from_rows(&rows, 0).unwrap();
    check_wired_children(&built);
    let root = built.root;
    let local = &built.terms[root];
    assert_eq!(local.ranked_edges.len(), 1);
    assert!(local.edge_runs.is_empty());
    assert!(local.edges.is_empty());
    let ranked = &local.ranked_edges[0];
    let distances = fabric_engine::term_graph::physical_hops::Distances::new(&built);
    for missing in [32, u32::MAX] {
        assert_eq!(built.unit_of(root, missing), None);
        assert_eq!(built.strand_of(root, missing), None);
    }

    for key in 0..32 {
        let edges = built.edges_of_unit(root, key);
        assert_eq!(edges.len(), 1);
        let id = edges[0];
        assert_eq!(built.unit_of(root, id), Some(key));
        assert_eq!(built.strand_of(root, id), Some(2));
        let (a, b, _) = ranked.named_row(id).unwrap().unwrap();
        let first = built.proxy_address(root, a).unwrap();
        let second = built.proxy_address(root, b).unwrap();
        let site = (key % 2) as u32;
        let pin = (key / 8) as u32;
        let cell = (key / 2 % 4) as u32;
        assert_eq!(first.path, [0, cell]);
        assert_eq!(second.path, [2 + site, cell]);
        assert_eq!(first.slot, BoundarySlot::Pin(pin));
        assert_eq!(second.slot, BoundarySlot::Pin(4 + pin));
        assert_eq!(ranked.incident_rows(b).unwrap(), [(a, b, id)]);
        let (_, owned) = distances.edge_ends(&Vec::new(), id).unwrap();
        let rack = built.cell_at[root][2 + site as usize];
        let switch = built.cell_at[built.ids[&1]][cell as usize];
        assert_eq!(owned.path, [rack, switch]);
        assert!(distances
            .incidents(&owned)
            .iter()
            .any(|edge| edge.edge == id && edge.owner.is_empty()));
    }

    graph.tamper_rows_mut("tg_chain")[0][7] = s(r#"{"dim":[2,4,4],"steps":[[1,8,2],[0,0,0]]}"#);
    let error = rows_from_graph(&graph, &terms).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("tg_chain coefficient dimensions"),
        "{error:#}"
    );
}

/// The reader hands the engine runs, not edges: a stored forwarding run becomes one `EdgeRun`
/// and a stored chain run stays one row (RT-ARCH-1023, the rule of the stated runs).
#[test]
fn a_stored_run_is_not_unpacked_by_the_reader() {
    let mut graph = TermGraphs::default();
    // Term 2: a crossbar (vertex 4) with spokes from ports 0..4, stored as one run of four.
    for v in 0..4 {
        graph.push(
            "tg_vertex",
            vec![i(2), i(v), s("port"), i(0), i(v), s(""), i(0)],
        );
    }
    graph.push(
        "tg_vertex",
        vec![i(2), i(4), s("forwarding"), i(0), Val::Null, s(""), i(2)],
    );
    let mut run = edge_row(2, 0, 0, 4, "forwarding");
    run[8] = i(4); // n
    run[11] = i(1); // a_vstep: ports 0, 1, 2, 3
    graph.push("tg_edge", run);
    // Term 0: a line of 1000 cells, stored as one chain run (link i joins cell i to cell i + 1).
    let mut line = chain_row(0, 0, 0, "0", 1, "1", 0);
    line[7] = i(999);
    line[9] = i(1); // l_step
    line[13] = s("1"); // a_pstep
    line[17] = s("1"); // b_pstep
    graph.push("tg_chain", line);
    let terms = vec![
        (0, (0..1000).map(|c| (format!("c[{c}]"), 2)).collect()),
        (2, vec![]),
    ];
    let read = rows_from_graph(&graph, &terms).unwrap();
    let by_id = |id: i64| read.iter().find(|r| r.id == id).unwrap();
    let switch = by_id(2);
    assert!(switch.forwarding.is_empty(), "no explicit edge");
    assert_eq!(switch.forwarding_runs.len(), 1);
    assert_eq!(switch.forwarding_runs[0].count, 4);
    let root = by_id(0);
    assert!(root.chains.is_empty(), "no explicit link");
    assert_eq!(root.chain_runs.len(), 1);
    assert_eq!(root.chain_runs[0].n, 999);
    assert_eq!(
        root.chain_runs[0].a,
        RunEnd {
            path: vec![0],
            pstep: vec![1],
            pouter: vec![],
            pin: 1,
            vstep: 0,
            vouter: 0
        }
    );
    // The graph builds from the runs and the engine gets the stated run.
    let g = LocalGraphs::from_rows(&read, 0).unwrap();
    assert_eq!(g.terms[g.ids[&2]].edge_runs.len(), 1);
    // The 999 chain links are one stated run of edges, none listed one by one.
    assert_eq!(g.terms[g.root].edge_runs.len(), 1);
    assert!(g.terms[g.root].edges.is_empty());
    assert_eq!(g.fallbacks.chain_links, 0);
    assert!(ChainRun::default().expand().is_empty());
}

/// A domain member declared above its device names the device cell and the pin.
#[test]
fn a_member_names_the_device_it_sits_on() {
    let (rows, root) = nested();
    let g = LocalGraphs::from_rows(&rows, root).unwrap();
    let rack = g.ids[&1];
    let switch = g.ids[&2];
    // The rack declares pin 0 of its two switches as members: their proxies.
    let members: Vec<u32> = (g.own_vertices[rack]..g.terms[rack].vertices)
        .filter(|&v| !g.protocol_of(rack, v).is_empty())
        .collect();
    assert_eq!(members.len(), 2);
    let mut cells = Vec::new();
    for v in members {
        let d = g.member_device(rack, v).expect("a member below the rack");
        assert_eq!((d.term, d.pin), (switch, 0));
        cells.push(d.path);
    }
    cells.sort();
    assert_eq!(cells, vec![vec![0], vec![1]]);
    // An own vertex of a device term has no device below it.
    assert!(g.member_device(switch, 0).is_none());
}

/// A design with cables and no stored chains is refused by name, never read as having none.
#[test]
fn cables_without_stored_chains_are_refused_by_name() {
    let mut graph = TermGraphs::default();
    graph.push("tg_count", vec![i(0), s("cable:trunk"), s(""), i(4)]);
    let terms = vec![(0, vec![])];
    let words = format!("{:#}", rows_from_graph(&graph, &terms).unwrap_err());
    assert!(
        words.contains("chains are not stored yet: RT-ARCH-1008"),
        "{words}"
    );
    // No cable, no chains: nothing to refuse.
    assert!(rows_from_graph(&TermGraphs::default(), &terms).is_ok());
}

/// A family that steps at a deeper level of the path (RT-ARCH-1008's run-level join): racks of
/// switches, link `(i, k)` joins switch `k` of rack `i` to switch `k` of rack `i + 1`, so the
/// first level steps with `i` and the second with `k`. One stored row, one stated EdgeRun, nothing
/// listed, and the unfolding equals the flat sets of the same links written out.
#[test]
fn a_family_that_steps_at_a_deeper_level_is_one_run_and_equals_flat() {
    let rack = TermRows {
        id: 1,
        cells: vec![2, 2, 2],
        ..TermRows::default()
    };
    let end_run = |first: i64| RunEnd {
        path: vec![first, 0],
        pstep: vec![1, 0],
        pouter: vec![0, 1],
        pin: 1,
        vstep: 0,
        vouter: 0,
    };
    let mut other = end_run(1);
    other.pin = 0;
    let run = ChainRun {
        n: 3,
        outer: 3,
        link: 0,
        l_step: 1,
        l_outer: 3,
        a: end_run(0),
        b: other,
        ..ChainRun::default()
    };
    let root = TermRows {
        id: 0,
        cells: vec![1, 1, 1, 1],
        chain_runs: vec![run],
        ..TermRows::default()
    };
    let rows = vec![root, rack, switch(2)];
    let g = LocalGraphs::from_rows(&rows, 0).unwrap();
    // Nine links, one stated run, none listed.
    assert_eq!(g.fallbacks.chain_links, 0);
    assert_eq!(g.terms[g.root].edge_runs.len(), 1);
    assert!(g.terms[g.root].edges.is_empty());
    let flat_rows: Vec<TermRows> = rows.iter().cloned().map(explicit).collect();
    assert_eq!(unfolded(&g), expected(&flat_rows, 0));
    assert_eq!(unfolded(&g).links.len(), 9);
}

/// A design lowered from connectors (connectors and no connections) has panel ports the store does
/// not hold as vertices: refused by name. A design with connections, or with neither, is read.
#[test]
fn a_connector_backed_design_is_refused_by_name() {
    let words = format!(
        "{:#}",
        require_no_connector_panels(true, false).unwrap_err()
    );
    assert!(
        words.contains("panel ports are not stored vertices yet: RT-ARCH-1008"),
        "{words}"
    );
    assert!(require_no_connector_panels(true, true).is_ok());
    assert!(require_no_connector_panels(false, false).is_ok());
    assert!(require_no_connector_panels(false, true).is_ok());
}

/// A domain over every server of every rack of every row (hall > row > rack > server) is ONE row
/// of ranges per level, and its members unfold to the flat sets: 3 rows x 4 racks x 2 servers.
#[test]
fn a_nested_domain_is_one_row_and_its_members_equal_flat() {
    let hall = TermRows {
        id: 0,
        cells: vec![1, 1, 1],
        domains: vec![DomainRow {
            first: vec![0, 0, 0],
            last: vec![2, 3, 1],
            pin: 0,
            pin_last: 0,
            domain: 0,
            kind: KIND_ENDPOINT,
            weight: 1,
            protocol: String::new(),
            class: 0,
        }],
        ..TermRows::default()
    };
    let row = TermRows {
        id: 1,
        cells: vec![2, 2, 2, 2],
        ..TermRows::default()
    };
    let rack = TermRows {
        id: 2,
        cells: vec![3, 3],
        ..TermRows::default()
    };
    let rows = vec![hall, row, rack, computer(3)];
    assert_eq!(rows[0].domains.len(), 1, "one row states the whole domain");
    let mut g = LocalGraphs::from_rows(&rows, 0).unwrap();
    assert_eq!(unfolded(&g), expected(&rows, 0));
    // 24 members.
    let members: usize = unfolded(&g)
        .weights
        .values()
        .map(|w| {
            w.iter()
                .filter(|(kind, _, _)| *kind == KIND_ENDPOINT)
                .count()
        })
        .sum();
    assert_eq!(members, 24);
    assert_eq!(
        g.closed_weight_total(KIND_ENDPOINT, 0).unwrap(),
        Some(members as u128)
    );
    assert_eq!(g.closed_weight_total(KIND_ENDPOINT, 1).unwrap(), Some(0));

    // A boundary port may leave some weight open. The scalar total then refuses
    // so a caller can ask the component solver which members are closed.
    let root = g.root;
    assert!(g.terms[root].vertices > 0);
    g.terms[root].ports.push(0);
    assert_eq!(g.closed_weight_total(KIND_ENDPOINT, 0).unwrap(), None);
}

/// The segments of a unit by arithmetic: a link through two panels is three cable cells of one
/// unit, stated as one run of names (`tg_name` kind `link`): no per-placement listing.
#[test]
fn a_unit_names_its_segments_by_arithmetic() {
    let mut graph = TermGraphs::default();
    // Closing term 0 has cells 0..4 of term 1 (a cable type); the link names run over cells 0, 2
    // (n = 2, cell step 2), unit key 7 + 1 * i.
    let mut run = name_row(0, "cab", "link", 7);
    run[4] = i(2); // n
    run[6] = s("0"); // path
    run[7] = s("2"); // pstep
    run[9] = i(1); // l_step
    graph.push("tg_name", run);
    let terms = vec![
        (0, (0..4).map(|c| (format!("c[{c}]"), 1)).collect()),
        (1, vec![]),
    ];
    let rows = rows_from_graph(&graph, &terms).unwrap();
    let g = LocalGraphs::from_rows(&rows, 0).unwrap();
    let root = g.root;
    let cable = g.ids[&1];
    assert_eq!(
        g.unit_segments(root, 7),
        vec![fabric_engine::term_graph::local_graph::Segment {
            cells: vec![0],
            term: cable
        }]
    );
    assert_eq!(
        g.unit_segments(root, 8),
        vec![fabric_engine::term_graph::local_graph::Segment {
            cells: vec![2],
            term: cable
        }]
    );
    assert!(g.unit_segments(root, 9).is_empty());
}

#[test]
fn one_segment_query_selects_only_the_requested_affine_coordinate() {
    use fabric_engine::term_graph::local_graph::{NameRun, Segment};
    let mut root = TermRows {
        id: 0,
        cells: vec![1, 1],
        ..Default::default()
    };
    root.link_name_runs.push(NameRun {
        // A descending run places this unit only at the far end.
        n: 1_000_000_000,
        outer: 1,
        target: 3_000_000_007,
        l_step: -3,
        path: vec![0],
        ..Default::default()
    });
    root.link_name_runs.push(NameRun {
        n: 2,
        outer: 1_000_000_000,
        target: 3,
        l_outer: 5,
        path: vec![0],
        pstep: vec![1],
        ..Default::default()
    });
    let graph = LocalGraphs::from_rows(
        &[
            root,
            TermRows {
                id: 1,
                ..Default::default()
            },
        ],
        0,
    )
    .unwrap();
    let segment = |cell| Segment {
        cells: vec![cell],
        term: graph.ids[&1],
    };
    assert_eq!(graph.unit_segments(graph.root, 10), [segment(0)]);
    assert_eq!(
        graph.unit_segments(graph.root, 4_999_999_998),
        [segment(0), segment(1)]
    );
    assert!(graph.unit_segments(graph.root, 9).is_empty());
}

/// A reader of members refuses a design whose domains are not stored: declared ones (domain_decls
/// rows) and inferred ones (compute endpoints and no declaration) alike, never "no member".
#[test]
fn a_reader_of_members_refuses_unstored_domains_by_name() {
    use fabric_engine::term_graph::classes::CLASS_ENDPOINT;
    use fabric_model::normalized::{Model, RowKey, Table, TermKey};
    use std::collections::{BTreeMap, BTreeSet};
    let empty = || Model {
        terms: BTreeMap::new(),
        placements: Vec::new(),
        placement_counts: BTreeMap::new(),
        variant_contexts: BTreeMap::new(),
        contexts: Default::default(),
        context_overrides: Vec::new(),
        rows: BTreeMap::new(),
        cells: BTreeMap::new(),
        placement_overrides: Vec::new(),
        root: TermKey(0),
        root_facts: BTreeMap::new(),
        present: BTreeSet::new(),
        orders: BTreeMap::new(),
        components_indexed: false,
        ranks: BTreeMap::new(),
    };
    // Nothing declared and no endpoint: nothing to refuse.
    assert!(require_domains(&empty(), &TermGraphs::default()).is_ok());
    // Declared domains and no tg_domain rows.
    let mut declared = empty();
    declared.rows.insert(
        RowKey {
            term: TermKey(0),
            table: Table::DomainDecls,
            key: "d".into(),
        },
        serde_json::json!({}),
    );
    let words = format!(
        "{:#}",
        require_domains(&declared, &TermGraphs::default()).unwrap_err()
    );
    assert!(
        words.contains("domains are not stored yet: RT-ARCH-1037 tg_domain"),
        "{words}"
    );
    assert!(words.contains("declares reachability domains"), "{words}");
    // Inferred domains: compute endpoints and no declaration.
    let mut graph = TermGraphs::default();
    graph.push(
        "tg_vertex",
        vec![i(1), i(0), s("port"), i(0), i(0), s(""), i(CLASS_ENDPOINT)],
    );
    let words = format!("{:#}", require_domains(&empty(), &graph).unwrap_err());
    assert!(words.contains("flat build infers"), "{words}");
    // With stored domain rows the refusal goes.
    graph.push(
        "tg_domain",
        vec![
            i(1),
            i(0),
            i(0), // ord: the box number of the domain row
            i(0),
            i(0),
            s(""),
            s(""),
            i(0),
            i(0),
            i(1),
            s(""),
        ],
    );
    assert!(require_domains(&empty(), &graph).is_ok());
}
