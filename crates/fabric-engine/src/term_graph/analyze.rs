//! `analyze` on the term model (RT-ARCH-1023): articulation vertices and bridges from the
//! boundary summaries of [`super::connectivity`], with no flat graph. The laws are in
//! `tests/analyze_oracles.rs`.
use super::connectivity::{
    Counts, Cut, CutTarget, Engine, LocalGraph, RunContexts, Signature, TermId, KIND_VERTEX,
};
use super::local_graph::{LocalGraphs, Path};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

pub(crate) mod run_names;
use run_names::RunNames;
std::thread_local! {
    static ARTICULATION_NAME_PROBES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Placed candidates inspected to construct a bounded articulation sample on this thread.
#[doc(hidden)]
pub fn articulation_name_probes() -> usize {
    ARTICULATION_NAME_PROBES.get()
}

mod blocks;
pub use blocks::{
    compact_articulation, unaffected_switch_tier, uniform_leaf_failures, LeafFailures,
};

/// The name of vertex `v` of the part term `t`, as the flat graph names it below the part's own
/// path: `/PIN` for a port and `#crossbar` for the crossbar of the part.
fn local_name(g: &LocalGraphs, t: usize, v: u32) -> String {
    match g.info[t].get(v as usize) {
        Some(info) => match (&info.pin_name, info.pin) {
            (Some(name), _) => format!("/{name}"),
            (None, Some(pin)) => format!("#pin{pin}"),
            (None, None) => "#crossbar".to_owned(),
        },
        None => String::new(),
    }
}

/// The articulation count and at most `limit` physical names in path text order.
pub fn named_articulation_summary(g: &LocalGraphs, limit: usize) -> (u128, Vec<String>) {
    let (count, hits) = articulation_summary(g, limit, &|t, v| local_name(g, t, v));
    let paths = hits
        .iter()
        .map(|hit| {
            let scope = g.name_of(&hit.path);
            let name = local_name(g, hit.term, hit.vertex);
            if scope.is_empty() {
                name.trim_start_matches('/').to_owned()
            } else {
                scope + &name
            }
        })
        .collect();
    (count, paths)
}

/// Articulation vertices of the whole expanded graph, by count (never listed per placement).
///
/// A vertex is an articulation vertex when removing it leaves two or more pieces of its
/// component. Whether a vertex of a term does depends on the term and on how its placement is
/// connected from outside, which is the [`Signature`] of the placement (the partition of the
/// term's ports by the outside, with which classes hold members): never on counts, never on
/// which cell. So the answer for one placement of a term under one signature is computed once
/// and multiplied by the cells that share it. `is_proxy` marks the vertices that stand for a
/// terminal below their term; they are not vertices of the flat graph and never count.
pub fn articulation_count(
    terms: &[LocalGraph],
    root: TermId,
    is_proxy: &dyn Fn(TermId, u32) -> bool,
) -> u128 {
    let mut weighted = terms.to_vec();
    for (term, graph) in weighted.iter_mut().enumerate() {
        graph.weights.extend(
            (0..graph.vertices)
                .filter(|&vertex| !is_proxy(term, vertex))
                .map(|vertex| (vertex, KIND_VERTEX, 0, 1)),
        );
    }
    let mut engine = Engine::for_articulation();
    let mut memo: BTreeMap<(TermId, Signature), u128> = BTreeMap::new();
    let none = Signature { classes: vec![] };
    in_placement(
        &mut engine,
        &weighted,
        root,
        &none,
        &[],
        is_proxy,
        &mut memo,
    )
}

// Boundary ranges may hold a proxy at a spare pin. A cut that leaves
// only a proxy outside the placement did not split a physical component.
fn splits_physical_vertices(cut: &Cut) -> bool {
    cut.parts
        .iter()
        .filter(|part| part.counts.get(&(KIND_VERTEX, 0)).is_some_and(|&n| n > 0))
        .nth(1)
        .is_some()
}

/// Both articulation readers mark every reportable own vertex with
/// `KIND_VERTEX`, including an edgeless child terminal lifted into this term.
/// A term with no such vertex still supplies its children's outside contexts.
fn local_articulation_vertices<'a>(
    engine: &mut Engine,
    terms: &[LocalGraph],
    t: TermId,
    signature: &Signature,
    outside: &[Counts],
    is_proxy: &'a dyn Fn(TermId, u32) -> bool,
) -> impl Iterator<Item = u32> + 'a {
    let graph = &terms[t];
    let has_candidate = graph
        .weights
        .iter()
        .any(|&(_, kind, domain, count)| kind == KIND_VERTEX && domain == 0 && count > 0)
        || graph
            .weight_runs
            .iter()
            .any(|run| run.kind == KIND_VERTEX && run.domain == 0 && run.count > 0 && run.each > 0);
    let cuts = if has_candidate {
        engine.vertex_cuts_under(terms, t, signature, outside)
    } else {
        Vec::new()
    };
    cuts.into_iter().filter_map(move |cut| match cut.target {
        CutTarget::Vertex(v) if !is_proxy(t, v) && splits_physical_vertices(&cut) => Some(v),
        _ => None,
    })
}

/// Articulation vertices inside one placement of `t` with the outside `signature` (its classes'
/// outside counts are `outside`), the placement's own vertices and everything below it.
fn in_placement(
    engine: &mut Engine,
    terms: &[LocalGraph],
    t: TermId,
    signature: &Signature,
    outside: &[super::connectivity::Counts],
    is_proxy: &dyn Fn(TermId, u32) -> bool,
    memo: &mut BTreeMap<(TermId, Signature), u128>,
) -> u128 {
    if let Some(&done) = memo.get(&(t, signature.clone())) {
        return done;
    }
    let mut total =
        local_articulation_vertices(engine, terms, t, signature, outside, is_proxy).count() as u128;
    // What the outside of this placement connects, as the virtual nodes its children see.
    let parent_ctx: Vec<(Vec<u32>, super::connectivity::Counts)> = signature
        .classes
        .iter()
        .zip(outside)
        .filter(|(class, _)| class.wired)
        .map(|(class, counts)| (class.ports.clone(), counts.clone()))
        .collect();
    for (pi, placement) in terms[t].children.iter().enumerate() {
        for ri in 0..placement.runs.len() {
            let contexts = engine.run_contexts(terms, t, pi, ri, &parent_ctx, &[]);
            let mut include = |signature: &Signature, counts: &[Counts], copies: u128| {
                total += copies
                    * in_placement(
                        engine,
                        terms,
                        placement.term,
                        signature,
                        counts,
                        is_proxy,
                        memo,
                    );
            };
            match contexts {
                RunContexts::Shared {
                    cells,
                    signature,
                    counts,
                } => {
                    include(&signature, &counts, u128::from(cells.end - cells.start));
                }
                RunContexts::Listed(contexts) => {
                    for group in &contexts.groups {
                        // An outside signature determines which vertices are cuts.
                        include(
                            &group.signature,
                            &contexts.counts[&group.cells[0]],
                            group.cells.len() as u128,
                        );
                    }
                }
            }
        }
    }
    memo.insert((t, signature.clone()), total);
    total
}

/// Bridges among the addressed edges (cable units) of the expanded graph, as a histogram
/// `required pairs lost -> number of bridges losing that many`.
///
/// A bridge here is an edge whose removal leaves two or more pieces of its component (every
/// edge is its own unit until the engine has `units`). The pairs it loses are, per domain of
/// required members (kind 0), all pairs of the component minus the pairs inside each piece.
/// Those counts depend on the cell (an outside count grows along a stepping run), so this
/// version visits each cell of a group; the closed form in the cell index replaces that walk.
pub fn bridge_histogram(terms: &[LocalGraph], root: TermId) -> BTreeMap<u128, u128> {
    let mut out = BTreeMap::new();
    walk_cuts(terms, root, &mut |_, cut| {
        if !matches!(cut.target, CutTarget::Vertex(_)) && cut.parts.len() >= 2 {
            *out.entry(lost_pairs(cut)).or_default() += 1;
        }
    });
    out
}

fn pairs(m: u128) -> u128 {
    m * m.saturating_sub(1) / 2
}

/// The required pairs a bridge loses: per domain of required members (kind 0), all pairs of the
/// component minus the pairs inside each piece.
fn lost_pairs(cut: &Cut) -> u128 {
    let mut total: BTreeMap<u32, u128> = BTreeMap::new();
    for part in &cut.parts {
        for (&(kind, domain), &m) in &part.counts {
            if kind == 0 {
                *total.entry(domain).or_default() += m;
            }
        }
    }
    let mut lost = total.values().map(|&n| pairs(n)).sum::<u128>();
    for part in &cut.parts {
        lost -= part
            .counts
            .iter()
            .filter(|((kind, _), _)| *kind == 0)
            .map(|(_, &m)| pairs(m))
            .sum::<u128>();
    }
    lost
}

/// What the flat `graph.no_bridges` row counts: the cable units whose loss disconnects the
/// graph, with the pairs each loses, split as the flat check splits them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BridgeReport {
    /// Bridges that separate two parts that each hold a switch: `lost pairs -> bridges`.
    pub fabric: BTreeMap<u128, u128>,
    /// Bridges that separate parts of which one holds no switch (a single-homed endpoint's
    /// attachment): `lost pairs -> bridges`.
    pub attachment: BTreeMap<u128, u128>,
}

impl BridgeReport {
    pub fn fabric_total(&self) -> u128 {
        self.fabric.values().sum()
    }
    pub fn attachment_total(&self) -> u128 {
        self.attachment.values().sum()
    }
    /// Bridges that lose at least one required pair.
    pub fn losing_total(&self) -> u128 {
        self.fabric
            .iter()
            .chain(&self.attachment)
            .filter(|(&lost, _)| lost > 0)
            .map(|(_, &n)| n)
            .sum()
    }
}

/// `graph.no_bridges` from the term model: only cable units are removable (`is_cable` says which
/// edge of a term is a cable, not the forwarding inside a switch, which is a contracted node),
/// and a bridge counts when at least two of the parts it separates hold a required member
/// (kind 0) or a switch (kind 2); it is a fabric bridge when two parts hold a switch.
pub fn cable_bridges(
    terms: &[LocalGraph],
    root: TermId,
    is_cable: &dyn Fn(TermId, u32) -> bool,
) -> BridgeReport {
    let mut report = BridgeReport::default();
    walk_cuts(terms, root, &mut |t, cut| {
        let cable = match cut.target {
            CutTarget::Vertex(_) => false,
            CutTarget::Edge(id) => is_cable(t, id),
            CutTarget::Unit(_) => true,
        };
        if !cable || cut.parts.len() < 2 {
            return;
        }
        let held = |part: &super::connectivity::Part, kind: u8| {
            part.counts.iter().any(|(&(k, _), &m)| k == kind && m > 0)
        };
        let matter = cut
            .parts
            .iter()
            .filter(|part| held(part, 0) || held(part, 2))
            .count();
        if matter < 2 {
            return;
        }
        let switching = cut.parts.iter().filter(|part| held(part, 2)).count();
        let into = if switching >= 2 {
            &mut report.fabric
        } else {
            &mut report.attachment
        };
        *into.entry(lost_pairs(cut)).or_default() += 1;
    });
    report
}

/// Visit every cut of every placement of the expanded graph, once per cell (the closed form
/// over a run replaces the cell walk).
fn walk_cuts(terms: &[LocalGraph], root: TermId, visit: &mut dyn FnMut(TermId, &Cut)) {
    let mut engine = Engine::default();
    let none = Signature { classes: vec![] };
    walk_placement(&mut engine, terms, root, &none, &[], visit);
}

fn walk_placement(
    engine: &mut Engine,
    terms: &[LocalGraph],
    t: TermId,
    signature: &Signature,
    outside: &[super::connectivity::Counts],
    visit: &mut dyn FnMut(TermId, &Cut),
) {
    for cut in engine.cuts_under(terms, t, signature, outside) {
        visit(t, &cut);
    }
    let parent_ctx: Vec<(Vec<u32>, super::connectivity::Counts)> = signature
        .classes
        .iter()
        .zip(outside)
        .filter(|(class, _)| class.wired)
        .map(|(class, counts)| (class.ports.clone(), counts.clone()))
        .collect();
    for (pi, placement) in terms[t].children.iter().enumerate() {
        for ri in 0..placement.runs.len() {
            let contexts = engine.contexts(terms, t, pi, ri, &parent_ctx);
            for group in &contexts.groups {
                for cell in &group.cells {
                    let counts = contexts.counts[cell].clone();
                    walk_placement(
                        engine,
                        terms,
                        placement.term,
                        &group.signature,
                        &counts,
                        visit,
                    );
                }
            }
        }
    }
}

/// What `analyze --reachability` prints under the unrestricted routing, read from the root
/// summary: no component of the flat graph is listed, the components are a histogram by member
/// count per domain with the number of components of each size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReachAny {
    /// Required in-domain pairs that share a component.
    pub reachable_pairs: u128,
    /// Required in-domain pairs: every pair of members of a domain.
    pub required_pairs: u128,
    pub compute: u128,
    pub fully: u128,
    pub partial: u128,
    pub isolated: u128,
    /// The mean over members of the fraction of their domain peers they reach.
    pub average: f64,
}

/// The reachability counts of the whole expanded graph (kind 0 members, by domain).
pub fn reachability_any(terms: &[LocalGraph], root: TermId) -> ReachAny {
    let summary = Engine::default().summarize(terms, root, &[]);
    let mut population: BTreeMap<u32, u128> = BTreeMap::new();
    for (&(kind, domain, size), &n) in &summary.closed_components {
        if kind == 0 {
            *population.entry(domain).or_default() += size * n;
        }
    }
    let mut report = ReachAny {
        reachable_pairs: 0,
        required_pairs: population.values().map(|&n| pairs(n)).sum(),
        compute: population.values().sum(),
        fully: 0,
        partial: 0,
        isolated: 0,
        average: 0.0,
    };
    let mut fraction = 0.0;
    for (&(kind, domain, size), &n) in &summary.closed_components {
        if kind != 0 {
            continue;
        }
        let required = population[&domain];
        report.reachable_pairs += pairs(size) * n;
        let members = size * n;
        let peers = if required > 1 {
            (size - 1) as f64 / (required - 1) as f64
        } else {
            1.0
        };
        fraction += members as f64 * peers;
        if size == required {
            report.fully += members;
        } else if size == 1 {
            report.isolated += members;
        } else {
            report.partial += members;
        }
    }
    if report.compute > 0 {
        report.average = fraction / report.compute as f64;
    }
    report
}

/// An articulation vertex found by [`articulation_first`]: the placement path of its part and the
/// vertex inside the part's term.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApHit {
    pub path: Path,
    pub term: TermId,
    pub vertex: u32,
}

/// The first `limit` articulation vertices in full path text order.
/// `name` supplies the suffix of each vertex, including its leading separator.
pub fn articulation_first(
    g: &LocalGraphs,
    limit: usize,
    name: &dyn Fn(TermId, u32) -> String,
) -> Vec<ApHit> {
    articulation_summary(g, limit, name).1
}

/// Count and sample articulation vertices using one set of physical weights and contexts.
pub fn articulation_summary(
    g: &LocalGraphs,
    limit: usize,
    name: &dyn Fn(TermId, u32) -> String,
) -> (u128, Vec<ApHit>) {
    let mut terms = g.physical_terms();
    let parent_owned = lift_edgeless_child_ports(g, &mut terms);
    let mut engine = Engine::for_articulation();
    let mut memo: BTreeMap<(TermId, Signature), u128> = BTreeMap::new();
    let mut out = Vec::new();
    let none = Signature { classes: vec![] };
    let proxy = |t: TermId, v: u32| g.is_proxy(t, v) && !parent_owned[t].contains_key(&v);
    let placed_name = |t: TermId, v: u32| match parent_owned[t].get(&v) {
        Some(&(placement, cell, vertex)) => {
            let child = &terms[t].children[placement];
            let path = &g.cell_names[t][g.cell_of(t, placement, cell) as usize];
            format!("/{path}{}", name(child.term, vertex))
        }
        None => name(t, v),
    };
    let count = in_placement(&mut engine, &terms, g.root, &none, &[], &proxy, &mut memo);
    list_placement(
        &mut engine,
        &terms,
        g,
        g.root,
        &none,
        &[],
        &proxy,
        &placed_name,
        &mut memo,
        &mut Path::new(),
        limit,
        &mut out,
    );
    let hits = out
        .into_iter()
        .map(|(_, mut hit)| {
            if let Some(&(placement, cell, vertex)) = parent_owned[hit.term].get(&hit.vertex) {
                hit.path.push((placement, cell));
                hit.term = terms[hit.term].children[placement].term;
                hit.vertex = vertex;
            }
            hit
        })
        .collect();
    (count, hits)
}

/// Each port of an edgeless leaf is a separate physical vertex. Test its
/// removal where the parent wires that vertex, and detach the child's copy
/// so it cannot contribute a surviving piece after removal. An exported
/// proxy can also separate physical pieces. The outside summary still joins
/// the surviving boundary ports according to their external connectivity.
fn lift_edgeless_child_ports(
    g: &LocalGraphs,
    terms: &mut [LocalGraph],
) -> Vec<BTreeMap<u32, (usize, u64, u32)>> {
    let mut lifted = vec![BTreeMap::new(); terms.len()];
    for (t, local) in terms.iter_mut().enumerate() {
        if !g.vertex_aliases[t].is_empty() {
            continue;
        }
        for (placement, child) in local.children.iter_mut().enumerate() {
            let shape = &g.terms[child.term];
            let mut ports = BTreeSet::new();
            if shape.vertices != g.own_vertices[child.term]
                || shape.ports.is_empty()
                || !shape.children.is_empty()
                || !shape.edges.is_empty()
                || !shape.edge_runs.is_empty()
                || !shape.ranked_edges.is_empty()
                || shape.ports.iter().any(|&vertex| !ports.insert(vertex))
            {
                continue;
            }
            for run in &mut child.runs {
                for (&leaf_vertex, wire) in shape.ports.iter().zip(&mut run.wires) {
                    let Some(binding) = *wire else { continue };
                    let resolve = |offset: u64| -> Option<(u32, u64)> {
                        let vertex = u32::try_from(
                            i128::from(binding.base)
                                + i128::from(binding.step) * i128::from(offset),
                        )
                        .ok()?;
                        let cell = run.start.checked_add(offset)?;
                        (g.wired_child(t, vertex) == Some((placement, cell, leaf_vertex)))
                            .then_some((vertex, cell))
                    };
                    let Some(targets) = (0..run.len).map(resolve).collect::<Option<Vec<_>>>()
                    else {
                        continue;
                    };
                    for (vertex, cell) in targets {
                        lifted[t].insert(vertex, (placement, cell, leaf_vertex));
                        local.weights.push((vertex, KIND_VERTEX, 0, 1));
                    }
                    *wire = None;
                }
            }
        }
    }
    lifted
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term_graph::local_graph::{End, InternalEdge, InternalEnd, TermRows, VertexRow};

    #[test]
    fn a_proxy_only_parent_still_checks_descendant_articulation() {
        use super::super::connectivity::{Placement, Wire, WireRun};
        for owns_junction in [false, true] {
            let own_vertices = (0..5).filter(|&v| owns_junction && v == 4);
            let terms = [
                LocalGraph {
                    vertices: 5,
                    edges: vec![(0, 4, 0), (4, 2, 1)],
                    weights: own_vertices.map(|v| (v, KIND_VERTEX, 0, 1)).collect(),
                    children: vec![Placement {
                        term: 1,
                        cells: 2,
                        runs: vec![WireRun {
                            start: 0,
                            len: 2,
                            wires: vec![
                                Some(Wire { base: 0, step: 2 }),
                                Some(Wire { base: 1, step: 2 }),
                            ],
                        }],
                    }],
                    ..Default::default()
                },
                LocalGraph {
                    vertices: 3,
                    edges: vec![(0, 2, 0), (2, 1, 1)],
                    ports: vec![0, 1],
                    weights: (0..3).map(|v| (v, KIND_VERTEX, 0, 1)).collect(),
                    ..Default::default()
                },
            ];
            let mut direct = vec![vec![2], vec![2], vec![0, 1], vec![5], vec![5], vec![3, 4]];
            if owns_junction {
                direct[0].push(6);
                direct[3].push(6);
                direct.push(vec![0, 3]);
            } else {
                direct[0].push(3);
                direct[3].push(0);
            }
            let expected =
                fabric_analysis::connectivity::articulation_points_by(direct.len(), |vertex| {
                    &direct[vertex as usize]
                });
            assert_eq!(expected.len(), 4 + usize::from(owns_junction));
            let hides = |term, vertex| term == 0 && (vertex != 4 || !owns_junction);
            let mut engine = Engine::default();
            let mut memo = BTreeMap::new();
            let count = in_placement(
                &mut engine,
                &terms,
                0,
                &Signature {
                    classes: Vec::new(),
                },
                &[],
                &hides,
                &mut memo,
            );
            assert_eq!(count, expected.len() as u128);
            assert_eq!(
                memo[&(
                    0,
                    Signature {
                        classes: Vec::new()
                    }
                )],
                count
            );
            assert_eq!(engine.walked, if owns_junction { 4 } else { 2 });
        }
    }

    #[test]
    fn a_full_articulation_sample_skips_later_shared_subtrees() {
        use std::cell::Cell;
        let holder = TermRows {
            id: 0,
            cells: vec![1, 1, 2, 2],
            cell_names: ["z0", "z1", "a0", "a1"].map(String::from).into(),
            ..Default::default()
        };
        let path = |id| TermRows {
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
        let graph = LocalGraphs::from_owned_rows(vec![holder, path(1), path(2)], 0).unwrap();
        let later = graph.ids[&1];
        let visited = Cell::new(0);
        let (count, hits) = articulation_summary(&graph, 1, &|term, _| {
            if term == later {
                visited.set(visited.get() + 1);
            }
            "/middle".into()
        });
        assert_eq!(count, 4);
        assert_eq!(hits.len(), 1);
        assert_eq!(graph.name_of(&hits[0].path), "a0");
        assert_eq!(
            visited.get(),
            0,
            "the entire z subtree sorts after the complete result"
        );
    }

    #[test]
    fn shared_articulation_samples_order_complete_names_not_cell_prefixes() {
        let cell_names: Vec<_> = ["rack", "rack-aux", "rack[2]", "rack[10]"]
            .into_iter()
            .map(str::to_owned)
            .chain((0..128).map(|i| format!("spare[{i}]")))
            .collect();
        let holder = TermRows {
            id: 0,
            cells: vec![1; cell_names.len()],
            cell_names: cell_names.clone(),
            ..Default::default()
        };
        let child = TermRows {
            id: 1,
            vertices: (0..4)
                .map(|idx| VertexRow {
                    idx,
                    ..Default::default()
                })
                .collect(),
            forwarding: vec![(0, 1), (1, 2), (2, 3)],
            ..Default::default()
        };
        let graph = LocalGraphs::from_owned_rows(vec![holder.clone(), child.clone()], 0).unwrap();
        let pin = |vertex| ["/end-a", "/first", "/second", "/end-b"][vertex as usize];
        let mut adjacency = vec![Vec::new(); 4 * cell_names.len()];
        for base in (0..adjacency.len()).step_by(4) {
            for a in base..base + 3 {
                adjacency[a].push((a + 1) as u32);
                adjacency[a + 1].push(a as u32);
            }
        }
        let mut expected: Vec<_> =
            fabric_analysis::connectivity::articulation_points_by(adjacency.len(), |vertex| {
                &adjacency[vertex as usize]
            })
            .into_iter()
            .map(|vertex| cell_names[vertex as usize / 4].clone() + pin(vertex % 4))
            .collect();
        expected.sort_unstable();
        assert_eq!(expected[0], "rack-aux/first");
        for limit in [1, 2, 10] {
            let before = articulation_name_probes();
            let indexed = run_names::indexed_local_name_rows();
            let (count, hits) =
                articulation_summary(&graph, limit, &|_, vertex| pin(vertex).into());
            let probes = articulation_name_probes() - before;
            let names: Vec<_> = hits
                .iter()
                .map(|hit| graph.name_of(&hit.path) + pin(hit.vertex))
                .collect();
            assert_eq!(count, expected.len() as u128);
            assert_eq!(names, expected[..limit]);
            assert!(
                probes <= limit + 2,
                "selecting {limit} of {} names probed {probes} equivalent placements",
                cell_names.len()
            );
            let setup = run_names::indexed_local_name_rows() - indexed;
            assert_eq!(setup, if limit == 1 { 132 } else { 0 });
            eprintln!("SHARED_AP limit={limit} own_index_rows={setup} placed_candidates={probes}");
        }

        // Both typed parents are visited: bare `parent` sorts first but its
        // first complete witness is later than the other parent's spelling.
        let parent = |id| TermRows {
            id,
            cells: vec![0],
            cell_names: vec!["site".to_owned()],
            ..Default::default()
        };
        let outer = TermRows {
            id: 4,
            cells: vec![2, 3],
            cell_names: vec!["parent".to_owned(), "parent-alt".to_owned()],
            ..Default::default()
        };
        let graph =
            LocalGraphs::from_owned_rows(vec![outer, parent(2), parent(3), holder, child], 4)
                .unwrap();
        let mut independent: Vec<_> = ["parent", "parent-alt"]
            .into_iter()
            .flat_map(|parent| {
                expected
                    .iter()
                    .map(move |name| format!("{parent}/site/{name}"))
            })
            .collect();
        independent.sort_unstable();
        let before = articulation_name_probes();
        let indexed = run_names::indexed_local_name_rows();
        let (count, hits) = articulation_summary(&graph, 1, &|_, vertex| pin(vertex).into());
        let actual = graph.name_of(&hits[0].path) + pin(hits[0].vertex);
        assert_eq!(
            (count, &actual),
            (independent.len() as u128, &independent[0])
        );
        assert_eq!(run_names::indexed_local_name_rows() - indexed, 132);
        let probes = articulation_name_probes() - before;
        assert_eq!(probes, 4);
        eprintln!("SHARED_AP_TWO_PARENTS own_index_rows=132 placed_candidates={probes}");
    }

    #[test]
    fn an_exported_terminal_of_an_edgeless_leaf_fails_at_its_parent() {
        let vertex = |idx, name: &str| VertexRow {
            idx,
            pin: Some(idx),
            pin_name: Some(name.to_owned()),
            ..Default::default()
        };
        let terminal = |path: &[u32], pin| {
            InternalEnd::Terminal(End {
                path: path.into(),
                pin,
            })
        };
        let edge = |a, b| InternalEdge {
            a,
            b,
            attrs: Default::default(),
        };
        let leaf = TermRows {
            id: 2,
            vertices: vec![vertex(0, "spare"), vertex(1, "feed")],
            ..Default::default()
        };
        let rack = TermRows {
            id: 1,
            vertices: vec![vertex(0, "inside"), vertex(1, "unused")],
            cells: vec![2],
            cell_names: vec!["part".into()],
            internal_edges: vec![
                edge(terminal(&[], 0), terminal(&[0], 1)),
                edge(terminal(&[], 1), terminal(&[0], 0)),
            ],
            ..Default::default()
        };
        for bypass in [false, true] {
            let mut root = TermRows {
                id: 0,
                vertices: vec![vertex(0, "outside")],
                cells: vec![1],
                cell_names: vec!["rack".into()],
                internal_edges: vec![edge(terminal(&[], 0), terminal(&[0, 0], 1))],
                ..Default::default()
            };
            let mut adjacency = vec![vec![2], vec![2], vec![0, 1], vec![4], vec![3]];
            if bypass {
                root.internal_edges
                    .push(edge(terminal(&[], 0), terminal(&[0], 0)));
                adjacency[0].push(1);
                adjacency[1].push(0);
            }
            let physical = [
                "outside",
                "rack/inside",
                "rack/part/feed",
                "rack/part/spare",
                "rack/unused",
            ];
            let expected =
                fabric_analysis::connectivity::articulation_points_by(adjacency.len(), |vertex| {
                    &adjacency[vertex as usize]
                });
            let paths = expected
                .iter()
                .map(|&vertex| physical[vertex as usize].to_owned())
                .collect();
            let graph = LocalGraphs::from_rows(&[root, rack.clone(), leaf.clone()], 0).unwrap();
            assert_eq!(
                named_articulation_summary(&graph, 10),
                (expected.len() as u128, paths)
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn list_placement(
    engine: &mut Engine,
    terms: &[LocalGraph],
    g: &LocalGraphs,
    t: TermId,
    signature: &Signature,
    outside: &[Counts],
    is_proxy: &dyn Fn(TermId, u32) -> bool,
    name: &dyn Fn(TermId, u32) -> String,
    memo: &mut BTreeMap<(TermId, Signature), u128>,
    prefix: &mut Path,
    limit: usize,
    out: &mut Vec<(String, ApHit)>,
) {
    if limit == 0 {
        return;
    }
    if in_placement(engine, terms, t, signature, outside, is_proxy, memo) == 0 {
        return;
    }
    let scope = g.name_of(prefix);
    let own = local_articulation_vertices(engine, terms, t, signature, outside, is_proxy);
    for v in own {
        let suffix = name(t, v);
        let label = if scope.is_empty() {
            suffix.trim_start_matches('/').to_owned()
        } else {
            format!("{scope}{suffix}")
        };
        insert_hit(
            out,
            limit,
            label,
            ApHit {
                path: prefix.clone(),
                term: t,
                vertex: v,
            },
        );
    }
    let parent_ctx: Vec<(Vec<u32>, Counts)> = signature
        .classes
        .iter()
        .zip(outside)
        .filter(|(class, _)| class.wired)
        .map(|(class, counts)| (class.ports.clone(), counts.clone()))
        .collect();
    // A child's path is a lower bound on every name in that subtree.
    // Merge the local hits and child subtrees into a bounded ordered sample.
    let mut cells = Vec::new();
    for (pi, placement) in terms[t].children.iter().enumerate() {
        for ri in 0..placement.runs.len() {
            match engine.run_contexts(terms, t, pi, ri, &parent_ctx, &[]) {
                RunContexts::Shared {
                    cells: shared,
                    signature,
                    counts,
                } => {
                    let least = match shared.end - shared.start {
                        0 => None,
                        1 => Some(shared.start),
                        _ => RunNames::new(g, t, pi, shared.clone()).least(),
                    };
                    if let Some(cell) = least {
                        let index = g.cell_of(t, pi, cell) as usize;
                        cells.push((index, pi, shared, signature, counts));
                    }
                }
                RunContexts::Listed(contexts) => {
                    for group in &contexts.groups {
                        for &cell in &group.cells {
                            cells.push((
                                g.cell_of(t, pi, cell) as usize,
                                pi,
                                cell..cell + 1,
                                group.signature.clone(),
                                contexts.counts[&cell].clone(),
                            ));
                        }
                    }
                }
            }
        }
    }
    cells.sort_unstable_by(|a, b| g.cell_names[t][a.0].cmp(&g.cell_names[t][b.0]));
    for (index, pi, range, sig, counts) in cells {
        let child = &g.cell_names[t][index];
        let lower = if scope.is_empty() {
            child.clone()
        } else {
            format!("{scope}/{child}")
        };
        if out.len() == limit && out.last().is_some_and(|(last, _)| &lower >= last) {
            break;
        }
        let cell = range.start;
        prefix.push((pi, cell));
        if range.end - cell == 1 {
            list_placement(
                engine,
                terms,
                g,
                terms[t].children[pi].term,
                &sig,
                &counts,
                is_proxy,
                name,
                memo,
                prefix,
                limit,
                out,
            );
            prefix.pop();
            continue;
        }
        // All cells in a shared context have identical articulation suffixes.
        // Only enter a representative after its best possible name can qualify.
        let representative = g.name_of(prefix);
        let mut hits = Vec::new();
        list_placement(
            engine,
            terms,
            g,
            terms[t].children[pi].term,
            &sig,
            &counts,
            is_proxy,
            name,
            memo,
            prefix,
            limit,
            &mut hits,
        );
        prefix.pop();
        merge_shared_hits(
            &RunNames::new(g, t, pi, range),
            pi,
            prefix.len(),
            &scope,
            &representative,
            &hits,
            limit,
            out,
        );
    }
}

fn insert_hit(out: &mut Vec<(String, ApHit)>, limit: usize, label: String, hit: ApHit) {
    let at = out.partition_point(|(prior, _)| prior <= &label);
    if at < limit {
        out.insert(at, (label, hit));
        out.truncate(limit);
    }
}

fn merge_shared_hits(
    names: &RunNames<'_>,
    placement: usize,
    depth: usize,
    parent: &str,
    representative: &str,
    hits: &[(String, ApHit)],
    limit: usize,
    out: &mut Vec<(String, ApHit)>,
) {
    let Some((first, _)) = hits.first() else {
        return;
    };
    let first = first
        .strip_prefix(representative)
        .expect("hit under its sampled cell");
    // Bare names bound the first complete hit. Extend only enough of them to
    // settle the next minimum, including cell names that prefix another cell.
    let mut remaining = names.ordered().peekable();
    let mut pending = BinaryHeap::<Reverse<(String, u64)>>::new();
    for _ in 0..limit {
        while let Some(&next) = remaining.peek() {
            let bare = names.name(next);
            if pending
                .peek()
                .is_some_and(|Reverse((first, _))| bare > first.as_str())
            {
                break;
            }
            remaining.next();
            ARTICULATION_NAME_PROBES.set(articulation_name_probes() + 1);
            pending.push(Reverse((format!("{bare}{first}"), next)));
        }
        let Some(Reverse((_, cell))) = pending.pop() else {
            break;
        };
        let cell_scope = if parent.is_empty() {
            names.name(cell).to_owned()
        } else {
            format!("{parent}/{}", names.name(cell))
        };
        for (label, hit) in hits {
            let suffix = label
                .strip_prefix(representative)
                .expect("hit under its sampled cell");
            let mut hit = hit.clone();
            hit.path[depth] = (placement, cell);
            insert_hit(out, limit, cell_scope.clone() + suffix, hit);
        }
    }
}
