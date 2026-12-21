//! Split a net into intervals with constant device ends, port membership and edge endpoints.

use super::{Node, StepSig};
use crate::build::wiring::MAX_STEPS;
use std::{collections::HashMap, ops::Range, sync::Arc};

#[derive(Debug, Clone)]
pub(in crate::build) struct Edge {
    pub(in crate::build) a: Node,
    pub(in crate::build) b: Node,
    /// The steps from `a` to `b`.
    pub(in crate::build) steps: Arc<[StepSig]>,
}

/// Walk a maximal unbranched chain from a degree-one node, marking its edges. Degree-one
/// starts are visited in net/bit order, so the first walk has canonical endpoint order.
pub(in crate::build) fn walk_chain(
    start_node: Node,
    edges: &[Edge],
    incident: &HashMap<Node, Vec<(usize, u8)>>,
    visited: &mut [bool],
) -> anyhow::Result<Option<(Node, Vec<StepSig>)>> {
    let Some(&[(start_edge, start_side)]) = incident.get(&start_node).map(Vec::as_slice) else {
        return Ok(None);
    };
    if visited[start_edge] {
        return Ok(None);
    }
    let mut steps = Vec::new();
    let (mut edge, mut side) = (start_edge, start_side);
    let mut guard = 0usize;
    let (end_node, end_edge, end_side) = loop {
        guard += 1;
        if guard > MAX_STEPS {
            anyhow::bail!("loop in passive cable path");
        }
        visited[edge] = true;
        let current = &edges[edge];
        if side == 0 {
            steps.extend_from_slice(&current.steps);
        } else {
            steps.extend(current.steps.iter().rev().map(|step| step.reversed()));
        }
        let far = if side == 0 { current.b } else { current.a };
        let far_side = 1 - side;
        let mut next = incident[&far]
            .iter()
            .copied()
            .filter(|&(candidate, candidate_side)| candidate != edge || candidate_side != far_side);
        match (next.next(), next.next()) {
            (Some((next_edge, next_side)), None) => {
                edge = next_edge;
                side = next_side;
            }
            _ => break (far, edge, far_side),
        }
    };
    if (start_node, (start_edge, start_side)) > (end_node, (end_edge, end_side)) {
        return Ok(None);
    }
    Ok(Some((end_node, steps)))
}

/// One sub-range of a class: the runs and the port that cover all of it, and whether it is the
/// single bit of an edge end.
pub(in crate::build) struct Segment {
    pub(in crate::build) lo: u64,
    pub(in crate::build) hi: u64,
    active: Range<usize>,
    pub(in crate::build) port: bool,
    pub(in crate::build) edge: bool,
}

/// Sweep output with active run indices stored once in a packed buffer.
pub(in crate::build) struct Sweep {
    pub(in crate::build) ends: HashMap<Node, Vec<(usize, u8)>>,
    pub(in crate::build) classes: Vec<Vec<Segment>>,
    active: Vec<u32>,
}

impl Sweep {
    pub(in crate::build) fn active(&self, segment: &Segment) -> &[u32] {
        &self.active[segment.active.clone()]
    }

    pub(in crate::build) fn segment_at(&self, node: Node) -> Option<&Segment> {
        let segments = self.classes.get(node.0 as usize)?;
        let index = segments.partition_point(|segment| segment.hi <= node.1);
        segments.get(index).filter(|segment| segment.lo <= node.1)
    }
}

/// Run indices refer to the caller's runs after stable sorting by (low, high).
pub(in crate::build) fn net_segments<R>(
    runs: &mut [Vec<R>],
    ports: Vec<Vec<(u64, u64)>>,
    edges: &[Edge],
    span: impl Fn(&R) -> (u64, u64),
) -> Sweep {
    let mut ends = HashMap::<Node, Vec<(usize, u8)>>::new();
    let mut edge_offsets = vec![Vec::new(); runs.len()];
    for (index, edge) in edges.iter().enumerate() {
        for (side, node) in [(0, edge.a), (1, edge.b)] {
            let endpoints = ends.entry(node).or_default();
            if endpoints.is_empty() {
                if let Some(offsets) = edge_offsets.get_mut(node.0 as usize) {
                    offsets.push(node.1);
                }
            }
            endpoints.push((index, side));
        }
    }
    let mut classes = Vec::with_capacity(runs.len());
    let mut active_words = Vec::new();
    for ((runs, mut ranges), mut offsets) in runs.iter_mut().zip(ports).zip(edge_offsets) {
        runs.sort_by_key(&span);
        ranges.sort_unstable();
        let mut merged: Vec<(u64, u64)> = Vec::with_capacity(ranges.len());
        for (lo, hi) in ranges {
            match merged.last_mut() {
                Some(last) if lo <= last.1 => last.1 = last.1.max(hi),
                _ => merged.push((lo, hi)),
            }
        }
        offsets.sort_unstable();
        let mut bounds: Vec<_> = runs
            .iter()
            .flat_map(|r| {
                let (lo, hi) = span(r);
                [lo, hi]
            })
            .collect();
        bounds.extend(merged.iter().flat_map(|&(lo, hi)| [lo, hi]));
        bounds.extend(offsets.iter().flat_map(|&offset| [offset, offset + 1]));
        bounds.sort_unstable();
        bounds.dedup();

        let mut segments = Vec::new();
        let mut active = Vec::<u32>::new();
        let (mut next, mut port_at, mut edge_at) = (0, 0, 0);
        for window in bounds.windows(2) {
            let (lo, hi) = (window[0], window[1]);
            active.retain(|&i| span(&runs[i as usize]).1 > lo);
            while next < runs.len() && span(&runs[next]).0 <= lo {
                if span(&runs[next]).1 > lo {
                    active.push(next as u32);
                }
                next += 1;
            }
            while port_at < merged.len() && merged[port_at].1 <= lo {
                port_at += 1;
            }
            let port = merged.get(port_at).is_some_and(|range| range.0 <= lo);
            while edge_at < offsets.len() && offsets[edge_at] < lo {
                edge_at += 1;
            }
            let edge = offsets.get(edge_at) == Some(&lo);
            if !active.is_empty() || port || edge {
                let active_start = active_words.len();
                active_words.extend_from_slice(&active);
                segments.push(Segment {
                    lo,
                    hi,
                    active: active_start..active_words.len(),
                    port,
                    edge,
                });
            }
        }
        classes.push(segments);
    }
    Sweep {
        ends,
        classes,
        active: active_words,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_model::normalized::TermKey;

    fn step(pin_in: u32, pin_out: u32) -> StepSig {
        StepSig {
            cable: true,
            ty: TermKey(1),
            pin_in,
            pin_out,
        }
    }

    fn incident(edges: &[Edge]) -> HashMap<Node, Vec<(usize, u8)>> {
        let mut result = HashMap::new();
        for (index, edge) in edges.iter().enumerate() {
            result
                .entry(edge.a)
                .or_insert_with(Vec::new)
                .push((index, 0));
            result
                .entry(edge.b)
                .or_insert_with(Vec::new)
                .push((index, 1));
        }
        result
    }

    #[test]
    fn chain_walk_preserves_reversed_pins_and_stops_at_branches() {
        let edges = vec![
            Edge {
                a: (0, 0),
                b: (1, 0),
                steps: Arc::from([step(10, 11)]),
            },
            // This edge is authored toward the junction, so the walk must reverse it.
            Edge {
                a: (2, 0),
                b: (1, 0),
                steps: Arc::from([step(20, 21)]),
            },
        ];
        let ends = incident(&edges);
        let mut visited = vec![false; edges.len()];
        let (end_node, steps) = walk_chain((0, 0), &edges, &ends, &mut visited)
            .unwrap()
            .unwrap();
        assert_eq!(end_node, (2, 0));
        assert_eq!(steps, vec![step(10, 11), step(21, 20)]);
        assert_eq!(visited, vec![true, true]);

        let branch_edges = vec![
            Edge {
                a: (0, 0),
                b: (1, 0),
                steps: Arc::from([step(1, 2)]),
            },
            Edge {
                a: (1, 0),
                b: (2, 0),
                steps: Arc::from([step(3, 4)]),
            },
            Edge {
                a: (1, 0),
                b: (3, 0),
                steps: Arc::from([step(5, 6)]),
            },
        ];
        let branch_ends = incident(&branch_edges);
        let mut visited = vec![false; branch_edges.len()];
        let (end_node, steps) = walk_chain((0, 0), &branch_edges, &branch_ends, &mut visited)
            .unwrap()
            .unwrap();
        assert_eq!(end_node, (1, 0));
        assert_eq!(steps, vec![step(1, 2)]);
        assert_eq!(visited, vec![true, false, false]);
    }

    #[test]
    fn closed_cycle_has_no_degree_one_start() {
        let edges = vec![
            Edge {
                a: (0, 0),
                b: (1, 0),
                steps: Arc::from([step(1, 2)]),
            },
            Edge {
                a: (1, 0),
                b: (2, 0),
                steps: Arc::from([step(3, 4)]),
            },
            Edge {
                a: (2, 0),
                b: (0, 0),
                steps: Arc::from([step(5, 6)]),
            },
        ];
        let ends = incident(&edges);
        let mut visited = vec![false; edges.len()];
        for node in ends.keys() {
            assert!(walk_chain(*node, &edges, &ends, &mut visited)
                .unwrap()
                .is_none());
        }
        assert_eq!(visited, vec![false, false, false]);
    }

    #[test]
    fn overlong_chain_preserves_loop_diagnostic_guard() {
        let edges: Vec<_> = (0..4097)
            .map(|offset| Edge {
                a: (0, offset),
                b: (0, offset + 1),
                steps: Arc::from([step(1, 2)]),
            })
            .collect();
        let ends = incident(&edges);
        let mut visited = vec![false; edges.len()];
        let error = walk_chain((0, 0), &edges, &ends, &mut visited).unwrap_err();
        assert_eq!(error.to_string(), "loop in passive cable path");
    }

    #[test]
    fn segments_match_each_bits_runs_ports_and_incident_edges() {
        // Include equal spans with distinct owners, overlapping spans, empty spans,
        // gaps, adjacent ports and several incident edges on the same bit.
        let unsorted = vec![
            vec![
                (3, 5, 'a'),
                (0, 3, 'b'),
                (3, 5, 'c'),
                (0, 0, 'd'),
                (3, 5, 'g'),
            ],
            vec![(2, 4, 'e'), (1, 3, 'f')],
            Vec::new(),
        ];
        let ports = vec![vec![(4, 5), (2, 3), (3, 5)], vec![(3, 3)], vec![]];
        for a in 0..6 {
            for b in 0..6 {
                let pairs = [((0, a), (1, b)), ((1, b), (0, a)), ((0, a), (0, a))];
                let edges: Vec<_> = pairs
                    .iter()
                    .map(|&(a, b)| Edge {
                        a,
                        b,
                        steps: Arc::from([]),
                    })
                    .collect();
                let mut runs = unsorted.clone();
                let sweep = net_segments(&mut runs, ports.clone(), &edges, |r| (r.0, r.1));
                for (class, segments) in sweep.classes.iter().enumerate() {
                    assert!(segments.iter().all(|s| s.lo < s.hi));
                    assert!(segments.windows(2).all(|s| s[0].hi <= s[1].lo));
                    for bit in 0..6 {
                        let node = (class as u32, bit);
                        let mut incident = Vec::new();
                        for (i, &(first, second)) in pairs.iter().enumerate() {
                            if first == node {
                                incident.push((i, 0));
                            }
                            if second == node {
                                incident.push((i, 1));
                            }
                        }
                        assert_eq!(
                            sweep.ends.get(&node).map(Vec::as_slice).unwrap_or(&[]),
                            incident
                        );
                        let mut owners: Vec<_> = unsorted[class]
                            .iter()
                            .filter(|&&(lo, hi, _)| lo <= bit && bit < hi)
                            .collect();
                        owners.sort_by_key(|r| (r.0, r.1));
                        let port = ports[class].iter().any(|&(lo, hi)| lo <= bit && bit < hi);
                        let edge = !incident.is_empty();
                        let found = segments.iter().find(|s| s.lo <= bit && bit < s.hi);
                        assert_eq!(found.is_some(), !owners.is_empty() || port || edge);
                        if let Some(segment) = found {
                            assert_eq!(
                                sweep
                                    .active(segment)
                                    .iter()
                                    .map(|&i| &runs[class][i as usize])
                                    .collect::<Vec<_>>(),
                                owners
                            );
                            assert_eq!((segment.port, segment.edge), (port, edge));
                        }
                    }
                }
            }
        }
    }
}
