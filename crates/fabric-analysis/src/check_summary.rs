//! Summaries of the design checks (RT-ARCH-814 step 7d).
//!
//! Each flat design check is two functions: *summarize* (read the graph, or the model, and keep
//! every fact the row depends on) and *word* (turn the summary into the row, reading nothing
//! else). The summary types here are plain owned data: integers, strings, vectors, small enums.
//! They hold no reference into a graph, no lifetime and no hash-ordered collection, so a fold
//! over an unexpanded model can build the very same values and print the very same row.
//!
//! The words live beside each check (`fabric_validate::graph::word_*`,
//! `fabric_verify::structure_cable_diagnostics::word_cable_length_feasibility`,
//! `fabric_verify::placement_diagnostics::word_rack_placement_coverage`).
//!
//! Conventions used in every doc comment below:
//!
//! - **\[message]** the field feeds the row's message (or the recommendation).
//! - **\[details]** the field feeds the row's `details` JSON.
//! - A sample list is in the order the flat check prints it; the doc comment of the field states
//!   the ordering rule. The sample limits are the `*_SAMPLE*` constants of this module: a builder
//!   keeps at most that many, the word prints what it is given.
//! - "Graph vertex order" is the vertex index of `fabric_engine::graph_lowering` (the order
//!   `lower_fabric_to_graph` adds vertices). "Hierarchy order" is the order of
//!   `FabricDef::graph_hierarchy`, which is the order the lowering adds hierarchy nodes.
//! - "Component order" is ascending least vertex of the component (the ordinal of
//!   [`StaticComponentIndex`](crate::StaticComponentIndex)).

/// Domains named in full in a reachability pass row; the rest are counted.
pub const REACHABILITY_SAMPLE_DOMAINS: usize = 6;
/// Alone members named by path in a reachability pass row.
pub const REACHABILITY_SAMPLE_ALONE: usize = 3;
/// Witness pairs kept for a reachability failure.
pub const REACHABILITY_SAMPLE_WITNESSES: usize = 10;
/// Domains without a NIC named in the fabric-only pass row.
pub const REACHABILITY_SAMPLE_OTHER_DOMAINS: usize = 6;
/// Groups kept by the NIC-less global full-mesh failure.
pub const REACHABILITY_SAMPLE_GROUPS: usize = 10;
/// Switches named per group of the NIC-less global full-mesh failure.
pub const REACHABILITY_SAMPLE_GROUP_SWITCHES: usize = 5;
/// Components a cut lists.
pub const CUT_COMPONENTS: usize = 4;
/// Devices and members named per cut component in the message.
pub const CUT_NAMES: usize = 3;
/// Member paths per cut component kept for the details.
pub const CUT_MEMBER_DETAILS: usize = 10;
/// Domains named in the aligned partition row.
pub const PARTITION_SAMPLE_DOMAINS: usize = 6;
/// Sample size of each bridge list.
pub const BRIDGE_SAMPLE: usize = 10;
/// Single-fed devices named per judged power cord.
pub const BRIDGE_SAMPLE_DEVICES: usize = 3;
/// Cabled ports named per degree.
pub const DEGREE_SAMPLE_PORTS: usize = 3;
/// Unplaced devices kept for the details of the placement coverage row.
pub const PLACEMENT_DETAIL_SAMPLE: usize = 100;
/// Unplaced devices the placement coverage message lists.
pub const PLACEMENT_MESSAGE_SAMPLE: usize = 10;

// ============================================================================
// Shared pieces
// ============================================================================

/// Whether the design wrote its reachability domains or the tool inferred them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SummaryOrigin {
    /// "declared"
    Authored,
    /// "inferred"
    Inferred,
}

/// A domain as a row counts it: "name: 4 NICs", "4 NICs", "1 NIC".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DomainFacts {
    /// The authored domain name without the `domain:` prefix. \[message]
    pub name: Option<String>,
    /// The plural word for the members: "NICs", "power terminals". \[message]
    pub members: String,
    /// How many members. \[message]
    pub count: usize,
}

/// Where a reachability cut lies: the components the cut separates, by what is in them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CutSummary {
    /// Components the cut separates, all of them (not only the listed). \[message, details]
    pub total: usize,
    /// The first [`CUT_COMPONENTS`] components, ordered by member count descending, then by the
    /// sorted device-name list ascending (byte order), ties by component order. \[message,
    /// details]
    pub listed: Vec<CutComponent>,
    /// The plural word for the forwarding devices: "switches". \[message]
    pub devices_word: String,
    /// The plural word for the members: "NICs". \[message]
    pub members_word: String,
}

/// One component of a cut.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CutComponent {
    /// Labels of the switch devices owning vertices in the component, ascending byte order, no
    /// duplicates. All of them. \[message (first [`CUT_NAMES`] and the count), details]
    pub devices: Vec<String>,
    /// How many domain members the component holds (a NIC cabled to two components counts in
    /// both). \[message, details]
    pub member_count: usize,
    /// The paths of the first [`CUT_MEMBER_DETAILS`] members, in the order the members were
    /// given to the cut: the failing domains' members in domain order, each domain's members in
    /// the persisted domain order (full mesh); the members sorted by vertex index (fabric only);
    /// all declared members in domain order (partitions). \[message (first [`CUT_NAMES`]),
    /// details]
    pub member_sample: Vec<String>,
}

// ============================================================================
// graph.full_mesh_reachability, graph.fabric_only_reachability
// ============================================================================

/// Which of the two reachability rows a [`ReachabilitySummary`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReachabilityRow {
    /// `graph.full_mesh_reachability`
    FullMesh,
    /// `graph.fabric_only_reachability`
    FabricOnly,
}

/// The facts behind `graph.full_mesh_reachability` and `graph.fabric_only_reachability`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReachabilitySummary {
    pub row: ReachabilityRow,
    pub outcome: ReachabilityOutcome,
}

/// What the check found. Every early exit of the flat check is a variant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReachabilityOutcome {
    /// The reachability scope evidence is unavailable (`scope_contract_failure`): error row
    /// "reachability scope evidence unavailable: {message}". \[message, details]
    ScopeContractFailure { message: String },
    /// The component index could not be built (`component_index_failure`): error row
    /// "component index unavailable: {error}". \[message, details]
    ComponentIndexFailure { error: String },
    /// Any other plain error row: the message verbatim, severity error. \[message]
    Failure { message: String },
    /// Fabric only: no compute NIC endpoints; an info row (`no_nic_endpoints`).
    NoNicEndpoints,
    /// Full mesh, global contract with no compute NIC, and no switch or compute device either:
    /// an info row.
    NoSubject,
    /// Full mesh, global contract with no compute NIC: the switch devices form several groups.
    NiclessDisconnected {
        /// Switch devices owning vertices. \[message, details]
        switch_devices: usize,
        /// Groups of switches that share a component, all of them. \[message, details]
        groups: usize,
        /// The first [`REACHABILITY_SAMPLE_GROUPS`] groups, each its first
        /// [`REACHABILITY_SAMPLE_GROUP_SWITCHES`] switch labels. Switches are scanned in hierarchy
        /// order; a switch with no group yet opens a new group, and a switch spanning several
        /// groups merges them into the least group; a group lists its switches in the order
        /// they joined it. \[details]
        sample_groups: Vec<Vec<String>>,
    },
    /// Full mesh, global contract with no compute NIC: compute devices exist, their
    /// reachability is unassessed (warning).
    NiclessComputeUnassessed {
        /// \[message, details]
        compute_devices: usize,
        /// \[message, details]
        switch_devices: usize,
    },
    /// Full mesh, global contract with no compute NIC: every switch device is connected (pass).
    NiclessConnected {
        /// \[message]
        switch_devices: usize,
    },
    /// Every required pair is reachable (pass).
    Reachable(ReachablePass),
    /// Full mesh: some required pairs are unreachable (error).
    FullMeshUnreachable(FullMeshUnreachable),
    /// Fabric only: some required NIC pairs are unreachable (error).
    FabricOnlyUnreachable(FabricOnlyUnreachable),
}

/// Group ordinary switch owners from their physical component memberships in hierarchy order.
/// Shared by the flat graph and the diagnostic projection of a term graph.
pub fn nicless_outcome(
    switches: &[(String, std::collections::BTreeSet<usize>)],
    compute_devices: usize,
) -> ReachabilityOutcome {
    use std::collections::{BTreeMap, BTreeSet};

    if switches.is_empty() && compute_devices == 0 {
        // Nothing exists for the obligation to be about: report that
        // explicitly, as information. It is neither a failure nor a pass.
        return ReachabilityOutcome::NoSubject;
    }

    // Group switches that share a component (a switch whose vertices
    // span several components joins them). A group retains only the prefix the report names.
    fn group_root(parents: &mut [usize], mut group: usize) -> usize {
        while group != parents[group] {
            parents[group] = parents[parents[group]];
            group = parents[group];
        }
        group
    }

    let mut group_of_component = BTreeMap::<usize, usize>::new();
    let mut parents = Vec::new();
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for (switch, (_, owned)) in switches.iter().enumerate() {
        let mut joined = owned
            .iter()
            .filter_map(|component| group_of_component.get(component).copied())
            .map(|group| group_root(&mut parents, group))
            .collect::<BTreeSet<_>>();
        let target = match joined.pop_first() {
            Some(target) => target,
            None => {
                let group = groups.len();
                groups.push(Vec::new());
                parents.push(group);
                group
            }
        };
        for other in joined {
            parents[other] = target;
            let moved = std::mem::take(&mut groups[other]);
            let remaining = REACHABILITY_SAMPLE_GROUP_SWITCHES - groups[target].len();
            groups[target].extend(moved.into_iter().take(remaining));
        }
        if groups[target].len() < REACHABILITY_SAMPLE_GROUP_SWITCHES {
            groups[target].push(switch);
        }
        for &component in owned {
            group_of_component.insert(component, target);
        }
    }
    groups.retain(|group| !group.is_empty());

    let switch_devices = switches.len();
    if groups.len() > 1 {
        let sample = groups
            .iter()
            .take(REACHABILITY_SAMPLE_GROUPS)
            .map(|group| {
                group
                    .iter()
                    .map(|switch| switches[*switch].0.clone())
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        return ReachabilityOutcome::NiclessDisconnected {
            switch_devices,
            groups: groups.len(),
            sample_groups: sample,
        };
    }
    if compute_devices > 0 {
        return ReachabilityOutcome::NiclessComputeUnassessed {
            compute_devices,
            switch_devices,
        };
    }
    ReachabilityOutcome::NiclessConnected { switch_devices }
}

/// The pass row of either reachability check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReachablePass {
    /// Whether the scope is the global contract. \[message]
    pub global: bool,
    /// \[message]
    pub origin: SummaryOrigin,
    /// Full mesh under the global contract: the one domain's members, counted over all domains
    /// (name and members word of domain 0). \[message]
    pub global_endpoints: Option<DomainFacts>,
    /// Domains with at least two members (for fabric only: two NICs). \[message]
    pub assessed_total: usize,
    /// The first [`REACHABILITY_SAMPLE_DOMAINS`] of them in domain order. Fabric only counts
    /// NIC members only and names the domain by its authored name. \[message]
    pub assessed_sample: Vec<DomainFacts>,
    /// Domains with a single member (for fabric only: a single NIC), which have no peer. \[message]
    pub alone_total: usize,
    /// The members word of the first such domain. \[message]
    pub alone_members: Option<String>,
    /// The paths of the first member of the first [`REACHABILITY_SAMPLE_ALONE`] such domains, in
    /// domain order. \[message]
    pub alone_sample_paths: Vec<String>,
    /// Fabric only: domains with no NIC member that have an authored name, the count. \[message]
    pub other_domains_total: usize,
    /// The first [`REACHABILITY_SAMPLE_OTHER_DOMAINS`] of their names, in domain order. \[message]
    pub other_domains_sample: Vec<String>,
}

/// One unreachable pair of the full-mesh row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FullMeshWitness {
    /// Domain index. \[details]
    pub domain: usize,
    /// \[details]
    pub source_path: Option<String>,
    /// \[details]
    pub unreachable_path: Option<String>,
}

/// The failing full-mesh row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FullMeshUnreachable {
    /// \[message]
    pub origin: SummaryOrigin,
    /// \[message]
    pub global: bool,
    /// Number of declared domains. \[message]
    pub domain_count: usize,
    /// Unreachable required pairs, exact. \[message, details]
    pub unreachable_count: u64,
    /// Members of the failing domains. \[details, recommendation]
    pub affected_compute_vertices: u64,
    /// Members of all domains. \[details]
    pub total_compute: usize,
    /// The members words of the failing domains, distinct, in first-seen domain order.
    /// \[message, recommendation]
    pub failing_members: Vec<String>,
    /// The first [`REACHABILITY_SAMPLE_WITNESSES`] witnesses: failing domains in domain order,
    /// the domain's first member against each later member of another component, in member
    /// order. \[details]
    pub sample: Vec<FullMeshWitness>,
    /// \[message, details]
    pub cut: Option<CutSummary>,
}

/// One unreachable pair of the fabric-only row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FabricOnlyWitness {
    /// Index among the NIC domains. \[details]
    pub domain: usize,
    /// Vertex id of the first NIC. \[details]
    pub source: Option<String>,
    /// Vertex id of the second NIC. \[details]
    pub unreachable: Option<String>,
    /// \[details]
    pub source_path: Option<String>,
    /// \[details]
    pub unreachable_path: Option<String>,
}

/// The failing fabric-only row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FabricOnlyUnreachable {
    /// \[message]
    pub origin: SummaryOrigin,
    /// \[message]
    pub global: bool,
    /// Pairs found, at most [`REACHABILITY_SAMPLE_WITNESSES`] ("at least N"). \[message]
    pub pairs_found: usize,
    /// The pairs, in domain order and member order, left member first. \[details]
    pub witnesses: Vec<FabricOnlyWitness>,
    /// \[message, details]
    pub cut: Option<CutSummary>,
}

// ============================================================================
// graph.no_partitions
// ============================================================================

/// The facts behind `graph.no_partitions`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PartitionSummary {
    /// \[message, details]
    ScopeContractFailure { message: String },
    /// \[message, details]
    ComponentIndexFailure { error: String },
    /// Authored domains joined in one component. Pass when every short is accepted by a plane
    /// contract, error otherwise.
    Shorts {
        /// Contract components. \[details]
        num_components: usize,
        /// \[details]
        declared_domains: usize,
        /// One entry per component holding members of two or more domains, in component order.
        /// \[message, details]
        shorts: Vec<PartitionShort>,
    },
    /// At most one contract component (pass).
    Connected {
        /// \[message, details]
        num_components: usize,
        /// Sum of the component sizes. \[message]
        vertices: u64,
        /// \[details]
        components_without_endpoints_or_switches: usize,
    },
    /// Each component holds exactly one domain (pass).
    Aligned {
        /// \[message, details]
        num_components: usize,
        /// Vertex count per contract component, descending. \[details]
        component_sizes: Vec<u64>,
        /// \[message, details]
        declared_domains: usize,
        /// \[message]
        origin: SummaryOrigin,
        /// The names of the first [`PARTITION_SAMPLE_DOMAINS`] domains in domain order, when every
        /// domain has an authored name; empty otherwise. \[message]
        named_sample: Vec<String>,
        /// Domains with fewer than two members. \[message]
        alone_domains: usize,
        /// \[details]
        components_without_endpoints_or_switches: usize,
    },
    /// The components do not align with the domains (warning).
    Mismatch {
        /// Whether the scope is the global contract. \[message, recommendation]
        global: bool,
        /// \[message, details, recommendation]
        num_components: usize,
        /// Vertex count per contract component, descending. \[details]
        component_sizes: Vec<u64>,
        /// \[message, details]
        declared_domains: usize,
        /// \[message, recommendation]
        origin: SummaryOrigin,
        /// \[details]
        components_without_endpoints_or_switches: usize,
        /// Components of the contract holding members or switch-owned vertices. \[message, details]
        cut: Option<CutSummary>,
    },
}

/// A short between declared domains: one component holding members of several.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartitionShort {
    /// For each domain with a member in the component, in domain order: its name (`domain N`
    /// when unnamed) and the path of its first member in the component. \[message, details]
    pub domains: Vec<(String, String)>,
    /// Vertex count of the component. \[message, details]
    pub vertices: u64,
    /// The plane contract covering exactly these domains, if one does. \[message, details]
    pub accepted_by_plane_contract: Option<String>,
}

// ============================================================================
// graph.no_bridges
// ============================================================================

/// The facts behind `graph.no_bridges`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BridgeSummary {
    /// The physical rows were read, but the cable-cut facts cannot be composed from them.
    NotComputed { reason: String },
    /// The cable graph could not be built: error row "cable-contracted graph unavailable: {0}".
    CableGraphUnavailable(String),
    /// Only with losing bridges: the scope evidence is unavailable (`scope_contract_failure`).
    ScopeContractFailure { message: String },
    /// The bridges were found.
    Assessed(BridgeFacts),
}

/// Plane-contract judgement of a bridge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BridgeContext {
    /// No plane contract applies.
    None,
    /// A contract records a single-element cut for it.
    Judged {
        /// The contract name.
        contract: String,
        /// Pairs that fall below the minimum planes.
        pairs_below_min: u64,
        /// The contract's effective minimum planes.
        min_planes: u32,
        /// Every pair the cut touches contains one endpoint.
        local: bool,
    },
    /// Contracts exist but none records this bridge; `contract_names` are the contracts joined
    /// with ", ".
    Unjudged { contract_names: String },
}

/// One domain a losing bridge cuts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LostDomain {
    /// The conductor word of the domain ("fabric cable", "power cord"). \[message]
    pub conductor: String,
    /// The members word of the domain. \[message]
    pub members: String,
    /// Required pairs lost in the domain. \[message]
    pub pairs: u64,
}

/// The effect of a power cord on its devices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PowerEffect {
    /// Devices that lose every feed, all of them, ascending byte order of the device path.
    /// \[message (first [`BRIDGE_SAMPLE_DEVICES`] and the count)]
    pub single_fed: Vec<String>,
    /// Devices that lose one feed and keep another. \[message]
    pub dual_fed: usize,
}

/// One listed single point of failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LosingBridge {
    /// \[message]
    pub label: String,
    /// The domains it cuts, in domain order. \[message]
    pub lost: Vec<LostDomain>,
    /// \[message]
    pub effect: Option<PowerEffect>,
    /// \[message]
    pub context: BridgeContext,
}

/// The power-cord judgement of the losing bridges (present only when some bridge loses pairs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PowerSection {
    /// Cords whose every lost load keeps another feed. \[message, details]
    pub covered_total: usize,
    /// The first [`BRIDGE_SAMPLE`] labels of them, in bridge order. \[details]
    pub covered_sample: Vec<String>,
    /// Losing bridges that remain single points of failure. \[message]
    pub remaining_total: usize,
    /// The first [`BRIDGE_SAMPLE`] of them, in bridge order. \[message]
    pub remaining_sample: Vec<LosingBridge>,
    /// Whether any remaining bridge was judged against a power supply. \[recommendation]
    pub judged: bool,
}

/// What `graph.no_bridges` found.
///
/// "Bridge order" is the order of `fabric_analysis::cable_bridges`: fabric bridges first, each
/// group by required pairs lost descending, then label ascending.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BridgeFacts {
    /// Authoring hints of the plane contracts. \[message, details]
    pub hints: Vec<String>,
    /// Fabric bridges (between two forwarding parts). \[message, details]
    pub fabric_total: usize,
    /// Fabric bridges losing required pairs that no contract calls degraded. \[details]
    pub losing_total: usize,
    /// Single-homed attachment bridges. \[message, details]
    pub attachment_total: usize,
    /// Fabric bridges that cost no required pair. \[message]
    pub harmless_total: usize,
    /// Labels of the first [`BRIDGE_SAMPLE`] fabric bridges, bridge order. \[details]
    pub fabric_sample: Vec<String>,
    /// Their `lost_required_pairs`. \[details]
    pub fabric_sample_lost_pairs: Vec<u64>,
    /// Labels of the first [`BRIDGE_SAMPLE`] attachment bridges, bridge order. \[details]
    pub attachment_sample: Vec<String>,
    /// Physical segments carrying several routes: the count of cables carrying at least two
    /// routes. \[message, details]
    pub shared_risk_segments: usize,
    /// Bridges a plane contract calls degraded. \[message, details]
    pub degraded_total: usize,
    /// Labels of the first [`BRIDGE_SAMPLE`] of them, bridge order. \[details]
    pub degraded_sample: Vec<String>,
    /// Their `pairs_affected`. \[details]
    pub degraded_sample_pairs: Vec<u64>,
    /// The contracts of the degraded bridges, ascending, no duplicates. \[message]
    pub degraded_contracts: Vec<String>,
    /// The largest `pairs_affected` of all degraded bridges, 0 when none. \[message]
    pub degraded_max_pairs: u64,
    /// Losing bridges a contract records. \[details]
    pub critical_judged: usize,
    /// Losing bridges no contract records, when contracts exist. \[details]
    pub unjudged: usize,
    /// Present iff `losing_total > 0`. \[message, details, recommendation]
    pub power: Option<PowerSection>,
}

// ============================================================================
// graph.uniform_degree
// ============================================================================

/// The facts behind `graph.uniform_degree`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DegreeSummary {
    /// A port has no persisted tier identity: error row. \[message, details]
    TierIdentityUnavailable { reason: String },
    /// The tiers whose cabled ports have more than one degree, in tier ordinal order. Empty is a
    /// pass.
    Tiers { non_uniform: Vec<TierDegrees> },
}

/// The degree distribution of one non-uniform tier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TierDegrees {
    /// \[message, details]
    pub tier: String,
    /// \[details]
    pub ordinal: u32,
    /// Cabled switch ports of the tier. \[message, details]
    pub cabled_ports: usize,
    /// One entry per distinct adjacency degree, ascending degree. \[message, details]
    pub distribution: Vec<DegreeCount>,
}

/// Cabled ports of one adjacency degree within a tier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DegreeCount {
    /// \[message, details]
    pub degree: usize,
    /// \[message, details]
    pub count: usize,
    /// The first [`DEGREE_SAMPLE_PORTS`] such ports in graph vertex order. \[message, details]
    pub sample_ports: Vec<String>,
}

// ============================================================================
// verify.CableLengthFeasibility
// ============================================================================

/// The facts behind `verify.CableLengthFeasibility`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CableReachSummary {
    /// More physical cables than the diagnostic budget: the budget warning.
    OverBudget {
        /// \[details]
        connector_end_count: usize,
        /// `ceil(connectors / 2)` plus the cable assemblies with no member. \[message, details]
        estimated_cables: usize,
        /// The budget. \[message, details]
        budget: usize,
    },
    /// The reach index, the cable list or a stock length could not be built.
    CouldNot {
        /// The error text, unbounded (the row bounds it). \[message]
        error: String,
        /// `ceil(connectors / 2)` plus the cable assemblies with no member. \[details]
        unassessed_cable_count: usize,
    },
    /// The cables were assessed.
    Assessed(CableReachFacts),
}

/// The tally of an assessed design.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CableReachFacts {
    /// Two-ended cables plus strand assemblies. \[details]
    pub physical_cable_count: usize,
    /// Strand assemblies. \[details]
    pub assembly_cable_count: usize,
    /// \[message, details]
    pub assessed: u64,
    /// \[message, details]
    pub under_reach: u64,
    /// \[message, details]
    pub unassessed: u64,
    /// \[details]
    pub exact_position_assessed: u64,
    /// \[details]
    pub rack_envelope_under_reach: u64,
    /// \[message, details]
    pub rack_envelope_bounded: u64,
    /// \[details]
    pub unknown_stock: u64,
    /// \[details]
    pub unknown_geometry: u64,
    /// \[message, details]
    pub contradicted_geometry: u64,
    /// The sentence for the first cable with contradictory geometry, in the order of
    /// `two_ended_cables` and then the strand assemblies in fabric order. \[message]
    pub first_contradicted: Option<String>,
    /// The sentence for the first under-reach cable, same order. \[message]
    pub first_under_reach: Option<String>,
    /// The sentence for the first unassessed cable, same order. \[message]
    pub first_unassessed: Option<String>,
    /// Some cable end has a location. \[selects the message]
    pub any_located: bool,
    /// The design has no rack. \[selects the message]
    pub no_racks: bool,
    /// The design has logical connections. \[selects the message]
    pub has_connections: bool,
    /// The mate key of the single affected cable, present when exactly one cable is affected
    /// and it is two-ended. The row's native location.
    pub single_mate_key: Option<String>,
}

// ============================================================================
// verify.RackPlacementCoverage
// ============================================================================

/// The facts behind `verify.RackPlacementCoverage`. The row exists only when some top-level
/// device is placed and some is not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacementCoverageSummary {
    /// Top-level devices that are placed. 0 means no row. \[message, details]
    pub placed: usize,
    /// Top-level devices that are not placed. 0 means no row. \[message, details]
    pub unplaced_total: usize,
    /// The first [`PLACEMENT_DETAIL_SAMPLE`] unplaced devices in hierarchy order. The message
    /// lists the first [`PLACEMENT_MESSAGE_SAMPLE`]. \[message, details]
    pub unplaced_sample: Vec<UnplacedDevice>,
}

/// A top-level device with no rack placement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnplacedDevice {
    /// The device path. \[message, details]
    pub path: String,
    /// The path of its nearest rack ancestor. \[message, details]
    pub rack: Option<String>,
}

// ============================================================================
// The seven design rows of a design that is not expanded (step 7m)
// ============================================================================

/// The cable the composed cable reach names first: its label, the id of its first end and the
/// stock length of its type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirstCable {
    /// The cable's id (its authored id, else its mate key); the row words it `cable '{id}'`.
    pub label: String,
    /// The cable's mate key: the native location when it is the only cable affected.
    pub mate_key: String,
    /// The id of the cable's first end, in the order of the type's ends.
    pub first_end_id: String,
    /// The stock length of the cable's type in nanometres, when it has one.
    pub stock_nm: Option<i64>,
    /// `Some(why)` when the first cable is a strand assembly: `label` is then the assembly's id,
    /// the row words it `cable assembly '{id}'` with no mate key, and `why` is the reason it has
    /// no location (`terminal t0 could not be located`, `no mated strand pair is located`).
    pub assembly_reason: Option<String>,
}

/// What `verify.CableLengthFeasibility` needs of a design that is not expanded: counts and the
/// first cable. `fabric-verify` cannot name the engine's build, so plain data crosses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComposedCableReach {
    /// Connector ends of the design.
    pub connector_ends: u64,
    /// Cable assemblies with no member, each a physical cable of its own.
    pub strand_assemblies: u64,
    /// Physical cables: two-ended cables plus strand assemblies. Not read when over the budget.
    pub cables: u64,
    /// Cables whose type has no stock length.
    pub unknown_stock: u64,
    /// Racks of the design.
    pub racks: u64,
    /// The design has logical connections.
    pub has_connections: bool,
    /// The first cable by mate key, when there are cables.
    pub first: Option<FirstCable>,
    /// What the located racks of the design say about the cables (RT-ARCH-1021), when some rack is
    /// both placed and enveloped. `None`: no end of any cable is located.
    pub located: Option<LocatedReach>,
    /// The complete assessment when authored connector coordinates are retained.
    pub positioned: Option<Box<CableReachSummary>>,
}

/// The cable the located-rack form of the reach row names first, with what it was assessed as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReachExample {
    /// The cable's id (its path); the row words it `cable '{id}'`.
    pub label: String,
    /// The stock length of the cable in nanometres, when it has one.
    pub stock_nm: Option<i64>,
    /// The least reach the located ends allow in nanometres, when both ends are located.
    pub minimum_reach_nm: Option<u64>,
    /// Why an end is not located (the first one, in the order of the cable's ends), when one is not.
    pub why: Option<String>,
}

/// The cables of a design with located racks, by what is known of each: every cable is unassessed
/// (no end is an exact point), and the counts say why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocatedReach {
    /// Some end of some cable lies in a placed and enveloped rack.
    pub any_located: bool,
    /// Cables with a stock whose two ends are located and whose minimum reach does not exceed it.
    pub bounded: u64,
    /// Cables whose stock is shorter than their minimum reach (a hard failure of the build, so
    /// zero in a design that built).
    pub under_reach: u64,
    /// Cables with no stock.
    pub unknown_stock: u64,
    /// Cables with an end that is not located.
    pub unknown_geometry: u64,
    /// The first cable by mate key.
    pub first: Option<ReachExample>,
}

/// The facts of the seven design rows, in the order production gives them: full mesh, fabric
/// only, partitions, bridges, degree, cable reach, placement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesignSummaries {
    pub full_mesh: ReachabilitySummary,
    pub fabric_only: ReachabilitySummary,
    pub partitions: PartitionSummary,
    pub bridges: BridgeSummary,
    pub degree: DegreeSummary,
    pub cable_reach: ComposedCableReach,
    pub placement: PlacementCoverageSummary,
}
