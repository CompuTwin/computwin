//! Named edge cuts whose isolated side holds no bridge member.

use super::{exterior_weights::WireSpan, wired_span, Domain, Engine, Kind, LocalGraph, TermId};

impl Engine {
    /// Each named edge ends at an unexported degree-one vertex in a closed
    /// bank of singleton child classes. Removing that edge leaves only its
    /// port and insignificant child component on that side.
    pub(in crate::term_graph) fn named_edges_have_inert_leaves(
        &mut self,
        terms: &[LocalGraph],
        term: TermId,
        named: impl Fn(u32) -> bool,
        is_member: impl Fn(Kind, Domain) -> bool,
    ) -> bool {
        let graph = &terms[term];
        if self.no_runs
            || !graph.edge_runs.is_empty()
            || !graph.ranked_edges.is_empty()
            || graph
                .weight_runs
                .iter()
                .any(|row| is_member(row.kind, row.domain))
        {
            return false;
        }
        let mut degrees = vec![0u8; graph.vertices as usize];
        let mut selected = Vec::new();
        for &(a, b, edge) in &graph.edges {
            for vertex in [a, b] {
                let Some(degree) = degrees.get_mut(vertex as usize) else {
                    return false;
                };
                *degree = degree.saturating_add(1);
            }
            if named(edge) {
                selected.push([a as usize, b as usize]);
            }
        }
        if selected.is_empty() {
            return false;
        }
        for &vertex in &graph.ports {
            let Some(degree) = degrees.get_mut(vertex as usize) else {
                return false;
            };
            *degree = 2;
        }
        for &(vertex, kind, domain, _) in &graph.weights {
            if is_member(kind, domain) {
                let Some(degree) = degrees.get_mut(vertex as usize) else {
                    return false;
                };
                *degree = 2;
            }
        }
        let runs = graph
            .children
            .iter()
            .enumerate()
            .flat_map(|(placement, child)| {
                child
                    .runs
                    .iter()
                    .enumerate()
                    .map(move |(run, wires)| ((placement, run), child.term, wires))
            });
        for (key, child, run) in runs.clone() {
            let ports = terms[child].ports.len();
            let Some(band) = wired_span(run, ports, graph.vertices) else {
                continue;
            };
            if !selected
                .iter()
                .all(|ends| ends.iter().any(|v| band.contains(v) && degrees[*v] == 1))
            {
                continue;
            }
            let exclusive =
                runs.clone()
                    .filter(|(other, _, _)| *other != key)
                    .all(|(_, _, other)| {
                        let Some(steps) = other.len.checked_sub(1) else {
                            return true;
                        };
                        other.wires.iter().flatten().all(|&wire| {
                            WireSpan::new(wire, steps, degrees.len()).is_some_and(|span| {
                                span.last < band.start || span.first >= band.end
                            })
                        })
                    });
            if !exclusive {
                continue;
            }
            let summary = self.term(terms, child, &[]);
            let mut inert = vec![false; ports];
            for class in &summary.classes {
                if let [port] = class.ports.as_slice() {
                    if !class
                        .counts
                        .keys()
                        .any(|&(kind, domain)| is_member(kind, domain))
                    {
                        inert[*port as usize] = true;
                    }
                }
            }
            if selected.iter().all(|ends| {
                ends.iter().any(|v| {
                    band.contains(v) && degrees[*v] == 1 && inert[(*v - band.start) % ports]
                })
            }) {
                return true;
            }
        }
        false
    }
}
