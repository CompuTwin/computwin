//! A terminal context changes the root partition, leaving authored exports fixed.
use super::{BoundaryWiring, NetView};
use crate::verilog_internal::{Endpoint, ExportWiringError};
use anyhow::Result;
use std::{collections::BTreeSet, sync::Arc};

struct Pair {
    source: Endpoint,
    nets: [usize; 2],
}

#[derive(Default)]
pub(super) struct Prepare {
    pairs: Vec<Pair>,
    seen: BTreeSet<[usize; 2]>,
}

impl Prepare {
    /// Called in the original component and authored terminal order, after a
    /// successful equality check on this pair. The whole result is retained
    /// only after the canonical export, connector, and mode checks pass.
    pub(super) fn record(&mut self, view: &NetView<'_, '_>, source: &Endpoint, target: &Endpoint) {
        let Some(a) = view.unjoined_net_of(source) else {
            return; // The validator admits an unwired export in every context.
        };
        let b = view
            .unjoined_net_of(target)
            .expect("a checked wired export has a target net");
        if a != b && self.seen.insert([a.min(b), a.max(b)]) {
            // A repeated equality has the same result. Keep the first
            // failing export and its original orientation for diagnostics.
            self.pairs.push(Pair {
                source: source.clone(),
                nets: [a, b],
            });
        }
    }

    pub(super) fn finish(self, wiring: Arc<BoundaryWiring>) -> Replay {
        Replay {
            wiring,
            pairs: self.pairs,
        }
    }
}

pub(super) struct Replay {
    pub(super) wiring: Arc<BoundaryWiring>,
    pairs: Vec<Pair>,
}

impl Replay {
    pub(super) fn check(&self, view: &NetView<'_, '_>) -> Result<usize> {
        for pair in &self.pairs {
            let [a, b] = pair.nets.map(|net| view.joined_net(net));
            if a != b {
                return Err(ExportWiringError {
                    endpoint: pair.source.clone(),
                    nets: (Some(a), Some(b)),
                }
                .into());
            }
        }
        Ok(self.pairs.len())
    }
}
