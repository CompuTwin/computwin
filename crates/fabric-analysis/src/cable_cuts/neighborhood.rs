//! Cable flow over an on-demand view of contracted forwarding nodes and failure units.
use super::{CableCut, CableCutError, FlowNetwork};
use std::collections::BTreeMap;

/// Both sides of one incidence relation. A unit may join several nodes (a breakout).
/// None means the view lacks the evidence to enumerate a complete neighborhood.
pub trait CableNeighborhood {
    type Node: Clone + Ord;
    type Unit: Clone + Ord;
    fn incident_units(&mut self, node: &Self::Node) -> Option<Vec<Self::Unit>>;
    fn incident_nodes(&mut self, unit: &Self::Unit) -> Option<Vec<Self::Node>>;
    fn label(&self, unit: &Self::Unit) -> Option<String>;
}

#[derive(Clone, Eq, PartialEq, Ord, PartialOrd)]
enum Vertex<N, U> {
    Node(N),
    In(U),
    Out(U),
}

/// Run the same residual-network augmentation as the materialized cable graph.
/// Each reached vertex supplies its outgoing arcs once. The last unsuccessful
/// search already holds the source side of the minimum cut.
pub fn cable_connectivity_from_neighbors<V: CableNeighborhood>(
    view: &mut V,
    source: V::Node,
    target: V::Node,
) -> Result<Option<CableCut>, CableCutError> {
    if source == target {
        return Err(CableCutError::SameEndpoint);
    }
    let mut vertices = vec![Vertex::Node(source), Vertex::Node(target)];
    let mut indices: BTreeMap<_, _> = vertices.iter().cloned().zip(0..).collect();
    let mut expanded = vec![false; 2];
    let mut network = FlowNetwork::new(2);
    let result = network.max_flow_with(0, 1, |network, from| {
        if std::mem::replace(&mut expanded[from], true) {
            return Some(());
        }
        let current = vertices.get(from)?.clone();
        let mut add = |to, capacity| {
            let id = *indices.entry(to).or_insert_with_key(|key| {
                let id = vertices.len();
                vertices.push(key.clone());
                network.out.push(Vec::new());
                expanded.push(false);
                id
            });
            network.add_arc(from, id, capacity);
        };
        // An incidence arc has no capacity constraint. Only the in -> out
        // arc of a failure unit can contribute to the cut.
        match current {
            Vertex::Node(node) => {
                for unit in view.incident_units(&node)? {
                    add(Vertex::In(unit), u32::MAX);
                }
            }
            Vertex::In(unit) => add(Vertex::Out(unit), 1),
            Vertex::Out(unit) => {
                for node in view.incident_nodes(&unit)? {
                    add(Vertex::Node(node), u32::MAX);
                }
            }
        }
        Some(())
    });
    let Some((count, reachable)) = result else {
        return Ok(None);
    };
    let mut cut = Vec::new();
    for (index, vertex) in vertices.iter().enumerate() {
        if let Vertex::In(unit) = vertex {
            if reachable[index] && !reachable[indices[&Vertex::Out(unit.clone())]] {
                let Some(label) = view.label(unit) else {
                    return Ok(None);
                };
                cut.push(label);
            }
        }
    }
    cut.sort();
    Ok(Some(CableCut { count, cut }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cable_cuts::{cable_connectivity, CableGraph};

    struct Wiring(Vec<Vec<usize>>);

    impl CableNeighborhood for Wiring {
        type Node = usize;
        type Unit = usize;
        fn incident_units(&mut self, node: &usize) -> Option<Vec<usize>> {
            assert!(*node < 7, "the query traversed an unrelated island");
            Some(
                self.0
                    .iter()
                    .enumerate()
                    .filter(|(_, ends)| ends.contains(node))
                    .map(|(unit, _)| unit)
                    .collect(),
            )
        }
        fn incident_nodes(&mut self, unit: &usize) -> Option<Vec<usize>> {
            self.0.get(*unit).cloned()
        }
        fn label(&self, unit: &usize) -> Option<String> {
            Some(format!("cable-{unit}"))
        }
    }

    #[test]
    fn lazy_flow_reroutes_the_first_path_and_counts_a_breakout_once() {
        // The first s-a-c-t path consumes the c-t route. The second flow
        // reroutes the first through d-t, leaving c-t to the b branch.
        let mut wiring = Wiring(vec![
            vec![0, 1],
            vec![0, 2],
            vec![1, 3],
            vec![2, 3],
            vec![1, 4],
            vec![3, 5],
            vec![4, 5],
            vec![7, 8],
        ]);
        for breakout in [false, true] {
            if breakout {
                wiring.0.push(vec![0, 1, 2, 5]);
            }
            let mut held = CableGraph::from_parts(
                9,
                vec![false; 9],
                wiring
                    .0
                    .iter()
                    .enumerate()
                    .map(|(unit, nodes)| (format!("cable-{unit}"), nodes.clone()))
                    .collect(),
            );
            held.node_of_vertex = (0..9).collect();
            for (a, b) in [(0, 5), (5, 0), (2, 6)] {
                let want = cable_connectivity(&held, a as u32, b as u32).unwrap();
                let got = cable_connectivity_from_neighbors(&mut wiring, a, b)
                    .unwrap()
                    .unwrap();
                assert_eq!(got, want);
                if a == 0 {
                    assert_eq!(got.count, if breakout { 3 } else { 2 });
                }
            }
        }
    }
}
