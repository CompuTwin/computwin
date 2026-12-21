//! Pivot searches computed ahead on the ambient rayon pool, applied in the serial order
//! (RT-ARCH-829).
//!
//! The exact terminal bounds ([`crate::reachability::exact_terminal_path_bound`] and
//! [`crate::weighted_paths::exact_weighted_terminal_diameter`]) apply one search per pivot, and the
//! next pivot is the terminal with the largest bound, lowest index first. A search is a pure
//! function of (graph, vertex); only the order in which the results are applied decides the
//! outcome. [`PivotRows`] holds the small result row of every search it has run. When the rule's
//! next pivot has no row, it runs one batch: that pivot plus the next candidates in the rule's own
//! order, on the ambient pool, and keeps the unused rows until the rule picks their vertex.
//!
//! The batch is one vertex wide at first and doubles after every batch, up to
//! `rayon::current_num_threads()`. In a pool of one thread the width stays 1, no rayon call is
//! made and the work is the serial loop's.
//!
//! Memory bound: at most `4 * max_width` rows are kept (the oldest are dropped first); a row holds
//! one distance per terminal, so at most `4 * threads * terminals` distances.
use rayon::prelude::*;
use rustc_hash::FxHashMap;
use std::{cmp::Reverse, collections::VecDeque};

/// What the pivot loop did, for measuring the speed-up.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PivotStats {
    /// Searches run from pivots (the applied ones and the speculative ones).
    pub pivot_searches: u64,
    /// Pivots the rule applied.
    pub applied: u64,
    /// Batches run (a batch of one is a search without speculation).
    pub batches: u64,
    /// Searches run beyond the rule's own pivot.
    pub speculative_run: u64,
    /// Speculative rows the rule later picked as its pivot.
    pub speculative_used: u64,
    /// Searches run from a midpoint or center (not taken from a cached row).
    pub midpoint_searches: u64,
    /// Midpoints or centers served by a cached row.
    pub midpoint_cached: u64,
    /// Nanoseconds spent choosing the speculative candidates (on the calling thread).
    pub candidates_ns: u64,
    /// Nanoseconds of wall clock the batches took, candidates excluded.
    pub batch_wall_ns: u64,
    /// Nanoseconds the pivot searches took, summed over every task (CPU time of the tasks).
    pub task_ns: u64,
}

pub(crate) struct PivotRows<R> {
    rows: FxHashMap<u32, (R, bool)>,
    order: VecDeque<u32>,
    width: usize,
    max_width: usize,
    stats: PivotStats,
    midpoint_searches: std::cell::Cell<u64>,
    midpoint_cached: std::cell::Cell<u64>,
}

impl<R: Send> PivotRows<R> {
    pub(crate) fn new() -> Self {
        let max_width = rayon::current_num_threads().max(1);
        Self {
            rows: FxHashMap::default(),
            order: VecDeque::new(),
            width: 1,
            max_width,
            stats: PivotStats::default(),
            midpoint_searches: Default::default(),
            midpoint_cached: Default::default(),
        }
    }

    /// A midpoint or center was served by a cached row (`true`) or searched (`false`).
    pub(crate) fn note_midpoint(&self, cached: bool) {
        let cell = if cached {
            &self.midpoint_cached
        } else {
            &self.midpoint_searches
        };
        cell.set(cell.get() + 1);
    }

    pub(crate) fn stats(&self) -> PivotStats {
        PivotStats {
            midpoint_searches: self.midpoint_searches.get(),
            midpoint_cached: self.midpoint_cached.get(),
            ..self.stats
        }
    }

    /// The cached row of `vertex`, if any.
    pub(crate) fn cached(&self, vertex: u32) -> Option<&R> {
        self.rows.get(&vertex).map(|(row, _)| row)
    }

    /// Make the row of the rule's next pivot available ([`Self::cached`]), running a batch first when it is not cached.
    /// `candidates(skip, n)` lists up to `n` further pivots in the rule's order, none for which
    /// `skip` is true.
    pub(crate) fn pivot(
        &mut self,
        vertex: u32,
        candidates: impl FnOnce(&dyn Fn(u32) -> bool, usize) -> Vec<u32>,
        search: &(impl Fn(u32) -> R + Sync),
    ) {
        self.stats.applied += 1;
        if !self.rows.contains_key(&vertex) {
            let mut batch = vec![vertex];
            if self.width > 1 {
                let started = std::time::Instant::now();
                let rows = &self.rows;
                batch.extend(candidates(
                    &|v| v == vertex || rows.contains_key(&v),
                    self.width - 1,
                ));
                self.stats.candidates_ns += started.elapsed().as_nanos() as u64;
            }
            let started = std::time::Instant::now();
            let timed = |v: u32| {
                let task = std::time::Instant::now();
                let row = search(v);
                (v, row, task.elapsed().as_nanos() as u64)
            };
            let timed_results: Vec<(u32, R, u64)> = if batch.len() == 1 {
                vec![timed(vertex)]
            } else {
                batch.par_iter().map(|&v| timed(v)).collect()
            };
            self.stats.batch_wall_ns += started.elapsed().as_nanos() as u64;
            self.stats.task_ns += timed_results.iter().map(|r| r.2).sum::<u64>();
            let mut results: Vec<(u32, R)> =
                timed_results.into_iter().map(|(v, r, _)| (v, r)).collect();
            self.stats.batches += 1;
            self.stats.pivot_searches += results.len() as u64;
            self.stats.speculative_run += results.len() as u64 - 1;
            // The pivot goes in last so that it is the newest row and cannot be dropped.
            let lead = results.remove(0);
            for (v, row) in results {
                self.insert(v, row, true);
            }
            self.insert(lead.0, lead.1, false);
            self.width = (self.width * 2).min(self.max_width);
        } else if let Some((_, speculative)) = self.rows.get_mut(&vertex) {
            if std::mem::take(speculative) {
                self.stats.speculative_used += 1;
            }
        }
    }

    fn insert(&mut self, vertex: u32, row: R, speculative: bool) {
        if self.rows.insert(vertex, (row, speculative)).is_none() {
            self.order.push_back(vertex);
        }
        let cap = (4 * self.max_width).max(4);
        while self.rows.len() > cap {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            self.rows.remove(&oldest);
        }
    }
}

/// The terminals the rule would take next, in its order (largest bound first, lowest index first
/// among equal bounds), as distinct vertices, at most `want`, none for which `skip` is true.
pub(crate) fn next_candidates<B: Ord + Copy>(
    bounds: &[B],
    terminals: &[u32],
    want: usize,
    skip: &dyn Fn(u32) -> bool,
) -> Vec<u32> {
    if want == 0 {
        return Vec::new();
    }
    let mut indices: Vec<usize> = (0..bounds.len()).filter(|&i| !skip(terminals[i])).collect();
    let key = |&i: &usize| (Reverse(bounds[i]), i);
    if indices.len() > want {
        indices.select_nth_unstable_by_key(want - 1, key);
        indices.truncate(want);
    }
    indices.sort_unstable_by_key(key);
    let mut seen = Vec::with_capacity(indices.len());
    for i in indices {
        let vertex = terminals[i];
        if !seen.contains(&vertex) {
            seen.push(vertex);
        }
    }
    seen
}

/// `bound = min(bound, distance + radius)` for every terminal, in one pass, and the largest
/// resulting bound with the lowest index that has it: what the rule's next pivot reads
/// (largest bound, lowest index first).
pub(crate) fn tighten<B: Ord + Copy>(
    bounds: &mut [B],
    distances: &[B],
    radius: B,
    add: impl Fn(B, B) -> B,
) -> (B, usize) {
    let mut largest = bounds[0];
    let mut at = 0;
    for (index, (bound, &distance)) in bounds.iter_mut().zip(distances).enumerate() {
        let tightened = (*bound).min(add(distance, radius));
        *bound = tightened;
        if tightened > largest || index == 0 {
            largest = tightened;
            at = index;
        }
    }
    (largest, at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reachability::{
        exact_terminal_path_bound, exact_terminal_path_bound_with_stats, serial_reference as hop,
        TerminalGraph,
    };
    use crate::weighted_paths::{
        exact_weighted_terminal_diameter, exact_weighted_terminal_diameter_with_stats,
        serial_reference as weighted,
    };
    use std::sync::atomic::{AtomicU64, Ordering};

    /// Undirected weighted edges; every `vertex_count` call is one search (or one terminal check).
    struct Graph {
        adjacency: Vec<Vec<(u32, u64)>>,
        unit: bool,
        calls: AtomicU64,
    }

    impl TerminalGraph for Graph {
        fn vertex_count(&self) -> u64 {
            self.calls.fetch_add(1, Ordering::Relaxed);
            self.adjacency.len() as u64
        }
        fn for_each_neighbor(&self, vertex: u32, visit: &mut dyn FnMut(u32)) {
            for &(n, _) in &self.adjacency[vertex as usize] {
                visit(n);
            }
        }
        fn for_each_weighted_neighbor(&self, vertex: u32, visit: &mut dyn FnMut(u32, u64)) {
            for &(n, w) in &self.adjacency[vertex as usize] {
                visit(n, if self.unit { 1 } else { w });
            }
        }
    }

    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self) -> u32 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (self.0 >> 33) as u32
        }
        fn below(&mut self, n: u32) -> u32 {
            self.next() % n.max(1)
        }
    }

    /// A random graph (random trees with some links missing, plus extra edges, so some are
    /// disconnected) and a random terminal list (duplicates allowed, sometimes an out-of-range
    /// one, sometimes empty).
    fn case(seed: u64) -> (Graph, Vec<u32>) {
        let mut rng = Lcg(seed.wrapping_mul(0x9E3779B97F4A7C15) ^ 0xABCD);
        let vertices = 2 + rng.below(70) as usize;
        let mut adjacency = vec![Vec::new(); vertices];
        let connected = rng.below(4) != 0;
        for v in 1..vertices as u32 {
            if connected || rng.below(6) != 0 {
                let parent = rng.below(v);
                let w = u64::from(rng.below(9)) + 1;
                adjacency[parent as usize].push((v, w));
                adjacency[v as usize].push((parent, w));
            }
        }
        for _ in 0..rng.below(vertices as u32 * 2) {
            let (a, b) = (rng.below(vertices as u32), rng.below(vertices as u32));
            if a != b {
                let w = u64::from(rng.below(9)) + 1;
                adjacency[a as usize].push((b, w));
                adjacency[b as usize].push((a, w));
            }
        }
        let count = 1 + rng.below(vertices as u32 + 4) as usize;
        let mut terminals: Vec<u32> = (0..count).map(|_| rng.below(vertices as u32)).collect();
        if rng.below(40) == 0 {
            terminals.push(vertices as u32 + 1);
        }
        if rng.below(40) == 0 {
            terminals.clear();
        }
        let graph = Graph {
            adjacency,
            unit: rng.below(2) == 0,
            calls: AtomicU64::new(0),
        };
        (graph, terminals)
    }

    fn pool(threads: usize) -> rayon::ThreadPool {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .expect("pool")
    }

    #[test]
    fn the_parallel_hop_bound_equals_the_serial_one_in_pools_of_1_2_and_8() {
        let pools = [pool(1), pool(2), pool(8)];
        let mut speculated = 0u64;
        for seed in 0..600u64 {
            let (graph, terminals) = case(seed);
            for max in [0, 1, 2, 3, 4, 6, 9, 20, u32::MAX] {
                let expected = hop::exact_terminal_path_bound_serial(&graph, &terminals, max);
                for pool in &pools {
                    let (got, stats) = pool
                        .install(|| exact_terminal_path_bound_with_stats(&graph, &terminals, max));
                    assert_eq!(got, expected, "seed {seed} max {max}");
                    assert_eq!(
                        got,
                        pool.install(|| exact_terminal_path_bound(&graph, &terminals, max))
                    );
                    if pool.current_num_threads() == 1 {
                        assert_eq!(stats.speculative_run, 0);
                    }
                    speculated += stats.speculative_run;
                }
            }
        }
        assert!(speculated > 0, "the property test never speculated");
    }

    #[test]
    fn the_parallel_weighted_diameter_equals_the_serial_one_in_pools_of_1_2_and_8() {
        let pools = [pool(1), pool(2), pool(8)];
        let mut speculated = 0u64;
        for seed in 0..600u64 {
            let (graph, terminals) = case(seed);
            let expected = weighted::exact_weighted_terminal_diameter_serial(&graph, &terminals);
            for pool in &pools {
                let (got, stats) = pool
                    .install(|| exact_weighted_terminal_diameter_with_stats(&graph, &terminals));
                assert_eq!(got, expected, "seed {seed}");
                assert_eq!(
                    got,
                    pool.install(|| exact_weighted_terminal_diameter(&graph, &terminals))
                );
                speculated += stats.speculative_run;
            }
        }
        assert!(speculated > 0, "the property test never speculated");
    }

    /// In a pool of one thread the work is the serial loop's: the same searches, counted through
    /// `vertex_count` (one call per search, and the same terminal check before the loop). The only
    /// difference is a search saved when a midpoint is a pivot measured earlier.
    #[test]
    fn in_a_pool_of_one_thread_the_searches_are_the_serial_count() {
        let one = pool(1);
        for seed in 0..300u64 {
            let (graph, terminals) = case(seed);
            for max in [1, 3, u32::MAX] {
                graph.calls.store(0, Ordering::Relaxed);
                let _ = hop::exact_terminal_path_bound_serial(&graph, &terminals, max);
                let serial = graph.calls.swap(0, Ordering::Relaxed);
                let (_, stats) =
                    one.install(|| exact_terminal_path_bound_with_stats(&graph, &terminals, max));
                // A midpoint that is an earlier pivot is read from its kept row, not searched again.
                assert_eq!(
                    graph.calls.swap(0, Ordering::Relaxed) + stats.midpoint_cached,
                    serial,
                    "hop {seed}"
                );
                assert_eq!(stats.batches, stats.pivot_searches);
            }
            let _ = weighted::exact_weighted_terminal_diameter_serial(&graph, &terminals);
            let serial = graph.calls.swap(0, Ordering::Relaxed);
            let _ = one.install(|| exact_weighted_terminal_diameter(&graph, &terminals));
            // The weighted loop reuses the pivot's own row when its center is the pivot, which the
            // serial loop searches again: never more than the serial count.
            assert!(
                graph.calls.swap(0, Ordering::Relaxed) <= serial,
                "weighted {seed}"
            );
        }
    }

    #[test]
    fn candidates_follow_the_rule_order_and_skip_what_is_asked() {
        let bounds = [5u32, 9, 9, 1, 9];
        let terminals = [10, 11, 12, 13, 11];
        // Order: index 1 (9), 2 (9), 4 (9), 0 (5), 3 (1); vertex 11 appears twice.
        assert_eq!(
            next_candidates(&bounds, &terminals, 3, &|_| false),
            vec![11, 12]
        );
        assert_eq!(
            next_candidates(&bounds, &terminals, 4, &|v| v == 11),
            vec![12, 10, 13]
        );
        assert!(next_candidates(&bounds, &terminals, 0, &|_| false).is_empty());
    }
}
