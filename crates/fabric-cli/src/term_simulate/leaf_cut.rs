//! Exact ordinary data-domain cuts at singly attached compute terminals.
use super::{
    terminal_member, Addr, BTreeMap, BTreeSet, Distances, Domain, LocalGraphs, Result, Target,
    Terminal, KIND_ENDPOINT,
};
use crate::cmd::LostDevices;
use fabric_engine::term_graph::physical_hops::scoped_component_weights;
use fabric_model::stage_timing::mark;

pub(super) fn isolate_leaves(
    graphs: &LocalGraphs,
    cuts: &[Addr],
) -> Result<Option<(u128, LostDevices)>> {
    // Multiplying component sizes assumes every member can reach every other member.
    if graphs.has_directed_edges() {
        return Ok(None);
    }
    mark("simulate_start_leaf_proof");
    let topology = Distances::new(graphs);
    let mut addressed = BTreeMap::<Terminal, Domain>::new();
    let mut seen = BTreeSet::new();
    for cut in cuts {
        let Target::Edge(edge) = cut.target else {
            return Ok(None);
        };
        if !seen.insert((&cut.path, edge)) {
            continue;
        }
        let Some((a, b)) = topology.edge_ends(&cut.path, edge) else {
            return Ok(None);
        };
        if a == b {
            return Ok(None);
        }
        let mut leaf = None;
        for at in [&a, &b] {
            if !topology.has_only_edge(at, &cut.path, edge) {
                continue;
            }
            if let Some((domain, false)) = terminal_member(graphs, &topology, at)? {
                if leaf.replace((at.clone(), domain)).is_some() {
                    return Ok(None);
                }
            }
        }
        let Some((at, domain)) = leaf else {
            return Ok(None);
        };
        if addressed.insert(at, domain).is_some() {
            return Ok(None);
        }
    }
    let Some(first) = addressed.first_key_value().map(|(at, _)| at.path.clone()) else {
        return Ok(None);
    };
    mark("simulate_prove_degree_one");
    let (marks, domains): (Vec<_>, Vec<_>) = addressed.into_iter().unzip();
    let keys = domains
        .iter()
        .map(|&domain| (KIND_ENDPOINT, domain))
        .collect::<BTreeSet<_>>();
    let mut prefix = 0;
    while prefix < first.len()
        && marks
            .iter()
            .all(|at| at.path.get(prefix) == first.get(prefix))
    {
        prefix += 1;
    }
    let scope = (0..=prefix).map(|n| &first[..n]).find(|path| {
        let local = &graphs.terms[topology.term_at(path)];
        local.ports.is_empty()
            && keys.iter().all(|&key| {
                local
                    .weights
                    .iter()
                    .any(|&(_, kind, domain, _)| (kind, domain) == key)
                    || local
                        .weight_runs
                        .iter()
                        .any(|run| (run.kind, run.domain) == key)
            })
    });
    let Some(scope) = scope else {
        return Ok(None);
    };
    let Some(census) = scoped_component_weights(graphs, scope, &marks, &keys) else {
        return Ok(None);
    };

    mark("simulate_count_leaf_components");
    let mut lost = BTreeMap::<(usize, Domain), u128>::new();
    let mut owners =
        BTreeMap::<String, (Vec<(usize, u64)>, BTreeMap<Domain, (u32, String)>)>::new();
    for (((at, domain), class), weight) in marks
        .into_iter()
        .zip(domains)
        .zip(census.classes)
        .zip(census.addressed_weights)
    {
        if weight.len() != 1 || weight.get(&(KIND_ENDPOINT, domain)) != Some(&1) {
            return Ok(None);
        }
        *lost.entry((class, domain)).or_default() += 1;
        let Some(name) = topology.name(&at) else {
            return Ok(None);
        };
        let Some((owner, pin)) = name.rsplit_once('/') else {
            return Ok(None);
        };
        let (path, members) = owners
            .entry(owner.to_owned())
            .or_insert_with(|| (at.path.clone(), BTreeMap::new()));
        if *path != at.path
            || members
                .insert(domain, (at.vertex, pin.to_owned()))
                .is_some()
        {
            return Ok(None);
        }
    }
    for (path, members) in owners.values() {
        let term = topology.term_at(path);
        // A second terminal in an affected domain may retain a supplier and
        // needs the ordinary degraded-member report.
        for vertex in 0..graphs.own_vertices[term] {
            let terminal = Terminal {
                path: path.clone(),
                vertex,
            };
            if let Some((domain, false)) = terminal_member(graphs, &topology, &terminal)? {
                if members
                    .get(&domain)
                    .is_some_and(|(lost, _)| *lost != vertex)
                {
                    return Ok(None);
                }
            }
        }
    }
    let mut pairs = 0;
    for ((component, domain), isolated) in lost {
        let before = census.weights[&component]
            .get(&(KIND_ENDPOINT, domain))
            .copied()
            .unwrap_or(0);
        let Some(surviving) = before.checked_sub(isolated) else {
            return Ok(None);
        };
        // Degree-one vertices cannot separate surviving peers. Require at
        // least two peers to remain so neither loses its last supplier.
        if surviving < 2 {
            return Ok(None);
        }
        pairs += isolated * surviving + isolated * (isolated - 1) / 2;
    }
    Ok(Some((
        pairs,
        LostDevices {
            cut_off: owners
                .into_iter()
                .map(|(name, (_, members))| {
                    // The simulator renders independent domains in their
                    // declared order, even if panel wiring rotates local pins.
                    let pins = members.into_values().map(|(_, pin)| pin).collect();
                    (name, pins)
                })
                .collect(),
            ..LostDevices::default()
        },
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_engine::term_graph::{
        cable_impact::{sources::Suppliers, NamedCableImpact},
        local_graph::{DomainRow, EdgeAttrs, End, InternalEdge, InternalEnd, TermRows, VertexRow},
    };
    use fabric_model::internal_topology::EdgeFlow;

    #[test]
    fn cutting_one_sink_of_a_directed_fork_loses_only_its_source_pair() {
        let pin = |cell| End {
            path: vec![cell],
            pin: 0,
        };
        let fabric = TermRows {
            cells: vec![1, 1, 1],
            cell_names: ["a", "b", "c"].map(String::from).to_vec(),
            domains: vec![DomainRow::run(pin(0), 2, 0, KIND_ENDPOINT, 1, "")],
            internal_edges: [1, 2]
                .map(|sink| InternalEdge {
                    a: InternalEnd::Terminal(pin(0)),
                    b: InternalEnd::Terminal(pin(sink)),
                    attrs: EdgeAttrs {
                        flow: EdgeFlow::Forward,
                        ..Default::default()
                    },
                })
                .to_vec(),
            ..Default::default()
        };
        let device = TermRows {
            id: 1,
            vertices: vec![VertexRow {
                pin: Some(0),
                pin_name: Some("rx".into()),
                ..Default::default()
            }],
            ..Default::default()
        };
        let graph = LocalGraphs::from_rows(&[fabric, device], 0).unwrap();
        let (path, _, vertex) = graph.resolve_terminal("b/rx").unwrap();
        let edges = Distances::new(&graph)
            .complete_forwarding(&Terminal { path, vertex }, true)
            .unwrap();
        let [edge] = edges.as_slice() else {
            panic!("expected one incoming edge")
        };
        let cuts = [Addr {
            path: edge.owner.clone(),
            target: Target::Edge(edge.edge),
        }];
        assert!(isolate_leaves(&graph, &cuts).unwrap().is_none());
        let cut = NamedCableImpact::new(&graph, &graph.terms, &cuts).unwrap();
        let loss = cut.forwarding_loss(&Suppliers::default()).unwrap().unwrap();
        assert_eq!(loss.lost_pairs, 1);
        assert_eq!(loss.affected_devices.keys().collect::<Vec<_>>(), ["b"]);
    }
}
