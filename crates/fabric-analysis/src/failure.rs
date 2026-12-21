//! Failure simulation and impact analysis.
//!
//! Provides tools for simulating failures (cable cuts, rack outages, etc.)
//! and analyzing their impact on network connectivity.

use fabric_graph::{
    CableId, FabricGraph, FailureSet, NodeType, ReachabilityScopeView, Tier, VertexId,
};
use roaring::RoaringBitmap;
use rustc_hash::FxHashMap;
use std::collections::{BTreeMap, BTreeSet};

use crate::connectivity::{connected_components, required_pair_losses, LiveNeighbors};
use crate::routing::{RoutingError, RoutingPolicy, RoutingView};

/// Impact analysis of a failure.
#[derive(Debug, Clone)]
pub struct FailureImpact {
    /// The failure set that was analyzed
    pub failure: FailureSet,
    /// Surviving vertices newly isolated by the failure: they reached another reachability
    /// endpoint before it and reach none after it (see [`LiveNeighbors`]). Vertices already
    /// cut off and removed vertices are excluded.
    pub isolated_vertices: u64,
    /// Originally connected vertex pairs no longer connected after failure,
    /// including pairs with an endpoint removed by the failure.
    pub lost_pairs: u64,
    /// Required in-domain compute pairs connected before the failure whose
    /// endpoints both survive and are no longer connected, under the
    /// simulator's routing policy (RT-ARCH-763).
    pub lost_required_pairs: u64,
    /// Required in-domain compute pairs connected before the failure with at
    /// least one endpoint removed by the failure.
    pub failed_endpoint_required_pairs: u64,
    /// Original number of connected components
    pub original_components: usize,
    /// Number of connected components after failure
    pub resulting_components: usize,
    /// Surviving vertices newly isolated (see [`FailureImpact::isolated_vertices`])
    pub isolated_vertex_set: RoaringBitmap,
    /// Whether survivors of a previously connected component were split apart
    pub causes_partition: bool,
}

impl FailureImpact {
    /// Check if the failure splits connected survivors or newly isolates a survivor.
    pub fn is_significant(&self) -> bool {
        self.causes_partition || self.isolated_vertices > 0
    }

    /// Fraction of original graph vertices that survive but become newly isolated.
    pub fn severity(&self, total_vertices: u64) -> f64 {
        if total_vertices == 0 {
            return 0.0;
        }
        self.isolated_vertices as f64 / total_vertices as f64
    }
}

/// A requested cable failure cannot be represented as a verified physical cut.
#[derive(Debug, thiserror::Error)]
pub enum CableFailureError {
    /// The graph could not resolve the requested public cable identity.
    #[error(transparent)]
    Graph(#[from] fabric_graph::GraphError),
    /// The GraphIR cable group contains an edge adjacent to a typed crossbar vertex.
    #[error("cable {cable_id} at graph edge {edge_index} touches a switch crossbar vertex and cannot be treated as a physical cable-cut target")]
    CrossbarAdjacent { cable_id: CableId, edge_index: u32 },
    /// The graph does not expose typed endpoints for a cable group's edge.
    #[error("cannot verify endpoints for cable {cable_id} at graph edge {edge_index}")]
    MissingEdgeEndpoints { cable_id: CableId, edge_index: u32 },
}

/// Failure simulator for analyzing network resilience.
///
/// Whole-graph impact ([`FailureImpact`]) always uses connected components.
/// Required in-domain pair counts follow the simulator's [`RoutingPolicy`]:
/// `Any` counts pairs inside components, `ValleyFree` runs a per-source
/// search from every required member, because up/down reachability is not
/// transitive (RT-ARCH-772, RT-ARCH-751).
pub struct FailureSimulator<'a> {
    graph: &'a FabricGraph,
    baseline_components: Vec<RoaringBitmap>,
    baseline_component_by_vertex: Vec<usize>,
    /// Persisted reachability scope that defines required pairs.
    scope: ReachabilityScopeView<'a>,
    /// Per baseline component: compute members by reachability domain.
    baseline_domain_counts: Vec<FxHashMap<u32, u64>>,
    /// Which neighbors of each vertex lead to a reachability endpoint.
    live: LiveNeighbors,
    /// Valley-free only: required pairs reachable with no failure.
    baseline_valley_free_pairs: u64,
    routing: RoutingView<'a>,
}

impl<'a> FailureSimulator<'a> {
    /// Create a new failure simulator that accepts every graph path.
    ///
    /// Missing reachability-scope evidence is an error (RT-ARCH-763).
    pub fn new(graph: &'a FabricGraph) -> fabric_graph::Result<Self> {
        Self::with_routing(graph, RoutingPolicy::Any).map_err(|error| match error {
            RoutingError::MissingScope(error) | RoutingError::MissingEvidence(error) => error,
            other => unreachable!("the any-path policy needs no tier ranks: {other}"),
        })
    }

    /// Create a failure simulator whose required-pair counts follow `policy`.
    pub fn with_routing(
        graph: &'a FabricGraph,
        policy: RoutingPolicy,
    ) -> Result<Self, RoutingError> {
        let routing = RoutingView::new(graph, policy)?;
        let scope = graph
            .reachability_scope()
            .map_err(RoutingError::MissingScope)?;
        let baseline_components = connected_components(graph, &FailureSet::new());
        let mut baseline_component_by_vertex = vec![0; graph.num_vertices() as usize];
        let mut baseline_domain_counts = vec![FxHashMap::default(); baseline_components.len()];
        for (component_index, component) in baseline_components.iter().enumerate() {
            for vertex in component.iter() {
                baseline_component_by_vertex[vertex as usize] = component_index;
                if let Some(domain) = scope.domain_of(vertex) {
                    *baseline_domain_counts[component_index]
                        .entry(domain)
                        .or_default() += 1;
                }
            }
        }
        let live = LiveNeighbors::build(graph, &scope);
        let mut simulator = Self {
            graph,
            baseline_components,
            baseline_component_by_vertex,
            scope,
            baseline_domain_counts,
            live,
            baseline_valley_free_pairs: 0,
            routing,
        };
        if policy == RoutingPolicy::ValleyFree {
            simulator.baseline_valley_free_pairs =
                simulator.required_pairs_per_source(&scope, &FailureSet::new());
        }
        Ok(simulator)
    }

    /// The routing policy required-pair counts follow.
    pub fn routing_policy(&self) -> RoutingPolicy {
        self.routing.policy()
    }

    /// Required in-domain compute pairs reachable under `failure`, and the
    /// total number of required pairs (every member, failed or not).
    ///
    /// A pair with a failed endpoint is not reachable. Missing scope evidence
    /// is an error.
    pub fn required_pair_counts(&self, failure: &FailureSet) -> fabric_graph::Result<(u64, u64)> {
        let scope = self.graph.reachability_scope()?;
        let total = (0..scope.domain_count() as u32)
            .map(|domain| {
                let n = scope
                    .domain(domain)
                    .expect("persisted domain offsets were checked at graph open")
                    .len() as u64;
                n * n.saturating_sub(1) / 2
            })
            .sum();
        let reachable = match self.routing.policy() {
            RoutingPolicy::Any => {
                required_pairs_in_components(&scope, &connected_components(self.graph, failure))
            }
            RoutingPolicy::ValleyFree => self.required_pairs_per_source(&scope, failure),
        };
        Ok((reachable, total))
    }

    /// Required in-domain compute pairs reachable before `failure` and not
    /// after it, including pairs with a failed endpoint: the sum of
    /// [`FailureImpact::lost_required_pairs`] and
    /// [`FailureImpact::failed_endpoint_required_pairs`].
    pub fn lost_required_pairs(&self, failure: &FailureSet) -> fabric_graph::Result<u64> {
        let (baseline, _) = self.required_pair_counts(&FailureSet::new())?;
        let (after, _) = self.required_pair_counts(failure)?;
        Ok(baseline.saturating_sub(after))
    }

    /// Per-source count: from every active member, search the accepted paths
    /// and count each later member of the same domain it reaches once.
    fn required_pairs_per_source(
        &self,
        scope: &fabric_graph::ReachabilityScopeView<'_>,
        failure: &FailureSet,
    ) -> u64 {
        let mut pairs = 0u64;
        for domain in 0..scope.domain_count() as u32 {
            let members = scope
                .domain(domain)
                .expect("persisted domain offsets were checked at graph open");
            for (position, &member) in members.iter().enumerate() {
                if failure.is_vertex_failed(member) {
                    continue;
                }
                let reached = self.routing.reachable_from(member, failure);
                pairs += members[position + 1..]
                    .iter()
                    .filter(|&&peer| reached.contains(peer))
                    .count() as u64;
            }
        }
        pairs
    }

    /// Analyze the impact of a failure on surviving graph vertices.
    pub fn analyze_failure(&self, failure: &FailureSet) -> FailureImpact {
        self.impact_from_components(failure, connected_components(self.graph, failure))
    }

    fn impact_from_components(
        &self,
        failure: &FailureSet,
        post_failure_components: Vec<RoaringBitmap>,
    ) -> FailureImpact {
        // Component counts alone cannot detect a split when the same failure
        // also removes another baseline component. Compare surviving membership
        // within each original component instead.
        let mut post_component_by_baseline = vec![None; self.baseline_components.len()];
        let mut causes_partition = false;
        for (post_index, component) in post_failure_components.iter().enumerate() {
            for vertex in component.iter() {
                let baseline_index = self.baseline_component_by_vertex[vertex as usize];
                match post_component_by_baseline[baseline_index] {
                    Some(first_post_index) if first_post_index != post_index => {
                        causes_partition = true;
                    }
                    None => post_component_by_baseline[baseline_index] = Some(post_index),
                    _ => {}
                }
            }
        }

        // Newly isolated: a survivor that reached another reachability endpoint (it had a live
        // neighbor, see [`LiveNeighbors`]) and no longer reaches one directly. Dead ends such
        // as export stubs do not keep it connected.
        let mut isolated = RoaringBitmap::new();
        for vertex in 0..self.graph.num_vertices() as u32 {
            if failure.is_vertex_failed(vertex) || !self.live.has_live(vertex) {
                continue;
            }
            let connected = self
                .graph
                .neighbors_with_edges(vertex)
                .zip(self.live.of(vertex))
                .any(|((neighbor, edge), &live)| {
                    live && !failure.is_vertex_failed(neighbor) && !failure.is_edge_failed(edge)
                });
            if !connected {
                isolated.insert(vertex);
            }
        }

        // Calculate lost pairs (simplified: compare component sizes)
        let original_total_pairs = self.count_pairs_in_components(&self.baseline_components);
        let post_failure_pairs = self.count_pairs_in_components(&post_failure_components);
        let lost_pairs = original_total_pairs.saturating_sub(post_failure_pairs);
        let (lost_required_pairs, failed_endpoint_required_pairs) =
            self.required_pair_impact(failure, &post_failure_components);

        FailureImpact {
            failure: failure.clone(),
            isolated_vertices: isolated.len(),
            lost_pairs,
            lost_required_pairs,
            failed_endpoint_required_pairs,
            original_components: self.baseline_components.len(),
            resulting_components: post_failure_components.len(),
            isolated_vertex_set: isolated,
            causes_partition,
        }
    }

    /// Simulate a cable cut.
    ///
    /// Rejects a public cable group if any edge touches a typed crossbar
    /// vertex. Crossbar adjacency makes the group ineligible as a physical
    /// cable-cut target without asserting what relation that edge represents.
    pub fn simulate_cable_cut(
        &self,
        cable_id: CableId,
    ) -> Result<FailureImpact, CableFailureError> {
        let failure = self.graph.fail_cable(cable_id)?;
        self.require_physical_cable_edges(cable_id, &failure)?;
        Ok(self.analyze_failure(&failure))
    }

    /// Simulate a cable cut by name.
    pub fn simulate_cable_cut_by_name(
        &self,
        name: &str,
    ) -> Result<FailureImpact, CableFailureError> {
        self.simulate_cable_cut(self.graph.cable_id_by_name(name)?)
    }

    /// Simulate cutting several named cables at once: the union of their
    /// failure sets (RT-ARCH-771). Every member must be a physical cable-cut
    /// target; one crossbar-adjacent or unknown member rejects the group.
    pub fn simulate_cable_cuts_by_name(
        &self,
        names: &[&str],
    ) -> Result<FailureImpact, CableFailureError> {
        let mut union = FailureSet::new();
        for name in names {
            // A connection is a public cable between devices or a conductor inside one.
            let Ok(cable_id) = self.graph.cable_id_by_name(name) else {
                union.merge(&self.graph.fail_connection_by_name(name)?);
                continue;
            };
            let failure = self.graph.fail_cable(cable_id)?;
            self.require_physical_cable_edges(cable_id, &failure)?;
            union.merge(&failure);
        }
        Ok(self.analyze_failure(&union))
    }

    fn require_physical_cable_edges(
        &self,
        cable_id: CableId,
        failure: &FailureSet,
    ) -> Result<(), CableFailureError> {
        for edge_index in failure.edges.iter() {
            let (left, right) = self
                .graph
                .edge(edge_index)
                .and_then(|edge| edge.endpoints())
                .ok_or(CableFailureError::MissingEdgeEndpoints {
                    cable_id,
                    edge_index,
                })?;
            if left.node_type() == NodeType::CrossbarPort
                || right.node_type() == NodeType::CrossbarPort
            {
                return Err(CableFailureError::CrossbarAdjacent {
                    cable_id,
                    edge_index,
                });
            }
        }
        Ok(())
    }

    /// The members of a reachability domain that `failure` leaves with nothing to reach that
    /// they could reach before it, sorted by vertex index: what the failure loses.
    ///
    /// What a member needs to reach is its domain's suppliers. A domain with some sources
    /// (members for which `is_source` holds) among its members is supplied by those: a source is never lost, and every other member is
    /// lost when it reached a source before the failure and reaches none after it. A domain with
    /// no source is symmetric: every other member supplies it. For a domain of power terminals
    /// the sources are the output terminals (the feed) and the lost members are the loads that
    /// lost their source; for a domain of NICs it is the NICs left alone. Failed members are not
    /// listed (see [`Self::lost_with_failed_members`] for those). Reachability is the connected
    /// component, as for [`FailureImpact`].
    pub fn lost_members(&self, failure: &FailureSet, is_source: impl Fn(u32) -> bool) -> Vec<u32> {
        self.lost_in_domains(failure, is_source, false)
    }

    /// The members that `failure` itself removes and that had a supplier before it: the loads
    /// that go down with the device that holds them (a die's supply pin when its board fails).
    /// Counted as [`Self::lost_members`] counts, except that a member is removed rather than cut
    /// off, and a source is never listed. Sorted by vertex index.
    pub fn lost_with_failed_members(
        &self,
        failure: &FailureSet,
        is_source: impl Fn(u32) -> bool,
    ) -> Vec<u32> {
        self.lost_in_domains(failure, is_source, true)
    }

    fn lost_in_domains(
        &self,
        failure: &FailureSet,
        is_source: impl Fn(u32) -> bool,
        failed: bool,
    ) -> Vec<u32> {
        /// Members and sources of one domain in one component.
        #[derive(Default, Clone, Copy)]
        struct Counts {
            members: u64,
            sources: u64,
        }
        let tally = |components: &[RoaringBitmap]| {
            let mut counts = FxHashMap::<(usize, u32), Counts>::default();
            let mut component_of = FxHashMap::<u32, usize>::default();
            for (index, component) in components.iter().enumerate() {
                for vertex in component.iter() {
                    let Some(domain) = self.scope.domain_of(vertex) else {
                        continue;
                    };
                    let entry = counts.entry((index, domain)).or_default();
                    entry.members += 1;
                    entry.sources += u64::from(is_source(vertex));
                    component_of.insert(vertex, index);
                }
            }
            (counts, component_of)
        };
        let (before, before_of) = tally(&self.baseline_components);
        let (after, after_of) = tally(&connected_components(self.graph, failure));
        let sourced: rustc_hash::FxHashSet<u32> = before
            .iter()
            .filter(|(_, counts)| counts.sources > 0)
            .map(|((_, domain), _)| *domain)
            .collect();
        let mut lost = Vec::new();
        // The members to judge and the component each reaches its suppliers in after the
        // failure: the survivors, or, for the failed ones, none.
        let judged: Vec<(u32, Option<usize>)> = if failed {
            before_of
                .keys()
                .filter(|member| !after_of.contains_key(member))
                .map(|&member| (member, None))
                .collect()
        } else {
            after_of
                .iter()
                .map(|(&member, &component)| (member, Some(component)))
                .collect()
        };
        for (member, after_component) in judged {
            let domain = self
                .scope
                .domain_of(member)
                .expect("tallied members have a domain");
            let is_sourced = sourced.contains(&domain);
            if is_sourced && is_source(member) {
                continue;
            }
            let suppliers = |counts: Option<&Counts>| {
                counts.map_or(0, |c| {
                    if is_sourced {
                        c.sources
                    } else {
                        c.members.saturating_sub(1)
                    }
                })
            };
            let reached_before = suppliers(before.get(&(before_of[&member], domain)));
            let reaches_after =
                after_component.map_or(0, |component| suppliers(after.get(&(component, domain))));
            if reached_before > 0 && reaches_after == 0 {
                lost.push(member);
            }
        }
        lost.sort_unstable();
        lost
    }

    /// Simulate a vertex failure.
    pub fn simulate_vertex_failure(&self, vertex_id: VertexId) -> FailureImpact {
        let failure = self.graph.fail_vertices(std::iter::once(vertex_id));
        self.analyze_failure(&failure)
    }

    /// Simulate multiple vertex failures.
    pub fn simulate_multi_vertex_failure(
        &self,
        vertex_ids: impl IntoIterator<Item = VertexId>,
    ) -> FailureImpact {
        let failure = self.graph.fail_vertices(vertex_ids);
        self.analyze_failure(&failure)
    }

    /// Find vertices whose removal splits connected survivors or newly isolates one.
    pub fn find_critical_vertices(&self, tier: Option<Tier>) -> Vec<(u32, FailureImpact)> {
        let vertices: Vec<u32> = if let Some(t) = tier {
            self.graph.vertices_in_tier(t).map(|v| v.index()).collect()
        } else {
            (0..self.graph.num_vertices() as u32).collect()
        };

        let mut critical = Vec::new();

        for v in vertices {
            if let Some(vertex_ref) = self.graph.vertex(v) {
                let impact = self.simulate_vertex_failure(vertex_ref.id());
                if impact.is_significant() {
                    critical.push((v, impact));
                }
            }
        }

        // Sort by severity (most severe first)
        critical.sort_by(|a, b| b.1.isolated_vertices.cmp(&a.1.isolated_vertices));

        critical
    }

    /// Find vertices whose failure disconnects compute pairs required by the
    /// persisted reachability domains, most required pairs lost first.
    ///
    /// See [`Self::critical_vertex_report`]; this returns its rows only.
    pub fn find_critical_vertices_by_required_pairs(
        &self,
        tier: Option<Tier>,
    ) -> fabric_graph::Result<Vec<CriticalVertex>> {
        Ok(self.critical_vertex_report(tier)?.critical)
    }

    /// Fabric criticality of every vertex in `tier` (every vertex for `None`).
    ///
    /// A vertex is critical when its failure disconnects a required in-domain
    /// compute pair whose endpoints both survive. Pairs with the failed vertex
    /// itself are endpoint loss: they are reported on each row and counted in
    /// [`CriticalVertexReport::endpoint_only`] for vertices that lose nothing
    /// else, but never make a vertex critical (RT-ARCH-763). Rows sort by
    /// lost pairs, then newly isolated vertices (both descending), then index.
    ///
    /// Under [`RoutingPolicy::Any`] one O(V + E) pass
    /// ([`required_pair_losses`]) covers every vertex. `ValleyFree` keeps a
    /// per-source search per candidate, because up/down reachability is not
    /// transitive. Missing scope evidence is an error.
    pub fn critical_vertex_report(
        &self,
        tier: Option<Tier>,
    ) -> fabric_graph::Result<CriticalVertexReport> {
        let scope = self.graph.reachability_scope()?;
        let mut losses = required_pair_losses(self.graph, &scope);
        let candidates: Vec<u32> = match tier {
            Some(t) => self.graph.vertices_in_tier(t).map(|v| v.index()).collect(),
            None => (0..self.graph.num_vertices() as u32).collect(),
        };
        if self.routing.policy() == RoutingPolicy::ValleyFree {
            let none = FailureSet::new();
            let baseline = self.baseline_valley_free_pairs;
            for &vertex in &candidates {
                let endpoint = match scope.domain_of(vertex) {
                    Some(domain) => {
                        let reached = self.routing.reachable_from(vertex, &none);
                        scope
                            .domain(domain)
                            .expect("persisted domain offsets were checked at graph open")
                            .iter()
                            .filter(|&&peer| peer != vertex && reached.contains(peer))
                            .count() as u64
                    }
                    None => 0,
                };
                let Some(vertex_ref) = self.graph.vertex(vertex) else {
                    continue;
                };
                let failure = self.graph.fail_vertices(std::iter::once(vertex_ref.id()));
                let after = self.required_pairs_per_source(&scope, &failure);
                let loss = &mut losses[vertex as usize];
                loss.endpoint_required_pairs = endpoint;
                loss.lost_required_pairs = baseline.saturating_sub(endpoint).saturating_sub(after);
            }
        }

        let mut critical = Vec::new();
        let mut endpoint_only = 0u64;
        for vertex in candidates {
            let loss = losses[vertex as usize];
            if loss.lost_required_pairs > 0 {
                critical.push(CriticalVertex {
                    vertex,
                    lost_required_pairs: loss.lost_required_pairs,
                    endpoint_required_pairs: loss.endpoint_required_pairs,
                    isolated_vertices: loss.isolated_vertices,
                });
            } else if loss.endpoint_required_pairs > 0 {
                endpoint_only += 1;
            }
        }
        critical.sort_by(|a, b| {
            b.lost_required_pairs
                .cmp(&a.lost_required_pairs)
                .then(b.isolated_vertices.cmp(&a.isolated_vertices))
                .then(a.vertex.cmp(&b.vertex))
        });
        Ok(CriticalVertexReport {
            critical,
            endpoint_only,
        })
    }

    /// Analyze reachability from every active compute vertex under a failure.
    ///
    /// Each compute vertex is fully reachable when it can reach every active
    /// compute member of its persisted reachability domain. Reachability is
    /// constant within a connected component, so one exact component scan
    /// replaces repeated per-compute BFS without sampling. Missing scope
    /// evidence is an error; observed partitions cannot define permission.
    pub fn compute_tier_reachability(
        &self,
        failure: &FailureSet,
    ) -> fabric_graph::Result<TierReachabilityReport> {
        let scope = self.graph.reachability_scope()?;
        let domain_populations = (0..scope.domain_count())
            .map(|domain| {
                scope
                    .domain(domain as u32)
                    .expect("persisted domain offsets were checked at graph open")
                    .iter()
                    .filter(|&&vertex| !failure.is_vertex_failed(vertex))
                    .count() as u64
            })
            .collect::<Vec<_>>();
        let compute_count = domain_populations.iter().sum::<u64>();
        let mut fully_reachable = 0u64;
        let mut partially_reachable = 0u64;
        let mut isolated = 0u64;
        let mut total_required_fraction = 0.0;

        if self.routing.policy() == RoutingPolicy::ValleyFree {
            // Up/down reachability is not transitive: search from every
            // active member and count the active peers of its domain it reaches.
            for domain in 0..scope.domain_count() as u32 {
                let members = scope
                    .domain(domain)
                    .expect("persisted domain offsets were checked at graph open");
                let required_compute = domain_populations[domain as usize];
                for &member in members {
                    if failure.is_vertex_failed(member) {
                        continue;
                    }
                    let reached = self.routing.reachable_from(member, failure);
                    let peers = members
                        .iter()
                        .filter(|&&peer| {
                            peer != member
                                && !failure.is_vertex_failed(peer)
                                && reached.contains(peer)
                        })
                        .count() as u64;
                    total_required_fraction += if required_compute > 1 {
                        peers as f64 / (required_compute - 1) as f64
                    } else {
                        1.0
                    };
                    if peers + 1 == required_compute {
                        fully_reachable += 1;
                    } else if peers == 0 {
                        isolated += 1;
                    } else {
                        partially_reachable += 1;
                    }
                }
            }
            return Ok(TierReachabilityReport {
                compute_count,
                fully_reachable,
                partially_reachable,
                isolated,
                avg_reachability: if compute_count > 0 {
                    total_required_fraction / compute_count as f64
                } else {
                    0.0
                },
            });
        }

        let components = connected_components(self.graph, failure);
        for component in components {
            let mut compute_by_domain = BTreeMap::<u32, u64>::new();
            for vertex in component.iter() {
                if let Some(domain) = scope.domain_of(vertex) {
                    *compute_by_domain.entry(domain).or_default() += 1;
                }
            }
            for (domain, component_compute) in compute_by_domain {
                let required_compute = domain_populations[domain as usize];
                let peer_fraction = if required_compute > 1 {
                    (component_compute - 1) as f64 / (required_compute - 1) as f64
                } else {
                    // A singleton domain has no peer obligation to violate.
                    1.0
                };
                total_required_fraction += component_compute as f64 * peer_fraction;
                if component_compute == required_compute {
                    fully_reachable += component_compute;
                } else if component_compute == 1 {
                    isolated += component_compute;
                } else {
                    partially_reachable += component_compute;
                }
            }
        }

        let avg_reachability = if compute_count > 0 {
            total_required_fraction / compute_count as f64
        } else {
            0.0
        };

        Ok(TierReachabilityReport {
            compute_count,
            fully_reachable,
            partially_reachable,
            isolated,
            avg_reachability,
        })
    }

    /// (required pairs lost between survivors, required pairs lost with a
    /// failed endpoint) for `failure`, under the routing policy.
    ///
    /// `Any`: O(V) from the baseline and post-failure components. A pair is
    /// required when its endpoints share a domain and a baseline component;
    /// the post-failure components only split baseline ones.
    fn required_pair_impact(
        &self,
        failure: &FailureSet,
        post_failure_components: &[RoaringBitmap],
    ) -> (u64, u64) {
        let pairs = |n: u64| n * n.saturating_sub(1) / 2;
        // Surviving members per (baseline component, domain).
        let mut failed_members = FxHashMap::<(usize, u32), u64>::default();
        for vertex in failure.vertices.iter() {
            if let Some(domain) = self.scope.domain_of(vertex) {
                let component = self.baseline_component_by_vertex[vertex as usize];
                *failed_members.entry((component, domain)).or_default() += 1;
            }
        }
        let mut baseline = 0u64;
        let mut surviving_baseline = 0u64;
        for (component, counts) in self.baseline_domain_counts.iter().enumerate() {
            for (&domain, &n) in counts {
                let failed = failed_members
                    .get(&(component, domain))
                    .copied()
                    .unwrap_or(0);
                baseline += pairs(n);
                surviving_baseline += pairs(n - failed);
            }
        }
        let failed_endpoint = baseline - surviving_baseline;
        let surviving_after = match self.routing.policy() {
            RoutingPolicy::Any => {
                required_pairs_in_components(&self.scope, post_failure_components)
            }
            RoutingPolicy::ValleyFree => {
                // Up/down reachability is per source: survivors' reachable
                // pairs after the failure, against the baseline pairs that
                // do not touch a failed vertex.
                let after = self.required_pairs_per_source(&self.scope, failure);
                let failed_endpoint_vf = self
                    .baseline_valley_free_pairs
                    .saturating_sub(self.surviving_valley_free_pairs(failure));
                return (
                    self.baseline_valley_free_pairs
                        .saturating_sub(failed_endpoint_vf)
                        .saturating_sub(after),
                    failed_endpoint_vf,
                );
            }
        };
        (
            surviving_baseline.saturating_sub(surviving_after),
            failed_endpoint,
        )
    }

    /// Valley-free required pairs reachable with no failure between members
    /// that `failure` does not remove.
    fn surviving_valley_free_pairs(&self, failure: &FailureSet) -> u64 {
        if failure.vertices.is_empty() {
            return self.baseline_valley_free_pairs;
        }
        let none = FailureSet::new();
        let mut pairs = 0u64;
        for domain in 0..self.scope.domain_count() as u32 {
            let members = self
                .scope
                .domain(domain)
                .expect("persisted domain offsets were checked at graph open");
            for (position, &member) in members.iter().enumerate() {
                if failure.is_vertex_failed(member) {
                    continue;
                }
                let reached = self.routing.reachable_from(member, &none);
                pairs += members[position + 1..]
                    .iter()
                    .filter(|&&peer| !failure.is_vertex_failed(peer) && reached.contains(peer))
                    .count() as u64;
            }
        }
        pairs
    }

    fn count_pairs_in_components(&self, components: &[RoaringBitmap]) -> u64 {
        components
            .iter()
            .map(|c| {
                let n = c.len();
                n * (n - 1) / 2
            })
            .sum()
    }
}

/// Required in-domain pairs inside each component (the `Any` policy:
/// reachability is constant within a component).
fn required_pairs_in_components(
    scope: &fabric_graph::ReachabilityScopeView<'_>,
    components: &[RoaringBitmap],
) -> u64 {
    components
        .iter()
        .map(|component| {
            let mut by_domain = BTreeMap::<u32, u64>::new();
            for vertex in component.iter() {
                if let Some(domain) = scope.domain_of(vertex) {
                    *by_domain.entry(domain).or_default() += 1;
                }
            }
            by_domain.values().map(|n| n * (n - 1) / 2).sum::<u64>()
        })
        .sum()
}

/// A vertex whose failure disconnects required in-domain compute pairs.
#[derive(Debug, Clone)]
pub struct CriticalVertex {
    /// Dense graph index of the failed vertex.
    pub vertex: u32,
    /// Required in-domain compute pairs connected before the failure and not
    /// after, between two surviving endpoints.
    pub lost_required_pairs: u64,
    /// Required in-domain compute pairs connected before the failure that
    /// have the failed vertex itself as an endpoint.
    pub endpoint_required_pairs: u64,
    /// Surviving GraphIR vertices newly isolated: the failed vertex was the only neighbor
    /// through which they reached another reachability endpoint.
    pub isolated_vertices: u64,
}

/// Critical vertices of one tier, and the tier's endpoint-only failures.
#[derive(Debug, Clone)]
pub struct CriticalVertexReport {
    /// Vertices whose failure loses a required pair between survivors.
    pub critical: Vec<CriticalVertex>,
    /// Vertices whose failure loses only pairs with the failed vertex itself.
    pub endpoint_only: u64,
}

/// Exact report on reachability from every active compute vertex.
#[derive(Debug, Clone, PartialEq)]
pub struct TierReachabilityReport {
    /// Total active compute vertices analyzed exhaustively
    pub compute_count: u64,
    /// Compute vertices reaching every active compute member of their declared domain
    pub fully_reachable: u64,
    /// Compute vertices with partial reachability
    pub partially_reachable: u64,
    /// Compute vertices reaching no other active compute member of their declared domain
    pub isolated: u64,
    /// Average fraction of active compute peers reachable within each vertex's declared domain
    /// (singleton domains are vacuously 100% reachable)
    pub avg_reachability: f64,
}

impl TierReachabilityReport {
    /// Get the percentage of fully reachable compute vertices.
    pub fn full_reachability_percent(&self) -> f64 {
        if self.compute_count == 0 {
            0.0
        } else {
            100.0 * self.fully_reachable as f64 / self.compute_count as f64
        }
    }

    /// Check if reachability is healthy (>99% full).
    pub fn is_healthy(&self) -> bool {
        self.full_reachability_percent() > 99.0
    }
}

/// Batch failure analysis for multiple scenarios.
pub struct BatchFailureAnalysis<'a> {
    simulator: FailureSimulator<'a>,
}

impl<'a> BatchFailureAnalysis<'a> {
    /// Create a new batch analyzer. Missing reachability-scope evidence is
    /// an error (RT-ARCH-763).
    pub fn new(graph: &'a FabricGraph) -> fabric_graph::Result<Self> {
        Ok(Self {
            simulator: FailureSimulator::new(graph)?,
        })
    }

    /// Analyze all eligible single-cable failures.
    ///
    /// Public cable groups containing a typed crossbar-adjacent edge are
    /// skipped because they are ineligible as physical cable-cut targets.
    /// Other graph or endpoint-evidence errors fail the batch.
    pub fn analyze_all_cable_failures(
        &self,
    ) -> Result<Vec<(CableId, FailureImpact)>, CableFailureError> {
        // Get unique cable IDs from edges
        let cable_ids = self
            .simulator
            .graph
            .cable_ids()
            .into_iter()
            .collect::<BTreeSet<_>>();

        let mut impacts = Vec::new();
        for cable_id in cable_ids {
            match self.simulator.simulate_cable_cut(cable_id) {
                Ok(impact) => impacts.push((cable_id, impact)),
                Err(CableFailureError::CrossbarAdjacent { .. }) => continue,
                Err(error) => return Err(error),
            }
        }
        Ok(impacts
            .into_iter()
            .filter(|(_, impact)| impact.is_significant())
            .collect())
    }

    /// Find the N most critical failures.
    pub fn find_n_most_critical(
        &self,
        failures: impl Iterator<Item = FailureSet>,
        n: usize,
    ) -> Vec<FailureImpact> {
        let mut impacts: Vec<FailureImpact> = failures
            .map(|f| self.simulator.analyze_failure(&f))
            .collect();

        impacts.sort_by(|a, b| b.isolated_vertices.cmp(&a.isolated_vertices));
        impacts.truncate(n);
        impacts
    }
}

#[cfg(test)]
mod tests {
    // Integration tests with actual graphs
}
