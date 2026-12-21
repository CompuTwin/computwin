//! Graph-stage validation checks.
//!
//! These checks verify that the built graph satisfies structural expectations:
//! reachability, connectivity, resilience, path length bounds, and degree uniformity.

use std::collections::{BTreeMap, BTreeSet, HashMap};

pub use fabric_analysis::check_summary::nicless_outcome;
use fabric_analysis::check_summary::{
    self as cs, BridgeSummary, DegreeSummary, PartitionSummary, ReachabilityOutcome,
    ReachabilitySummary,
};
use fabric_analysis::{bfs_reachable_excluding, StaticComponentIndex};
use fabric_graph::{FailureSet, HierarchyKind, HierarchyNodeId, NodeType};

use crate::domains::{
    bounded_list, bounded_sample, count_phrase, DomainDescriptors, DomainOrigin, DomainView,
    Vocabulary,
};
use crate::{
    CheckDescriptor, CheckResult, CheckSeverity, GraphCheck, GraphContext, PipelineStage,
    Recommendation,
};

/// The graph checks every production validation runs, in report order.
///
/// This is the one production list: native design validation starts from it
/// and the CLI check-name registry is derived from it, so a registered name is
/// always a check that runs (RT-ARCH-772). Opt-in checks such as
/// [`FabricOnlyNMinus1Resilience`] and library-only diagnostics owned below
/// are not in it.
pub fn production_graph_checks() -> Vec<Box<dyn GraphCheck>> {
    production_graph_checks_for(DomainDescriptors::default())
}

/// The production checks, with the reachability-domain rows worded from `domains`: the name and
/// the protocol of each domain's members, and whether the design declared the domains.
pub fn production_graph_checks_for(domains: DomainDescriptors) -> Vec<Box<dyn GraphCheck>> {
    let domains = std::sync::Arc::new(domains);
    vec![
        Box::new(Described {
            check: FullMeshReachability,
            domains: domains.clone(),
        }),
        Box::new(Described {
            check: FabricOnlyReachability,
            domains: domains.clone(),
        }),
        Box::new(Described {
            check: NoPartitions,
            domains: domains.clone(),
        }),
        Box::new(Described {
            check: NoBridges,
            domains,
        }),
        Box::new(UniformDegree),
    ]
}

/// A check whose rows name reachability domains: it is told what each domain is made of.
trait DomainCheck: Send + Sync {
    const DESCRIPTOR: CheckDescriptor;

    /// `components` is the caller's prepared projection when it has one.
    fn check_domains(
        &self,
        graph: &fabric_graph::FabricGraph,
        components: Option<&StaticComponentIndex<'_>>,
        domains: &DomainDescriptors,
    ) -> CheckResult;
}

/// A [`DomainCheck`] bound to the descriptors of the design it runs on.
struct Described<C> {
    check: C,
    domains: std::sync::Arc<DomainDescriptors>,
}

impl<C: DomainCheck> GraphCheck for Described<C> {
    fn descriptor(&self) -> CheckDescriptor {
        C::DESCRIPTOR
    }

    fn check(&self, ctx: &GraphContext) -> CheckResult {
        self.check.check_domains(ctx.graph, None, &self.domains)
    }

    fn check_prepared(
        &self,
        components: &StaticComponentIndex<'_>,
        _facts: &PreparedGraphTierFacts<'_>,
    ) -> CheckResult {
        self.check
            .check_domains(components.graph(), Some(components), &self.domains)
    }
}

/// The checks used bare describe their domains from the graph alone.
macro_rules! bare_domain_check {
    ($check:ident) => {
        impl GraphCheck for $check {
            fn descriptor(&self) -> CheckDescriptor {
                Self::DESCRIPTOR
            }

            fn check(&self, ctx: &GraphContext) -> CheckResult {
                self.check_domains(ctx.graph, None, &DomainDescriptors::default())
            }

            fn check_prepared(
                &self,
                components: &StaticComponentIndex<'_>,
                _facts: &PreparedGraphTierFacts<'_>,
            ) -> CheckResult {
                self.check_domains(
                    components.graph(),
                    Some(components),
                    &DomainDescriptors::default(),
                )
            }
        }
    };
}

/// Every graph-check implementation owned by this module.
pub const ALL_CHECK_DESCRIPTORS: &[CheckDescriptor] = &[
    FullMeshReachability::DESCRIPTOR,
    FabricOnlyReachability::DESCRIPTOR,
    FabricOnlyNMinus1Resilience::DESCRIPTOR,
    FabricOnlyNMinus1PerNicResilience::DESCRIPTOR,
    NoPartitions::DESCRIPTOR,
    NoBridges::DESCRIPTOR,
    UniformDegree::DESCRIPTOR,
    OversubscriptionMatch::DESCRIPTOR,
    NonBlocking::DESCRIPTOR,
    NMinus1Resilience::DESCRIPTOR,
];

fn scope_contract_failure(descriptor: CheckDescriptor, message: impl Into<String>) -> CheckResult {
    let message = message.into();
    descriptor
        .fail(
            CheckSeverity::Error,
            format!("reachability scope evidence unavailable: {message}"),
        )
        .with_details(serde_json::json!({
            "reachability_scope_error": message,
        }))
}

/// Info, not a pass: with no compute NIC a fabric-only NIC obligation has
/// nothing to check (RT-ARCH-772).
fn no_nic_endpoints(descriptor: CheckDescriptor) -> CheckResult {
    descriptor.fail(
        CheckSeverity::Info,
        "no compute NIC endpoints; fabric-only NIC reachability does not apply",
    )
}

fn component_index_failure_text(descriptor: CheckDescriptor, error: &str) -> CheckResult {
    descriptor
        .fail(
            CheckSeverity::Error,
            format!("component index unavailable: {error}"),
        )
        .with_details(serde_json::json!({
            "component_index_error": error,
        }))
}

/// Validate exact contract membership and translate stable IDs to this graph's
/// runtime indices. No observed component, BFS result, hierarchy, or display
/// path participates in the permission decision. The error is the scope
/// contract's message.
fn required_compute_domain_slices(
    graph: &fabric_graph::FabricGraph,
) -> Result<Vec<&[u32]>, String> {
    let scope = graph
        .reachability_scope()
        .map_err(|error| error.to_string())?;
    let mut domains = Vec::with_capacity(scope.domain_count());
    for domain in 0..scope.domain_count() as u32 {
        domains.push(
            scope
                .domain(domain)
                .expect("version-2 scope offsets were validated during graph open"),
        );
    }
    Ok(domains)
}

/// [`required_compute_domain_slices`] with the failure as a check result.
fn required_compute_domains<'a>(
    ctx: &GraphContext<'a>,
    descriptor: CheckDescriptor,
) -> Result<Vec<&'a [u32]>, CheckResult> {
    required_compute_domain_slices(ctx.graph)
        .map_err(|message| scope_contract_failure(descriptor, message))
}

// ============================================================================
// FullMeshReachability
// ============================================================================

/// Verify 100% compute-to-compute reachability.
///
/// Uses one prepared component projection to check every declared compute
/// reachability domain.
pub struct FullMeshReachability;

impl FullMeshReachability {
    pub const DESCRIPTOR: CheckDescriptor =
        CheckDescriptor::new("graph.full_mesh_reachability", PipelineStage::Graph);

    fn summarize_with_components(
        components: &StaticComponentIndex<'_>,
        domains: &DomainDescriptors,
    ) -> ReachabilitySummary {
        ReachabilitySummary {
            row: cs::ReachabilityRow::FullMesh,
            outcome: Self::outcome_with_components(components, domains),
        }
    }

    fn outcome_with_components(
        components: &StaticComponentIndex<'_>,
        domains: &DomainDescriptors,
    ) -> ReachabilityOutcome {
        let graph = components.graph();
        let required_domains = match required_compute_domain_slices(graph) {
            Ok(domains) => domains,
            Err(message) => return ReachabilityOutcome::ScopeContractFailure { message },
        };
        if required_domains.iter().all(|domain| domain.is_empty()) {
            // Explicit domains are never empty (rejected at graph open), so
            // this is a global contract with no compute NIC (RT-ARCH-772).
            return Self::outcome_nicless_global(components);
        }

        // A graph accepted by StaticComponentIndex has at most u32::MAX
        // vertices. Count pairs in u128 so the intermediate n * (n - 1)
        // remains exact before converting to the public u64 report field.
        let mut unreachable_count = 0u128;
        let mut affected_compute_vertices = 0u128;
        let mut unreachable_sample = Vec::new();
        let mut failing_domains = Vec::new();
        for (domain_index, domain) in required_domains.iter().enumerate() {
            let mut component_sizes = HashMap::new();
            for &vertex in *domain {
                let component = components
                    .component_of(vertex)
                    .expect("persisted domain member is a graph vertex");
                *component_sizes.entry(component).or_insert(0u128) += 1;
            }
            if component_sizes.len() <= 1 {
                continue;
            }

            let domain_size = domain.len() as u128;
            let reachable_pairs = component_sizes
                .values()
                .map(|&size| size * (size - 1) / 2)
                .sum::<u128>();
            unreachable_count += domain_size * (domain_size - 1) / 2 - reachable_pairs;
            affected_compute_vertices += domain_size;
            failing_domains.push(domain_index);

            // A few concrete witnesses make the exact aggregate inspectable.
            // The aggregate above does not depend on which member comes first.
            let source = domain[0];
            for &vertex in &domain[1..] {
                if unreachable_sample.len() >= cs::REACHABILITY_SAMPLE_WITNESSES {
                    break;
                }
                if !components.same_component(source, vertex) {
                    unreachable_sample.push((domain_index, source, vertex));
                }
            }
        }

        let unreachable_count = match u64::try_from(unreachable_count) {
            Ok(count) => count,
            Err(_) => {
                return ReachabilityOutcome::Failure {
                    message: "required compute pair count exceeds u64 report capacity".to_string(),
                }
            }
        };
        let affected_compute_vertices = match u64::try_from(affected_compute_vertices) {
            Ok(count) => count,
            Err(_) => {
                return ReachabilityOutcome::Failure {
                    message: "affected compute vertex count exceeds u64 report capacity"
                        .to_string(),
                }
            }
        };

        let scope = graph
            .reachability_scope()
            .expect("required_compute_domain_slices already validated scope evidence");
        let origin = summary_origin(domains.origin());
        if unreachable_count == 0 {
            let views: Vec<DomainView> = required_domains
                .iter()
                .map(|domain| domains.describe(graph, domain))
                .collect();
            // A member alone in its domain has no peer to reach, so it is not counted as
            // reachable: the pass says nothing about it.
            let (assessed, alone): (Vec<usize>, Vec<usize>) =
                (0..required_domains.len()).partition(|&index| required_domains[index].len() >= 2);
            let facts = |index: usize, count: usize| cs::DomainFacts {
                name: views[index].name.clone(),
                members: views[index].vocabulary.members.clone(),
                count,
            };
            let global = scope.is_global();
            ReachabilityOutcome::Reachable(cs::ReachablePass {
                global,
                origin,
                global_endpoints: global
                    .then(|| facts(0, required_domains.iter().map(|domain| domain.len()).sum())),
                assessed_total: assessed.len(),
                assessed_sample: assessed
                    .iter()
                    .take(cs::REACHABILITY_SAMPLE_DOMAINS)
                    .map(|&index| facts(index, required_domains[index].len()))
                    .collect(),
                alone_total: alone.len(),
                alone_members: alone
                    .first()
                    .map(|&first| views[first].vocabulary.members.clone()),
                alone_sample_paths: alone
                    .iter()
                    .filter_map(|&index| graph.vertex(required_domains[index][0]))
                    .map(|vertex| vertex.path().to_string())
                    .take(cs::REACHABILITY_SAMPLE_ALONE)
                    .collect(),
                other_domains_total: 0,
                other_domains_sample: Vec::new(),
            })
        } else {
            let sample = unreachable_sample
                .iter()
                .map(|&(domain, source, vertex)| cs::FullMeshWitness {
                    domain,
                    source_path: vertex_path(graph, source),
                    unreachable_path: vertex_path(graph, vertex),
                })
                .collect();
            let failing_members_list: Vec<u32> = failing_domains
                .iter()
                .flat_map(|&index| required_domains[index].iter().copied())
                .collect();
            let cut = summarize_cut(
                graph,
                &|vertex| {
                    components
                        .component_of(vertex)
                        .and_then(|component| components.summary(component))
                        .map(|summary| summary.first_vertex)
                        .into_iter()
                        .collect()
                },
                &failing_members_list,
                &domains.describe(graph, &failing_members_list).vocabulary,
                false,
            );
            let failing_members = distinct(failing_domains.iter().map(|&index| {
                domains
                    .describe(graph, required_domains[index])
                    .vocabulary
                    .members
            }));
            ReachabilityOutcome::FullMeshUnreachable(cs::FullMeshUnreachable {
                origin,
                global: scope.is_global(),
                domain_count: required_domains.len(),
                unreachable_count,
                affected_compute_vertices,
                total_compute: required_domains.iter().map(|domain| domain.len()).sum(),
                failing_members,
                sample,
                cut,
            })
        }
    }

    /// A global contract with no compute NIC still has an obligation: every
    /// switch device must be in one connected fabric. Computes without NICs
    /// cannot be named by a reachability domain, so their reachability is
    /// reported as unassessed (RT-ARCH-772).
    fn outcome_nicless_global(components: &StaticComponentIndex<'_>) -> ReachabilityOutcome {
        let graph = components.graph();
        let nodes = match graph.hierarchy_nodes() {
            Ok(nodes) => nodes,
            Err(error) => {
                return ReachabilityOutcome::ScopeContractFailure {
                    message: error.to_string(),
                }
            }
        };
        let mut compute_devices = 0usize;
        // Switch device -> the components its vertices are in.
        let mut switches = Vec::new();
        for node in nodes {
            match node.kind() {
                // NVSwitch trays are not counted yet: NVLink planes are
                // separate components joined only by GPUs, and
                // nvl72-gb300-two-racks is two NVLink domains with no NIC a
                // domain could name, so counting them would fail a shipped
                // example. Open with RT-ARCH-772 owner decision O3.
                HierarchyKind::Switch => {
                    let owned = node
                        .owned_vertices()
                        .filter_map(|vertex| components.component_of(vertex.index()))
                        // A component's first vertex identifies it.
                        .filter_map(|component| components.summary(component))
                        .map(|summary| summary.first_vertex as usize)
                        .collect::<BTreeSet<_>>();
                    if !owned.is_empty() {
                        switches.push((node.label().to_string(), owned));
                    }
                }
                HierarchyKind::Compute => compute_devices += 1,
                _ => {}
            }
        }
        nicless_outcome(&switches, compute_devices)
    }
}

/// The full-mesh summary of `graph`: everything `graph.full_mesh_reachability` says, as plain
/// data.
pub fn summarize_full_mesh_reachability(
    graph: &fabric_graph::FabricGraph,
    domains: &DomainDescriptors,
) -> ReachabilitySummary {
    match StaticComponentIndex::build(graph) {
        Ok(components) => FullMeshReachability::summarize_with_components(&components, domains),
        Err(error) => ReachabilitySummary {
            row: cs::ReachabilityRow::FullMesh,
            outcome: ReachabilityOutcome::ComponentIndexFailure {
                error: error.to_string(),
            },
        },
    }
}

/// The row of a reachability summary (either row): nothing but the summary is read.
pub fn word_reachability(summary: &ReachabilitySummary) -> CheckResult {
    match summary.row {
        cs::ReachabilityRow::FullMesh => word_full_mesh(&summary.outcome),
        cs::ReachabilityRow::FabricOnly => word_fabric_only(&summary.outcome),
    }
}

/// The outcomes both rows word alike.
fn word_common_failure(
    descriptor: CheckDescriptor,
    outcome: &ReachabilityOutcome,
) -> Option<CheckResult> {
    match outcome {
        ReachabilityOutcome::ScopeContractFailure { message } => {
            Some(scope_contract_failure(descriptor, message.clone()))
        }
        ReachabilityOutcome::ComponentIndexFailure { error } => {
            Some(component_index_failure_text(descriptor, error))
        }
        ReachabilityOutcome::Failure { message } => {
            Some(descriptor.fail(CheckSeverity::Error, message.clone()))
        }
        _ => None,
    }
}

fn word_full_mesh(outcome: &ReachabilityOutcome) -> CheckResult {
    let descriptor = FullMeshReachability::DESCRIPTOR;
    if let Some(result) = word_common_failure(descriptor, outcome) {
        return result;
    }
    match outcome {
        ReachabilityOutcome::NoSubject => descriptor.fail(
            CheckSeverity::Info,
            "no reachability subject: the design has no compute NIC, switch or compute device",
        ),
        ReachabilityOutcome::NiclessDisconnected {
            switch_devices,
            groups,
            sample_groups,
        } => descriptor
            .fail(
                CheckSeverity::Error,
                format!(
                    "{switch_devices} switch devices form {groups} disconnected groups under the global contract (no compute NICs)"
                ),
            )
            .with_details(serde_json::json!({
                "switch_devices": switch_devices,
                "groups": groups,
                "sample_groups": sample_groups,
            }))
            .with_recommendation(Recommendation {
                explanation: "A global design with no compute NIC requires one connected \
                              switch fabric. Connect the groups, or declare the intended \
                              separation."
                    .to_string(),
            }),
        ReachabilityOutcome::NiclessComputeUnassessed {
            compute_devices,
            switch_devices,
        } => {
            let switches_clause = if *switch_devices > 0 {
                format!("; all {switch_devices} switch devices are connected")
            } else {
                String::new()
            };
            descriptor
                .fail(
                    CheckSeverity::Warning,
                    format!(
                        "{compute_devices} compute device(s) have no compute NIC; their reachability \
                         is unassessed (reachability domains name compute NICs only){switches_clause}"
                    ),
                )
                .with_details(serde_json::json!({
                    "compute_devices_without_nics": compute_devices,
                    "switch_devices": switch_devices,
                }))
        }
        ReachabilityOutcome::NiclessConnected { switch_devices } => descriptor.pass(format!(
            "all {switch_devices} switch devices are connected under the global contract (no compute NICs)"
        )),
        ReachabilityOutcome::Reachable(pass) => {
            let message = if pass.global {
                let endpoints = pass
                    .global_endpoints
                    .as_ref()
                    .expect("a global pass carries its endpoints");
                format!(
                    "all {} reach each other under the global contract",
                    count_phrase_of(endpoints)
                )
            } else {
                let origin = origin_word(pass.origin);
                let mut message = if pass.assessed_total == 0 {
                    format!("no {origin} domain has two members, so no member has a peer to reach")
                } else {
                    let listed: Vec<String> =
                        pass.assessed_sample.iter().map(count_phrase_of).collect();
                    format!(
                        "all members reach each other within {} {origin} domain(s): {}",
                        pass.assessed_total,
                        bounded_sample(
                            &listed,
                            pass.assessed_total,
                            cs::REACHABILITY_SAMPLE_DOMAINS
                        )
                    )
                };
                message.push_str(&alone_clause(pass));
                message
            };
            descriptor.pass(message)
        }
        ReachabilityOutcome::FullMeshUnreachable(failure) => {
            let sample: Vec<_> = failure
                .sample
                .iter()
                .map(|witness| {
                    serde_json::json!({
                        "domain": witness.domain,
                        "source_path": witness.source_path,
                        "unreachable_path": witness.unreachable_path,
                    })
                })
                .collect();
            let cut = failure.cut.as_ref().map(word_cut);
            let across = if failure.global {
                "under the global contract".to_string()
            } else {
                format!(
                    "across {} {} domain(s)",
                    failure.domain_count,
                    origin_word(failure.origin)
                )
            };
            let failing_members = failure.failing_members.join(" and ");
            descriptor
                .fail(
                    CheckSeverity::Error,
                    format!(
                        "{} required pair(s) of {} are unreachable {}{}",
                        failure.unreachable_count,
                        failing_members,
                        across,
                        cut.as_ref()
                            .map_or(String::new(), |(text, _)| format!("; {text}")),
                    ),
                )
                .with_details(serde_json::json!({
                    "cut": cut.as_ref().map(|(_, json)| json),
                    "unreachable_count": failure.unreachable_count,
                    "affected_compute_vertices": failure.affected_compute_vertices,
                    "total_compute": failure.total_compute,
                    "sample_unreachable": sample,
                }))
                .with_recommendation(Recommendation {
                    explanation: format!(
                        "{} {} cannot reach at least one required peer in their domain. \
                         The row names the components the cut separates; connect them, or \
                         correct the intended connections.",
                        failure.affected_compute_vertices, failing_members,
                    ),
                })
        }
        other => malformed_summary(descriptor, other),
    }
}

impl DomainCheck for FullMeshReachability {
    const DESCRIPTOR: CheckDescriptor = FullMeshReachability::DESCRIPTOR;

    fn check_domains(
        &self,
        graph: &fabric_graph::FabricGraph,
        components: Option<&StaticComponentIndex<'_>>,
        domains: &DomainDescriptors,
    ) -> CheckResult {
        word_reachability(&match components {
            Some(components) => Self::summarize_with_components(components, domains),
            None => summarize_full_mesh_reachability(graph, domains),
        })
    }
}

bare_domain_check!(FullMeshReachability);

// ============================================================================
// Where a reachability cut lies (RT-ARCH-808 finding 29)
// ============================================================================

/// The components a reachability failure separates, by what is in them: the forwarding devices
/// that own vertices there and the domain members by path, both worded by the domain's
/// vocabulary (`Vocabulary::of`: NICs and switches, power terminals and PDUs/UPSes, ...). `component_of` maps a vertex to its
/// components (a NIC cabled to two components is in both). A component with no member is listed
/// only when `with_switch_only` is set. The summary keeps what the row prints; [`word_cut`]
/// words it.
fn summarize_cut(
    graph: &fabric_graph::FabricGraph,
    component_of: &dyn Fn(u32) -> Vec<u32>,
    members: &[u32],
    vocabulary: &Vocabulary,
    with_switch_only: bool,
) -> Option<cs::CutSummary> {
    let nodes = graph.hierarchy_nodes().ok()?;
    let mut by_component = BTreeMap::<u32, (BTreeSet<String>, Vec<String>)>::new();
    for &member in members {
        let Some(vertex) = graph.vertex(member) else {
            continue;
        };
        for component in component_of(member) {
            by_component
                .entry(component)
                .or_default()
                .1
                .push(vertex.path().to_string());
        }
    }
    for node in nodes {
        if node.kind() != HierarchyKind::Switch {
            continue;
        }
        for vertex in node.owned_vertices() {
            for component in component_of(vertex.index()) {
                if with_switch_only || by_component.contains_key(&component) {
                    by_component
                        .entry(component)
                        .or_default()
                        .0
                        .insert(node.label().to_string());
                }
            }
        }
    }
    if by_component.len() < 2 {
        return None;
    }
    let mut listed: Vec<_> = by_component.into_values().collect();
    listed.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.0.cmp(&b.0)));
    let total = listed.len();
    Some(cs::CutSummary {
        total,
        listed: listed
            .into_iter()
            .take(cs::CUT_COMPONENTS)
            .map(|(devices, members)| cs::CutComponent {
                devices: devices.into_iter().collect(),
                member_count: members.len(),
                member_sample: members.into_iter().take(cs::CUT_MEMBER_DETAILS).collect(),
            })
            .collect(),
        devices_word: vocabulary.devices.clone(),
        members_word: vocabulary.members.clone(),
    })
}

/// Text for the row, and JSON for the details, of a cut summary.
fn word_cut(cut: &cs::CutSummary) -> (String, serde_json::Value) {
    let vocabulary = Vocabulary {
        members: cut.members_word.clone(),
        conductor: String::new(),
        devices: cut.devices_word.clone(),
    };
    let mut texts = Vec::new();
    let mut json = Vec::new();
    let view = DomainView {
        name: None,
        vocabulary: vocabulary.clone(),
    };
    for (index, component) in cut.listed.iter().enumerate() {
        let devices = &component.devices;
        let mut parts = Vec::new();
        if !devices.is_empty() {
            parts.push(format!(
                "{} {}",
                vocabulary.devices,
                bounded_list(devices, cs::CUT_NAMES)
            ));
        }
        if component.member_count > 0 {
            parts.push(format!(
                "{}: {}",
                count_phrase(&view, component.member_count),
                bounded_sample(
                    &component.member_sample,
                    component.member_count,
                    cs::CUT_NAMES
                )
            ));
        }
        texts.push(format!("component {}: {}", index + 1, parts.join("; ")));
        json.push(serde_json::json!({
            "component": index + 1,
            "devices": devices,
            "member_count": component.member_count,
            "members": component.member_sample.iter().take(cs::CUT_MEMBER_DETAILS).collect::<Vec<_>>(),
        }));
    }
    let more = if cut.total > cs::CUT_COMPONENTS {
        format!("; and {} more component(s)", cut.total - cs::CUT_COMPONENTS)
    } else {
        String::new()
    };
    (
        format!(
            "no path between {} components. {}{more}",
            cut.total,
            texts.join(". ")
        ),
        serde_json::json!({"components": cut.total, "listed": json}),
    )
}

/// A vertex's path for a JSON witness.
fn vertex_path(graph: &fabric_graph::FabricGraph, vertex: u32) -> Option<String> {
    graph.vertex(vertex).map(|vertex| vertex.path().to_string())
}

/// `count` of a domain's members, as the rows word it.
fn count_phrase_of(facts: &cs::DomainFacts) -> String {
    count_phrase(
        &DomainView {
            name: facts.name.clone(),
            vocabulary: Vocabulary {
                members: facts.members.clone(),
                conductor: String::new(),
                devices: String::new(),
            },
        },
        facts.count,
    )
}

fn summary_origin(origin: DomainOrigin) -> cs::SummaryOrigin {
    match origin {
        DomainOrigin::Authored => cs::SummaryOrigin::Authored,
        DomainOrigin::Inferred => cs::SummaryOrigin::Inferred,
    }
}

fn origin_word(origin: cs::SummaryOrigin) -> &'static str {
    match origin {
        cs::SummaryOrigin::Authored => DomainOrigin::Authored.word(),
        cs::SummaryOrigin::Inferred => DomainOrigin::Inferred.word(),
    }
}

/// A summary of the other row, which a builder never makes for this row: an error row that
/// says so, never a panic.
fn malformed_summary(descriptor: CheckDescriptor, outcome: &ReachabilityOutcome) -> CheckResult {
    descriptor.fail(
        CheckSeverity::Error,
        format!("malformed reachability summary for this row: {outcome:?}"),
    )
}

/// "; 1 NIC not cabled, not assessed (hosts[7]/server/nic0)" for the members that are alone in
/// their domain, or nothing when none is. A domain of one member has no pair to be reachable.
fn alone_clause(pass: &cs::ReachablePass) -> String {
    let Some(members) = &pass.alone_members else {
        return String::new();
    };
    let phrase = count_phrase_of(&cs::DomainFacts {
        name: None,
        members: members.clone(),
        count: pass.alone_total,
    });
    let reason = match pass.origin {
        cs::SummaryOrigin::Inferred => "not cabled",
        cs::SummaryOrigin::Authored => "alone in its domain",
    };
    format!(
        "; {phrase} {reason}, not assessed ({})",
        bounded_sample(
            &pass.alone_sample_paths,
            pass.alone_total,
            cs::REACHABILITY_SAMPLE_ALONE
        )
    )
}

/// The distinct items, in first-seen order.
fn distinct(items: impl Iterator<Item = String>) -> Vec<String> {
    let mut seen = Vec::new();
    for item in items {
        if !seen.contains(&item) {
            seen.push(item);
        }
    }
    seen
}

/// The distinct items joined with " and ", in first-seen order.
fn distinct_joined(items: impl Iterator<Item = String>) -> String {
    distinct(items).join(" and ")
}

// ============================================================================
// FabricOnlyReachability
// ============================================================================

/// Check required compute pairs through usable network-fabric strands,
/// excluding host, GPU, NVSwitch, and intermediate compute-NIC transit. This
/// remains a positive reachability obligation: a shared network switch may
/// connect two domains, and this check does not prove their isolation. Global
/// scope is the persisted single domain containing all compute NICs. A domain
/// member that is no compute NIC is outside this check's subject.
pub struct FabricOnlyReachability;

#[derive(Clone)]
struct FabricVertexFilter {
    traversable: Vec<bool>,
    nic: Vec<bool>,
    crossbar: Vec<bool>,
    switch_port: Vec<bool>,
    direct_owner: Vec<Option<HierarchyNodeId>>,
    switch_owner: Vec<Option<HierarchyNodeId>>,
}

#[derive(Default)]
struct NicAttachments {
    components: Vec<u32>,
    direct_peers: Vec<u32>,
}

impl FabricOnlyReachability {
    pub const DESCRIPTOR: CheckDescriptor =
        CheckDescriptor::new("graph.fabric_only_reachability", PipelineStage::Graph);

    fn vertex_filter(graph: &fabric_graph::FabricGraph) -> Result<FabricVertexFilter, String> {
        let count = usize::try_from(graph.num_vertices())
            .map_err(|_| "GraphIR vertex count exceeds host address space".to_string())?;
        let mut filter = FabricVertexFilter {
            traversable: vec![false; count],
            nic: vec![false; count],
            crossbar: vec![false; count],
            switch_port: vec![false; count],
            direct_owner: vec![None; count],
            switch_owner: vec![None; count],
        };
        for vertex in graph.vertices() {
            let index = vertex.index() as usize;
            let node_type = vertex.node_type();
            filter.nic[index] = node_type.is_network_nic();
            filter.crossbar[index] = node_type.is_fabric_crossbar();
            filter.switch_port[index] = node_type.is_switch_port();
            let direct_owner = vertex
                .parent_device()
                .map_err(|error| format!("vertex {} has no typed owner: {error}", vertex.id()))?;
            filter.direct_owner[index] = Some(direct_owner.id());
            let mut owner = Some(direct_owner);
            let mut excluded = node_type.is_other_fabric_port();
            while let Some(node) = owner {
                excluded |= node.kind().blocks_transit();
                if node.kind().forwards_network() && filter.switch_owner[index].is_none() {
                    filter.switch_owner[index] = Some(node.id());
                }
                owner = node.parent();
            }
            filter.traversable[index] = !excluded && !filter.nic[index];
            if filter.crossbar[index]
                && filter.traversable[index]
                && !direct_owner.kind().forwards_network()
            {
                return Err(format!(
                    "fabric crossbar {} must be directly owned by a Switch",
                    vertex.id()
                ));
            }
        }
        Ok(filter)
    }

    /// The devices that do not forward the network and enclose every one of `members`: the
    /// ancestors-or-equal of the members' lowest common ancestor that block transit. A path
    /// between the members may pass through them (a domain of NICs on one board is inside its
    /// computer); every other such device stays an obstacle (RT-ARCH-988).
    fn enclosing_devices(
        graph: &fabric_graph::FabricGraph,
        members: &[u32],
    ) -> Result<Vec<HierarchyNodeId>, String> {
        let mut common: Option<Vec<(HierarchyNodeId, bool)>> = None;
        for &member in members {
            let vertex = graph
                .vertex(member)
                .ok_or_else(|| format!("required compute NIC index {member} is missing"))?;
            let mut chain = Vec::new();
            let mut owner = Some(vertex.parent_device().map_err(|error| {
                format!(
                    "required compute NIC {} has no typed owner: {error}",
                    vertex.id()
                )
            })?);
            while let Some(node) = owner {
                chain.push((node.id(), node.kind().blocks_transit()));
                owner = node.parent();
            }
            chain.reverse();
            common = Some(match common {
                None => chain,
                Some(mut kept) => {
                    let shared = kept
                        .iter()
                        .zip(&chain)
                        .take_while(|(left, right)| left.0 == right.0)
                        .count();
                    kept.truncate(shared);
                    kept
                }
            });
            if common
                .as_ref()
                .is_some_and(|kept| !kept.iter().any(|(_, blocks)| *blocks))
            {
                return Ok(Vec::new());
            }
        }
        Ok(common
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(id, blocks)| blocks.then_some(id))
            .collect())
    }

    /// `base` with the `exempt` devices no obstacle.
    fn exempted_filter(
        graph: &fabric_graph::FabricGraph,
        base: &FabricVertexFilter,
        exempt: &[HierarchyNodeId],
    ) -> Result<FabricVertexFilter, String> {
        let mut filter = base.clone();
        for vertex in graph.vertices() {
            let index = vertex.index() as usize;
            let mut excluded = vertex.node_type().is_other_fabric_port();
            let mut owner =
                Some(vertex.parent_device().map_err(|error| {
                    format!("vertex {} has no typed owner: {error}", vertex.id())
                })?);
            while let Some(node) = owner {
                excluded |= node.kind().blocks_transit() && !exempt.contains(&node.id());
                owner = node.parent();
            }
            filter.traversable[index] = !excluded && !filter.nic[index];
        }
        Ok(filter)
    }

    fn usable_fabric_edge(
        graph: &fabric_graph::FabricGraph,
        filter: &FabricVertexFilter,
        left: u32,
        right: u32,
        edge_index: u32,
    ) -> Result<bool, String> {
        let edge = graph
            .edge(edge_index)
            .ok_or_else(|| format!("fabric adjacency references missing edge {edge_index}"))?;
        let left_crossbar = filter.crossbar[left as usize];
        let right_crossbar = filter.crossbar[right as usize];
        if left_crossbar || right_crossbar {
            let (crossbar, peer) = if left_crossbar {
                (left as usize, right as usize)
            } else {
                (right as usize, left as usize)
            };
            if left_crossbar == right_crossbar
                || filter.switch_owner[left as usize].is_none()
                || filter.switch_owner[left as usize] != filter.switch_owner[right as usize]
                || filter.direct_owner[crossbar] != filter.direct_owner[peer]
                || !filter.switch_port[peer]
            {
                return Err(format!(
                    "fabric edge {} has malformed or cross-owner switch crossbar endpoints",
                    edge.id()
                ));
            }
        }
        Ok(edge.is_usable())
    }

    fn fabric_components(
        graph: &fabric_graph::FabricGraph,
        filter: &FabricVertexFilter,
        removed: &[bool],
    ) -> Result<Vec<u32>, String> {
        let mut components = vec![u32::MAX; filter.traversable.len()];
        let mut stack = Vec::new();
        let mut next_component = 0u32;
        for start in 0..filter.traversable.len() {
            if !filter.traversable[start] || removed[start] || components[start] != u32::MAX {
                continue;
            }
            let start =
                u32::try_from(start).map_err(|_| "fabric vertex index exceeds u32".to_string())?;
            components[start as usize] = next_component;
            stack.push(start);
            while let Some(vertex) = stack.pop() {
                for (neighbor, edge_index) in graph.neighbors_with_edges(vertex) {
                    let neighbor_index = neighbor as usize;
                    if neighbor_index >= filter.traversable.len() {
                        return Err(format!(
                            "fabric adjacency {vertex} references missing vertex {neighbor}"
                        ));
                    }
                    if filter.traversable[neighbor_index]
                        && !removed[neighbor_index]
                        && Self::usable_fabric_edge(graph, filter, vertex, neighbor, edge_index)?
                        && components[neighbor_index] == u32::MAX
                    {
                        components[neighbor_index] = next_component;
                        stack.push(neighbor);
                    }
                }
            }
            next_component = next_component
                .checked_add(1)
                .ok_or_else(|| "fabric component count exceeds u32".to_string())?;
        }
        Ok(components)
    }

    fn nic_attachments(
        graph: &fabric_graph::FabricGraph,
        filter: &FabricVertexFilter,
        components: &[u32],
        removed: &[bool],
        nic: u32,
    ) -> Result<NicAttachments, String> {
        let vertex = graph
            .vertex(nic)
            .ok_or_else(|| format!("required compute NIC index {nic} is missing"))?;
        let owner = vertex.parent_device().map_err(|error| {
            format!(
                "required compute NIC {} has no typed owner: {error}",
                vertex.id()
            )
        })?;
        if !vertex.node_type().is_network_nic() || !owner.kind().may_own_network_nic() {
            return Err(format!(
                "required compute NIC {} must be directly owned by a Compute",
                vertex.id()
            ));
        }
        let mut attachments = NicAttachments::default();
        for (neighbor, edge_index) in graph.neighbors_with_edges(nic) {
            let index = neighbor as usize;
            if index >= filter.traversable.len() {
                return Err(format!(
                    "compute NIC adjacency {nic} references missing vertex {neighbor}"
                ));
            }
            if removed[index]
                || !(filter.traversable[index] || filter.nic[index])
                || !Self::usable_fabric_edge(graph, filter, nic, neighbor, edge_index)?
            {
                continue;
            }
            if filter.nic[index] {
                attachments.direct_peers.push(neighbor);
            } else {
                attachments.components.push(components[index]);
            }
        }
        attachments.components.sort_unstable();
        attachments.components.dedup();
        attachments.direct_peers.sort_unstable();
        attachments.direct_peers.dedup();
        Ok(attachments)
    }

    fn shared_component(left: &NicAttachments, right: &NicAttachments) -> bool {
        left.components
            .iter()
            .any(|component| right.components.binary_search(component).is_ok())
    }

    /// Return a bounded set of concrete required-pair witnesses. The same
    /// fabric projection is used by baseline reachability and every switch
    /// removal, so N-1 cannot silently fall back to raw GraphIR traversal.
    fn disconnected_pairs(
        graph: &fabric_graph::FabricGraph,
        domains: &[&[u32]],
        explicit_scope: bool,
        filter: &FabricVertexFilter,
        removed: &[bool],
        by_device: bool,
    ) -> Result<Vec<(usize, u32, u32)>, String> {
        let base_components = Self::fabric_components(graph, filter, removed)?;
        // A domain wholly inside a device that does not forward (NICs on one board of a computer)
        // may pass through that device; the projection of such a domain is kept by the devices
        // it exempts (RT-ARCH-988). Most designs have none.
        let mut variants: HashMap<Vec<HierarchyNodeId>, (FabricVertexFilter, Vec<u32>)> =
            HashMap::new();
        let mut disconnected = Vec::new();
        for (domain, members) in domains.iter().enumerate() {
            if members.is_empty() && explicit_scope {
                return Err(format!("explicit compute domain {domain} is empty"));
            }
            let exempt = Self::enclosing_devices(graph, members)?;
            let (filter, components): (&FabricVertexFilter, &Vec<u32>) = if exempt.is_empty() {
                (filter, &base_components)
            } else {
                if !variants.contains_key(&exempt) {
                    let variant = Self::exempted_filter(graph, filter, &exempt)?;
                    let components = Self::fabric_components(graph, &variant, removed)?;
                    variants.insert(exempt.clone(), (variant, components));
                }
                let (variant, components) = &variants[&exempt];
                (variant, components)
            };
            let mut attachments = members
                .iter()
                .map(|&member| Self::nic_attachments(graph, filter, components, removed, member))
                .collect::<Result<Vec<_>, _>>()?;
            let device_members: Vec<u32>;
            let members: &[u32] = if by_device {
                // One member per device: its first NIC stands for it, and the device is attached
                // to everything any of its NICs is attached to.
                let mut slot_of = HashMap::<Option<HierarchyNodeId>, usize>::new();
                let mut merged: Vec<NicAttachments> = Vec::new();
                let mut representatives: Vec<u32> = Vec::new();
                for (position, &member) in members.iter().enumerate() {
                    let owner = filter.direct_owner[member as usize];
                    let slot = *slot_of.entry(owner).or_insert_with(|| {
                        merged.push(NicAttachments::default());
                        representatives.push(member);
                        merged.len() - 1
                    });
                    merged[slot]
                        .components
                        .extend(attachments[position].components.iter().copied());
                    merged[slot]
                        .direct_peers
                        .extend(attachments[position].direct_peers.iter().copied());
                }
                for entry in &mut merged {
                    entry.components.sort_unstable();
                    entry.components.dedup();
                    // A direct peer is named by its device's representative.
                    entry.direct_peers = entry
                        .direct_peers
                        .iter()
                        .filter_map(|&peer| {
                            slot_of
                                .get(&filter.direct_owner[peer as usize])
                                .map(|&slot| representatives[slot])
                        })
                        .collect();
                    entry.direct_peers.sort_unstable();
                    entry.direct_peers.dedup();
                }
                attachments = merged;
                device_members = representatives;
                &device_members
            } else {
                members
            };
            // Ordinary single-homed domains take O(m) after the component scan.
            if attachments.first().is_some_and(|first| {
                first.components.iter().any(|component| {
                    attachments[1..]
                        .iter()
                        .all(|entry| entry.components.binary_search(component).is_ok())
                })
            }) {
                continue;
            }
            // Multi-homed domains and direct NIC cables need pairwise terminal
            // checks; no compute NIC may forward traffic for a third peer.
            for left in 0..members.len() {
                for right in left + 1..members.len() {
                    if attachments[left]
                        .direct_peers
                        .binary_search(&members[right])
                        .is_err()
                        && !Self::shared_component(&attachments[left], &attachments[right])
                    {
                        disconnected.push((domain, members[left], members[right]));
                        if disconnected.len() == 10 {
                            break;
                        }
                    }
                }
                if disconnected.len() == 10 {
                    break;
                }
            }
            if disconnected.len() == 10 {
                break;
            }
        }
        Ok(disconnected)
    }

    fn outcome_graph(
        graph: &fabric_graph::FabricGraph,
        descriptors: &DomainDescriptors,
    ) -> ReachabilityOutcome {
        let domains = match required_compute_domain_slices(graph) {
            Ok(domains) => domains,
            Err(message) => return ReachabilityOutcome::ScopeContractFailure { message },
        };
        let scope = graph
            .reachability_scope()
            .expect("required_compute_domain_slices already validated scope");
        let filter = match Self::vertex_filter(graph) {
            Ok(filter) => filter,
            Err(message) => return ReachabilityOutcome::Failure { message },
        };
        if domains.iter().all(|domain| domain.is_empty()) {
            return ReachabilityOutcome::NoNicEndpoints;
        }
        // This check is about compute NICs reaching each other through the network fabric. A
        // domain member that is no NIC (a terminal of another part) is assessed by the
        // full-mesh check over the one adjacency; a domain with no NIC member is not its subject.
        let nic_domains: Vec<Vec<u32>> = domains
            .iter()
            .map(|domain| {
                domain
                    .iter()
                    .copied()
                    .filter(|&member| filter.nic[member as usize])
                    .collect::<Vec<_>>()
            })
            .filter(|members| !members.is_empty())
            .collect();
        // The domains of other terminals (power, recovery, ...) are not this check's subject;
        // the rows name them so the omission is visible.
        let other_domains: Vec<String> = domains
            .iter()
            .filter(|domain| !domain.iter().any(|&member| filter.nic[member as usize]))
            .filter_map(|domain| descriptors.describe(graph, domain).name)
            .collect();
        if nic_domains.is_empty() {
            return ReachabilityOutcome::NoNicEndpoints;
        }
        let domains: Vec<&[u32]> = nic_domains.iter().map(Vec::as_slice).collect();
        let removed = vec![false; filter.traversable.len()];
        let disconnected = match Self::disconnected_pairs(
            graph,
            &domains,
            !scope.is_global(),
            &filter,
            &removed,
            false,
        ) {
            Ok(disconnected) => disconnected,
            Err(message) => return ReachabilityOutcome::Failure { message },
        };
        let origin = summary_origin(descriptors.origin());
        if disconnected.is_empty() {
            // A NIC alone in its domain has no pair, so it is not counted as reachable.
            let (assessed, alone): (Vec<&[u32]>, Vec<&[u32]>) = domains
                .iter()
                .copied()
                .partition(|domain| domain.len() >= 2);
            let nic_members = crate::domains::Vocabulary::of(
                &std::iter::once(crate::domains::MemberKind::Nic).collect(),
            )
            .members;
            ReachabilityOutcome::Reachable(cs::ReachablePass {
                global: scope.is_global(),
                origin,
                global_endpoints: None,
                assessed_total: assessed.len(),
                assessed_sample: assessed
                    .iter()
                    .take(cs::REACHABILITY_SAMPLE_DOMAINS)
                    .map(|domain| cs::DomainFacts {
                        name: descriptors.describe(graph, domain).name,
                        members: nic_members.clone(),
                        count: domain.len(),
                    })
                    .collect(),
                alone_total: alone.len(),
                alone_members: (!alone.is_empty()).then(|| nic_members.clone()),
                alone_sample_paths: alone
                    .iter()
                    .filter_map(|domain| graph.vertex(domain[0]))
                    .map(|vertex| vertex.path().to_string())
                    .take(cs::REACHABILITY_SAMPLE_ALONE)
                    .collect(),
                other_domains_total: other_domains.len(),
                other_domains_sample: other_domains
                    .iter()
                    .take(cs::REACHABILITY_SAMPLE_OTHER_DOMAINS)
                    .cloned()
                    .collect(),
            })
        } else {
            let witnesses = disconnected
                .iter()
                .take(cs::REACHABILITY_SAMPLE_WITNESSES)
                .map(|&(domain, source, member)| cs::FabricOnlyWitness {
                    domain,
                    source: graph.vertex(source).map(|vertex| vertex.id().to_string()),
                    unreachable: graph.vertex(member).map(|vertex| vertex.id().to_string()),
                    source_path: vertex_path(graph, source),
                    unreachable_path: vertex_path(graph, member),
                })
                .collect::<Vec<_>>();
            // Where the cut lies: the fabric components the NICs attach to.
            // The cut is described in the projection of the first failing domain (a domain
            // inside a computer passes through that computer).
            let cut_exempt = disconnected
                .first()
                .and_then(|&(domain, _, _)| Self::enclosing_devices(graph, domains[domain]).ok())
                .unwrap_or_default();
            let cut_variant = if cut_exempt.is_empty() {
                None
            } else {
                Self::exempted_filter(graph, &filter, &cut_exempt).ok()
            };
            let filter = cut_variant.as_ref().unwrap_or(&filter);
            let cut = FabricOnlyReachability::fabric_components(graph, filter, &removed)
                .ok()
                .and_then(|fabric| {
                    let members: Vec<u32> = disconnected
                        .iter()
                        .flat_map(|&(_, a, b)| [a, b])
                        .collect::<BTreeSet<_>>()
                        .into_iter()
                        .collect();
                    // Every member of the failing domains, so a component is sized by all.
                    let failing: BTreeSet<usize> =
                        disconnected.iter().map(|&(domain, _, _)| domain).collect();
                    let all: Vec<u32> = failing
                        .iter()
                        .flat_map(|&domain| domains[domain].iter().copied())
                        .chain(members)
                        .collect::<BTreeSet<_>>()
                        .into_iter()
                        .collect();
                    summarize_cut(
                        graph,
                        &|vertex| {
                            if filter.nic[vertex as usize] {
                                Self::nic_attachments(graph, filter, &fabric, &removed, vertex)
                                    .map(|attached| attached.components)
                                    .unwrap_or_default()
                            } else {
                                match fabric.get(vertex as usize) {
                                    Some(&component) if component != u32::MAX => vec![component],
                                    _ => Vec::new(),
                                }
                            }
                        },
                        &all,
                        &descriptors.describe(graph, &all).vocabulary,
                        false,
                    )
                });
            ReachabilityOutcome::FabricOnlyUnreachable(cs::FabricOnlyUnreachable {
                origin,
                global: scope.is_global(),
                pairs_found: disconnected.len(),
                witnesses,
                cut,
            })
        }
    }
}

/// The fabric-only summary of `graph`: everything `graph.fabric_only_reachability` says, as
/// plain data.
pub fn summarize_fabric_only_reachability(
    graph: &fabric_graph::FabricGraph,
    domains: &DomainDescriptors,
) -> ReachabilitySummary {
    ReachabilitySummary {
        row: cs::ReachabilityRow::FabricOnly,
        outcome: FabricOnlyReachability::outcome_graph(graph, domains),
    }
}

fn word_fabric_only(outcome: &ReachabilityOutcome) -> CheckResult {
    let descriptor = FabricOnlyReachability::DESCRIPTOR;
    if let Some(result) = word_common_failure(descriptor, outcome) {
        return result;
    }
    match outcome {
        ReachabilityOutcome::NoNicEndpoints => no_nic_endpoints(descriptor),
        ReachabilityOutcome::Reachable(pass) => {
            if pass.global {
                descriptor.pass(
                    "all compute NIC pairs are reachable through usable fabric paths under the global contract",
                )
            } else {
                let origin = origin_word(pass.origin);
                let mut message = if pass.assessed_total == 0 {
                    format!("no {origin} domain has two NICs, so no NIC has a peer to reach")
                } else {
                    let listed: Vec<String> =
                        pass.assessed_sample.iter().map(count_phrase_of).collect();
                    format!(
                        "all NIC pairs are reachable through usable fabric paths within {} {origin} domain(s): {}",
                        pass.assessed_total,
                        bounded_sample(&listed, pass.assessed_total, cs::REACHABILITY_SAMPLE_DOMAINS)
                    )
                };
                message.push_str(&alone_clause(pass));
                if pass.other_domains_total > 0 {
                    message.push_str(&format!(
                        "; {} domain(s) with no NIC ({}) are assessed by {}",
                        pass.other_domains_total,
                        bounded_sample(
                            &pass.other_domains_sample,
                            pass.other_domains_total,
                            cs::REACHABILITY_SAMPLE_OTHER_DOMAINS
                        ),
                        FullMeshReachability::DESCRIPTOR.name()
                    ));
                }
                descriptor.pass(message)
            }
        }
        ReachabilityOutcome::FabricOnlyUnreachable(failure) => {
            let witnesses = failure
                .witnesses
                .iter()
                .map(|witness| {
                    serde_json::json!({
                        "domain": witness.domain,
                        "source": witness.source,
                        "unreachable": witness.unreachable,
                        "source_path": witness.source_path,
                        "unreachable_path": witness.unreachable_path,
                    })
                })
                .collect::<Vec<_>>();
            let cut = failure.cut.as_ref().map(word_cut);
            let scope_description = if failure.global {
                "the global contract".to_string()
            } else {
                format!("their {} domain(s)", origin_word(failure.origin))
            };
            descriptor
                .fail(
                    CheckSeverity::Error,
                    format!(
                        "at least {} compute NIC pair(s) are unreachable through usable fabric paths within {scope_description}{}",
                        failure.pairs_found,
                        cut.as_ref()
                            .map_or(String::new(), |(text, _)| format!("; {text}")),
                    ),
                )
                .with_details(serde_json::json!({
                    "cut": cut.as_ref().map(|(_, json)| json),
                    "sample_unreachable": witnesses,
                }))
        }
        other => malformed_summary(descriptor, other),
    }
}

impl DomainCheck for FabricOnlyReachability {
    const DESCRIPTOR: CheckDescriptor = FabricOnlyReachability::DESCRIPTOR;

    fn check_domains(
        &self,
        graph: &fabric_graph::FabricGraph,
        _components: Option<&StaticComponentIndex<'_>>,
        domains: &DomainDescriptors,
    ) -> CheckResult {
        word_reachability(&summarize_fabric_only_reachability(graph, domains))
    }
}

bare_domain_check!(FabricOnlyReachability);

// ============================================================================
// NoPartitions
// ============================================================================

/// Report connected components against the declared compute reachability scope.
///
/// Uses the exact immutable component projection from fabric-analysis.
///
/// A connected graph passes regardless of the number of declared compute
/// domains, because domains define obligations rather than required isolation.
/// Multiple components pass only when each contains exactly one domain.
/// `FullMeshReachability` remains the authoritative required-reachability test.
pub struct NoPartitions;

impl NoPartitions {
    pub const DESCRIPTOR: CheckDescriptor =
        CheckDescriptor::new("graph.no_partitions", PipelineStage::Graph);

    fn summarize_with_components(
        components: &StaticComponentIndex<'_>,
        domains: &DomainDescriptors,
    ) -> PartitionSummary {
        let graph = components.graph();
        let origin = summary_origin(domains.origin());
        let scope = match graph.reachability_scope() {
            Ok(scope) => scope,
            Err(error) => {
                return PartitionSummary::ScopeContractFailure {
                    message: error.to_string(),
                }
            }
        };
        // The check applies where its subject exists: a partition is a connected component that
        // matters to the reachability contract, one that holds a reachability endpoint (a
        // member of a persisted domain) or a switch. A component with neither, such as the
        // inside of a package that no link reaches, is not a partition; its number stays in the
        // details.
        let mut contract_components: std::collections::HashSet<_> = (0..scope.domain_count()
            as u32)
            .filter_map(|domain| scope.domain(domain))
            .flatten()
            .filter_map(|&vertex| components.component_of(vertex))
            .collect();
        for vertex in graph.vertices() {
            if vertex
                .parent_device()
                .is_ok_and(|device| device.kind().is_switching())
            {
                contract_components.extend(components.component_of(vertex.index()));
            }
        }
        let partitions = || {
            components
                .components()
                .filter(|(ordinal, _)| contract_components.contains(ordinal))
        };
        let component_count = contract_components.len();
        let components_without_endpoints_or_switches =
            components.component_count() - component_count;
        let mut sizes = partitions()
            .map(|(_, component)| component.vertex_count)
            .collect::<Vec<_>>();
        // Descending, so an unexpanded build can give the same list without a graph's order.
        sizes.sort_unstable_by(|a, b| b.cmp(a));

        // A declared domain is an authored boundary: one connected component that holds members
        // of two or more declared domains is a short between them, whatever the reachability.
        if domains.origin() == DomainOrigin::Authored && !scope.is_global() {
            let mut joined = HashMap::<_, std::collections::BTreeMap<usize, u32>>::new();
            for domain in 0..scope.domain_count() {
                for &member in scope.domain(domain as u32).into_iter().flatten() {
                    if let Some(component) = components.component_of(member) {
                        joined
                            .entry(component)
                            .or_default()
                            .entry(domain)
                            .or_insert(member);
                    }
                }
            }
            let mut shorts: Vec<_> = joined
                .into_iter()
                .filter(|(_, members)| members.len() > 1)
                .collect();
            shorts.sort_by_key(|(ordinal, _)| {
                components
                    .summary(*ordinal)
                    .map_or(u32::MAX, |summary| summary.first_vertex)
            });
            if !shorts.is_empty() {
                let mut listed = Vec::new();
                for (ordinal, members) in &shorts {
                    let vertices = components
                        .summary(*ordinal)
                        .map_or(0, |summary| summary.vertex_count);
                    let named: Vec<(String, String)> = members
                        .iter()
                        .map(|(&domain, &member)| {
                            let slice = scope.domain(domain as u32).unwrap_or(&[]);
                            let name = domains
                                .describe(graph, slice)
                                .name
                                .unwrap_or_else(|| format!("domain {domain}"));
                            let path = graph
                                .vertex(member)
                                .map(|vertex| vertex.path().to_string())
                                .unwrap_or_default();
                            (name, path)
                        })
                        .collect();
                    let names: Vec<String> = named.iter().map(|(name, _)| name.clone()).collect();
                    // The author accepted the shared risk between exactly these domains: they
                    // are planes of one contract that judges disjointness.
                    let accepted_by_plane_contract =
                        domains.accepted_plane_contract(&names).map(str::to_string);
                    listed.push(cs::PartitionShort {
                        domains: named,
                        vertices,
                        accepted_by_plane_contract,
                    });
                }
                return PartitionSummary::Shorts {
                    num_components: component_count,
                    declared_domains: scope.domain_count(),
                    shorts: listed,
                };
            }
        }

        if component_count <= 1 {
            PartitionSummary::Connected {
                num_components: component_count,
                vertices: sizes.iter().sum::<u64>(),
                components_without_endpoints_or_switches,
            }
        } else if !scope.is_global()
            && component_count == scope.domain_count()
            && (|| -> bool {
                let mut seen_domains = vec![false; scope.domain_count()];
                // The members of each component, by the domain that names them.
                let mut component_domains = std::collections::HashMap::<_, Option<u32>>::new();
                for domain in 0..scope.domain_count() as u32 {
                    for &member in scope.domain(domain).into_iter().flatten() {
                        let Some(component) = components.component_of(member) else {
                            return false;
                        };
                        match component_domains.entry(component) {
                            std::collections::hash_map::Entry::Vacant(slot) => {
                                slot.insert(Some(domain));
                            }
                            std::collections::hash_map::Entry::Occupied(mut slot) => {
                                if *slot.get() != Some(domain) {
                                    slot.insert(None);
                                }
                            }
                        }
                    }
                }
                partitions().all(|(ordinal, _)| {
                    // A component aligns when exactly one domain names its members.
                    let Some(Some(domain)) = component_domains.get(&ordinal).copied() else {
                        return false;
                    };
                    let domain = domain as usize;
                    if seen_domains[domain] {
                        return false;
                    }
                    seen_domains[domain] = true;
                    true
                }) && seen_domains.into_iter().all(|seen| seen)
            })()
        {
            // The domains by name, and the ones with a single member and nothing to reach.
            let views: Vec<DomainView> = (0..scope.domain_count() as u32)
                .filter_map(|domain| scope.domain(domain))
                .map(|members| domains.describe(graph, members))
                .collect();
            let names: Vec<String> = views.iter().filter_map(|view| view.name.clone()).collect();
            let named_sample = if names.len() == views.len() && !names.is_empty() {
                names
                    .iter()
                    .take(cs::PARTITION_SAMPLE_DOMAINS)
                    .cloned()
                    .collect()
            } else {
                Vec::new()
            };
            let alone_domains = (0..scope.domain_count() as u32)
                .filter_map(|domain| scope.domain(domain))
                .filter(|members| members.len() < 2)
                .count();
            PartitionSummary::Aligned {
                num_components: component_count,
                component_sizes: sizes,
                declared_domains: scope.domain_count(),
                origin,
                named_sample,
                alone_domains,
                components_without_endpoints_or_switches,
            }
        } else {
            let endpoints: Vec<u32> = (0..scope.domain_count() as u32)
                .filter_map(|domain| scope.domain(domain))
                .flatten()
                .copied()
                .collect();
            let cut = summarize_cut(
                graph,
                &|vertex| {
                    components
                        .component_of(vertex)
                        .filter(|component| contract_components.contains(component))
                        .and_then(|component| components.summary(component))
                        .map(|summary| summary.first_vertex)
                        .into_iter()
                        .collect()
                },
                &endpoints,
                &domains.describe(graph, &endpoints).vocabulary,
                true,
            );
            PartitionSummary::Mismatch {
                global: scope.is_global(),
                num_components: component_count,
                component_sizes: sizes,
                declared_domains: scope.domain_count(),
                origin,
                components_without_endpoints_or_switches,
                cut,
            }
        }
    }
}

/// The partition summary of `graph`: everything `graph.no_partitions` says, as plain data.
pub fn summarize_no_partitions(
    graph: &fabric_graph::FabricGraph,
    domains: &DomainDescriptors,
) -> PartitionSummary {
    match StaticComponentIndex::build(graph) {
        Ok(components) => NoPartitions::summarize_with_components(&components, domains),
        Err(error) => PartitionSummary::ComponentIndexFailure {
            error: error.to_string(),
        },
    }
}

/// Describe a component using the first domain witnesses in report order. A
/// normalized query can supply a bounded sample and the complete domain count.
pub fn describe_partition_short(
    domains: &[(String, String)],
    total: usize,
    vertices: u64,
) -> String {
    let limit = cs::PARTITION_SAMPLE_DOMAINS;
    let names: Vec<_> = domains
        .iter()
        .take(limit)
        .map(|(name, _)| name.clone())
        .collect();
    let witnesses: Vec<_> = domains
        .iter()
        .take(limit)
        .map(|(name, path)| format!("{name} at {path}"))
        .collect();
    format!(
        "{} are joined in one connected component of {vertices} vertices ({})",
        bounded_sample(&names, total, limit),
        bounded_sample(&witnesses, total, limit),
    )
}

/// The row of a partition summary: nothing but the summary is read.
pub fn word_no_partitions(summary: &PartitionSummary) -> CheckResult {
    let descriptor = NoPartitions::DESCRIPTOR;
    match summary {
        PartitionSummary::ScopeContractFailure { message } => {
            scope_contract_failure(descriptor, message.clone())
        }
        PartitionSummary::ComponentIndexFailure { error } => {
            component_index_failure_text(descriptor, error)
        }
        PartitionSummary::Shorts {
            num_components,
            declared_domains,
            shorts,
        } => {
            let mut texts = Vec::new();
            let mut details = Vec::new();
            let mut accepted: Vec<(String, String)> = Vec::new();
            let mut accepted_details = Vec::new();
            for short in shorts {
                let vertices = short.vertices;
                let text = describe_partition_short(&short.domains, short.domains.len(), vertices);
                let mut detail = serde_json::json!({
                    "domains": short
                        .domains
                        .iter()
                        .map(|(name, path)| serde_json::json!({"domain": name, "member": path}))
                        .collect::<Vec<_>>(),
                    "vertex_count": vertices,
                });
                match &short.accepted_by_plane_contract {
                    Some(group) => {
                        detail["accepted_by_plane_contract"] = group.as_str().into();
                        accepted.push((group.clone(), text));
                        accepted_details.push(detail);
                    }
                    None => {
                        texts.push(text);
                        details.push(detail);
                    }
                }
            }
            if texts.is_empty() {
                let listed: Vec<String> = accepted
                    .iter()
                    .map(|(group, text)| format!("{text}, accepted by plane contract {group}"))
                    .collect();
                return descriptor
                    .pass(format!(
                        "short between declared reachability domains accepted \
                         (plane contract, disclosed by \
                         verify.IsolationIndependence): {}",
                        bounded_list(&listed, 3)
                    ))
                    .with_details(serde_json::json!({
                        "accepted_shorts": accepted_details,
                        "num_components": num_components,
                        "declared_domains": declared_domains,
                        "scope_alignment": "accepted_short",
                    }));
            }
            details.extend(accepted_details);
            descriptor
                .fail(
                    CheckSeverity::Error,
                    format!(
                        "short between declared reachability domains: {}",
                        bounded_list(&texts, 3)
                    ),
                )
                .with_details(serde_json::json!({
                    "shorts": details,
                    "num_components": num_components,
                    "declared_domains": declared_domains,
                    "scope_alignment": "short",
                }))
                .with_recommendation(Recommendation {
                    explanation: "Each declared domain must stay in components of its own. \
                                  Find the cable, link or net that connects the named \
                                  members and remove it, or merge the domains if they are \
                                  one."
                        .to_string(),
                })
        }
        PartitionSummary::Connected {
            num_components,
            vertices,
            components_without_endpoints_or_switches,
        } => descriptor
            .pass(format!(
                "graph has {num_components} connected component(s) with {vertices} vertices"
            ))
            .with_details(serde_json::json!({
                "num_components": num_components,
                "components_without_endpoints_or_switches": components_without_endpoints_or_switches,
            })),
        PartitionSummary::Aligned {
            num_components,
            component_sizes,
            declared_domains,
            origin,
            named_sample,
            alone_domains,
            components_without_endpoints_or_switches,
        } => {
            let origin_word = origin_word(*origin);
            let named = if named_sample.is_empty() {
                String::new()
            } else {
                format!(
                    ": {}",
                    bounded_sample(
                        named_sample,
                        *declared_domains,
                        cs::PARTITION_SAMPLE_DOMAINS
                    )
                )
            };
            let alone = if *alone_domains > 0 {
                format!("; {alone_domains} domain(s) hold one member with no peer to reach")
            } else {
                String::new()
            };
            descriptor
                .pass(format!(
                    "{num_components} connected components align with {declared_domains} {origin_word} reachability domains{named}{alone}"
                ))
                .with_details(serde_json::json!({
                    "num_components": num_components,
                    "component_sizes": component_sizes,
                    "declared_domains": declared_domains,
                    "components_without_endpoints_or_switches": components_without_endpoints_or_switches,
                    "scope_alignment": "exact",
                }))
        }
        PartitionSummary::Mismatch {
            global,
            num_components,
            component_sizes,
            declared_domains,
            origin,
            components_without_endpoints_or_switches,
            cut,
        } => {
            let origin_word = origin_word(*origin);
            let cut = cut.as_ref().map(word_cut);
            let (message, explanation) = if *global {
                (
                    format!(
                        "graph is partitioned into {num_components} connected components under a global reachability contract"
                    ),
                    format!(
                        "The graph has {num_components} connected components. Inspect isolated devices or \
                         ports; the separate full-mesh check determines whether required compute \
                         reachability is violated."
                    ),
                )
            } else {
                (
                    format!(
                        "graph has {num_components} connected components that do not align with {declared_domains} {origin_word} reachability domains"
                    ),
                    format!(
                        "The graph has {num_components} connected components that do not match its {origin_word} \
                         reachability domains. Check the domain assignments and intended \
                         connections; the separate full-mesh check determines whether required \
                         reachability is violated."
                    ),
                )
            };
            let message = match &cut {
                Some((text, _)) => format!("{message}; {text}"),
                None => message,
            };
            descriptor
                .fail(CheckSeverity::Warning, message)
                .with_details(serde_json::json!({
                    "cut": cut.as_ref().map(|(_, json)| json),
                    "num_components": num_components,
                    "component_sizes": component_sizes,
                    "declared_domains": declared_domains,
                    "components_without_endpoints_or_switches": components_without_endpoints_or_switches,
                    "scope_alignment": "mismatch",
                }))
                .with_recommendation(Recommendation { explanation })
        }
    }
}

impl DomainCheck for NoPartitions {
    const DESCRIPTOR: CheckDescriptor = NoPartitions::DESCRIPTOR;

    fn check_domains(
        &self,
        graph: &fabric_graph::FabricGraph,
        components: Option<&StaticComponentIndex<'_>>,
        domains: &DomainDescriptors,
    ) -> CheckResult {
        let summary = match components {
            Some(components) => Self::summarize_with_components(components, domains),
            None => summarize_no_partitions(graph, domains),
        };
        word_no_partitions(&summary)
    }
}

bare_domain_check!(NoPartitions);

// ============================================================================
// NoBridges
// ============================================================================

/// Report cable bridges: physical cables or internal links whose loss
/// disconnects the cable-contracted graph (RT-ARCH-772).
///
/// Forwarding inside a device is contracted and every strand of a cable
/// counts as one unit. A bridge between two parts that both contain switches
/// is a fabric bridge. Fabric bridges whose loss disconnects required compute
/// pairs (persisted reachability domains) are a warning, ranked by pairs lost;
/// fabric bridges that cost no required pair and single-homed endpoint
/// attachments are informational. Shared-risk physical segments are disclosed
/// but not assessed (RT-ARCH-742).
pub struct NoBridges;

impl NoBridges {
    pub const DESCRIPTOR: CheckDescriptor =
        CheckDescriptor::new("graph.no_bridges", PipelineStage::Graph);
}

/// What losing one power cord does to the devices behind it, judged per device.
struct PowerCut {
    /// Devices that lose every power input they have: the cord is their single point of failure.
    single_fed: Vec<String>,
    /// Devices that lose one feed and keep another.
    dual_fed: usize,
}

/// The power domains of a design and their members, for telling a device with one feed from one
/// with two.
struct PowerSupply<'a> {
    domains: &'a DomainDescriptors,
    graph: &'a fabric_graph::FabricGraph,
    /// Member vertex -> its domain, for the members of power domains that are not sources.
    member_domain: HashMap<u32, u32>,
    /// Device path -> its members in power domains.
    device_members: HashMap<String, Vec<u32>>,
    /// Domains whose conductor is a power cord.
    power: Vec<bool>,
}

impl<'a> PowerSupply<'a> {
    fn new(
        graph: &'a fabric_graph::FabricGraph,
        domains: &'a DomainDescriptors,
        required: &[&[u32]],
    ) -> Self {
        let power: Vec<bool> = required
            .iter()
            .map(|members| domains.describe(graph, members).vocabulary.conductor == "power cord")
            .collect();
        let mut member_domain = HashMap::new();
        let mut device_members: HashMap<String, Vec<u32>> = HashMap::new();
        for (domain, members) in required.iter().enumerate() {
            if !power[domain] {
                continue;
            }
            for &member in *members {
                let Some(vertex) = graph.vertex(member) else {
                    continue;
                };
                if domains.is_source(vertex.path()) {
                    continue;
                }
                member_domain.insert(member, domain as u32);
                let device = vertex
                    .path()
                    .rsplit_once('/')
                    .map_or(vertex.path(), |(device, _)| device);
                device_members
                    .entry(device.to_owned())
                    .or_default()
                    .push(member);
            }
        }
        Self {
            domains,
            graph,
            member_domain,
            device_members,
            power,
        }
    }

    /// The effect of losing `bridge`, or `None` when it cannot be judged: a lost domain is not
    /// made of power terminals, or names no source to measure the loss against.
    fn cut(
        &self,
        cables: &fabric_analysis::CableGraph,
        bridge: &fabric_analysis::CableBridge,
        required: &[&[u32]],
    ) -> Option<PowerCut> {
        if !bridge
            .lost_pairs_by_domain
            .iter()
            .all(|&(domain, _)| self.power.get(domain as usize) == Some(&true))
        {
            return None;
        }
        let parts = cables.member_parts_without(bridge.unit);
        let mut part_of = HashMap::new();
        for (index, part) in parts.iter().enumerate() {
            for &vertex in part {
                part_of.insert(vertex, index);
            }
        }
        // The parts that hold a source of each domain.
        let mut source_parts: HashMap<u32, BTreeSet<usize>> = HashMap::new();
        for (domain, members) in required.iter().enumerate() {
            for &member in *members {
                if let (Some(&part), Some(vertex)) =
                    (part_of.get(&member), self.graph.vertex(member))
                {
                    if self.domains.is_source(vertex.path()) {
                        source_parts.entry(domain as u32).or_default().insert(part);
                    }
                }
            }
        }
        if bridge
            .lost_pairs_by_domain
            .iter()
            .any(|(domain, _)| !source_parts.contains_key(domain))
        {
            return None;
        }
        // A member is lost when its part holds no source of its domain.
        let lost = |member: u32, domain: u32| match part_of.get(&member) {
            None => false,
            Some(part) => source_parts
                .get(&domain)
                .map_or(true, |parts| !parts.contains(part)),
        };
        let mut single_fed = BTreeSet::new();
        let mut dual_fed = BTreeSet::new();
        for (device, members) in &self.device_members {
            let lost_here = members
                .iter()
                .any(|member| lost(*member, self.member_domain[member]));
            if !lost_here {
                continue;
            }
            let keeps = members
                .iter()
                .any(|member| !lost(*member, self.member_domain[member]));
            if keeps {
                dual_fed.insert(device.clone());
            } else {
                single_fed.insert(device.clone());
            }
        }
        Some(PowerCut {
            single_fed: single_fed.into_iter().collect(),
            dual_fed: dual_fed.len(),
        })
    }
}

/// How many losing bridges are judged device by device; each judgement walks the cable graph.
const POWER_CUT_JUDGED: usize = 256;

impl DomainCheck for NoBridges {
    const DESCRIPTOR: CheckDescriptor = NoBridges::DESCRIPTOR;

    fn check_domains(
        &self,
        graph: &fabric_graph::FabricGraph,
        _components: Option<&StaticComponentIndex<'_>>,
        domains: &DomainDescriptors,
    ) -> CheckResult {
        word_no_bridges(&summarize_no_bridges(graph, domains))
    }
}

/// The bridge summary of `graph`: everything `graph.no_bridges` says, as plain data.
pub fn summarize_no_bridges(
    graph: &fabric_graph::FabricGraph,
    domains: &DomainDescriptors,
) -> BridgeSummary {
    const SAMPLE: usize = cs::BRIDGE_SAMPLE;
    let cables = match fabric_analysis::CableGraph::new(graph) {
        Ok(cables) => cables,
        Err(error) => return BridgeSummary::CableGraphUnavailable(error.to_string()),
    };
    // Fabric bridges come first, most required pairs lost first.
    let bridges = fabric_analysis::cable_bridges(&cables);
    let (fabric, attachment): (Vec<_>, Vec<_>) = bridges
        .iter()
        .partition(|bridge| bridge.kind == fabric_analysis::CableBridgeKind::Fabric);
    let (losing, harmless): (Vec<_>, Vec<_>) = fabric
        .iter()
        .copied()
        .partition(|bridge| bridge.lost_required_pairs > 0);
    // A bridge a plane contract records as a single-element cut is judged against the
    // contract: it is degraded (a plane is lost for some pairs, every pair keeps k planes) or
    // critical (some pair falls below the minimum). Everything else keeps its per-domain
    // judgement (RT-ARCH-742, design section 4.4).
    let (degraded, losing): (Vec<_>, Vec<_>) = losing.into_iter().partition(|bridge| {
        domains.contract_cut(&bridge.label).is_some_and(|(_, cut)| {
            fabric_model::isolation::ContractRecord::standing(cut)
                == fabric_model::isolation::Standing::Degraded
        })
    });
    let critical_judged = losing
        .iter()
        .filter(|bridge| domains.contract_cut(&bridge.label).is_some())
        .count();
    // A losing bridge no contract records is said to be unjudged, never silently judged by
    // the per-domain rule.
    let contract_names = domains
        .plane_contracts()
        .iter()
        .map(|contract| contract.contract.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let unjudged = if domains.plane_contracts().is_empty() {
        0
    } else {
        losing
            .iter()
            .filter(|bridge| domains.contract_cut(&bridge.label).is_none())
            .count()
    };
    let critical_context = |label: &str| -> cs::BridgeContext {
        match domains.contract_cut(label) {
            Some((contract, cut)) => cs::BridgeContext::Judged {
                contract: contract.contract.clone(),
                pairs_below_min: cut.pairs_below_min,
                min_planes: contract.effective_min_planes(),
                local: cut.local,
            },
            None if !domains.plane_contracts().is_empty() => cs::BridgeContext::Unjudged {
                contract_names: contract_names.clone(),
            },
            None => cs::BridgeContext::None,
        }
    };
    let degraded_contracts: BTreeSet<String> = degraded
        .iter()
        .filter_map(|bridge| domains.contract_cut(&bridge.label))
        .map(|(contract, _)| contract.contract.clone())
        .collect();
    let degraded_pairs: Vec<u64> = degraded
        .iter()
        .filter_map(|bridge| domains.contract_cut(&bridge.label))
        .map(|(_, cut)| cut.pairs_affected)
        .collect();
    let sample = |list: &[&fabric_analysis::CableBridge]| {
        list.iter()
            .take(SAMPLE)
            .map(|bridge| bridge.label.clone())
            .collect::<Vec<_>>()
    };
    let hints: Vec<String> = domains
        .plane_contracts()
        .iter()
        .filter_map(|contract| contract.authoring_hint())
        .collect();
    let power = if losing.is_empty() {
        None
    } else {
        let required = match required_compute_domain_slices(graph) {
            Ok(required) => required,
            Err(message) => return BridgeSummary::ScopeContractFailure { message },
        };
        // A power cord whose every lost load has another feed is not a single point of
        // failure of a load: it is set apart, and a cord that leaves a device with no feed
        // names that device.
        let supply = PowerSupply::new(graph, domains, &required);
        let cuts: Vec<Option<PowerCut>> = losing
            .iter()
            .enumerate()
            .map(|(index, bridge)| {
                if index < POWER_CUT_JUDGED {
                    supply.cut(&cables, bridge, &required)
                } else {
                    None
                }
            })
            .collect();
        let is_covered =
            |cut: &Option<PowerCut>| cut.as_ref().is_some_and(|cut| cut.single_fed.is_empty());
        let covered: Vec<&fabric_analysis::CableBridge> = losing
            .iter()
            .zip(&cuts)
            .filter(|(_, cut)| is_covered(cut))
            .map(|(bridge, _)| *bridge)
            .collect();
        let (remaining, cuts): (Vec<&fabric_analysis::CableBridge>, Vec<Option<PowerCut>>) = losing
            .iter()
            .copied()
            .zip(cuts)
            .filter(|(_, cut)| !is_covered(cut))
            .unzip();
        let remaining_sample = remaining
            .iter()
            .zip(&cuts)
            .take(SAMPLE)
            .map(|(bridge, power_cut)| cs::LosingBridge {
                label: bridge.label.clone(),
                // Each conductor is named for what the domains it cuts are made of.
                lost: bridge
                    .lost_pairs_by_domain
                    .iter()
                    .filter_map(|&(domain, pairs)| {
                        let members = required.get(domain as usize)?;
                        let view = domains.describe(graph, members);
                        Some(cs::LostDomain {
                            conductor: view.vocabulary.conductor,
                            members: view.vocabulary.members,
                            pairs,
                        })
                    })
                    .collect(),
                effect: power_cut.as_ref().map(|power_cut| cs::PowerEffect {
                    single_fed: power_cut.single_fed.clone(),
                    dual_fed: power_cut.dual_fed,
                }),
                context: critical_context(&bridge.label),
            })
            .collect();
        Some(cs::PowerSection {
            covered_total: covered.len(),
            covered_sample: sample(&covered),
            remaining_total: remaining.len(),
            remaining_sample,
            judged: cuts.iter().any(Option::is_some),
        })
    };
    BridgeSummary::Assessed(cs::BridgeFacts {
        hints,
        fabric_total: fabric.len(),
        losing_total: losing.len(),
        attachment_total: attachment.len(),
        harmless_total: harmless.len(),
        fabric_sample: sample(&fabric),
        fabric_sample_lost_pairs: fabric
            .iter()
            .take(SAMPLE)
            .map(|bridge| bridge.lost_required_pairs)
            .collect(),
        attachment_sample: sample(&attachment),
        shared_risk_segments: cables.shared_segment_count(),
        degraded_total: degraded.len(),
        degraded_sample: degraded
            .iter()
            .take(SAMPLE)
            .map(|bridge| bridge.label.clone())
            .collect(),
        degraded_sample_pairs: degraded_pairs.iter().take(SAMPLE).copied().collect(),
        degraded_contracts: degraded_contracts.into_iter().collect(),
        degraded_max_pairs: degraded_pairs.iter().max().copied().unwrap_or(0),
        critical_judged,
        unjudged,
        power,
    })
}

/// The row of a bridge summary: nothing but the summary is read.
pub fn word_no_bridges(summary: &BridgeSummary) -> CheckResult {
    let descriptor = NoBridges::DESCRIPTOR;
    let facts = match summary {
        BridgeSummary::NotComputed { reason } => {
            return descriptor
                .fail(CheckSeverity::Warning, format!("not computed: {reason}"))
                .with_details(serde_json::json!({
                    "status": "not_computed",
                    "reason": reason,
                }));
        }
        BridgeSummary::CableGraphUnavailable(error) => {
            return descriptor.fail(
                CheckSeverity::Error,
                format!("cable-contracted graph unavailable: {error}"),
            )
        }
        BridgeSummary::ScopeContractFailure { message } => {
            return scope_contract_failure(descriptor, message.clone())
        }
        BridgeSummary::Assessed(facts) => facts,
    };
    let degraded_contracts = facts.degraded_contracts.join(", ");
    let degraded_pairs = facts.degraded_max_pairs;
    let degraded_note = if facts.degraded_total == 0 {
        String::new()
    } else {
        format!(
            "; {} cable bridge(s) are degraded, not single points of failure: each loses a plane for some pairs and every pair keeps at least its minimum planes under plane contract(s) {} (up to {} pair(s) per bridge)",
            facts.degraded_total, degraded_contracts, degraded_pairs
        )
    };
    let mut shared_note_hints = String::new();
    for hint in &facts.hints {
        shared_note_hints.push_str(&format!("; hint: {hint}"));
    }
    let shared = facts.shared_risk_segments;
    let details = serde_json::json!({
        "contract_authoring_hints": facts.hints,
        "fabric_cable_bridges": facts.fabric_total,
        "fabric_cable_bridges_losing_required_pairs": facts.losing_total,
        "endpoint_attachment_cable_bridges": facts.attachment_total,
        "sample_fabric_bridges": facts.fabric_sample,
        "sample_fabric_bridge_lost_required_pairs": facts.fabric_sample_lost_pairs,
        "sample_attachment_bridges": facts.attachment_sample,
        "shared_risk_segments": shared,
        "shared_risk_assessed": false,
        "contract_degraded_bridges": facts.degraded_total,
        "contract_critical_bridges": facts.critical_judged,
        "contract_unjudged_bridges": facts.unjudged,
        "sample_contract_degraded_bridges": facts.degraded_sample,
        "sample_contract_degraded_pairs": facts.degraded_sample_pairs,
    });
    let shared_note = if shared > 0 {
        format!(
            "; {shared} physical segment(s) carry several routes and their shared-risk cuts are not assessed (RT-ARCH-742){shared_note_hints}"
        )
    } else {
        shared_note_hints
    };
    // A terminal's own attachment is a bridge by construction: it stays in the details and
    // is not counted in the row.
    let harmless_note = if facts.harmless_total == 0 {
        String::new()
    } else {
        format!(
            "; {} cable bridge(s) between forwarding parts cut no required pair (their labels are in the JSON details, `--format json`)",
            facts.harmless_total
        )
    };

    if let Some(power) = &facts.power {
        let covered_note = if power.covered_total == 0 {
            String::new()
        } else {
            format!(
                "; {} power cord(s) cut only devices that keep another feed (dual-fed) and are not single points of failure (their labels are in the JSON details, `--format json`)",
                power.covered_total
            )
        };
        let details = {
            let mut details = details;
            details["power_cords_with_another_feed"] = serde_json::json!(power.covered_total);
            details["sample_power_cords_with_another_feed"] =
                serde_json::json!(power.covered_sample);
            details
        };
        if power.remaining_total == 0 {
            let message = format!(
                "{} power cord(s) cut required pairs of power terminals, but every device behind them keeps another feed: no single point of failure of a load (their labels are in the JSON details, `--format json`){harmless_note}{shared_note}",
                power.covered_total,
            );
            return descriptor
                .fail(CheckSeverity::Info, message)
                .with_details(details);
        }
        let mut listed = power
            .remaining_sample
            .iter()
            .map(|bridge| {
                let conductor = distinct_joined(
                    bridge
                        .lost
                        .iter()
                        .map(|lost| lost.conductor.clone()),
                )
                .replace(" and ", " or ");
                let pairs = bridge
                    .lost
                    .iter()
                    .map(|lost| format!("{} pair(s) of {}", lost.pairs, lost.members))
                    .collect::<Vec<_>>()
                    .join(", ");
                let effect = bridge.effect.as_ref().map_or(String::new(), |effect| {
                    let names = bounded_sample(
                        &effect.single_fed,
                        effect.single_fed.len(),
                        cs::BRIDGE_SAMPLE_DEVICES,
                    );
                    let others = if effect.dual_fed == 0 {
                        String::new()
                    } else {
                        format!(
                            "; {} dual-fed device(s) keep another feed",
                            effect.dual_fed
                        )
                    };
                    format!(" (no other feed for {names}{others})")
                });
                let context = match &bridge.context {
                    cs::BridgeContext::Judged {
                        contract,
                        pairs_below_min,
                        min_planes,
                        local,
                    } => format!(
                        " (plane contract {}: {} pair(s) fall below min_planes {}{})",
                        contract,
                        pairs_below_min,
                        min_planes,
                        if *local {
                            "; every pair it cuts contains one endpoint, so this is that endpoint's own fate"
                        } else {
                            ""
                        }
                    ),
                    cs::BridgeContext::Unjudged { contract_names } => format!(
                        " (not judged by plane contract(s) {contract_names}: no recorded single-element cut for it, so the per-domain rule applies)"
                    ),
                    cs::BridgeContext::None => String::new(),
                };
                format!("{conductor} {} cuts {pairs}{effect}{context}", bridge.label)
            })
            .collect::<Vec<_>>()
            .join("; ");
        if power.remaining_total > cs::BRIDGE_SAMPLE {
            listed.push_str(&format!(
                "; and {} more",
                power.remaining_total - cs::BRIDGE_SAMPLE
            ));
        }
        let explanation = if power.judged {
            "A listed power cord names the devices that have no other feed: it is their only \
             supply, so its loss powers them off. That is expected for a device built with \
             one power input (a single-fed ToR switch), and it clears when the device gets a \
             second feed (a second power input on another feed, in the domain of that \
             feed). Cords whose devices all keep another feed are not listed. Any other \
             conductor listed is the only connection between two parts that hold required \
             pairs of a reachability domain; add a parallel conductor or another path if the \
             design needs to survive its loss. `computwin simulate GRAPH --fail-vertex FEED` \
             shows each device's effect."
        } else {
            "Each listed conductor is the only connection between two \
             parts that hold required pairs of a reachability domain. Add \
             a parallel conductor or another path if the design needs to \
             survive its loss."
        };
        descriptor
            .fail(
                CheckSeverity::Warning,
                format!(
                    "{} single point(s) of failure cut required pairs: {listed}{harmless_note}{covered_note}{degraded_note}{shared_note}",
                    power.remaining_total,
                ),
            )
            .with_details(details)
            .with_recommendation(Recommendation {
                explanation: explanation.to_string(),
            })
    } else if facts.fabric_total > 0 || facts.attachment_total > 0 {
        let message = if facts.degraded_total > 0 {
            format!(
                "no single point of failure under plane contract(s) {}: {} cable bridge(s) are degraded (each loses a plane for some pairs, up to {} pair(s) per bridge, and every pair keeps at least its minimum planes); {} cable bridge(s) cut no required pair (their labels are in the JSON details, `--format json`){shared_note}",
                degraded_contracts,
                facts.degraded_total,
                degraded_pairs,
                facts.harmless_total,
            )
        } else if facts.fabric_total == 0 {
            format!(
                "no cable bridge between forwarding parts; single-homed endpoint attachments are in the JSON details (`--format json`){shared_note}"
            )
        } else {
            format!(
                "{} cable bridge(s) between forwarding parts cut no required pair (their labels are in the JSON details, `--format json`){shared_note}",
                facts.harmless_total,
            )
        };
        descriptor
            .fail(CheckSeverity::Info, message)
            .with_details(details)
    } else {
        descriptor
            .pass(format!(
                "no cable bridges: every cable and internal link has an alternative path{shared_note}"
            ))
            .with_details(details)
    }
}

bare_domain_check!(NoBridges);

// ============================================================================
// UniformDegree
// ============================================================================

/// Report variation in GraphIR adjacency degree among the cabled switch ports
/// of a tier. A spare port (one with no cable) says nothing about uniformity
/// and is not counted (RT-ARCH-808 finding 35).
///
/// This is not switch port count or radix: a port vertex may have one
/// crossbar adjacency plus multiple strand adjacencies.
pub struct UniformDegree;

/// Cabled ports of one adjacency degree within a tier: how many, and the first few by path.
#[derive(Default, Clone)]
struct DegreeGroup {
    count: usize,
    samples: Vec<String>,
}

const DEGREE_SAMPLE_PORTS: usize = cs::DEGREE_SAMPLE_PORTS;

/// Cabled ports of a tier by adjacency degree.
type DegreeCounts = BTreeMap<usize, DegreeGroup>;

/// Count `vertex` in `degrees` if it has a physical cable; a spare port is not counted.
fn record_cabled_port(
    graph: &fabric_graph::FabricGraph,
    vertex: fabric_graph::VertexRef<'_>,
    degrees: &mut DegreeCounts,
) -> bool {
    let cabled = graph.edges_of(vertex.id()).any(|(edge_id, _)| {
        graph.edge_by_id(edge_id).is_some_and(|edge| {
            matches!(edge.relation(), fabric_graph::EdgeRelation::PhysicalCable)
        })
    });
    if !cabled {
        return false;
    }
    let group = degrees.entry(graph.degree(vertex.index())).or_default();
    group.count += 1;
    if group.samples.len() < DEGREE_SAMPLE_PORTS {
        group.samples.push(vertex.path().to_string());
    }
    true
}

impl UniformDegree {
    pub const DESCRIPTOR: CheckDescriptor =
        CheckDescriptor::new("graph.uniform_degree", PipelineStage::Graph);

    /// The tiers whose cabled ports have more than one adjacency degree. A tier with no cabled
    /// port says nothing and is skipped.
    fn summarize<'a>(
        distributions: impl IntoIterator<Item = (u32, &'a str, usize, &'a DegreeCounts)>,
    ) -> DegreeSummary {
        let mut non_uniform = Vec::new();
        for (ordinal, tier, total, degree_counts) in distributions {
            if total == 0 || degree_counts.len() <= 1 {
                continue;
            }
            non_uniform.push(cs::TierDegrees {
                tier: tier.to_string(),
                ordinal,
                cabled_ports: total,
                distribution: degree_counts
                    .iter()
                    .map(|(&degree, group)| cs::DegreeCount {
                        degree,
                        count: group.count,
                        sample_ports: group.samples.clone(),
                    })
                    .collect(),
            });
        }
        DegreeSummary::Tiers { non_uniform }
    }

    fn evaluate<'a>(
        distributions: impl IntoIterator<Item = (u32, &'a str, usize, &'a DegreeCounts)>,
    ) -> CheckResult {
        word_uniform_degree(&Self::summarize(distributions))
    }
}

/// The degree summary of `graph`: the tiers whose cabled switch ports differ in adjacency degree.
pub fn summarize_uniform_degree(graph: &fabric_graph::FabricGraph) -> DegreeSummary {
    // Deliberately independent per-tier oracle; production aggregates once.
    let tiers = match graph.switch_tiers() {
        Ok(tiers) => tiers,
        Err(error) => {
            return DegreeSummary::TierIdentityUnavailable {
                reason: error.to_string(),
            }
        }
    };
    let mut distributions = Vec::with_capacity(tiers.len());
    if tiers.is_empty() {
        for vertex in graph.vertices() {
            if let Err(reason) = port_tier_ordinal(vertex) {
                return DegreeSummary::TierIdentityUnavailable { reason };
            }
        }
    }
    for tier in &tiers {
        let mut degrees = DegreeCounts::new();
        let mut total = 0;
        for vertex in graph.vertices() {
            let ordinal = match port_tier_ordinal(vertex) {
                Ok(ordinal) => ordinal,
                Err(reason) => return DegreeSummary::TierIdentityUnavailable { reason },
            };
            if ordinal == Some(tier.ordinal) && record_cabled_port(graph, vertex, &mut degrees) {
                total += 1;
            }
        }
        distributions.push((tier.ordinal, tier.name, total, degrees));
    }
    UniformDegree::summarize(
        distributions
            .iter()
            .map(|(ordinal, name, total, degrees)| (*ordinal, *name, *total, degrees)),
    )
}

/// The row of a degree summary: nothing but the summary is read.
pub fn word_uniform_degree(summary: &DegreeSummary) -> CheckResult {
    let non_uniform = match summary {
        DegreeSummary::TierIdentityUnavailable { reason } => {
            return tier_identity_unavailable(reason.clone())
        }
        DegreeSummary::Tiers { non_uniform } => non_uniform,
    };
    UniformDegree::word(non_uniform)
}

impl UniformDegree {
    fn word(non_uniform: &[cs::TierDegrees]) -> CheckResult {
        let non_uniform_tiers: Vec<serde_json::Value> = non_uniform
            .iter()
            .map(|tier| {
                serde_json::json!({
                    "tier": tier.tier,
                    "tier_ordinal": tier.ordinal,
                    "vertex_count": tier.cabled_ports,
                    "distinct_degrees": tier.distribution.len(),
                    "degree_distribution": tier
                        .distribution
                        .iter()
                        .map(|group| {
                            serde_json::json!({
                                "degree": group.degree,
                                "count": group.count,
                                "ports": group.sample_ports,
                            })
                        })
                        .collect::<Vec<_>>(),
                })
            })
            .collect();

        if non_uniform_tiers.is_empty() {
            Self::DESCRIPTOR.pass("switch port vertices have uniform GraphIR adjacency degree within each tier; switch port counts are not assessed")
        } else {
            let tier_names: Vec<String> = non_uniform_tiers
                .iter()
                .filter_map(|t| {
                    t.get("tier")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                })
                .collect();
            // The distribution, in the row itself (RT-ARCH-808 finding 34).
            let distributions: Vec<String> = non_uniform_tiers
                .iter()
                .map(|t| {
                    let degrees = t["degree_distribution"]
                        .as_array()
                        .map(|list| {
                            list.iter()
                                .map(|entry| {
                                    let named: Vec<&str> = entry["ports"]
                                        .as_array()
                                        .map(|ports| {
                                            ports.iter().filter_map(|p| p.as_str()).collect()
                                        })
                                        .unwrap_or_default();
                                    let more =
                                        entry["count"].as_u64().unwrap_or(0) - named.len() as u64;
                                    let more = if more > 0 {
                                        format!(", and {more} more")
                                    } else {
                                        String::new()
                                    };
                                    format!(
                                        "{} with degree {} ({}{more})",
                                        entry["count"],
                                        entry["degree"],
                                        named.join(", ")
                                    )
                                })
                                .collect::<Vec<_>>()
                                .join(", ")
                        })
                        .unwrap_or_default();
                    format!(
                        "{}: {} cabled port(s): {degrees}",
                        t["tier"].as_str().unwrap_or(""),
                        t["vertex_count"]
                    )
                })
                .collect();
            Self::DESCRIPTOR
                .fail(
                    CheckSeverity::Warning,
                    format!(
                        "non-uniform GraphIR adjacency degree among the cabled switch ports in tier(s): {} ({}); ports with no cable are not counted",
                        tier_names.join(", "),
                        distributions.join("; ")
                    ),
                )
                .with_details(serde_json::json!({
                    "measurement": "port_vertex_graph_adjacency",
                    "non_uniform_tiers": non_uniform_tiers,
                }))
                .with_recommendation(Recommendation {
                    explanation: format!(
                        "Cabled port vertices in the {} tier(s) have different GraphIR adjacency \
                         counts, for example a port with more strands on its cable than its peers. \
                         Compare the named ports with the intended cabling; this check does not \
                         establish switch port counts or model consistency.",
                        tier_names.join(", "),
                    ),
                })
        }
    }
}

impl GraphCheck for UniformDegree {
    fn descriptor(&self) -> CheckDescriptor {
        Self::DESCRIPTOR
    }

    fn check(&self, ctx: &GraphContext) -> CheckResult {
        word_uniform_degree(&summarize_uniform_degree(ctx.graph))
    }

    fn check_with_tier_facts(
        &self,
        _ctx: &GraphContext,
        facts: &PreparedGraphTierFacts<'_>,
    ) -> CheckResult {
        if let Some(reason) = &facts.tier_unavailable {
            return tier_identity_unavailable(reason.clone());
        }
        Self::evaluate(facts.tier_names.iter().enumerate().map(|(ordinal, name)| {
            (
                ordinal as u32,
                name.as_str(),
                facts.tier_vertex_counts[ordinal],
                &facts.tier_degree_counts[ordinal],
            )
        }))
    }
}

// ============================================================================
// Prepared switch-tier facts
// ============================================================================

/// Immutable switch-tier facts prepared from one exact graph state.
///
/// Construction performs one vertex scan and records degree distributions for
/// all switch tiers. It intentionally does not translate adjacency edges into
/// lanes: standalone GraphIR does not persist the connector profile, active-pair
/// geometry, lane rate, or edge-to-pair binding required for that translation.
/// The borrow binds these facts to the graph that produced them; callers must
/// not substitute a hash- or pointer-keyed cache entry from another graph.
pub struct PreparedGraphTierFacts<'a> {
    graph: &'a fabric_graph::FabricGraph,
    tier_names: Vec<String>,
    tier_unavailable: Option<String>,
    tier_vertex_counts: Vec<usize>,
    tier_degree_counts: Vec<DegreeCounts>,
    vertex_visits: u64,
}

/// Prepared tier facts were paired with a component index for another graph.
#[derive(Debug)]
pub enum PreparedGraphBindingError {
    /// Facts and another prepared projection borrow different graph objects.
    DifferentGraph,
    /// A retained GraphIR file changed after the graph snapshot was opened.
    Snapshot(fabric_graph::GraphError),
}

impl std::fmt::Display for PreparedGraphBindingError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DifferentGraph => {
                formatter.write_str("prepared tier facts belong to a different graph")
            }
            Self::Snapshot(error) => write!(formatter, "prepared graph snapshot changed: {error}"),
        }
    }
}

impl std::error::Error for PreparedGraphBindingError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::DifferentGraph => None,
            Self::Snapshot(error) => Some(error),
        }
    }
}

fn tier_identity_unavailable(reason: String) -> CheckResult {
    UniformDegree::DESCRIPTOR
        .fail(
            CheckSeverity::Error,
            format!("switch tier identity unavailable: {reason}"),
        )
        .with_details(serde_json::json!({
            "reason_code": "graphir_tier_identity_unavailable",
            "evidence_status": "missing",
            "required_evidence": "persisted_switch_tier_identity",
            "reason": reason,
        }))
}

// Only real switch-port vertices participate; crossbar hubs and explicitly
// auxiliary devices are not fabric tier ports. Names never select semantics.
fn port_tier_ordinal(vertex: fabric_graph::VertexRef<'_>) -> Result<Option<u32>, String> {
    if !matches!(
        vertex.node_type(),
        NodeType::LeafPort | NodeType::SpinePort | NodeType::CorePort | NodeType::GenericPort
    ) {
        return Ok(None);
    }
    let owner = vertex.parent_device().map_err(|error| error.to_string())?;
    if owner.kind() != HierarchyKind::Switch {
        return Ok(None);
    }
    owner.switch_tier_ordinal().map(Some).ok_or_else(|| {
        format!(
            "switch port vertex {} has no persisted tier ordinal",
            vertex.index()
        )
    })
}

impl<'a> PreparedGraphTierFacts<'a> {
    /// Prepare exact tier facts with one complete vertex scan.
    pub fn build(graph: &'a fabric_graph::FabricGraph) -> Result<Self, PreparedGraphBindingError> {
        graph
            .verify_retained_files_unchanged()
            .map_err(PreparedGraphBindingError::Snapshot)?;
        let (tier_names, mut tier_unavailable) = match graph.switch_tiers() {
            Ok(tiers) => (
                tiers
                    .iter()
                    .map(|tier| tier.name.to_owned())
                    .collect::<Vec<_>>(),
                None,
            ),
            Err(error) => (Vec::new(), Some(error.to_string())),
        };
        let mut tier_vertex_counts = vec![0usize; tier_names.len()];
        let mut tier_degree_counts = vec![BTreeMap::new(); tier_names.len()];
        let mut vertex_visits = 0u64;

        for vertex in graph.vertices() {
            vertex_visits += 1;
            if tier_unavailable.is_some() {
                continue;
            }
            match port_tier_ordinal(vertex) {
                Ok(Some(ordinal)) => {
                    let index = ordinal as usize;
                    if record_cabled_port(graph, vertex, &mut tier_degree_counts[index]) {
                        tier_vertex_counts[index] += 1;
                    }
                }
                Ok(None) => {}
                Err(reason) => tier_unavailable = Some(reason),
            }
        }

        graph
            .verify_retained_files_unchanged()
            .map_err(PreparedGraphBindingError::Snapshot)?;
        Ok(Self {
            graph,
            tier_names,
            tier_unavailable,
            tier_vertex_counts,
            tier_degree_counts,
            vertex_visits,
        })
    }

    /// Confirm that these facts and another prepared graph projection borrow
    /// the identical graph object.
    pub fn ensure_graph(
        &self,
        graph: &fabric_graph::FabricGraph,
    ) -> Result<(), PreparedGraphBindingError> {
        if !std::ptr::eq(self.graph, graph) {
            return Err(PreparedGraphBindingError::DifferentGraph);
        }
        self.graph
            .verify_retained_files_unchanged()
            .map_err(PreparedGraphBindingError::Snapshot)
    }

    /// Number of aggregation builds represented by this immutable value.
    pub fn preparation_passes(&self) -> usize {
        1
    }

    /// Exact number of vertices visited during preparation.
    pub fn vertex_visits(&self) -> u64 {
        self.vertex_visits
    }
}

// ============================================================================
// GraphIR connector profile evidence (RT-ARCH-089)
// ============================================================================

/// Exact non-negative rational bandwidth in Gbps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ExactBandwidth {
    numerator: u128,
    denominator: u128,
}

impl ExactBandwidth {
    const ZERO: Self = Self {
        numerator: 0,
        denominator: 1,
    };

    fn gcd(mut a: u128, mut b: u128) -> u128 {
        while b != 0 {
            (a, b) = (b, a % b);
        }
        a
    }

    fn reduced(numerator: u128, denominator: u128) -> Option<Self> {
        if denominator == 0 {
            return None;
        }
        let divisor = Self::gcd(numerator, denominator).max(1);
        Some(Self {
            numerator: numerator / divisor,
            denominator: denominator / divisor,
        })
    }

    fn checked_add(self, other: Self) -> Option<Self> {
        let numerator = self
            .numerator
            .checked_mul(other.denominator)?
            .checked_add(other.numerator.checked_mul(self.denominator)?)?;
        Self::reduced(numerator, self.denominator.checked_mul(other.denominator)?)
    }

    /// Exact `self * left_scale` versus `other * right_scale`.
    fn checked_cmp_scaled(
        self,
        left_scale: u128,
        other: Self,
        right_scale: u128,
    ) -> Option<std::cmp::Ordering> {
        let left = self
            .numerator
            .checked_mul(left_scale)?
            .checked_mul(other.denominator)?;
        let right = other
            .numerator
            .checked_mul(right_scale)?
            .checked_mul(self.denominator)?;
        Some(left.cmp(&right))
    }

    fn render(self) -> String {
        format!("{}/{}", self.numerator, self.denominator)
    }
}

/// Exact persisted downlink and uplink bandwidth of one leaf switch.
struct LeafProfileBandwidth {
    leaf: String,
    downlinks: ExactBandwidth,
    uplinks: ExactBandwidth,
}

/// Fail-closed result of consuming GraphIR profile evidence.
fn graphir_profile_evidence_rejected(
    descriptor: CheckDescriptor,
    reason_code: &'static str,
    message: String,
) -> CheckResult {
    descriptor
        .fail(CheckSeverity::Error, message)
        .with_details(serde_json::json!({
            "reason_code": reason_code,
            "evidence_status": "rejected",
            "evidence": "graphir_connector_profile_table",
        }))
}

/// Exact per-leaf bandwidth from the persisted format-8 connector profile
/// table. A port's bandwidth is its cage's exact per-pair rate times the
/// persisted active pairs it carries (the whole face for a representative
/// connector port, one pair for a lane port). Physical cable strand counts
/// are never consulted. Every cabled leaf port and every peer must have a
/// face binding with an agreeing exact bandwidth; peers classify a port as a
/// downlink (compute NIC) or uplink (spine/core) and anything else fails
/// closed.
fn leaf_profile_bandwidth(
    graph: &fabric_graph::FabricGraph,
    evidence: &fabric_graph::ConnectorProfileEvidence,
) -> Result<Vec<LeafProfileBandwidth>, (&'static str, String)> {
    let mut port_bandwidth = HashMap::new();
    for cage in 0..evidence.cage_count() {
        let rate = evidence.exact_lane_rate(cage).ok_or((
            "graphir_profile_rate_unavailable",
            format!("cage {cage} has no exact rate"),
        ))?;
        for face in evidence.cage_faces(cage).into_iter().flatten() {
            let ports = face.ports().collect::<Vec<_>>();
            let pairs = if ports.len() == 1 {
                u128::from(face.active_pairs)
            } else {
                1
            };
            let bandwidth = ExactBandwidth::reduced(
                u128::from(rate.numerator) * pairs,
                u128::from(rate.denominator),
            )
            .ok_or((
                "graphir_profile_rate_unavailable",
                format!("cage {cage} rate is invalid"),
            ))?;
            for port in ports {
                if port_bandwidth.insert(port, bandwidth).is_some() {
                    return Err((
                        "graphir_profile_port_ambiguous",
                        format!("port {port:?} is bound to more than one connector face"),
                    ));
                }
            }
        }
    }

    let mut leaves: BTreeMap<HierarchyNodeId, LeafProfileBandwidth> = BTreeMap::new();
    for vertex in graph.vertices() {
        if vertex.node_type() != NodeType::LeafPort {
            continue;
        }
        let mut cables = BTreeSet::new();
        let mut peer_types = BTreeSet::new();
        let mut peers = Vec::new();
        for (edge_id, peer_id) in graph.edges_of(vertex.id()) {
            let Some(edge) = graph.edge_by_id(edge_id) else {
                continue;
            };
            if !matches!(edge.relation(), fabric_graph::EdgeRelation::PhysicalCable) {
                continue;
            }
            cables.insert(edge.cable_id());
            let peer = graph.vertex_by_id(peer_id).ok_or((
                "graphir_profile_peer_missing",
                format!("{} peers with an absent vertex", vertex.path()),
            ))?;
            peer_types.insert(peer.node_type() as u8);
            peers.push(peer);
        }
        if peers.is_empty() {
            continue;
        }
        if cables.len() != 1 {
            return Err((
                "graphir_profile_edge_binding_ambiguous",
                format!(
                    "{} carries {} cables; one face port binds one cable",
                    vertex.path(),
                    cables.len()
                ),
            ));
        }
        let is_down = peers
            .iter()
            .all(|peer| peer.node_type() == NodeType::ComputeNic);
        let is_up = peers
            .iter()
            .all(|peer| matches!(peer.node_type(), NodeType::SpinePort | NodeType::CorePort));
        if !is_down && !is_up {
            return Err((
                "graphir_profile_direction_ambiguous",
                format!(
                    "{} peers are neither all compute NICs nor all upper-tier ports",
                    vertex.path()
                ),
            ));
        }
        let bandwidth = *port_bandwidth.get(&vertex.id()).ok_or((
            "graphir_profile_face_binding_missing",
            format!("{} has no persisted connector face", vertex.path()),
        ))?;
        for peer in &peers {
            match port_bandwidth.get(&peer.id()) {
                Some(peer_bandwidth) if *peer_bandwidth == bandwidth => {}
                Some(peer_bandwidth) => {
                    return Err((
                        "graphir_profile_endpoint_conflict",
                        format!(
                            "{} carries {} Gbps but peer {} carries {} Gbps",
                            vertex.path(),
                            bandwidth.render(),
                            peer.path(),
                            peer_bandwidth.render()
                        ),
                    ))
                }
                None => {
                    return Err((
                        "graphir_profile_face_binding_missing",
                        format!("peer {} has no persisted connector face", peer.path()),
                    ))
                }
            }
        }
        let leaf = vertex.parent_device().map_err(|error| {
            (
                "graphir_profile_owner_missing",
                format!("{} has no owning leaf: {error}", vertex.path()),
            )
        })?;
        let entry = leaves
            .entry(leaf.id())
            .or_insert_with(|| LeafProfileBandwidth {
                leaf: leaf.label().to_owned(),
                downlinks: ExactBandwidth::ZERO,
                uplinks: ExactBandwidth::ZERO,
            });
        let total = if is_down {
            &mut entry.downlinks
        } else {
            &mut entry.uplinks
        };
        *total = total.checked_add(bandwidth).ok_or((
            "graphir_profile_bandwidth_overflow",
            format!("{} bandwidth total overflows", entry.leaf),
        ))?;
    }
    Ok(leaves.into_values().collect())
}

fn graphir_lane_evidence_unavailable(
    descriptor: CheckDescriptor,
    requested_contract: &str,
) -> CheckResult {
    descriptor
        .fail(
            CheckSeverity::Error,
            format!(
                "{requested_contract} unavailable: standalone GraphIR lacks authoritative \
                 active-pair and exact lane-rate evidence"
            ),
        )
        .with_details(serde_json::json!({
            "reason_code": "graphir_lane_evidence_unavailable",
            "evidence_status": "missing",
            "required_evidence": [
                "connector_profile_identity",
                "active_pair_geometry",
                "transceiver_capacity_or_exact_lane_rate",
                "edge_to_active_pair_binding",
            ],
            "required_predecessor": "validated_versioned_profile_predecessor",
        }))
}

// ============================================================================
// OversubscriptionMatch
// ============================================================================

/// Request verification of the authored leaf oversubscription cap.
///
/// Standalone GraphIR cannot perform this check authoritatively because its
/// adjacency rows do not bind edges to active connector pairs or exact rates.
/// Direct invocation therefore returns a typed missing-evidence error. The
/// validated source-design verifier owns the check only when supplied with a
/// versioned connector-profile predecessor.
pub struct OversubscriptionMatch {
    /// Authored maximum downlink-to-uplink bandwidth ratio.
    pub expected_leaf_to_spine: f64,
}

impl OversubscriptionMatch {
    pub const DESCRIPTOR: CheckDescriptor =
        CheckDescriptor::new("graph.oversubscription_match", PipelineStage::Graph);
}

impl GraphCheck for OversubscriptionMatch {
    fn descriptor(&self) -> CheckDescriptor {
        Self::DESCRIPTOR
    }

    fn check(&self, ctx: &GraphContext) -> CheckResult {
        let Some(evidence) = ctx.graph.connector_profile_evidence() else {
            return graphir_lane_evidence_unavailable(
                Self::DESCRIPTOR,
                "oversubscription validation",
            );
        };
        let (numerator, denominator) =
            match fabric_model::numeric::oversubscription_downlink_fraction(
                self.expected_leaf_to_spine,
            ) {
                Ok(fraction) => fraction,
                Err(error) => {
                    return Self::DESCRIPTOR.fail(CheckSeverity::Error, error.to_string())
                }
            };
        let leaves = match leaf_profile_bandwidth(ctx.graph, evidence) {
            Ok(leaves) => leaves,
            Err((reason, message)) => {
                return graphir_profile_evidence_rejected(Self::DESCRIPTOR, reason, message)
            }
        };
        let mut violations = Vec::new();
        for leaf in &leaves {
            if leaf.uplinks == ExactBandwidth::ZERO {
                if leaf.downlinks != ExactBandwidth::ZERO {
                    violations.push(format!(
                        "{}: {} Gbps downlink with no uplink bandwidth",
                        leaf.leaf,
                        leaf.downlinks.render()
                    ));
                }
                continue;
            }
            let ordering = leaf.downlinks.checked_add(leaf.uplinks).and_then(|total| {
                leaf.downlinks.checked_cmp_scaled(
                    u128::from(denominator),
                    total,
                    u128::from(numerator),
                )
            });
            match ordering {
                Some(std::cmp::Ordering::Greater) => violations.push(format!(
                    "{}: down={} up={} Gbps exceeds {numerator}/{denominator} of active bandwidth",
                    leaf.leaf,
                    leaf.downlinks.render(),
                    leaf.uplinks.render()
                )),
                Some(_) => {}
                None => {
                    return graphir_profile_evidence_rejected(
                        Self::DESCRIPTOR,
                        "graphir_profile_bandwidth_overflow",
                        format!("{} ratio overflows", leaf.leaf),
                    )
                }
            }
        }
        let details = serde_json::json!({
            "evidence": "graphir_connector_profile_table",
            "connector_catalog_digest": evidence.connector_catalog_digest(),
            "leaves": leaves.len(),
            "downlink_fraction": [numerator, denominator],
        });
        if violations.is_empty() {
            Self::DESCRIPTOR
                .pass(format!(
                    "{} leaf switch(es) within {}:1 from exact persisted profile evidence",
                    leaves.len(),
                    self.expected_leaf_to_spine
                ))
                .with_details(details)
        } else {
            Self::DESCRIPTOR
                .fail(CheckSeverity::Error, violations.join("; "))
                .with_details(details)
        }
    }

    fn check_with_tier_facts(
        &self,
        ctx: &GraphContext,
        _facts: &PreparedGraphTierFacts<'_>,
    ) -> CheckResult {
        self.check(ctx)
    }
}

// ============================================================================
// NonBlocking
// ============================================================================

/// Request verification that every leaf switch is non-blocking.
///
/// Standalone GraphIR lacks the active-pair and exact-rate evidence required for
/// a bandwidth verdict, so direct invocation returns a typed missing-evidence
/// error. A validated source-design verifier needs versioned connector-profile
/// predecessor evidence to own the authoritative check.
pub struct NonBlocking;

impl NonBlocking {
    pub const DESCRIPTOR: CheckDescriptor =
        CheckDescriptor::new("graph.non_blocking", PipelineStage::Graph);
}

impl GraphCheck for NonBlocking {
    fn descriptor(&self) -> CheckDescriptor {
        Self::DESCRIPTOR
    }

    fn check(&self, ctx: &GraphContext) -> CheckResult {
        let Some(evidence) = ctx.graph.connector_profile_evidence() else {
            return graphir_lane_evidence_unavailable(Self::DESCRIPTOR, "non-blocking validation");
        };
        let leaves = match leaf_profile_bandwidth(ctx.graph, evidence) {
            Ok(leaves) => leaves,
            Err((reason, message)) => {
                return graphir_profile_evidence_rejected(Self::DESCRIPTOR, reason, message)
            }
        };
        let blocking = leaves
            .iter()
            .filter(|leaf| {
                leaf.downlinks.checked_cmp_scaled(1, leaf.uplinks, 1)
                    == Some(std::cmp::Ordering::Greater)
            })
            .map(|leaf| {
                format!(
                    "{}: down={} > up={} Gbps",
                    leaf.leaf,
                    leaf.downlinks.render(),
                    leaf.uplinks.render()
                )
            })
            .collect::<Vec<_>>();
        let details = serde_json::json!({
            "evidence": "graphir_connector_profile_table",
            "connector_catalog_digest": evidence.connector_catalog_digest(),
            "leaves": leaves.len(),
        });
        if blocking.is_empty() {
            Self::DESCRIPTOR
                .pass(format!(
                    "{} leaf switch(es) non-blocking from exact persisted profile evidence",
                    leaves.len()
                ))
                .with_details(details)
        } else {
            Self::DESCRIPTOR
                .fail(CheckSeverity::Error, blocking.join("; "))
                .with_details(details)
        }
    }

    fn check_with_tier_facts(
        &self,
        ctx: &GraphContext,
        _facts: &PreparedGraphTierFacts<'_>,
    ) -> CheckResult {
        self.check(ctx)
    }
}

// ============================================================================
// NMinus1Resilience
// ============================================================================

/// Verify N-1 resilience within each persisted compute reachability domain.
///
/// Each switch removal must preserve mutual compute reachability separately
/// for every declared domain. Cross-domain connectivity is never inferred from
/// observed components. Severity: Warning for a failed removal; missing scope
/// or a disconnected baseline is an Error.
pub struct NMinus1Resilience;

struct SwitchRemoval {
    id: fabric_graph::HierarchyNodeId,
    label: String,
    port_count: usize,
    vertices: Vec<u32>,
}

impl NMinus1Resilience {
    pub const DESCRIPTOR: CheckDescriptor =
        CheckDescriptor::new("graph.n_minus_1_resilience", PipelineStage::Graph);

    /// Collect one removal per exact switch ancestor, including all GraphIR
    /// vertices owned by its descendant devices as well as its direct ports.
    fn switch_groups(ctx: &GraphContext) -> Result<Vec<SwitchRemoval>, String> {
        let graph = ctx.graph;
        let mut groups = BTreeMap::<fabric_graph::HierarchyNodeId, SwitchRemoval>::new();
        for vertex in graph.vertices() {
            let owner = vertex.parent_device().map_err(|error| error.to_string())?;
            // Count ports only: a tiered switch's crossbar is a tier member
            // but not a port (RT-ARCH-763).
            let switch_tier_port = matches!(
                vertex.node_type(),
                NodeType::LeafPort | NodeType::SpinePort | NodeType::CorePort
            );
            let mut current = Some(owner);
            let mut has_switch_ancestor = false;
            while let Some(node) = current {
                if node.kind() == HierarchyKind::Switch {
                    has_switch_ancestor = true;
                    let group = groups.entry(node.id()).or_insert_with(|| SwitchRemoval {
                        id: node.id(),
                        label: node.label().to_string(),
                        port_count: 0,
                        vertices: Vec::new(),
                    });
                    group.vertices.push(vertex.index());
                    group.port_count += usize::from(switch_tier_port);
                }
                current = node.parent();
            }
            if switch_tier_port && !has_switch_ancestor {
                return Err(format!(
                    "switch-tier vertex {} has no typed switch ancestor (direct owner is {:?})",
                    vertex.index(),
                    owner.kind()
                ));
            }
        }
        Ok(groups.into_values().collect())
    }

    fn unreachable_members(
        graph: &fabric_graph::FabricGraph,
        domain: &[u32],
        failure: &FailureSet,
    ) -> (Option<u32>, Vec<u32>) {
        let source = domain
            .iter()
            .copied()
            .find(|&vertex| !failure.is_vertex_failed(vertex));
        let Some(source) = source else {
            return (None, domain.to_vec());
        };
        let reachable = bfs_reachable_excluding(graph, source, failure);
        let unreachable = domain
            .iter()
            .copied()
            .filter(|&vertex| !reachable.is_reachable(vertex))
            .collect();
        (Some(source), unreachable)
    }

    fn stable_member_ids(graph: &fabric_graph::FabricGraph, members: &[u32]) -> Vec<String> {
        members
            .iter()
            .map(|&index| {
                graph
                    .vertex(index)
                    .expect("persisted domain member is a graph vertex")
                    .id()
                    .to_string()
            })
            .collect()
    }

    fn stable_source_id(graph: &fabric_graph::FabricGraph, source: Option<u32>) -> Option<String> {
        source.map(|index| {
            graph
                .vertex(index)
                .expect("persisted domain member is a graph vertex")
                .id()
                .to_string()
        })
    }
}

impl GraphCheck for NMinus1Resilience {
    fn descriptor(&self) -> CheckDescriptor {
        Self::DESCRIPTOR
    }

    fn check(&self, ctx: &GraphContext) -> CheckResult {
        let graph = ctx.graph;
        let required_domains = match required_compute_domains(ctx, Self::DESCRIPTOR) {
            Ok(domains) => domains,
            Err(failure) => return failure,
        };
        let compute_count = required_domains
            .iter()
            .map(|domain| domain.len())
            .sum::<usize>();
        if compute_count == 0 {
            return Self::DESCRIPTOR
                .pass("no compute tier vertices found, skipping N-1 resilience check");
        }

        if required_domains.iter().all(|domain| domain.len() < 2) {
            return Self::DESCRIPTOR
                .pass("every declared compute domain is a singleton; N-1 reachability is vacuous")
                .with_details(serde_json::json!({
                    "required_domains": required_domains.len(),
                    "compute_vertices": compute_count,
                }));
        }

        // A pre-existing required partition is a baseline error, not a
        // switch-removal failure. Cross-domain isolation is irrelevant here.
        let mut baseline_failures = Vec::new();
        for (domain_index, domain) in required_domains.iter().enumerate() {
            if domain.len() < 2 {
                continue;
            }
            let (source, unreachable) =
                Self::unreachable_members(graph, domain, &FailureSet::new());
            if !unreachable.is_empty() {
                baseline_failures.push(serde_json::json!({
                    "domain": domain_index,
                    "domain_population": domain.len(),
                    "source_compute": source,
                    "source_compute_id": Self::stable_source_id(graph, source),
                    "affected_compute": domain.len(),
                    "unreachable_members": unreachable,
                    "unreachable_member_ids": Self::stable_member_ids(graph, &unreachable),
                }));
            }
        }
        if !baseline_failures.is_empty() {
            return Self::DESCRIPTOR
                .fail(
                    CheckSeverity::Error,
                    format!(
                        "{} required compute domain(s) are disconnected before switch removal",
                        baseline_failures.len()
                    ),
                )
                .with_details(serde_json::json!({
                    "required_domains": required_domains.len(),
                    "baseline_failures": baseline_failures,
                }));
        }

        let all_switch_groups = match Self::switch_groups(ctx) {
            Ok(groups) => groups,
            Err(error) => {
                return Self::DESCRIPTOR.fail(
                    CheckSeverity::Error,
                    format!("switch containment evidence unavailable: {error}"),
                )
            }
        };

        if all_switch_groups.is_empty() {
            return Self::DESCRIPTOR
                .pass("no switch-owned vertices found, skipping N-1 resilience check")
                .with_details(serde_json::json!({
                    "required_domains": required_domains.len(),
                    "switches_tested": 0,
                }));
        }

        let mut failed_switch_ids = BTreeSet::new();
        let mut failures = Vec::new();
        for switch in &all_switch_groups {
            let mut failure = FailureSet::new();
            for &idx in &switch.vertices {
                failure.vertices.insert(idx);
            }

            for (domain_index, domain) in required_domains.iter().enumerate() {
                if domain.len() < 2 {
                    continue;
                }
                let (source, unreachable) = Self::unreachable_members(graph, domain, &failure);
                if !unreachable.is_empty() {
                    failed_switch_ids.insert(switch.id);
                    failures.push(serde_json::json!({
                        "switch": switch.label,
                        "switch_id": format!("{:016x}", switch.id.raw()),
                        "ports_removed": switch.port_count,
                        "vertices_removed": switch.vertices.len(),
                        "domain": domain_index,
                        "domain_population": domain.len(),
                        "source_compute": source,
                        "source_compute_id": Self::stable_source_id(graph, source),
                        "affected_compute": domain.len(),
                        "unreachable_compute": unreachable.len(),
                        "unreachable_from_source": unreachable.len(),
                        "unreachable_members": unreachable,
                        "unreachable_member_ids": Self::stable_member_ids(graph, &unreachable),
                    }));
                }
            }
        }

        if failures.is_empty() {
            Self::DESCRIPTOR
                .pass(format!(
                    "all {} switch removals preserve reachability within {} declared compute domain(s)",
                    all_switch_groups.len(),
                    required_domains.len(),
                ))
                .with_details(serde_json::json!({
                    "switches_tested": all_switch_groups.len(),
                    "required_domains": required_domains.len(),
                    "domain_populations": required_domains.iter().map(|domain| domain.len()).collect::<Vec<_>>(),
                }))
        } else {
            let sample: Vec<_> = failures.iter().take(10).cloned().collect();
            Self::DESCRIPTOR
                .fail(
                    CheckSeverity::Warning,
                    format!(
                        "{} of {} switch removals break {} required domain obligation(s)",
                        failed_switch_ids.len(),
                        all_switch_groups.len(),
                        failures.len(),
                    ),
                )
                .with_details(serde_json::json!({
                    "failed_count": failed_switch_ids.len(),
                    "total_switches": all_switch_groups.len(),
                    "required_domains": required_domains.len(),
                    "failed_domain_obligations": failures.len(),
                    "failures": failures,
                    "sample_failures": sample,
                }))
        }
    }
}

// ============================================================================
// FabricOnlyNMinus1Resilience (opt-in GraphIR diagnostic)
// ============================================================================

/// Test every typed switch removal against the persisted NIC reachability
/// contract. N-1 resilience is judged per device: removing one switch must leave every device
/// connected to every other device of its domain through at least one of its NICs, so a server
/// dual-homed to two switches passes and a single-homed server fails. The per-NIC form, which
/// also requires the NIC on the removed switch to keep its paths, is
/// [`FabricOnlyNMinus1PerNicResilience`]. Uses the same usable-fabric projection as
/// [`FabricOnlyReachability`]. This is an opt-in GraphIR path check, not a
/// physical cable, panel-occupancy, or general datacenter correctness proof.
/// The older [`NMinus1Resilience`] intentionally retains raw GraphIR semantics.
pub struct FabricOnlyNMinus1Resilience;

impl FabricOnlyNMinus1Resilience {
    pub const DESCRIPTOR: CheckDescriptor = CheckDescriptor::new(
        "graph.fabric_only_n_minus_1_resilience",
        PipelineStage::Graph,
    );

    // Exact switch-by-switch component scans cost approximately this many
    // vertex, strand, and required-pair visits. Refuse larger designs rather
    // than silently sampling removals and calling the result exact.
    pub const MAX_ESTIMATED_WORK: u128 = 50_000_000;

    fn estimated_work(switches: usize, vertices: u64, edges: u64, domains: &[&[u32]]) -> u128 {
        Self::estimated_work_for_domains(switches, vertices, edges, domains.iter().map(|d| d.len()))
    }

    pub fn estimated_work_for_domains(
        switches: usize,
        vertices: u64,
        edges: u64,
        domain_sizes: impl IntoIterator<Item = usize>,
    ) -> u128 {
        Self::estimated_work_for_domain_classes(
            switches,
            vertices,
            edges,
            domain_sizes.into_iter().map(|members| (members as u128, 1)),
        )
    }

    pub fn estimated_work_for_domain_classes(
        switches: usize,
        vertices: u64,
        edges: u64,
        domain_classes: impl IntoIterator<Item = (u128, u128)>,
    ) -> u128 {
        let required_pairs = domain_classes
            .into_iter()
            .fold(0u128, |total, (members, copies)| {
                let pairs = members.saturating_mul(members.saturating_sub(1)) / 2;
                total.saturating_add(pairs.saturating_mul(copies))
            });
        (switches as u128 + 1).saturating_mul(
            u128::from(vertices)
                .saturating_add(u128::from(edges))
                .saturating_add(required_pairs),
        )
    }

    pub fn budget_failure(
        descriptor: CheckDescriptor,
        estimated_work: u128,
        switches: Option<usize>,
    ) -> CheckResult {
        descriptor
            .fail(
                CheckSeverity::Error,
                format!(
                    "exact fabric-only N-1 work estimate {estimated_work} exceeds the opt-in limit {}",
                    Self::MAX_ESTIMATED_WORK
                ),
            )
            .with_details(serde_json::json!({
                "estimated_work": estimated_work.to_string(),
                "max_estimated_work": Self::MAX_ESTIMATED_WORK,
                "switches": switches,
                "sampled": false,
            }))
    }

    /// A diagnostic `PatchPanelPort` is one face of a passive panel path.
    /// Parallel strands to the same peer are valid; three distinct usable
    /// peers on one face would invent a passive broadcast hub. Normal source
    /// lowering uses GenericPort for auxiliary panel faces, so this guard is
    /// deliberately narrow and cannot replace physical connector validation.
    fn validate_diagnostic_panel_incidence(
        graph: &fabric_graph::FabricGraph,
        filter: &FabricVertexFilter,
    ) -> Result<(), String> {
        for vertex in graph.vertices() {
            if !vertex.node_type().is_passive_panel_port() {
                continue;
            }
            let mut peers = BTreeSet::new();
            for (neighbor, edge) in graph.neighbors_with_edges(vertex.index()) {
                let index = neighbor as usize;
                if index >= filter.traversable.len() {
                    return Err(format!(
                        "diagnostic panel adjacency {} references missing vertex {neighbor}",
                        vertex.id()
                    ));
                }
                if (filter.traversable[index] || filter.nic[index])
                    && FabricOnlyReachability::usable_fabric_edge(
                        graph,
                        filter,
                        vertex.index(),
                        neighbor,
                        edge,
                    )?
                {
                    peers.insert(neighbor);
                    if peers.len() > 2 {
                        return Err(format!(
                            "diagnostic PatchPanelPort {} has more than two distinct usable fabric peers",
                            vertex.id()
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    fn sample_witnesses(
        graph: &fabric_graph::FabricGraph,
        disconnected: &[(usize, u32, u32)],
    ) -> Vec<serde_json::Value> {
        disconnected
            .iter()
            .take(10)
            .map(|&(domain, source, member)| {
                serde_json::json!({
                    "domain": domain,
                    "source": graph.vertex(source).map(|vertex| vertex.id().to_string()),
                    "unreachable": graph.vertex(member).map(|vertex| vertex.id().to_string()),
                    "source_path": vertex_path(graph, source),
                    "unreachable_path": vertex_path(graph, member),
                })
            })
            .collect()
    }
}

impl GraphCheck for FabricOnlyNMinus1Resilience {
    fn descriptor(&self) -> CheckDescriptor {
        Self::DESCRIPTOR
    }

    fn check(&self, ctx: &GraphContext) -> CheckResult {
        Self::run(ctx, false)
    }
}

/// The strict form of [`FabricOnlyNMinus1Resilience`]: every NIC of every device must keep
/// fabric reachability to every NIC of its domain when one switch is removed. A dual-homed
/// device fails it by design, because the NIC on the removed switch is cut off. Opt in by the
/// exact name `graph.fabric_only_n_minus_1_per_nic_resilience`.
pub struct FabricOnlyNMinus1PerNicResilience;

impl FabricOnlyNMinus1PerNicResilience {
    pub const DESCRIPTOR: CheckDescriptor = CheckDescriptor::new(
        "graph.fabric_only_n_minus_1_per_nic_resilience",
        PipelineStage::Graph,
    );
}

impl GraphCheck for FabricOnlyNMinus1PerNicResilience {
    fn descriptor(&self) -> CheckDescriptor {
        Self::DESCRIPTOR
    }

    fn check(&self, ctx: &GraphContext) -> CheckResult {
        FabricOnlyNMinus1Resilience::run(ctx, true)
    }
}

impl FabricOnlyNMinus1Resilience {
    pub fn descriptor_for(per_nic: bool) -> CheckDescriptor {
        if per_nic {
            FabricOnlyNMinus1PerNicResilience::DESCRIPTOR
        } else {
            Self::DESCRIPTOR
        }
    }

    pub fn no_nics(descriptor: CheckDescriptor) -> CheckResult {
        no_nic_endpoints(descriptor)
    }

    pub fn vacuous(descriptor: CheckDescriptor, domains: usize) -> CheckResult {
        descriptor
            .pass("every required NIC domain has fewer than two members; switch-removal reachability is vacuous")
            .with_details(serde_json::json!({
                "required_domains": domains,
                "switches_tested": 0,
                "vacuous": true,
                "physical_panel_occupancy_assessed": false,
            }))
    }

    pub fn baseline_failed(
        descriptor: CheckDescriptor,
        domains: usize,
        witnesses: Vec<serde_json::Value>,
    ) -> CheckResult {
        descriptor
            .fail(
                CheckSeverity::Error,
                "required NIC pairs are disconnected through usable fabric paths before switch removal",
            )
            .with_details(serde_json::json!({
                "baseline_failures": witnesses,
                "required_domains": domains,
            }))
    }

    /// `per_nic`: judge every NIC (the strict requirement); otherwise judge every device, which
    /// keeps reachability while any one of its NICs does.
    fn run(ctx: &GraphContext, per_nic: bool) -> CheckResult {
        let descriptor = Self::descriptor_for(per_nic);
        let graph = ctx.graph;
        let domains = match required_compute_domains(ctx, descriptor) {
            Ok(domains) => domains,
            Err(failure) => return failure,
        };
        let scope = graph
            .reachability_scope()
            .expect("required_compute_domains already validated scope");
        if domains.iter().all(|domain| domain.is_empty()) {
            return no_nic_endpoints(descriptor);
        }
        if domains.iter().all(|domain| domain.len() < 2) {
            return Self::vacuous(descriptor, domains.len());
        }

        let baseline_work =
            Self::estimated_work(0, graph.num_vertices(), graph.num_edges(), &domains);
        if baseline_work > Self::MAX_ESTIMATED_WORK {
            return Self::budget_failure(descriptor, baseline_work, None);
        }

        let filter = match FabricOnlyReachability::vertex_filter(graph) {
            Ok(filter) => filter,
            Err(error) => return descriptor.fail(CheckSeverity::Error, error),
        };
        if let Err(error) = Self::validate_diagnostic_panel_incidence(graph, &filter) {
            return descriptor.fail(CheckSeverity::Error, error);
        }

        let switches = match NMinus1Resilience::switch_groups(ctx) {
            Ok(groups) => groups,
            Err(error) => {
                return descriptor.fail(
                    CheckSeverity::Error,
                    format!("switch containment evidence unavailable: {error}"),
                )
            }
        };
        let estimated_work = Self::estimated_work(
            switches.len(),
            graph.num_vertices(),
            graph.num_edges(),
            &domains,
        );
        if estimated_work > Self::MAX_ESTIMATED_WORK {
            return Self::budget_failure(descriptor, estimated_work, Some(switches.len()));
        }

        let mut removed = vec![false; filter.traversable.len()];
        let baseline = match FabricOnlyReachability::disconnected_pairs(
            graph,
            &domains,
            !scope.is_global(),
            &filter,
            &removed,
            false,
        ) {
            Ok(disconnected) => disconnected,
            Err(error) => return descriptor.fail(CheckSeverity::Error, error),
        };
        if !baseline.is_empty() {
            return Self::baseline_failed(
                descriptor,
                domains.len(),
                Self::sample_witnesses(graph, &baseline),
            );
        }

        let mut failed_switches = 0usize;
        let mut samples = Vec::new();
        for switch in &switches {
            removed.fill(false);
            for &vertex in &switch.vertices {
                removed[vertex as usize] = true;
            }
            let disconnected = match FabricOnlyReachability::disconnected_pairs(
                graph,
                &domains,
                !scope.is_global(),
                &filter,
                &removed,
                !per_nic,
            ) {
                Ok(disconnected) => disconnected,
                Err(error) => return descriptor.fail(CheckSeverity::Error, error),
            };
            if !disconnected.is_empty() {
                failed_switches += 1;
                if samples.len() < 10 {
                    samples.push(serde_json::json!({
                        "switch": switch.label,
                        "switch_id": format!("{:016x}", switch.id.raw()),
                        "ports_removed": switch.port_count,
                        "vertices_removed": switch.vertices.len(),
                        "sample_unreachable": Self::sample_witnesses(graph, &disconnected),
                    }));
                }
            }
        }
        Self::switch_result(
            per_nic,
            switches.len(),
            domains.len(),
            estimated_work,
            failed_switches,
            samples,
        )
    }

    pub fn switch_result(
        per_nic: bool,
        switches: usize,
        domains: usize,
        estimated_work: u128,
        failed_switches: usize,
        samples: Vec<serde_json::Value>,
    ) -> CheckResult {
        let descriptor = Self::descriptor_for(per_nic);
        if switches == 0 {
            return descriptor
                .pass("baseline NIC fabric paths are connected; no typed switches exist to test for removal")
                .with_details(serde_json::json!({
                    "switches_tested": 0,
                    "required_domains": domains,
                    "estimated_work": estimated_work,
                    "sampled": false,
                    "vacuous": true,
                    "physical_panel_occupancy_assessed": false,
                }));
        }

        if failed_switches == 0 {
            descriptor
                .pass(if per_nic {
                    format!(
                        "all {} typed switch removals preserve required NIC pairs through usable GraphIR fabric paths (per NIC: every NIC keeps its paths)",
                        switches,
                    )
                } else {
                    format!(
                        "all {} typed switch removals keep every device connected through at least one NIC (per device: a device with a NIC left on another switch stays connected)",
                        switches,
                    )
                })
                .with_details(serde_json::json!({
                    "switches_tested": switches,
                    "required_domains": domains,
                    "estimated_work": estimated_work,
                    "sampled": false,
                    "physical_panel_occupancy_assessed": false,
                }))
        } else {
            descriptor
                .fail(
                    CheckSeverity::Error,
                    if per_nic {
                        format!(
                            "{} of {} typed switch removals break required NIC fabric-path reachability; this check is per NIC, so a dual-homed device fails it by design when the NIC on the removed switch is cut off. To require only that each device keeps a path through some NIC, use {}",
                            failed_switches,
                            switches,
                            Self::DESCRIPTOR.name(),
                        )
                    } else {
                        format!(
                            "{} of {} typed switch removals leave a device with no fabric path through any of its NICs (per device: a device with a NIC on another switch stays connected, a single-homed device does not; to require every NIC to keep its paths use {})",
                            failed_switches,
                            switches,
                            FabricOnlyNMinus1PerNicResilience::DESCRIPTOR.name(),
                        )
                    },
                )
                .with_details(serde_json::json!({
                    "failed_switches": failed_switches,
                    "switches_tested": switches,
                    "required_domains": domains,
                    "sample_failures": samples,
                    "estimated_work": estimated_work,
                    "sampled": false,
                    "physical_panel_occupancy_assessed": false,
                }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_mesh_reachability_is_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<FullMeshReachability>();
    }

    #[test]
    fn no_partitions_is_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<NoPartitions>();
    }

    #[test]
    fn no_bridges_is_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<NoBridges>();
    }

    #[test]
    fn uniform_degree_is_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<UniformDegree>();
    }

    #[test]
    fn oversubscription_match_is_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<OversubscriptionMatch>();
    }

    #[test]
    fn non_blocking_is_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<NonBlocking>();
    }

    #[test]
    fn n_minus_1_resilience_is_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<NMinus1Resilience>();
    }

    #[test]
    fn fabric_only_n_minus_1_resilience_is_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<FabricOnlyNMinus1Resilience>();
    }

    #[test]
    fn fabric_only_n_minus_1_work_estimate_is_bounded_without_sampling() {
        let domains: &[&[u32]] = &[&[0, 1, 2]];
        assert_eq!(
            FabricOnlyNMinus1Resilience::estimated_work(3, 15, 18, domains),
            144
        );
        assert!(
            FabricOnlyNMinus1Resilience::estimated_work(1_000, 1_000_000, 1_000_000, domains)
                > FabricOnlyNMinus1Resilience::MAX_ESTIMATED_WORK
        );
        assert_eq!(
            FabricOnlyNMinus1Resilience::estimated_work_for_domain_classes(
                3,
                15,
                18,
                [(3, 2), (1, 65_536)],
            ),
            156
        );
        let refused = FabricOnlyNMinus1Resilience::budget_failure(
            FabricOnlyNMinus1Resilience::DESCRIPTOR,
            50_000_001,
            Some(1),
        );
        assert!(!refused.passed);
        assert_eq!(refused.severity, CheckSeverity::Error);
        assert_eq!(refused.details.as_ref().unwrap()["sampled"], false);
    }
}
