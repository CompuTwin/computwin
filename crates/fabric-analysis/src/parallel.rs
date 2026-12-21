//! Parallel analysis algorithms using Rayon.
//!
//! Provides parallel implementations for large-scale analysis
//! operations across many vertices.

use fabric_graph::{FabricGraph, FailureSet, Tier};
use rayon::prelude::*;
use roaring::RoaringBitmap;

use crate::reachability::{bfs_reachable_excluding, ReachabilityResult};

/// Selection algorithm used by an explicitly approximate analysis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApproximateSelectionMethod {
    /// Select source indices `first_index`, `first_index + stride`, ... in
    /// canonical graph order.
    DeterministicStride { first_index: usize, stride: usize },
}

/// What population coverage an approximate count represents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApproximationCoverageSemantics {
    /// Every target is evaluated for each selected source; unselected sources
    /// have no implied or scaled counts.
    AllTargetsForSampledSources,
}

/// Statistical interpretation of an approximate result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApproximationErrorSemantics {
    /// Deterministic stride sampling carries no statistical confidence/error bound.
    NoStatisticalErrorBound,
}

/// Complete provenance for an explicitly approximate analysis.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApproximationProvenance {
    pub selection_method: ApproximateSelectionMethod,
    pub requested_sample_size: usize,
    pub sampled_population: u64,
    pub total_population: u64,
    /// `true` because the same ordered graph yields the same selected sources.
    pub deterministic: bool,
    /// No seed exists for deterministic stride selection.
    pub seed: Option<u64>,
    pub coverage_semantics: ApproximationCoverageSemantics,
    pub error_semantics: ApproximationErrorSemantics,
}

/// A sampled result that cannot be mistaken for an exact report.
#[derive(Debug, Clone, PartialEq)]
pub struct ApproximateAnalysis<T> {
    pub observed: T,
    pub provenance: ApproximationProvenance,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ApproximationError {
    #[error("approximate analysis sample size must be greater than zero")]
    ZeroSampleSize,
}

fn deterministic_stride_sample(
    sources: &[u32],
    requested_sample_size: usize,
) -> Result<(Vec<u32>, ApproximationProvenance), ApproximationError> {
    if requested_sample_size == 0 {
        return Err(ApproximationError::ZeroSampleSize);
    }
    let stride = std::cmp::max(1, sources.len() / requested_sample_size);
    let sampled = sources.iter().step_by(stride).copied().collect::<Vec<_>>();
    let provenance = ApproximationProvenance {
        selection_method: ApproximateSelectionMethod::DeterministicStride {
            first_index: 0,
            stride,
        },
        requested_sample_size,
        sampled_population: sampled.len() as u64,
        total_population: sources.len() as u64,
        deterministic: true,
        seed: None,
        coverage_semantics: ApproximationCoverageSemantics::AllTargetsForSampledSources,
        error_semantics: ApproximationErrorSemantics::NoStatisticalErrorBound,
    };
    Ok((sampled, provenance))
}

fn record_observed_hop(hop_counts: &mut Vec<u64>, distance: usize) {
    if distance >= hop_counts.len() {
        hop_counts.resize(distance + 1, 0);
    }
    hop_counts[distance] += 1;
}

/// Parallel analysis utilities.
pub struct ParallelAnalysis<'a> {
    graph: &'a FabricGraph,
}

impl<'a> ParallelAnalysis<'a> {
    /// Create a new parallel analysis context.
    pub fn new(graph: &'a FabricGraph) -> Self {
        Self { graph }
    }

    /// Compute reachability from all vertices in a tier (parallel).
    pub fn tier_reachability(&self, tier: Tier, failed: &FailureSet) -> Vec<ReachabilityResult> {
        let vertices: Vec<u32> = self
            .graph
            .vertices_in_tier(tier)
            .map(|v| v.index())
            .collect();

        self.batch_reachability(&vertices, failed)
    }

    /// Compute reachability from a batch of vertices (parallel).
    pub fn batch_reachability(
        &self,
        vertices: &[u32],
        failed: &FailureSet,
    ) -> Vec<ReachabilityResult> {
        vertices
            .par_iter()
            .map(|&v| bfs_reachable_excluding(self.graph, v, failed))
            .collect()
    }

    /// Compute reachability from a batch of vertices in chunks (memory-efficient).
    pub fn chunked_reachability<'b>(
        &'b self,
        vertices: &'b [u32],
        failed: &'b FailureSet,
        chunk_size: usize,
    ) -> impl Iterator<Item = Vec<ReachabilityResult>> + 'b {
        vertices.chunks(chunk_size).map(move |chunk| {
            chunk
                .par_iter()
                .map(|&v| bfs_reachable_excluding(self.graph, v, failed))
                .collect()
        })
    }

    /// Find all isolated vertices under a failure (parallel).
    pub fn find_isolated_vertices(&self, failed: &FailureSet) -> RoaringBitmap {
        let num_vertices = self.graph.num_vertices() as u32;

        // Process in chunks for memory efficiency
        let chunk_size = 10000u32;
        let chunks: Vec<_> = (0..num_vertices)
            .step_by(chunk_size as usize)
            .map(|start| start..std::cmp::min(start + chunk_size, num_vertices))
            .collect();

        let isolated_chunks: Vec<RoaringBitmap> = chunks
            .par_iter()
            .map(|range| {
                let mut isolated = RoaringBitmap::new();
                for v in range.clone() {
                    if failed.is_vertex_failed(v) {
                        continue;
                    }
                    let reachable = bfs_reachable_excluding(self.graph, v, failed);
                    if reachable.count() == 1 {
                        isolated.insert(v);
                    }
                }
                isolated
            })
            .collect();

        // Merge all chunks
        let mut result = RoaringBitmap::new();
        for chunk in isolated_chunks {
            result |= chunk;
        }
        result
    }

    /// Approximate a hop-count distribution from deterministically sampled sources.
    pub fn approximate_hop_count_distribution(
        &self,
        source_tier: Tier,
        target_tier: Tier,
        sample_size: usize,
        failed: &FailureSet,
    ) -> Result<ApproximateAnalysis<HopCountDistribution>, ApproximationError> {
        let sources: Vec<u32> = self
            .graph
            .vertices_in_tier(source_tier)
            .map(|v| v.index())
            .collect();

        let targets: Vec<u32> = self
            .graph
            .vertices_in_tier(target_tier)
            .map(|v| v.index())
            .collect();

        let (sampled_sources, provenance) = deterministic_stride_sample(&sources, sample_size)?;

        // Compute distances in parallel
        let results: Vec<crate::reachability::ReachabilityResult> = sampled_sources
            .par_iter()
            .map(|&src| crate::reachability::bfs_reachable_with_distances(self.graph, src, failed))
            .collect();

        // Aggregate hop counts
        let mut hop_counts = Vec::new();
        let mut unreachable = 0u64;
        let mut total_pairs = 0u64;

        for result in &results {
            if let Some(distances) = &result.distances {
                for &target in &targets {
                    total_pairs += 1;
                    if result.is_reachable(target) {
                        let dist = distances[target as usize] as usize;
                        record_observed_hop(&mut hop_counts, dist);
                    } else {
                        unreachable += 1;
                    }
                }
            }
        }

        Ok(ApproximateAnalysis {
            observed: HopCountDistribution {
                hop_counts,
                unreachable,
                total_pairs,
            },
            provenance,
        })
    }

    /// Approximate tier-pair connectivity from deterministically sampled sources.
    pub fn approximate_tier_pair_connectivity(
        &self,
        tier_a: Tier,
        tier_b: Tier,
        sample_size: usize,
        failed: &FailureSet,
    ) -> Result<ApproximateAnalysis<ConnectivitySummary>, ApproximationError> {
        let vertices_a: Vec<u32> = self
            .graph
            .vertices_in_tier(tier_a)
            .map(|v| v.index())
            .collect();

        let vertices_b: Vec<u32> = self
            .graph
            .vertices_in_tier(tier_b)
            .map(|v| v.index())
            .collect();

        let (sampled_a, provenance) = deterministic_stride_sample(&vertices_a, sample_size)?;

        // Check connectivity in parallel
        let results: Vec<(u64, u64)> = sampled_a
            .par_iter()
            .map(|&a| {
                let reachable = bfs_reachable_excluding(self.graph, a, failed);
                let connected = vertices_b
                    .iter()
                    .filter(|&&b| reachable.is_reachable(b))
                    .count() as u64;
                (connected, vertices_b.len() as u64)
            })
            .collect();

        let total_connected: u64 = results.iter().map(|(c, _)| c).sum();
        let total_pairs: u64 = results.iter().map(|(_, t)| t).sum();

        Ok(ApproximateAnalysis {
            observed: ConnectivitySummary {
                connected_pairs: total_connected,
                total_pairs,
                connectivity_ratio: if total_pairs > 0 {
                    total_connected as f64 / total_pairs as f64
                } else {
                    0.0
                },
            },
            provenance,
        })
    }
}

/// Distribution of hop counts between vertex pairs.
#[derive(Debug, Clone, Default)]
pub struct HopCountDistribution {
    /// Count of pairs at each hop distance
    pub hop_counts: Vec<u64>,
    /// Number of unreachable pairs
    pub unreachable: u64,
    /// Total pairs analyzed
    pub total_pairs: u64,
}

impl HopCountDistribution {
    /// Get the average hop count (excluding unreachable).
    pub fn average_hops(&self) -> f64 {
        let total_hops: u64 = self
            .hop_counts
            .iter()
            .enumerate()
            .map(|(h, &count)| h as u64 * count)
            .sum();
        let reachable = self.total_pairs - self.unreachable;
        if reachable > 0 {
            total_hops as f64 / reachable as f64
        } else {
            0.0
        }
    }

    /// Get the maximum hop count observed.
    pub fn max_hops(&self) -> usize {
        self.hop_counts
            .iter()
            .enumerate()
            .rev()
            .find(|(_, &count)| count > 0)
            .map(|(h, _)| h)
            .unwrap_or(0)
    }

    /// Get the percentage of unreachable pairs.
    pub fn unreachable_percent(&self) -> f64 {
        if self.total_pairs > 0 {
            100.0 * self.unreachable as f64 / self.total_pairs as f64
        } else {
            0.0
        }
    }
}

/// Summary of connectivity between vertex sets.
#[derive(Debug, Clone, Default)]
pub struct ConnectivitySummary {
    /// Number of connected pairs
    pub connected_pairs: u64,
    /// Total pairs checked
    pub total_pairs: u64,
    /// Ratio of connected pairs
    pub connectivity_ratio: f64,
}

impl ConnectivitySummary {
    /// Check if connectivity is perfect (100%).
    pub fn is_fully_connected(&self) -> bool {
        self.connectivity_ratio >= 1.0 - f64::EPSILON
    }

    /// Get connectivity as a percentage.
    pub fn connectivity_percent(&self) -> f64 {
        self.connectivity_ratio * 100.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approximate_stride_provenance_is_complete_and_does_not_imply_scaling() {
        let sources = (0..10).collect::<Vec<_>>();
        let (sampled, provenance) = deterministic_stride_sample(&sources, 3).unwrap();

        assert_eq!(sampled, vec![0, 3, 6, 9]);
        assert_eq!(provenance.requested_sample_size, 3);
        assert_eq!(provenance.sampled_population, 4);
        assert_eq!(provenance.total_population, 10);
        assert!(provenance.deterministic);
        assert_eq!(provenance.seed, None);
        assert_eq!(
            provenance.selection_method,
            ApproximateSelectionMethod::DeterministicStride {
                first_index: 0,
                stride: 3,
            }
        );
        assert_eq!(
            provenance.coverage_semantics,
            ApproximationCoverageSemantics::AllTargetsForSampledSources
        );
        assert_eq!(
            provenance.error_semantics,
            ApproximationErrorSemantics::NoStatisticalErrorBound
        );
    }

    #[test]
    fn approximate_analysis_rejects_zero_sample_size() {
        assert_eq!(
            deterministic_stride_sample(&[0, 1], 0),
            Err(ApproximationError::ZeroSampleSize)
        );
    }

    #[test]
    fn hop_count_buckets_include_distances_beyond_the_legacy_cap() {
        let mut hop_counts = Vec::new();

        record_observed_hop(&mut hop_counts, 40);

        assert_eq!(hop_counts.len(), 41);
        assert_eq!(hop_counts[40], 1);
        assert_eq!(hop_counts.iter().sum::<u64>(), 1);
    }

    #[test]
    fn test_hop_count_distribution_average() {
        let dist = HopCountDistribution {
            hop_counts: vec![0, 10, 20, 10, 0],
            unreachable: 5,
            total_pairs: 45,
        };

        // Average = (1*10 + 2*20 + 3*10) / 40 = 80/40 = 2.0
        assert!((dist.average_hops() - 2.0).abs() < 0.01);
    }

    #[test]
    fn test_connectivity_summary() {
        let summary = ConnectivitySummary {
            connected_pairs: 90,
            total_pairs: 100,
            connectivity_ratio: 0.9,
        };

        assert!(!summary.is_fully_connected());
        assert!((summary.connectivity_percent() - 90.0).abs() < 0.01);
    }
}
