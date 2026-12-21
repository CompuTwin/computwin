use super::{Component, Meta};
use std::collections::HashMap;

#[derive(Clone, Copy)]
struct Cheapest {
    weight: u64,
    /// Oriented lists of steps. None means the minimum has no unique step key.
    steps: Option<(u32, u32)>,
}

impl Cheapest {
    fn include(&mut self, other: Self) {
        if other.weight < self.weight {
            *self = other;
        } else if other.weight == self.weight && other.steps != self.steps {
            self.steps = None;
        }
    }
}

/// Minimum-weight chains between adjacent hubs, retaining their oriented step keys when
/// every chain of minimum weight agrees. Built only when two anchors have no common
/// individually weight-tight neighbour.
pub(super) struct TwoChains {
    neighbours: Vec<HashMap<u32, Cheapest>>,
    least_chain: u64,
}

impl TwoChains {
    pub(super) fn new(component: &Component, chains: &[Meta], lists: &[(u32, u32)]) -> Self {
        let mut neighbours = vec![HashMap::<u32, Cheapest>::new(); component.hubs.len()];
        let mut least_chain = u64::MAX;
        for (edge, &mask) in component.edges.iter().zip(&component.edge_chains) {
            least_chain = least_chain.min(edge.wmin);
            let mut candidates = chains
                .iter()
                .take(64)
                .zip(lists)
                .enumerate()
                .filter(|(bit, (chain, _))| mask >> bit & 1 != 0 && chain.weight == edge.wmin)
                .map(|(_, (_, &steps))| steps);
            let step_key = candidates
                .next()
                .filter(|first| candidates.all(|steps| steps == *first));
            for (a, b, steps) in [
                (edge.lo, edge.hi, step_key),
                (edge.hi, edge.lo, step_key.map(|(out, back)| (back, out))),
            ] {
                let arm = Cheapest {
                    weight: edge.wmin,
                    steps,
                };
                neighbours[a as usize]
                    .entry(b)
                    .and_modify(|old| old.include(arm))
                    .or_insert(arm);
            }
        }
        Self {
            neighbours,
            least_chain,
        }
    }

    /// An exact shortest middle and its outward and arriving step keys for nonadjacent
    /// anchors. Every longer path must spend at least one additional chain beyond the
    /// cheapest departure and arrival. Strict inequality keeps every weighted tie inside
    /// the reporter's common-neighbour subgraph.
    pub(super) fn between(
        &self,
        from: u32,
        to: u32,
        departure: u64,
        arrival: u64,
    ) -> Option<(u64, u32, u32)> {
        let lower = departure
            .checked_add(arrival)?
            .checked_add(self.least_chain)?;
        let to = &self.neighbours[to as usize];
        let best = self.neighbours[from as usize]
            .iter()
            .filter_map(|(hub, first)| {
                let last = to.get(hub)?;
                Some(Cheapest {
                    weight: first.weight.checked_add(last.weight)?,
                    steps: first
                        .steps
                        .zip(last.steps)
                        .map(|((out, _), (_, arrive))| (out, arrive)),
                })
            })
            .reduce(|mut best, candidate| {
                best.include(candidate);
                best
            })?;
        let (out, arrive) = best.steps?;
        (best.weight < lower).then_some((best.weight, out, arrive))
    }
}
