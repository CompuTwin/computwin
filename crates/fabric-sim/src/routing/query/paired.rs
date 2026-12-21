//! Exact first-hop choices between a selected sender and the cached destination.

use super::{Hop, Phase, QueryRoutes, RoutingMode, SimError, UNREACHABLE};
use crate::error::Result;
use rustc_hash::{FxHashMap, FxHashSet};

type State = (u32, Phase);

impl QueryRoutes<'_> {
    /// Expand from both ends until we know every equal-cost first hop.
    pub(super) fn selected_choices(&mut self, origin: u32) -> Result<Box<[u16]>> {
        let mut choices = self.paired_choices(origin, Phase::Down)?;
        if choices.is_empty() && matches!(self.mode, RoutingMode::FatTree) {
            choices = self.paired_choices(origin, Phase::Up)?;
        }
        Ok(choices.into_boxed_slice())
    }

    fn forward_phases(&self, src: State, peer: u32, first: bool) -> [Option<Phase>; 2] {
        if !self.may_enter(peer) {
            return [None, None];
        }
        if matches!(self.mode, RoutingMode::ShortestPath) {
            return [Some(Phase::Down), None];
        }
        let dir = self.direction(src.0, peer);
        match src.1 {
            Phase::Down => [(dir != Hop::Up).then_some(Phase::Down), None],
            // A vertex climbs only once a descent has been ruled out. Its
            // selected first hop must retain the Up label at its peer.
            Phase::Up if first => [(dir != Hop::Down).then_some(Phase::Up), None],
            Phase::Up => [Some(Phase::Down), (dir != Hop::Down).then_some(Phase::Up)],
        }
    }

    fn paired_choices(&mut self, origin: u32, phase: Phase) -> Result<Vec<u16>> {
        let start = (origin, phase);
        self.read_vertex(origin)?;
        let mut prefix = FxHashMap::from_iter([(start, 0u32)]);
        let mut layers = vec![vec![start]];
        let mut depth = 0u32;
        let mut best = UNREACHABLE;
        loop {
            // A discovered reverse label is exact, even before its expansion.
            // Inspect the whole prefix after moving the reverse boundary,
            // because the new meeting point can be in an earlier prefix layer.
            for (&(v, state), &distance) in &prefix {
                best = best.min(distance.saturating_add(self.distance(v, state)));
            }
            let reverse_depth = self.frontier.front().map(|&(v, p)| self.distance(v, p));
            if depth != 0
                && (layers.last().unwrap().is_empty()
                    || reverse_depth.is_none()
                    || (best != UNREACHABLE
                        && depth.saturating_add(reverse_depth.unwrap()) >= best))
            {
                break;
            }
            let front = layers.last().unwrap();
            if depth == 0 || front.len() <= self.frontier.len() {
                let next_depth = depth
                    .checked_add(1)
                    .filter(|&d| d != UNREACHABLE)
                    .ok_or_else(|| {
                        SimError::RoutingBuild("route distance exceeds the index range".into())
                    })?;
                let mut next = Vec::new();
                for &state in front {
                    if state.0 == self.dst {
                        continue;
                    }
                    self.check_links(state.0)?;
                    for link in self.links(state.0) {
                        let peer = link.neighbor_idx;
                        for phase in self
                            .forward_phases(state, peer, depth == 0)
                            .into_iter()
                            .flatten()
                        {
                            let next_state = (peer, phase);
                            if let std::collections::hash_map::Entry::Vacant(slot) =
                                prefix.entry(next_state)
                            {
                                slot.insert(next_depth);
                                next.push(next_state);
                            }
                        }
                    }
                }
                layers.push(next);
                depth = next_depth;
            } else if let Some(layer) = reverse_depth {
                while self
                    .frontier
                    .front()
                    .is_some_and(|&(v, p)| self.distance(v, p) == layer)
                {
                    self.expand_next()?;
                }
            }
        }
        if best == UNREACHABLE {
            return Ok(Vec::new());
        }

        // Mark the prefix states that lie on any optimal path. A valid suffix
        // crosses the last discovered prefix layer or a known reverse label.
        let mut optimal = FxHashSet::default();
        for (at, layer) in layers.iter().enumerate().rev() {
            if at == 0 {
                break;
            }
            let distance = at as u32;
            for &state in layer {
                let suffix = self.distance(state.0, state.1);
                let meets = distance.checked_add(suffix) == Some(best);
                let extends = distance < depth
                    && state.0 != self.dst
                    && self.links(state.0).iter().any(|link| {
                        self.forward_phases(state, link.neighbor_idx, false)
                            .into_iter()
                            .flatten()
                            .any(|p| {
                                let peer = (link.neighbor_idx, p);
                                prefix.get(&peer) == Some(&(distance + 1))
                                    && optimal.contains(&peer)
                            })
                    });
                if meets || extends {
                    optimal.insert(state);
                }
            }
        }
        Ok(self
            .links(origin)
            .iter()
            .enumerate()
            .filter_map(|(slot, link)| {
                let peer = (link.neighbor_idx, phase);
                (prefix.get(&peer) == Some(&1)
                    && optimal.contains(&peer)
                    && self
                        .forward_phases(start, peer.0, true)
                        .contains(&Some(phase)))
                .then_some(slot as u16)
            })
            .collect())
    }
}
