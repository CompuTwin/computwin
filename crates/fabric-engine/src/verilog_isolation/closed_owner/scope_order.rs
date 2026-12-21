//! The lexical and natural order of the placed names in a closed plane report.

use super::RoutePhase;
use crate::build::placement_runs::{count, Context as PlacementRange, Hop};
use anyhow::{Context, Result};
use fabric_model::normalized::Model;
use fabric_model::path_order::compare_paths;
use std::cmp::{Ordering, Reverse};
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

type Axes<'a> = BTreeMap<Hop, Vec<&'a str>>;

pub(in crate::verilog_isolation) struct ScopeOrder<'a> {
    ranges: Vec<PlacementRange>,
    lexical: Axes<'a>,
    panel: Axes<'a>,
    pub(in crate::verilog_isolation) count: u64,
    pub(in crate::verilog_isolation) first: [String; 2],
}

impl<'a> ScopeOrder<'a> {
    pub(super) fn new(
        model: &'a Model,
        ranges: Vec<PlacementRange>,
        has_panel: bool,
    ) -> Result<Self> {
        let hops: BTreeSet<_> = ranges.iter().flatten().copied().collect();
        let names = |phase| {
            hops.iter()
                .map(|&hop| {
                    let mut names: Vec<_> = model.cells[&hop.parent]
                        [hop.run.start as usize..hop.run.end as usize]
                        .iter()
                        .map(|cell| cell.name.as_str())
                        .collect();
                    names.sort_unstable_by(|a, b| compare(phase, a, b));
                    (hop, names)
                })
                .collect()
        };
        let lexical = names(RoutePhase::Direct);
        let panel = if has_panel {
            names(RoutePhase::Panel)
        } else {
            BTreeMap::new()
        };
        let count = u64::try_from(ranges.iter().map(|range| count(range)).sum::<u128>())?;
        let mut order = Self {
            ranges,
            lexical,
            panel,
            count,
            first: Default::default(),
        };
        order.first = order
            .for_phase(RoutePhase::Direct)
            .take(2)
            .collect::<Vec<_>>()
            .try_into()
            .ok()
            .context("repeated plane report needs two scope names")?;
        Ok(order)
    }

    pub(in crate::verilog_isolation) fn for_phase(
        &self,
        phase: RoutePhase,
    ) -> impl Iterator<Item = String> + '_ {
        let axes = match phase {
            RoutePhase::Direct => &self.lexical,
            RoutePhase::Panel => &self.panel,
        };
        let mut cursors: BinaryHeap<_> = self
            .ranges
            .iter()
            .enumerate()
            .map(|(index, range)| {
                Reverse(Cursor {
                    phase,
                    index,
                    ordinal: 0,
                    path: render(axes, range, 0),
                })
            })
            .collect();
        std::iter::from_fn(move || {
            let Reverse(cursor) = cursors.pop()?;
            let range = &self.ranges[cursor.index];
            let next = cursor.ordinal + 1;
            if next < count(range) {
                cursors.push(Reverse(Cursor {
                    ordinal: next,
                    path: render(axes, range, next),
                    ..cursor
                }));
            }
            Some(cursor.path)
        })
    }
}

fn render(axes: &Axes<'_>, range: &PlacementRange, mut rank: u128) -> String {
    let mut parts = Vec::with_capacity(range.len());
    for hop in range.iter().rev() {
        let radix = u128::from(hop.run.len());
        parts.push(axes[hop][(rank % radix) as usize]);
        rank /= radix;
    }
    let mut path = String::new();
    for part in parts.into_iter().rev() {
        path.push_str(part);
        path.push('/');
    }
    path
}

fn compare(phase: RoutePhase, a: &str, b: &str) -> Ordering {
    match phase {
        // The slash matters if the raw name ends before another's next
        // character. The emitted parent prefix always includes it.
        RoutePhase::Direct => a.bytes().chain([b'/']).cmp(b.bytes().chain([b'/'])),
        RoutePhase::Panel => compare_paths(a, b),
    }
}

#[derive(PartialEq, Eq)]
struct Cursor {
    phase: RoutePhase,
    index: usize,
    ordinal: u128,
    path: String,
}

impl Ord for Cursor {
    fn cmp(&self, other: &Self) -> Ordering {
        self.phase
            .cmp(&other.phase)
            .then_with(|| match self.phase {
                RoutePhase::Direct => self.path.cmp(&other.path),
                RoutePhase::Panel => compare_paths(&self.path, &other.path),
            })
            .then_with(|| (self.index, self.ordinal).cmp(&(other.index, other.ordinal)))
    }
}

impl PartialOrd for Cursor {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
