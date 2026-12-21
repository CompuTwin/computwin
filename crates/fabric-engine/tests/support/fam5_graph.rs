//! Graph-level analyses shared by the graph-pipeline tests (RT-ARCH-809). Each function reads only
//! the built model and the graph lowered from it; nothing here knows a particular design, and no
//! saved expansion is read. A design's tests state their expected structure as formulas of the
//! design's own parameters and feed the built model to these checks.
//!
//! Lowering contract used by the formulas: every port of a computer or switch is one vertex, every
//! switch also has one crossbar vertex joined to all its ports, and every cable contributes one edge
//! per lane position between its two port vertices. A walk through a switch therefore costs two
//! edges (port, crossbar, port) and a cable costs one.
#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;

use fabric_graph::{EdgeSink, FabricGraph, GraphBuilder, TopologyMetadata};
use fabric_model::FabricDef;

pub fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Compile the native project at `relative` (under the repository root) and return its model.
pub fn compile(relative: &str) -> FabricDef {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;
    let path = root().join(relative).join("design.v");
    let dir = tempfile::tempdir().unwrap();
    physical::build_archive(&path, dir.path(), ConstraintMode::Strict, false)
        .unwrap_or_else(|error| panic!("{relative} must compile: {error:#}"));
    let (_seal, db) = physical::open_archive(dir.path()).unwrap();
    physical::load_primary(&db).unwrap().fabric().unwrap()
}

/// A lowered graph together with the directory that backs it.
pub struct Lowered {
    pub graph: FabricGraph,
    _dir: tempfile::TempDir,
}

/// Lower `f` the way `computwin build` does.
pub fn lower(f: &FabricDef) -> Result<Lowered, String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let count = fabric_engine::graph_lowering_cardinality(f).map_err(|e| e.to_string())?;
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        dir.path(),
        TopologyMetadata {
            name: f.name.clone(),
            num_vertices: count.num_vertices,
            estimated_edges: count.num_edges,
        },
        count.num_cables,
    )
    .map_err(|e| e.to_string())?;
    let scope = fabric_engine::native_reachability_scope_contract(f).map_err(|e| e.to_string())?;
    fabric_engine::lower_fabric_to_graph(f, scope, &mut builder).map_err(|e| e.to_string())?;
    builder.finish().map_err(|e| e.to_string())?;
    let graph = FabricGraph::open(dir.path()).map_err(|e| e.to_string())?;
    Ok(Lowered { graph, _dir: dir })
}

/// The unordered pair of port paths of a connection.
pub fn link(a: impl Into<String>, b: impl Into<String>) -> [String; 2] {
    let mut ends = [a.into(), b.into()];
    ends.sort();
    ends
}

/// What a cable must be: its length in millimetres and its lane positions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cable {
    pub length_mm: u64,
    pub positions: u16,
}

/// Compare the model's connections with an expected set of cables, exactly: every expected cable
/// present once with its length and lane count, no other cable.
pub fn link_violations(f: &FabricDef, expected: &BTreeMap<[String; 2], Cable>) -> Vec<String> {
    let mut bad = Vec::new();
    let mut seen = BTreeSet::new();
    for c in &f.connections {
        let key = link(&c.src_path, &c.dst_path);
        let Some(want) = expected.get(&key) else {
            bad.push(format!("unexpected cable {} - {}", key[0], key[1]));
            continue;
        };
        if !seen.insert(key.clone()) {
            bad.push(format!("cable {} - {} appears twice", key[0], key[1]));
        }
        let length = c.length_nm.map(|l| l.nm() / 1_000_000);
        if length != Some(want.length_mm) {
            bad.push(format!(
                "cable {} - {} is {length:?} mm, expected {} mm",
                key[0], key[1], want.length_mm
            ));
        }
        if c.positions != want.positions {
            bad.push(format!(
                "cable {} - {} has {} lane positions, expected {}",
                key[0], key[1], c.positions, want.positions
            ));
        }
    }
    for key in expected.keys() {
        if !seen.contains(key) {
            bad.push(format!("missing cable {} - {}", key[0], key[1]));
        }
    }
    bad
}

/// Device-independent model invariants: every endpoint is a port of a built device, no port is
/// cabled twice, connector ids are unique and every mate key joins exactly two connectors.
pub fn model_violations(f: &FabricDef) -> Vec<String> {
    let mut bad = Vec::new();
    let ports: HashSet<&str> = f
        .computes
        .iter()
        .flat_map(|d| d.ports.iter().map(|p| p.path.as_str()))
        .chain(
            f.switches
                .iter()
                .flat_map(|d| d.ports.iter().map(|p| p.path.as_str())),
        )
        .collect();
    let mut used = HashSet::new();
    for c in &f.connections {
        for end in [&c.src_path, &c.dst_path] {
            if !ports.contains(end.as_str()) {
                bad.push(format!("cable on a non-device port {end}"));
            }
            if !used.insert(end.as_str()) {
                bad.push(format!("port {end} is cabled twice"));
            }
        }
    }
    let mut ids = HashSet::new();
    for c in &f.connectors {
        if !ids.insert(c.id.clone()) {
            bad.push(format!("duplicate connector id {:?}", c.id));
        }
    }
    let mut mates: HashMap<&str, usize> = HashMap::new();
    for c in &f.connectors {
        if let Some(key) = c.mate_key.as_deref() {
            *mates.entry(key).or_default() += 1;
        }
    }
    for (key, n) in mates {
        if n != 2 {
            bad.push(format!("mate key {key} joins {n} connectors, not two"));
        }
    }
    bad
}

/// The ports of the model, grouped as the lowering joins them: a switch's ports are one group (its
/// crossbar), a computer's ports are separate, and a cable joins its two ports.
pub fn model_port_partition(f: &FabricDef) -> BTreeSet<BTreeSet<String>> {
    let mut parent: HashMap<String, String> = HashMap::new();
    fn find(parent: &mut HashMap<String, String>, x: &str) -> String {
        let mut root = x.to_owned();
        while let Some(p) = parent.get(&root) {
            if *p == root {
                break;
            }
            root = p.clone();
        }
        parent.insert(x.to_owned(), root.clone());
        root
    }
    let union = |parent: &mut HashMap<String, String>, a: &str, b: &str| {
        let (ra, rb) = (find(parent, a), find(parent, b));
        if ra != rb {
            parent.insert(ra, rb);
        }
    };
    for d in &f.computes {
        for p in &d.ports {
            parent.insert(p.path.clone(), p.path.clone());
        }
    }
    for d in &f.switches {
        for p in &d.ports {
            parent.insert(p.path.clone(), p.path.clone());
        }
        if let Some(first) = d.ports.first() {
            for p in &d.ports {
                union(&mut parent, &first.path, &p.path);
            }
        }
    }
    for c in &f.connections {
        if parent.contains_key(&c.src_path) && parent.contains_key(&c.dst_path) {
            union(&mut parent, &c.src_path, &c.dst_path);
        }
    }
    let keys: Vec<String> = parent.keys().cloned().collect();
    let mut groups: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for k in keys {
        let r = find(&mut parent, &k);
        groups.entry(r).or_default().insert(k);
    }
    groups.into_values().collect()
}

/// The same grouping read from the lowered graph: port vertices reachable from one another.
pub fn graph_port_partition(f: &FabricDef, graph: &FabricGraph) -> BTreeSet<BTreeSet<String>> {
    let ports: HashSet<&str> = f
        .computes
        .iter()
        .flat_map(|d| d.ports.iter().map(|p| p.path.as_str()))
        .chain(
            f.switches
                .iter()
                .flat_map(|d| d.ports.iter().map(|p| p.path.as_str())),
        )
        .collect();
    let n = graph.num_vertices() as usize;
    let mut seen = vec![false; n];
    let mut groups = BTreeSet::new();
    for start in 0..n as u32 {
        if seen[start as usize] {
            continue;
        }
        let mut stack = vec![start];
        seen[start as usize] = true;
        let mut group = BTreeSet::new();
        while let Some(v) = stack.pop() {
            if let Some(vertex) = graph.vertex(v) {
                if ports.contains(vertex.path()) {
                    group.insert(vertex.path().to_owned());
                }
            }
            for &w in graph.neighbors(v) {
                if !seen[w as usize] {
                    seen[w as usize] = true;
                    stack.push(w);
                }
            }
        }
        if !group.is_empty() {
            groups.insert(group);
        }
    }
    groups
}

/// Graph invariants that hold for any design: the cardinality the lowering announces equals the
/// graph it writes, vertex paths are unique, the graph partitions the ports as the model's cables do,
/// and lowering twice gives the same vertices and edges.
pub fn graph_violations(f: &FabricDef) -> Vec<String> {
    let mut bad = Vec::new();
    let Ok(count) = fabric_engine::graph_lowering_cardinality(f) else {
        return vec!["graph lowering cardinality".into()];
    };
    let first = match lower(f) {
        Ok(l) => l,
        Err(e) => return vec![format!("graph lowering: {e}")],
    };
    let g = &first.graph;
    if g.num_vertices() != count.num_vertices || g.num_edges() != count.num_edges {
        bad.push("lowered graph differs from the announced cardinality".into());
    }
    let paths: Vec<String> = g.vertices().map(|v| v.path().to_owned()).collect();
    if paths.iter().collect::<HashSet<_>>().len() != paths.len() {
        bad.push("two vertices share a path".into());
    }
    if model_port_partition(f) != graph_port_partition(f, g) {
        bad.push("graph reachability differs from the model's cable connectivity".into());
    }
    let second = match lower(f) {
        Ok(l) => l,
        Err(e) => return vec![format!("second lowering: {e}")],
    };
    if edge_multiset(g) != edge_multiset(&second.graph) {
        bad.push("lowering twice gives different edges".into());
    }
    bad
}

/// Edges as sorted pairs of vertex paths, sorted.
pub fn edge_multiset(g: &FabricGraph) -> Vec<(String, String)> {
    let mut edges: Vec<(String, String)> = g
        .edges()
        .filter_map(|e| e.endpoints())
        .map(|(a, b)| {
            let (a, b) = (a.path().to_owned(), b.path().to_owned());
            if a <= b {
                (a, b)
            } else {
                (b, a)
            }
        })
        .collect();
    edges.sort();
    edges
}

/// The graph must keep computer ports in exactly `planes` isolated fabrics, each holding one port
/// of every one of `computes` computers (computers do not carry traffic between their ports).
pub fn plane_violations(
    f: &FabricDef,
    graph: &FabricGraph,
    planes: usize,
    computes: usize,
) -> Vec<String> {
    let compute_ports: HashSet<&str> = f
        .computes
        .iter()
        .flat_map(|d| d.ports.iter().map(|p| p.path.as_str()))
        .collect();
    let groups: Vec<BTreeSet<String>> = graph_port_partition(f, graph)
        .into_iter()
        .filter(|g| g.iter().any(|p| compute_ports.contains(p.as_str())))
        .collect();
    let mut bad = Vec::new();
    if groups.len() != planes {
        bad.push(format!(
            "{} fabrics reach computers, expected {planes}",
            groups.len()
        ));
    }
    for g in &groups {
        let n = g
            .iter()
            .filter(|p| compute_ports.contains(p.as_str()))
            .count();
        if n != computes {
            bad.push(format!(
                "a fabric reaches {n} computer ports, expected {computes}"
            ));
        }
    }
    bad
}

/// The device a port path belongs to.
pub fn device_of(port: &str) -> &str {
    port.rsplit_once('/').map_or(port, |(d, _)| d)
}

/// How many switches the lowering gives a crossbar vertex: the vertex count beyond the port count.
pub fn crossbar_vertices(f: &FabricDef, vertices: u64) -> i64 {
    let ports: usize = f.computes.iter().map(|d| d.ports.len()).sum::<usize>()
        + f.switches.iter().map(|d| d.ports.len()).sum::<usize>();
    vertices as i64 - ports as i64
}

/// Number of cable edges (lane positions summed over cables) plus crossbar edges: each switch's
/// crossbar joins each of its ports.
pub fn expected_edges(f: &FabricDef) -> u64 {
    let lanes: u64 = f.connections.iter().map(|c| u64::from(c.positions)).sum();
    let crossbar: u64 = f.switches.iter().map(|d| d.ports.len() as u64).sum();
    lanes + crossbar
}

/// A switch port that no cable uses, for distance probes that start and end inside a switch.
pub fn free_port(f: &FabricDef, device: &str) -> Option<String> {
    let used: HashSet<&str> = f
        .connections
        .iter()
        .flat_map(|c| [c.src_path.as_str(), c.dst_path.as_str()])
        .collect();
    f.switches
        .iter()
        .find(|d| d.path == device)?
        .ports
        .iter()
        .rev()
        .map(|p| p.path.as_str())
        .find(|p| !used.contains(p))
        .map(str::to_owned)
}

/// Check graph distances between vertex pairs against expected edge counts.
pub fn distance_violations(graph: &FabricGraph, expected: &[(String, String, u32)]) -> Vec<String> {
    let mut bad = Vec::new();
    let mut by_source: BTreeMap<&str, Vec<(&str, u32)>> = BTreeMap::new();
    for (a, b, d) in expected {
        by_source.entry(a).or_default().push((b, *d));
    }
    for (a, targets) in by_source {
        let Some(src) = graph.vertex_by_path(a).map(|v| v.index()) else {
            bad.push(format!("no vertex {a}"));
            continue;
        };
        let result = ::fabric_analysis::reachability::bfs_reachable_with_distances(
            graph,
            src,
            &fabric_graph::FailureSet::new(),
        );
        let dist = result.distances.as_ref().unwrap();
        for (b, want) in targets {
            let Some(dst) = graph.vertex_by_path(b).map(|v| v.index()) else {
                bad.push(format!("no vertex {b}"));
                continue;
            };
            let got = dist[dst as usize];
            if got != want {
                bad.push(format!("distance {a} -> {b} is {got}, expected {want}"));
                if bad.len() > 8 {
                    return bad;
                }
            }
        }
    }
    bad
}

/// Breadth-first hop counts over an adjacency list; `u32::MAX` marks unreachable.
pub fn hops_from(adj: &[Vec<usize>], start: usize) -> Vec<u32> {
    let mut dist = vec![u32::MAX; adj.len()];
    dist[start] = 0;
    let mut queue = std::collections::VecDeque::from([start]);
    while let Some(v) = queue.pop_front() {
        for &w in &adj[v] {
            if dist[w] == u32::MAX {
                dist[w] = dist[v] + 1;
                queue.push_back(w);
            }
        }
    }
    dist
}

/// Reconcile the model against an observation of itself: a greenfield design has no drift. Returns
/// (differences, matched links).
pub fn drift(f: &FabricDef) -> Result<(usize, usize), String> {
    use fabric_reconcile::{fabric_to_observed, reconcile, Evidence, Lens, ReconcileOptions};
    let observed =
        fabric_to_observed(f, Evidence::import_now("fam5")).map_err(|e| e.to_string())?;
    let plan = reconcile(
        f,
        &observed,
        &ReconcileOptions {
            lens: Lens::DesiredOnly,
            ..Default::default()
        },
    );
    Ok((plan.diffs.len(), plan.summary.matched as usize))
}

/// Run `check` on the unmutated model (must be clean), then on each mutation (must report).
pub fn assert_rejects(
    f: &FabricDef,
    check: &dyn Fn(&FabricDef) -> Vec<String>,
    mutations: &[(&str, &dyn Fn(&mut FabricDef))],
) {
    let clean = check(f);
    assert!(
        clean.is_empty(),
        "the unmutated model must be clean: {:#?}",
        &clean[..clean.len().min(8)]
    );
    for (what, edit) in mutations {
        let mut m = f.clone();
        edit(&mut m);
        assert!(!check(&m).is_empty(), "{what} must be rejected");
    }
}

/// Move the far end of the first cable to another, unused port of the same device.
pub fn moved_port(m: &mut FabricDef) {
    let device = device_of(&m.connections[0].dst_path).to_owned();
    let used: HashSet<String> = m
        .connections
        .iter()
        .flat_map(|c| [c.src_path.clone(), c.dst_path.clone()])
        .collect();
    let free = m
        .switches
        .iter()
        .find(|d| d.path == device)
        .into_iter()
        .flat_map(|d| d.ports.iter())
        .find(|p| !used.contains(&p.path))
        .expect("a free port on the device")
        .path
        .clone();
    m.connections[0].dst_path = free;
}

/// Mutations every wiring check must catch.
pub fn standard_mutations() -> Vec<(&'static str, Box<dyn Fn(&mut FabricDef)>)> {
    vec![
        (
            "a removed cable",
            Box::new(|m: &mut FabricDef| {
                m.connections.pop();
            }),
        ),
        (
            "two swapped endpoints",
            Box::new(|m: &mut FabricDef| {
                // Swap the far ends of two cables that share no device.
                let first = m.connections[0].clone();
                let other = m
                    .connections
                    .iter()
                    .position(|c| {
                        device_of(&c.src_path) != device_of(&first.src_path)
                            && device_of(&c.dst_path) != device_of(&first.dst_path)
                            && device_of(&c.src_path) != device_of(&first.dst_path)
                            && device_of(&c.dst_path) != device_of(&first.src_path)
                    })
                    .expect("two disjoint cables");
                let far = m.connections[other].dst_path.clone();
                m.connections[other].dst_path = first.dst_path.clone();
                m.connections[0].dst_path = far;
            }),
        ),
        (
            "a wrong cable length",
            Box::new(|m: &mut FabricDef| {
                m.connections[0].length_nm = Some(fabric_model::Length::from_nm(1_234_000_000));
            }),
        ),
        (
            "a wrong lane count",
            Box::new(|m: &mut FabricDef| {
                m.connections[0].positions += 1;
            }),
        ),
    ]
}

/// Reachable compute ports from the first compute port: the ports of the same fabric plane.
pub fn reachable_compute_ports(f: &FabricDef) -> usize {
    let lowered = lower(f).unwrap();
    let graph = &lowered.graph;
    let first = &f.computes[0].ports[0].path;
    let start = graph.vertex_by_path(first).unwrap().index();
    let reach = ::fabric_analysis::bfs_reachable(graph, start);
    f.computes
        .iter()
        .flat_map(|d| d.ports.iter())
        .filter(|p| reach.is_reachable(graph.vertex_by_path(&p.path).unwrap().index()))
        .count()
}

/// Mutations as the borrowed pairs `assert_rejects` takes.
pub fn refs<'a>(
    m: &'a [(&'static str, Box<dyn Fn(&mut FabricDef)>)],
) -> Vec<(&'static str, &'a dyn Fn(&mut FabricDef))> {
    m.iter().map(|(n, f)| (*n, f.as_ref())).collect()
}
