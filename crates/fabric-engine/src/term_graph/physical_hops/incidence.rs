use super::super::connectivity::LocalGraph;
use fabric_model::affine::{Aff, AffineError};
use std::cell::OnceCell;

type Row = (u32, u32, u32);
type Bounds = Result<Option<(i64, i64)>, AffineError>;

/// Indices for one immutable local graph. An alias lookup needs only the explicit
/// rows; build the interval index when the first physical incidence is requested.
#[derive(Default)]
pub(super) struct LocalIncidence {
    explicit: OnceCell<Vec<(u32, usize)>>,
    runs: OnceCell<RunRanges>,
}

impl LocalIncidence {
    pub(super) fn explicit<'a>(
        &'a self,
        local: &'a LocalGraph,
        vertex: u32,
    ) -> impl Iterator<Item = Row> + 'a {
        let endpoints = self.explicit.get_or_init(|| {
            let mut endpoints = Vec::new();
            for (row, &(a, b, _)) in local.edges.iter().enumerate() {
                endpoints.push((a, row));
                if a != b {
                    endpoints.push((b, row));
                }
            }
            endpoints.sort_unstable();
            endpoints
        });
        let start = endpoints.partition_point(|&(at, _)| at < vertex);
        endpoints[start..]
            .iter()
            .take_while(move |&&(at, _)| at == vertex)
            .map(|&(_, row)| local.edges[row])
    }

    pub(super) fn rows<'a>(
        &'a self,
        local: &'a LocalGraph,
        vertex: u32,
    ) -> impl Iterator<Item = Row> + 'a {
        let ranges = self.runs.get_or_init(|| RunRanges::new(local));
        let touches = move |&(a, b, _): &Row| a == vertex || b == vertex;
        self.explicit(local, vertex)
            .chain(ranges.at(vertex).into_iter().flat_map(move |run| {
                #[cfg(test)]
                INCIDENCE_SOLVER_CALLS.with(|count| count.set(count.get() + 1));
                if let Some(run) = local.edge_runs.get(run) {
                    run.incident_rows(vertex)
                        .unwrap_or_else(|_| run.rows().filter(touches).collect())
                } else {
                    let run = &local.ranked_edges[run - local.edge_runs.len()];
                    run.incident_rows(vertex)
                        .unwrap_or_else(|_| run.rows().filter(touches).collect())
                }
            }))
    }
}

#[cfg(test)]
thread_local! {
    pub(super) static INCIDENCE_SOLVER_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[derive(Default)]
struct RunRanges {
    sorted: Vec<RunRange>,
    unbounded: Vec<usize>,
}

struct RunRange {
    low: u32,
    high: u32,
    max_high: u32,
    ordinal: usize,
}

impl RunRanges {
    fn new(local: &LocalGraph) -> Self {
        let mut index = Self::default();
        for (ordinal, run) in local.edge_runs.iter().enumerate() {
            let a = Aff {
                base: run.a_base,
                step: run.a_step,
                outer: run.a_outer,
            };
            let b = Aff {
                base: run.b_base,
                step: run.b_step,
                outer: run.b_outer,
            };
            index.add(ordinal, [a, b].map(|end| end.bounds(run.count, run.outer)));
        }
        for (ordinal, run) in local.ranked_edges.iter().enumerate() {
            index.add(
                local.edge_runs.len() + ordinal,
                [&run.a, &run.b].map(|end| end.bounds(&run.dim)),
            );
        }
        index.sorted.sort_unstable_by_key(|range| range.low);
        Self::summarize(&mut index.sorted);
        index
    }

    fn add(&mut self, ordinal: usize, bounds: [Bounds; 2]) {
        let [Ok(a), Ok(b)] = bounds else {
            // Either endpoint can make the exact solver use its whole-run fallback.
            self.unbounded.push(ordinal);
            return;
        };
        for (low, high) in [a, b].into_iter().flatten() {
            let (Ok(low), Ok(high)) = (
                u32::try_from(low.max(0)),
                u32::try_from(high.min(i64::from(u32::MAX))),
            ) else {
                continue;
            };
            self.sorted.push(RunRange {
                low,
                high,
                max_high: high,
                ordinal,
            });
        }
    }

    // The middle entry records the latest end in each sorted subtree.
    fn summarize(rows: &mut [RunRange]) -> u32 {
        let (left, middle_and_right) = rows.split_at_mut(rows.len() / 2);
        let Some((node, right)) = middle_and_right.split_first_mut() else {
            return 0;
        };
        node.max_high = node
            .high
            .max(Self::summarize(left))
            .max(Self::summarize(right));
        node.max_high
    }

    fn collect(rows: &[RunRange], vertex: u32, ordinals: &mut Vec<usize>) {
        let (left, middle_and_right) = rows.split_at(rows.len() / 2);
        let Some((node, right)) = middle_and_right.split_first() else {
            return;
        };
        if node.max_high < vertex {
            return;
        }
        Self::collect(left, vertex, ordinals);
        if node.low <= vertex {
            if vertex <= node.high {
                ordinals.push(node.ordinal);
            }
            Self::collect(right, vertex, ordinals);
        }
    }

    fn at(&self, vertex: u32) -> Vec<usize> {
        let mut ordinals = self.unbounded.clone();
        Self::collect(&self.sorted, vertex, &mut ordinals);
        // The sweep order remains explicit, then compact runs, then ranked runs.
        ordinals.sort_unstable();
        ordinals.dedup();
        ordinals
    }
}
