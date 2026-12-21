//! CableGraph incidence for a term's named route units.
use super::super::connectivity::{EdgeRun, LocalGraph};
use std::collections::BTreeMap;

/// Connect every endpoint of a multi-lane unit to one unweighted cut vertex.
/// A one-lane unit is equivalent to its original edge. The caller holds the
/// physical graph separately and uses this projection for bridge cuts only.
pub(super) fn connect(
    row: &mut LocalGraph,
    representatives: &BTreeMap<u64, u64>,
) -> Option<BTreeMap<u32, u64>> {
    if representatives.is_empty() {
        let has_units = !row.units.is_empty()
            || row.edge_runs.iter().any(|run| run.unit.is_some())
            || !row.ranked_edges.is_empty();
        return (!has_units).then(BTreeMap::new);
    }
    let mut counts = BTreeMap::<u64, u64>::new();
    let mut count = |unit, lanes| {
        let representative = *representatives.get(&unit)?;
        let count = counts.entry(representative).or_default();
        *count = count.checked_add(lanes)?;
        Some(())
    };
    for &(_, key) in &row.units {
        count(key, 1)?;
    }
    for run in row.edge_runs.iter().filter(|run| run.unit.is_some()) {
        unit_blocks(*run, |key, block| {
            count(key, block.count.checked_mul(block.outer)?)
        })?;
    }
    for run in &row.ranked_edges {
        for key in run.unit_keys() {
            count(key, 1)?;
        }
    }
    let mut hubs = BTreeMap::new();
    for (key, lanes) in counts {
        if lanes > 1 {
            hubs.insert(key, row.vertices);
            row.vertices = row.vertices.checked_add(1)?;
        }
    }
    if hubs.is_empty() {
        return Some(BTreeMap::new());
    }
    let hub = |unit: u64| hubs.get(&representatives[&unit]).copied();
    let mut next = next_edge(row)?;

    let mut explicit = BTreeMap::new();
    for (id, unit) in std::mem::take(&mut row.units) {
        if let Some(vertex) = hub(unit) {
            if explicit.insert(id, vertex).is_some() {
                return None;
            }
        }
    }
    let mut edges = Vec::with_capacity(row.edges.len());
    let mut append = |a, b, vertex, edges: &mut Vec<_>| {
        for endpoint in [a, b] {
            edges.push((endpoint, vertex, u32::try_from(next).ok()?));
            next += 1;
        }
        Some(())
    };
    for (a, b, id) in std::mem::take(&mut row.edges) {
        if let Some(vertex) = explicit.remove(&id) {
            append(a, b, vertex, &mut edges)?;
        } else {
            edges.push((a, b, id));
        }
    }
    if !explicit.is_empty() {
        return None;
    }
    for run in std::mem::take(&mut row.ranked_edges) {
        for ((a, b, id), key) in run.rows().zip(run.unit_keys()) {
            if let Some(vertex) = hub(key) {
                append(a, b, vertex, &mut edges)?;
            } else {
                edges.push((a, b, id));
            }
        }
    }
    row.edges = edges;
    for run in std::mem::take(&mut row.edge_runs) {
        if run.unit.is_none() {
            row.edge_runs.push(run);
            continue;
        }
        unit_blocks(run, |key, block| {
            let Some(vertex) = hub(key) else {
                row.edge_runs.push(EdgeRun {
                    unit: None,
                    ..block
                });
                return Some(());
            };
            let n = block.count.checked_mul(block.outer)?;
            for (base, step, outer) in [
                (block.a_base, block.a_step, block.a_outer),
                (block.b_base, block.b_step, block.b_outer),
            ] {
                let first = u32::try_from(next).ok()?;
                next = next.checked_add(n)?;
                u32::try_from(next.checked_sub(1)?).ok()?;
                row.edge_runs.push(EdgeRun {
                    a_base: base,
                    a_step: step,
                    a_outer: outer,
                    b_base: i64::from(vertex),
                    b_step: 0,
                    b_outer: 0,
                    id_base: i64::from(first),
                    id_step: 1,
                    id_outer: i64::try_from(block.count).ok()?,
                    unit: None,
                    ..block
                });
            }
            Some(())
        })?;
    }
    Some(
        hubs.into_iter()
            .map(|(key, vertex)| (vertex, key))
            .collect(),
    )
}

/// Only the axes changing cable identity are enumerated. The remaining lane
/// axes still describe an affine block, even for a large multi-ended unit.
fn unit_blocks(run: EdgeRun, mut visit: impl FnMut(u64, EdgeRun) -> Option<()>) -> Option<()> {
    let unit = run.unit?;
    let n = if unit.step == 0 { 1 } else { run.count };
    let outer = if unit.outer == 0 { 1 } else { run.outer };
    for j in 0..i64::try_from(outer).ok()? {
        for i in 0..i64::try_from(n).ok()? {
            let base = |base: i64, step: i64, outer: i64| {
                base.checked_add(step.checked_mul(i)?)?
                    .checked_add(outer.checked_mul(j)?)
            };
            let key = unit
                .base
                .wrapping_add(unit.step.wrapping_mul(i) as u64)
                .wrapping_add(unit.outer.wrapping_mul(j) as u64);
            visit(
                key,
                EdgeRun {
                    count: if unit.step == 0 { run.count } else { 1 },
                    outer: if unit.outer == 0 { run.outer } else { 1 },
                    a_base: base(run.a_base, run.a_step, run.a_outer)?,
                    b_base: base(run.b_base, run.b_step, run.b_outer)?,
                    id_base: base(run.id_base, run.id_step, run.id_outer)?,
                    ..run
                },
            )?;
        }
    }
    Some(())
}

fn next_edge(row: &LocalGraph) -> Option<u64> {
    let mut next = row
        .edges
        .iter()
        .map(|&(_, _, id)| u64::from(id) + 1)
        .max()
        .unwrap_or(0);
    for run in &row.edge_runs {
        let extent =
            |n: u64, step: i64| i128::from(n.checked_sub(1)?).checked_mul(i128::from(step.max(0)));
        let max = i128::from(run.id_base)
            .checked_add(extent(run.count, run.id_step)?)?
            .checked_add(extent(run.outer, run.id_outer)?)?;
        next = next.max(u64::from(u32::try_from(max).ok()?) + 1);
    }
    for run in &row.ranked_edges {
        next = next.max(u64::from(run.id_base).checked_add(run.count())?);
    }
    Some(next)
}

#[cfg(test)]
mod tests {
    use super::{
        super::{
            fold_bridges, required_pair_losses, Groups, LocalGraphs, RouteLabels, KIND_ENDPOINT,
            KIND_SWITCH, OTHER_INSTANCE_ENDPOINT,
        },
        *,
    };
    use crate::term_graph::connectivity::{
        CutTarget, Engine, Placement, RankedEdgeRun, UnitKey, Wire, WireRun,
    };
    use fabric_analysis::cable_cuts::{cable_bridges, CableBridgeKind, CableGraph};
    use fabric_model::affine::AffN;
    use std::collections::BTreeSet;

    #[test]
    fn grouped_routes_match_multiterminal_flat_bridge_incidence() {
        for both_multi in [true, false] {
            let other = if both_multi {
                vec![2, 3, 4, 5]
            } else {
                vec![2, 4]
            };
            let flat = CableGraph::from_contracted(
                vec![false, false, false, false, true, true],
                vec![("10".into(), vec![0, 1, 4, 5]), ("20".into(), other)],
                vec![(0, 0), (1, 1), (2, 0), (3, 1)],
                2,
                0,
            );
            let expected: BTreeMap<_, _> = cable_bridges(&flat)
                .into_iter()
                .map(|bridge| {
                    (
                        bridge.label.parse::<u64>().unwrap(),
                        (
                            bridge.kind,
                            bridge
                                .lost_pairs_by_domain
                                .into_iter()
                                .map(|(domain, pairs)| (domain, u128::from(pairs)))
                                .collect::<Vec<_>>(),
                        ),
                    )
                })
                .collect();
            assert_eq!(
                expected[&10].0,
                if both_multi {
                    CableBridgeKind::EndpointAttachment
                } else {
                    CableBridgeKind::Fabric
                }
            );
            let accepted = |graph: LocalGraph, hubs: &BTreeMap<_, _>, broken| {
                Engine::default()
                    .cuts_in(&[graph], 0, None)
                    .into_iter()
                    .filter_map(|cut| {
                        let unit = match cut.target {
                            CutTarget::Vertex(id) => *hubs.get(&id)?,
                            CutTarget::Edge(2) if !both_multi => 20,
                            CutTarget::Unit(key) if broken => key,
                            _ => return None,
                        };
                        let switches = |part: &&crate::term_graph::connectivity::Part| {
                            part.counts.contains_key(&(KIND_SWITCH, 0))
                        };
                        let matters = |part: &&crate::term_graph::connectivity::Part| {
                            switches(part)
                                || part.counts.keys().any(|&(kind, _)| {
                                    matches!(kind, KIND_ENDPOINT | OTHER_INSTANCE_ENDPOINT)
                                })
                        };
                        if cut.parts.iter().filter(matters).count() < 2 {
                            return None;
                        }
                        let kind = if cut.parts.iter().filter(switches).count() >= 2 {
                            CableBridgeKind::Fabric
                        } else {
                            CableBridgeKind::EndpointAttachment
                        };
                        let losses = required_pair_losses(
                            &cut,
                            &BTreeMap::new(),
                            &BTreeSet::new(),
                            &Groups::default(),
                        );
                        Some((unit, (kind, losses)))
                    })
                    .collect::<BTreeMap<_, _>>()
            };
            for representation in ["explicit", "affine", "ranked"] {
                let mut graph = LocalGraph {
                    vertices: 6,
                    weights: vec![
                        (0, KIND_ENDPOINT, 0, 1),
                        (1, KIND_ENDPOINT, 1, 1),
                        (2, KIND_ENDPOINT, 0, 1),
                        (3, KIND_ENDPOINT, 1, 1),
                        (4, KIND_SWITCH, 0, 1),
                        (5, KIND_SWITCH, 0, 1),
                    ],
                    ..Default::default()
                };
                let copies = if both_multi { 2 } else { 1 };
                match representation {
                    "explicit" => {
                        graph.edges.extend([(0, 4, 0), (1, 5, 1)]);
                        graph.units.extend([(0, 10), (1, 10)]);
                        if both_multi {
                            graph.edges.extend([(2, 4, 2), (3, 5, 3)]);
                            graph.units.extend([(2, 20), (3, 20)]);
                        }
                    }
                    "affine" => graph.edge_runs.push(EdgeRun {
                        count: 2,
                        outer: copies,
                        a_base: 0,
                        a_step: 1,
                        a_outer: 2,
                        b_base: 4,
                        b_step: 1,
                        b_outer: 0,
                        id_base: 0,
                        id_step: 1,
                        id_outer: 2,
                        unit: Some(UnitKey {
                            base: 10,
                            step: 0,
                            outer: 10,
                        }),
                    }),
                    _ => graph.ranked_edges.push(RankedEdgeRun {
                        dim: vec![2, copies],
                        a: AffN {
                            base: 0,
                            coef: vec![1, 2],
                        },
                        b: AffN {
                            base: 4,
                            coef: vec![1, 0],
                        },
                        id_base: 0,
                        unit: AffN {
                            base: 10,
                            coef: vec![0, 10],
                        },
                        lane: AffN {
                            base: 0,
                            coef: vec![1, 0],
                        },
                    }),
                }
                if !both_multi {
                    graph.edges.push((2, 4, 2));
                    graph.units.push((2, 20));
                }
                if both_multi {
                    assert_ne!(accepted(graph.clone(), &BTreeMap::new(), true), expected);
                }
                assert!(connect(&mut graph.clone(), &BTreeMap::from([(10, 10)])).is_none());
                let hubs = connect(&mut graph, &BTreeMap::from([(10, 10), (20, 20)])).unwrap();
                if representation == "affine" {
                    assert_eq!(graph.edge_runs.len(), if both_multi { 4 } else { 2 });
                    assert!(graph.edge_runs.iter().all(|run| run.count == 2));
                }
                assert_eq!(accepted(graph, &hubs, false), expected, "{representation}");
            }
        }
    }

    #[test]
    fn bridge_hubs_fold_repeated_scopes_with_distinct_outside_paths() {
        let child = LocalGraph {
            vertices: 6,
            edges: vec![(0, 4, 0), (1, 5, 1), (2, 4, 2), (2, 4, 3)],
            units: vec![(0, 10), (1, 11), (2, 20), (3, 20)],
            weights: vec![
                (0, KIND_ENDPOINT, 0, 1),
                (1, KIND_ENDPOINT, 1, 1),
                (2, KIND_ENDPOINT, 0, 1),
                (4, KIND_SWITCH, 0, 1),
                (5, KIND_SWITCH, 0, 1),
            ],
            ports: vec![4, 5],
            ..Default::default()
        };
        let sites = ["pods[9]", "pods[2]", "pods[3]"];
        let wire = |base| Some(Wire { base, step: 0 });
        let mut graph = LocalGraphs::default();
        graph.root = 1;
        graph.info = vec![vec![], vec![]];
        graph.edge_attrs = vec![BTreeMap::new(), BTreeMap::new()];
        graph.spans = vec![Default::default(), Default::default()];
        graph.members = vec![vec![], vec![vec![0, 1, 2]]];
        graph.cell_names = vec![vec![], sites.iter().map(ToString::to_string).collect()];
        graph.terms = vec![
            child,
            LocalGraph {
                vertices: 4,
                children: vec![Placement {
                    term: 0,
                    cells: 3,
                    runs: vec![
                        WireRun {
                            start: 0,
                            len: 1,
                            wires: vec![wire(0), wire(0)],
                        },
                        WireRun {
                            start: 1,
                            len: 1,
                            wires: vec![wire(1), wire(2)],
                        },
                        WireRun {
                            start: 2,
                            len: 1,
                            wires: vec![wire(3), wire(3)],
                        },
                    ],
                }],
                ..Default::default()
            },
        ];

        let names = BTreeMap::from([
            (10, vec!["breakout".to_string()]),
            (11, vec!["breakout".to_string()]),
            (20, vec!["uplink".to_string()]),
        ]);
        let labels = RouteLabels {
            names: vec![names, BTreeMap::new()],
            representatives: vec![
                BTreeMap::from([(10, 10), (11, 10), (20, 20)]),
                BTreeMap::new(),
            ],
            shared: vec![0, 0],
        };
        let scope = BTreeMap::from([(0, 0), (1, 0)]);
        let before = Engine::default()
            .summarize(&graph.terms, graph.root, &[])
            .closed_by_counts;
        let actual = fold_bridges(&graph, 10, &[], None, labels, &scope, true).unwrap();
        let mut switches = Vec::new();
        let mut units = Vec::new();
        let mut members = Vec::new();
        for (copy, name) in sites.into_iter().enumerate() {
            let node = switches.len();
            let leaf = node + 3;
            let peer = if copy == 1 { leaf + 1 } else { leaf };
            switches.extend([false, false, false, true]);
            if copy == 1 {
                switches.push(true);
            }
            units.push((format!("{name}/breakout"), vec![node, node + 1, leaf, peer]));
            units.push((format!("{name}/uplink"), vec![node + 2, leaf]));
            members.extend([
                (node, (copy * 2) as u32),
                (node + 2, (copy * 2) as u32),
                (node + 1, (copy * 2 + 1) as u32),
            ]);
        }
        let flat = CableGraph::from_contracted(switches, units, members, 6, 0);
        let expected = cable_bridges(&flat);
        let held = |rows: &[super::super::Bridge]| {
            rows.iter()
                .map(|row| (row.label(), row.pairs()))
                .collect::<Vec<_>>()
        };
        let reference = |kind| {
            expected
                .iter()
                .filter(|row| row.kind == kind)
                .map(|row| (row.label.clone(), u128::from(row.lost_required_pairs)))
                .collect::<Vec<_>>()
        };
        assert_eq!((actual.fabric, actual.attachment), (1, 5));
        assert_eq!(
            held(&actual.fabric_sample),
            reference(CableBridgeKind::Fabric)
        );
        assert_eq!(
            held(&actual.attachment_sample),
            reference(CableBridgeKind::EndpointAttachment)
        );
        assert_eq!(actual.fabric_sample[0].label(), "pods[2]/breakout");
        assert_eq!(
            Engine::default()
                .summarize(&graph.terms, graph.root, &[])
                .closed_by_counts,
            before
        );
        assert_eq!(graph.terms[0].vertices, 6);
    }
}
