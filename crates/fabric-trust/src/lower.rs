use std::collections::{BTreeMap, HashSet};

use fabric_graph::{
    EdgeId, EdgeRef, FabricGraph, HierarchyKind, HierarchyNodeId, NodeType, StrandStatus, VertexRef,
};
use fabric_model::internal_graph::{
    ComponentEdge, InternalGraph, LoweredKind, ENDPOINT_TERMINAL_KIND, NET_KIND, TERMINAL_KIND,
};
use fabric_model::schema::NodeKind;
use fabric_model::{ConnectionDef, FabricDef, PortDef, SwitchDef};
use rustc_hash::FxHashMap;

use crate::{TrustError, TrustHash};

/// Semantic contract for the lower pass: the multiset of non-crossbar endpoint
/// pairs that the graph must preserve from the `FabricDef`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LowerContract {
    design_edges: BTreeMap<(String, String), usize>,
    crossbar_edges: usize,
}

impl LowerContract {
    pub fn design_edges(&self) -> &BTreeMap<(String, String), usize> {
        &self.design_edges
    }

    pub fn crossbar_edges(&self) -> usize {
        self.crossbar_edges
    }
}

/// Structured lower-pass unmet obligations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unmet {
    HierarchyMismatch {
        reason: String,
    },
    ReachabilityDomainMismatch {
        reason: String,
    },
    LogicalLinkMismatch {
        identity: String,
        reason: String,
    },
    MissingForwardingNode {
        owner: String,
    },
    DuplicateForwardingNode {
        owner: String,
    },
    PhantomForwardingNode {
        path: String,
    },
    MissingForwardingEdge {
        owner: String,
        port: String,
    },
    UnexpectedForwardingEdge {
        owner: String,
        endpoint: String,
    },
    PortBankCardinalityMismatch {
        owner: String,
        bank: &'static str,
        declared: usize,
        explicit: usize,
    },
    MissingPort {
        path: String,
    },
    PhantomPort {
        path: String,
        actual_type: NodeType,
    },
    DuplicateSourcePort {
        path: String,
    },
    PortTypeMismatch {
        path: String,
        expected: NodeType,
        actual: NodeType,
    },
    PortOwnerMismatch {
        path: String,
        expected: String,
        actual: String,
    },
    PortKindMismatch {
        path: String,
        expected: &'static str,
        actual: String,
    },
    AmbiguousSourceConnections {
        endpoint_pair: (String, String),
        connections: usize,
    },
    InvalidSourcePhysicalEvidence {
        endpoint_pair: (String, String),
        reason: String,
    },
    PhysicalEdgeFactMismatch {
        endpoint_pair: (String, String),
        cable_identity: String,
        strand_index: u16,
        field: &'static str,
        expected: String,
        actual: String,
    },
    MissingEdge {
        endpoint_pair: (String, String),
        expected: usize,
        actual: usize,
    },
    PhantomEdge {
        endpoint_pair: (String, String),
        expected: usize,
        actual: usize,
    },
    EdgeTotalMismatch {
        expected_design_edges: usize,
        actual_design_edges: usize,
    },
    UnaccountedEdges {
        design_edges: usize,
        crossbar_edges: usize,
        internal_edges: usize,
        graph_edges: usize,
    },
}

impl std::fmt::Display for Unmet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::HierarchyMismatch { reason } => write!(f, "hierarchy mismatch: {reason}"),
            Self::ReachabilityDomainMismatch { reason } => write!(f, "reachability domain mismatch: {reason}"),
            Self::LogicalLinkMismatch { identity, reason } => write!(f,"logical link {identity}: {reason}"),
            Self::MissingForwardingNode { owner } => write!(f, "missing forwarding node for '{owner}'"),
            Self::DuplicateForwardingNode { owner } => write!(f, "duplicate forwarding nodes for '{owner}'"),
            Self::PhantomForwardingNode { path } => write!(f, "unexpected forwarding node '{path}'"),
            Self::MissingForwardingEdge { owner, port } => write!(f, "missing forwarding edge from '{owner}' to port '{port}'"),
            Self::UnexpectedForwardingEdge { owner, endpoint } => write!(f, "unexpected or duplicate forwarding edge from '{owner}' to '{endpoint}'"),
            Self::PortBankCardinalityMismatch {
                owner,
                bank,
                declared,
                explicit,
            } => write!(
                f,
                "lower port bank '{owner}' ({bank}) declares {declared} ports but supplies {explicit} explicit PortDefs"
            ),
            Self::MissingPort { path } => {
                write!(f, "lower graph is missing explicit source port '{path}'")
            }
            Self::PhantomPort { path, actual_type } => write!(
                f,
                "lower graph contains phantom endpoint port '{path}' with type {actual_type:?}"
            ),
            Self::DuplicateSourcePort { path } => {
                write!(f, "source port identity '{path}' is declared more than once")
            }
            Self::PortTypeMismatch {
                path,
                expected,
                actual,
            } => write!(
                f,
                "lower port '{path}' type mismatch: expected {expected:?}, got {actual:?}"
            ),
            Self::PortOwnerMismatch {
                path,
                expected,
                actual,
            } => write!(
                f,
                "lower port '{path}' owner mismatch: expected '{expected}', got '{actual}'"
            ),
            Self::PortKindMismatch {
                path,
                expected,
                actual,
            } => write!(
                f,
                "lower terminal '{path}' kind mismatch: expected {expected}, got {actual}"
            ),
            Self::AmbiguousSourceConnections {
                endpoint_pair,
                connections,
            } => write!(
                f,
                "lower source has {connections} physical connections for endpoint pair {endpoint_pair:?}, which GraphIR strand identity cannot distinguish"
            ),
            Self::InvalidSourcePhysicalEvidence {
                endpoint_pair,
                reason,
            } => write!(
                f,
                "lower source physical evidence for {endpoint_pair:?} is invalid: {reason}"
            ),
            Self::PhysicalEdgeFactMismatch {
                endpoint_pair,
                cable_identity,
                strand_index,
                field,
                expected,
                actual,
            } => write!(
                f,
                "lower physical edge {endpoint_pair:?} cable '{cable_identity}' strand {strand_index} changes {field}: expected {expected}, got {actual}"
            ),
            Self::MissingEdge {
                endpoint_pair,
                expected,
                actual,
            } => write!(
                f,
                "missing lower edge {:?}: expected {expected}, got {actual}",
                endpoint_pair
            ),
            Self::PhantomEdge {
                endpoint_pair,
                expected,
                actual,
            } => write!(
                f,
                "phantom lower edge {:?}: expected {expected}, got {actual}",
                endpoint_pair
            ),
            Self::EdgeTotalMismatch {
                expected_design_edges,
                actual_design_edges,
            } => write!(
                f,
                "lower design-edge total mismatch: expected {expected_design_edges}, got {actual_design_edges}"
            ),
            Self::UnaccountedEdges {
                design_edges,
                crossbar_edges,
                internal_edges,
                graph_edges,
            } => write!(
                f,
                "lower edge accounting mismatch: design {design_edges} + crossbar {crossbar_edges} + internal {internal_edges} != graph {graph_edges}"
            ),
        }
    }
}

/// Lower validator failures.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum LowerValidationError {
    #[error("GraphIR artifact could not be hashed for its lower receipt: {0}")]
    ArtifactDigest(String),
    #[error("graph edge {edge_index} endpoint data is missing or corrupt")]
    CorruptGraphEdge { edge_index: u32 },
    #[error("lowering {context} cardinality exceeds usize")]
    CardinalityOverflow { context: &'static str },
    #[error("GraphIR lacks required lower-validation evidence for {context}: {reason}")]
    GraphEvidence {
        context: &'static str,
        reason: String,
    },
    #[error("lowering does not realize FabricDef contract: {0:?}")]
    Unmet(Vec<Unmet>),
    #[error(transparent)]
    Trust(#[from] TrustError),
}

/// Build the lower-pass semantic contract observed in a `FabricGraph`.
pub fn graph_lower_contract(graph: &FabricGraph) -> Result<LowerContract, LowerValidationError> {
    let mut observed = BTreeMap::new();
    let mut crossbar_edges = 0usize;

    for edge in graph.edges() {
        let (a, b) = edge
            .endpoints()
            .ok_or(LowerValidationError::CorruptGraphEdge {
                edge_index: edge.index(),
            })?;
        let a_path = a.path().to_string();
        let b_path = b.path().to_string();
        if is_crossbar(a.node_type()) || is_crossbar(b.node_type()) {
            crossbar_edges =
                crossbar_edges
                    .checked_add(1)
                    .ok_or(LowerValidationError::CardinalityOverflow {
                        context: "crossbar-edge",
                    })?;
            continue;
        }
        let count = observed.entry(pair_key(&a_path, &b_path)).or_insert(0usize);
        *count = count
            .checked_add(1)
            .ok_or(LowerValidationError::CardinalityOverflow {
                context: "observed endpoint-pair",
            })?;
    }

    Ok(LowerContract {
        design_edges: observed,
        crossbar_edges,
    })
}

#[derive(Debug, Default)]
struct EdgePairState {
    expected: usize,
    observed: usize,
    connection_index: Option<usize>,
    source_connections: usize,
    physical_evidence_valid: bool,
}

#[derive(Debug)]
struct ExpectedPort<'a> {
    path: &'a str,
    owner: &'a str,
    node_type: NodeType,
    /// The registry name of a custom vertex kind (an internal-topology terminal or net hub).
    kind_name: Option<&'static str>,
}

const SEGMENT_SET_DOMAIN: &str = "computwin.graph.failure-domain.segment-set.v1";

fn segment_set_identity(domain: &str, segments: &[&str]) -> String {
    let mut identity = format!("{domain}|{}", segments.len());
    for segment in segments {
        use std::fmt::Write as _;
        write!(identity, "|{}:{segment}", segment.len())
            .expect("writing to an in-memory String cannot fail");
    }
    identity
}

fn segment_set_failure_domain_identity(segments: &[&str]) -> String {
    segment_set_identity(SEGMENT_SET_DOMAIN, segments)
}

#[derive(Debug)]
struct PreparedMultisegmentProof<'a> {
    canonical_identity: String,
    expected_segments: HashSet<&'a str>,
}

impl PreparedMultisegmentProof<'_> {
    fn segment_membership_matches(&self, actual: &[String]) -> bool {
        // Preparation rejects duplicate source names, and graph-open
        // validation makes registry names globally unique. Equal cardinality
        // plus exact membership therefore proves set equality without sorting
        // or allocation per observed strand.
        actual.len() == self.expected_segments.len()
            && actual
                .iter()
                .all(|candidate| self.expected_segments.contains(candidate.as_str()))
    }
}

/// A formatting sink that checks one exact canonical identity without first
/// materializing it as a `String`.
struct ExactIdentityMatcher<'a> {
    actual: &'a str,
    matched: usize,
    exact: bool,
}

impl<'a> ExactIdentityMatcher<'a> {
    fn new(actual: &'a str) -> Self {
        Self {
            actual,
            matched: 0,
            exact: true,
        }
    }

    fn finish(self) -> bool {
        self.exact && self.matched == self.actual.len()
    }
}

impl std::fmt::Write for ExactIdentityMatcher<'_> {
    fn write_str(&mut self, expected: &str) -> std::fmt::Result {
        if !self.exact {
            return Ok(());
        }
        let Some(end) = self.matched.checked_add(expected.len()) else {
            self.exact = false;
            return Ok(());
        };
        if self.actual.get(self.matched..end) == Some(expected) {
            self.matched = end;
        } else {
            self.exact = false;
        }
        Ok(())
    }
}

fn auto_cable_identity_matches(connection: &ConnectionDef, actual: &str) -> bool {
    let prefix = fabric_model::types::AUTO_CABLE_IDENTITY;
    let (left, right) = if connection.src_path <= connection.dst_path {
        (connection.src_path.as_str(), connection.dst_path.as_str())
    } else {
        (connection.dst_path.as_str(), connection.src_path.as_str())
    };
    let mate_key = connection.mate_key.as_deref().unwrap_or("");
    let mut matcher = ExactIdentityMatcher::new(actual);
    use std::fmt::Write as _;
    write!(
        matcher,
        "{prefix}|{}:{left}|{}:{right}|{}:{mate_key}",
        left.len(),
        right.len(),
        mate_key.len()
    )
    .expect("matching an in-memory identity cannot fail");
    matcher.finish()
}

fn canonical_identity_matches(
    connection: &ConnectionDef,
    proof: Option<&PreparedMultisegmentProof<'_>>,
    actual: &str,
) -> bool {
    match connection.segment_cable_ids.as_slice() {
        [] => connection.cable_name.as_deref().map_or_else(
            || auto_cable_identity_matches(connection, actual),
            |name| actual == name,
        ),
        [segment] => actual == segment,
        _ => {
            actual
                == proof
                    .expect("valid multisegment evidence retains one sparse proof")
                    .canonical_identity
                    .as_str()
        }
    }
}

/// Validate every source segment but retain owned proof state only for true
/// multisegment routes. Common direct and single-segment rows return `None` and
/// use borrowed structural identity matching during edge traversal.
fn prepare_multisegment_proof(
    connection: &ConnectionDef,
) -> Result<Option<PreparedMultisegmentProof<'_>>, String> {
    match connection.segment_cable_ids.as_slice() {
        [] => return Ok(None),
        [segment] => {
            if segment.is_empty() || segment.contains(['\n', '\r']) {
                return Err(
                    "physical cable segment identity must be non-empty and single-line".into(),
                );
            }
            return Ok(None);
        }
        _ => {}
    }

    let segments = connection.segment_cable_ids.as_slice();
    let mut expected_segments = HashSet::with_capacity(segments.len());
    for segment in segments {
        if segment.is_empty() || segment.contains(['\n', '\r']) {
            return Err("physical cable segment identity must be non-empty and single-line".into());
        }
        if !expected_segments.insert(segment.as_str()) {
            return Err(format!(
                "connection declares duplicate physical cable segment '{segment}'"
            ));
        }
    }

    let mut sorted = segments.iter().map(String::as_str).collect::<Vec<_>>();
    sorted.sort_unstable();
    Ok(Some(PreparedMultisegmentProof {
        canonical_identity: segment_set_failure_domain_identity(&sorted),
        expected_segments,
    }))
}

fn segment_membership_matches(
    connection: &ConnectionDef,
    proof: Option<&PreparedMultisegmentProof<'_>>,
    actual: &[String],
) -> bool {
    match connection.segment_cable_ids.as_slice() {
        [] => actual.len() == 1 && canonical_identity_matches(connection, None, actual[0].as_str()),
        [segment] => actual.len() == 1 && actual[0].as_str() == segment,
        _ => proof
            .expect("valid multisegment evidence retains one sparse proof")
            .segment_membership_matches(actual),
    }
}

fn canonical_identity_diagnostic(
    connection: &ConnectionDef,
    proof: Option<&PreparedMultisegmentProof<'_>>,
) -> String {
    match connection.segment_cable_ids.as_slice() {
        [] => connection.canonical_cable_identity(),
        [segment] => segment.clone(),
        _ => proof
            .expect("valid multisegment evidence retains one sparse proof")
            .canonical_identity
            .clone(),
    }
}

fn segment_membership_diagnostic(
    connection: &ConnectionDef,
    proof: Option<&PreparedMultisegmentProof<'_>>,
) -> String {
    if connection.segment_cable_ids.is_empty() {
        return format!("{:?}", [canonical_identity_diagnostic(connection, proof)]);
    }
    let mut sorted = connection
        .segment_cable_ids
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>();
    sorted.sort_unstable();
    format!("{sorted:?}")
}

fn observed_segment_membership_diagnostic(actual: &[String]) -> String {
    let mut sorted = actual.iter().map(String::as_str).collect::<Vec<_>>();
    sorted.sort_unstable();
    format!("{sorted:?}")
}

fn validate_port_bijection<'a>(
    fabric: &'a FabricDef,
    internal: &'a InternalGraph,
    graph: &FabricGraph,
) -> Result<Vec<Unmet>, LowerValidationError> {
    let projection =
        fabric
            .nvlink_projection()
            .map_err(|reason| LowerValidationError::GraphEvidence {
                context: "NVLink endpoint ownership",
                reason,
            })?;
    let mut expected = FxHashMap::<u32, ExpectedPort<'_>>::default();
    let mut unmet = Vec::new();

    for group in &fabric.groups {
        for switch in &group.switches {
            register_switch_ports(
                fabric,
                switch,
                &projection,
                graph,
                &mut expected,
                &mut unmet,
            )?;
        }
        for compute in &group.computes {
            register_compute_ports(compute, &projection, graph, &mut expected, &mut unmet)?;
        }
    }
    for switch in &fabric.switches {
        register_switch_ports(
            fabric,
            switch,
            &projection,
            graph,
            &mut expected,
            &mut unmet,
        )?;
    }
    for compute in &fabric.computes {
        register_compute_ports(compute, &projection, graph, &mut expected, &mut unmet)?;
    }
    // The terminals and net hubs of the internal topology (RT-ARCH-799).
    for vertex in &internal.vertices {
        let Some(index) = exact_graph_vertex_index(graph, &vertex.path) else {
            unmet.push(Unmet::MissingPort {
                path: vertex.path.clone(),
            });
            continue;
        };
        if expected
            .insert(
                index,
                ExpectedPort {
                    path: &vertex.path,
                    owner: &vertex.parent_path,
                    node_type: NodeType::Other,
                    kind_name: Some(if vertex.hub {
                        NET_KIND
                    } else if vertex.endpoint {
                        ENDPOINT_TERMINAL_KIND
                    } else {
                        TERMINAL_KIND
                    }),
                },
            )
            .is_some()
        {
            unmet.push(Unmet::DuplicateSourcePort {
                path: vertex.path.clone(),
            });
        }
    }

    for vertex in graph.vertices() {
        if is_crossbar(vertex.node_type()) {
            continue;
        }
        let Some(port) = expected.remove(&vertex.index()) else {
            unmet.push(Unmet::PhantomPort {
                path: vertex.path().to_string(),
                actual_type: vertex.node_type(),
            });
            continue;
        };

        if vertex.node_type() != port.node_type {
            unmet.push(Unmet::PortTypeMismatch {
                path: port.path.to_string(),
                expected: port.node_type,
                actual: vertex.node_type(),
            });
        }
        if let Some(kind_name) = port.kind_name {
            if vertex.kind_name() != kind_name
                || vertex.kind_flags().endpoint != (kind_name == ENDPOINT_TERMINAL_KIND)
                || vertex.kind_flags().forwarding_hub != (kind_name == NET_KIND)
            {
                unmet.push(Unmet::PortKindMismatch {
                    path: port.path.to_string(),
                    expected: kind_name,
                    actual: vertex.kind_name().to_string(),
                });
            }
        }
        let parent =
            vertex
                .parent_device()
                .map_err(|error| LowerValidationError::GraphEvidence {
                    context: "vertex parent device",
                    reason: error.to_string(),
                })?;
        let expected_parent = HierarchyNodeId::from_stable_name(port.owner);
        if parent.id() != expected_parent || parent.label() != port.owner {
            unmet.push(Unmet::PortOwnerMismatch {
                path: port.path.to_string(),
                expected: port.owner.to_string(),
                actual: parent.label().to_string(),
            });
        }
    }

    for port in expected.into_values() {
        unmet.push(Unmet::MissingPort {
            path: port.path.to_string(),
        });
    }
    Ok(unmet)
}

fn register_switch_ports<'a>(
    fabric: &'a FabricDef,
    switch: &'a SwitchDef,
    projection: &'a fabric_model::nvlink_projection::NvlinkProjection,
    graph: &FabricGraph,
    expected: &mut FxHashMap<u32, ExpectedPort<'a>>,
    unmet: &mut Vec<Unmet>,
) -> Result<(), LowerValidationError> {
    // `populated_ports` limits which ports the design currently connects; it
    // does not shrink the switch's declared endpoint bank. Expansion emits an
    // exact `PortDef` for every one of `num_ports`, including unpopulated spare
    // ports, and lower trust must preserve that complete bank.
    let declared = usize::try_from(switch.num_ports).map_err(|_| {
        LowerValidationError::CardinalityOverflow {
            context: "switch port bank",
        }
    })?;
    check_port_bank_cardinality(&switch.path, "switch", declared, switch.ports.len(), unmet);
    let tier = fabric
        .switch_tier_ordinal(&switch.tier)
        .map(|ordinal| fabric.switch_tiers[ordinal as usize].role);
    let node_type =
        expected_switch_node_type(tier, fabric.auxiliary_switch_kinds.get(&switch.path));
    for port in &switch.ports {
        let owner = projection.ports.get(&port.path);
        register_expected_port(
            graph,
            owner.map_or(switch.path.as_str(), |o| o.path.as_str()),
            port,
            owner.map_or(node_type, |o| {
                if o.kind == NodeKind::NvSwitch {
                    NodeType::NvSwitchPort
                } else {
                    NodeType::GenericPort
                }
            }),
            expected,
            unmet,
        );
    }
    Ok(())
}

fn register_compute_ports<'a>(
    compute: &'a fabric_model::ComputeDef,
    projection: &'a fabric_model::nvlink_projection::NvlinkProjection,
    graph: &FabricGraph,
    expected: &mut FxHashMap<u32, ExpectedPort<'a>>,
    unmet: &mut Vec<Unmet>,
) -> Result<(), LowerValidationError> {
    let declared_nics = usize::try_from(compute.num_nics).map_err(|_| {
        LowerValidationError::CardinalityOverflow {
            context: "compute NIC port bank",
        }
    })?;
    check_port_bank_cardinality(
        &compute.path,
        "compute_nic",
        declared_nics,
        compute.ports.len(),
        unmet,
    );
    let declared_nvlink = usize::try_from(compute.num_nvlink_ports).map_err(|_| {
        LowerValidationError::CardinalityOverflow {
            context: "compute NVLink port bank",
        }
    })?;
    check_port_bank_cardinality(
        &compute.path,
        "compute_nvlink",
        declared_nvlink,
        compute.nvlink_ports.len(),
        unmet,
    );
    for port in &compute.ports {
        register_expected_port(
            graph,
            &compute.path,
            port,
            NodeType::ComputeNic,
            expected,
            unmet,
        );
    }
    for port in &compute.nvlink_ports {
        register_expected_port(
            graph,
            projection
                .ports
                .get(&port.path)
                .map_or(compute.path.as_str(), |o| o.path.as_str()),
            port,
            NodeType::GenericPort,
            expected,
            unmet,
        );
    }
    Ok(())
}

fn check_port_bank_cardinality(
    owner: &str,
    bank: &'static str,
    declared: usize,
    explicit: usize,
    unmet: &mut Vec<Unmet>,
) {
    if declared != explicit {
        unmet.push(Unmet::PortBankCardinalityMismatch {
            owner: owner.to_string(),
            bank,
            declared,
            explicit,
        });
    }
}

fn register_expected_port<'a>(
    graph: &FabricGraph,
    owner: &'a str,
    port: &'a PortDef,
    node_type: NodeType,
    expected: &mut FxHashMap<u32, ExpectedPort<'a>>,
    unmet: &mut Vec<Unmet>,
) {
    let Some(index) = exact_graph_vertex_index(graph, &port.path) else {
        unmet.push(Unmet::MissingPort {
            path: port.path.clone(),
        });
        return;
    };
    if expected
        .insert(
            index,
            ExpectedPort {
                path: &port.path,
                owner,
                node_type,
                kind_name: None,
            },
        )
        .is_some()
    {
        unmet.push(Unmet::DuplicateSourcePort {
            path: port.path.clone(),
        });
    }
}

/// Expected port kind from the typed resolved tier role (RT-ARCH-056). The
/// tier's display name is matched exactly against the FabricDef tier table and
/// never parsed; a switch without typed tier identity is a generic port.
/// Port kind required by the lower contract for a declared switch role.
pub fn expected_switch_node_type(
    tier: Option<fabric_model::SwitchTierRole>,
    auxiliary_kind: Option<&NodeKind>,
) -> NodeType {
    match auxiliary_kind {
        Some(NodeKind::NvSwitch) => return NodeType::NvSwitchPort,
        Some(_) => return NodeType::GenericPort,
        None => {}
    }
    match tier {
        Some(fabric_model::SwitchTierRole::Leaf) => NodeType::LeafPort,
        Some(fabric_model::SwitchTierRole::Spine) => NodeType::SpinePort,
        Some(fabric_model::SwitchTierRole::Core) => NodeType::CorePort,
        Some(fabric_model::SwitchTierRole::Generic) | None => NodeType::GenericPort,
    }
}

/// Expected exact tier ordinal of each tiered Switch hierarchy node.
fn expected_switch_tier_ordinals(fabric: &FabricDef) -> BTreeMap<&str, u32> {
    fabric
        .switches
        .iter()
        .chain(fabric.groups.iter().flat_map(|group| group.switches.iter()))
        .filter(|switch| !fabric.auxiliary_switch_kinds.contains_key(&switch.path))
        .filter_map(|switch| {
            fabric
                .switch_tier_ordinal(&switch.tier)
                .map(|ordinal| (switch.path.as_str(), ordinal))
        })
        .collect()
}

/// Bind the persisted switch-tier table to the FabricDef table exactly.
fn validate_switch_tier_table(
    fabric: &FabricDef,
    graph: &FabricGraph,
    unmet: &mut Vec<Unmet>,
) -> Result<(), LowerValidationError> {
    // Raw compatibility graphs may omit tiers, but a lowering witness must
    // retain tier authority for every ordinary fabric switch (RT353).
    if fabric.switch_tiers.is_empty() {
        if let Some(switch) = fabric
            .switches
            .iter()
            .chain(fabric.groups.iter().flat_map(|group| group.switches.iter()))
            .find(|switch| !fabric.auxiliary_switch_kinds.contains_key(&switch.path))
        {
            unmet.push(Unmet::HierarchyMismatch {
                reason: format!(
                    "switch tier identity is missing for non-auxiliary switch '{}'",
                    switch.path
                ),
            });
        }
    }
    if let Err(reason) = fabric.validate_switch_tiers() {
        unmet.push(Unmet::HierarchyMismatch { reason });
    }
    if let Some(mismatch) = compare_switch_tier_table(&fabric.switch_tiers, graph)? {
        unmet.push(mismatch);
    }
    Ok(())
}

/// Compare the ordered tier names and roles retained by GraphIR to the source tier registry.
pub fn compare_switch_tier_table(
    tiers: &[fabric_model::SwitchTierDef],
    graph: &FabricGraph,
) -> Result<Option<Unmet>, LowerValidationError> {
    let actual = graph
        .switch_tiers()
        .map_err(|error| LowerValidationError::GraphEvidence {
            context: "switch tier identity",
            reason: error.to_string(),
        })?;
    let actual = actual
        .iter()
        .map(|tier| (tier.name.to_owned(), tier.role as u8))
        .collect::<Vec<_>>();
    let expected = tiers
        .iter()
        .map(|tier| {
            let role = match tier.role {
                fabric_model::SwitchTierRole::Leaf => fabric_graph::SwitchTierRole::Leaf,
                fabric_model::SwitchTierRole::Spine => fabric_graph::SwitchTierRole::Spine,
                fabric_model::SwitchTierRole::Core => fabric_graph::SwitchTierRole::Core,
                fabric_model::SwitchTierRole::Generic => fabric_graph::SwitchTierRole::Generic,
            };
            (tier.name.clone(), role as u8)
        })
        .collect::<Vec<_>>();
    Ok((actual != expected).then(|| Unmet::HierarchyMismatch {
        reason: format!("switch tier table: expected {expected:?}, found {actual:?}"),
    }))
}

/// Check the forwarding relation separately from physical strand evidence.
/// One typed, same-owner hub must reach every explicit port exactly once.
/// Only the hub index is retained globally; the port index is bounded by one
/// device's bank, rather than retaining a second graph-sized edge contract.
fn validate_forwarding(
    fabric: &FabricDef,
    graph: &FabricGraph,
) -> Result<Vec<Unmet>, LowerValidationError> {
    let projection =
        fabric
            .nvlink_projection()
            .map_err(|reason| LowerValidationError::GraphEvidence {
                context: "NVLink forwarding ownership",
                reason,
            })?;
    let mut comparison = ForwardingComparison::new(graph)?;
    for switch in fabric
        .switches
        .iter()
        .chain(fabric.groups.iter().flat_map(|g| &g.switches))
    {
        if switch.ports.len() >= 2
            && !projection.envelopes.contains(&switch.path)
            && !projection.composites.contains(&switch.path)
        {
            comparison.device(&switch.path, switch.ports.iter())?;
        }
    }
    for compute in fabric
        .computes
        .iter()
        .chain(fabric.groups.iter().flat_map(|g| &g.computes))
    {
        // Ordinary multi-NIC compute endpoints are not routers. The current
        // GraphIR policy bridges compute ports only when NVLink is present.
        if compute.num_nvlink_ports > 0
            && !projection.envelopes.contains(&compute.path)
            && compute
                .ports
                .len()
                .saturating_add(compute.nvlink_ports.len())
                >= 2
        {
            comparison.device(
                &compute.path,
                compute.ports.iter().chain(&compute.nvlink_ports),
            )?;
        }
    }
    for (owner, ports) in &projection.forwarding {
        if ports.len() >= 2 {
            comparison.device(owner, ports.iter())?;
        }
    }
    Ok(comparison.finish())
}

/// Check a graph's forwarding hubs against a stream of declared device port banks.
pub struct ForwardingComparison<'graph> {
    graph: &'graph FabricGraph,
    hubs: FxHashMap<HierarchyNodeId, VertexRef<'graph>>,
    unmet: Vec<Unmet>,
}

impl<'graph> ForwardingComparison<'graph> {
    pub fn new(graph: &'graph FabricGraph) -> Result<Self, LowerValidationError> {
        let mut hubs = FxHashMap::default();
        let mut unmet = Vec::new();
        for vertex in graph.vertices().filter(|v| is_crossbar(v.node_type())) {
            let parent =
                vertex
                    .parent_device()
                    .map_err(|error| LowerValidationError::GraphEvidence {
                        context: "forwarding node owner",
                        reason: error.to_string(),
                    })?;
            if hubs.insert(parent.id(), vertex).is_some() {
                unmet.push(Unmet::DuplicateForwardingNode {
                    owner: parent.label().to_string(),
                });
            }
        }
        Ok(Self { graph, hubs, unmet })
    }

    pub fn device<'port>(
        &mut self,
        owner: &str,
        ports: impl Iterator<Item = &'port PortDef>,
    ) -> Result<(), LowerValidationError> {
        validate_device_forwarding(owner, ports, self.graph, &mut self.hubs, &mut self.unmet)
    }

    pub fn finish(mut self) -> Vec<Unmet> {
        for hub in self.hubs.into_values() {
            self.unmet.push(Unmet::PhantomForwardingNode {
                path: hub.path().to_string(),
            });
        }
        self.unmet
    }
}

fn validate_device_forwarding<'source, 'graph>(
    owner: &str,
    ports: impl Iterator<Item = &'source PortDef>,
    graph: &'graph FabricGraph,
    hubs: &mut FxHashMap<HierarchyNodeId, VertexRef<'graph>>,
    unmet: &mut Vec<Unmet>,
) -> Result<(), LowerValidationError> {
    let Some(hub) = hubs.remove(&HierarchyNodeId::from_stable_name(owner)) else {
        unmet.push(Unmet::MissingForwardingNode {
            owner: owner.to_string(),
        });
        return Ok(());
    };
    let parent = hub
        .parent_device()
        .map_err(|error| LowerValidationError::GraphEvidence {
            context: "forwarding node owner",
            reason: error.to_string(),
        })?;
    // Stable IDs accelerate lookup, but do not replace exact source identity.
    if parent.label() != owner {
        unmet.push(Unmet::MissingForwardingNode {
            owner: owner.to_string(),
        });
        unmet.push(Unmet::PhantomForwardingNode {
            path: hub.path().to_string(),
        });
        return Ok(());
    }
    let mut expected = FxHashMap::default();
    for port in ports {
        if let Some(index) = exact_graph_vertex_index(graph, &port.path) {
            expected.insert(index, port.path.as_str());
        }
        // Missing/duplicate source ports are already rejected by the port
        // bijection check; they cannot be repaired by forwarding evidence.
    }
    for (neighbor, edge_index) in graph.neighbors_with_edges(hub.index()) {
        let relation_valid = graph.edge(edge_index).is_some_and(|e| {
            e.relation() == fabric_graph::EdgeRelation::InternalForwarding { owner: parent.id() }
        });
        if !relation_valid || expected.remove(&neighbor).is_none() {
            let endpoint = graph
                .vertex(neighbor)
                .expect("validated adjacency endpoint");
            unmet.push(Unmet::UnexpectedForwardingEdge {
                owner: owner.to_string(),
                endpoint: endpoint.path().to_string(),
            });
        }
    }
    for port in expected.into_values() {
        unmet.push(Unmet::MissingForwardingEdge {
            owner: owner.to_string(),
            port: port.to_string(),
        });
    }
    Ok(())
}

/// Match each source strand to its stable graph edge, retaining one bit per graph edge.
pub struct PhysicalStrandComparison<'graph> {
    graph: &'graph FabricGraph,
    matched: Vec<u64>,
}

impl<'graph> PhysicalStrandComparison<'graph> {
    pub fn new(graph: &'graph FabricGraph) -> Result<Self, LowerValidationError> {
        let count = usize::try_from(graph.num_edges()).map_err(|_| {
            LowerValidationError::CardinalityOverflow {
                context: "graph-edge",
            }
        })?;
        Ok(Self {
            graph,
            matched: vec![0; count.div_ceil(64)],
        })
    }

    pub fn connection(&mut self, connection: &ConnectionDef) -> anyhow::Result<()> {
        let proof = prepare_multisegment_proof(connection).map_err(anyhow::Error::msg)?;
        let a = &connection.src_path;
        let b = &connection.dst_path;
        let vertices = (
            fabric_graph::VertexId::from_path(a),
            fabric_graph::VertexId::from_path(b),
        );
        for strand in 0..connection.positions {
            let id = EdgeId::from_vertices(vertices.0, vertices.1, strand);
            let edge = self.graph.edge_by_id(id).ok_or_else(|| {
                anyhow::anyhow!(
                    "lowering: missing physical strand {strand} between '{a}' and '{b}'"
                )
            })?;
            let (from, to) = edge
                .endpoints()
                .ok_or(LowerValidationError::CorruptGraphEdge {
                    edge_index: edge.index(),
                })?;
            anyhow::ensure!(
                (from.path() == a && to.path() == b || from.path() == b && to.path() == a)
                && edge.attrs_ref().is_some_and(|attrs| attrs.strand_index == strand),
                "lowering: strand {strand} between '{a}' and '{b}' has different ends, relation or ordinal"
            );
            let index = edge.index() as usize;
            let mask = 1u64 << (index % 64);
            anyhow::ensure!(
                self.matched[index / 64] & mask == 0,
                "lowering: duplicate declaration for strand {strand} between '{a}' and '{b}'"
            );
            let mut unmet = Vec::new();
            compare_physical_edge(connection, proof.as_ref(), edge, from, to, &mut unmet);
            if !unmet.is_empty() {
                return Err(LowerValidationError::Unmet(unmet).into());
            }
            self.matched[index / 64] |= mask;
        }
        Ok(())
    }

    pub fn finish(self) -> anyhow::Result<()> {
        for edge in self
            .graph
            .edges()
            .filter(|edge| edge.relation_kind() == fabric_graph::EdgeRelationKind::PhysicalCable)
        {
            let index = edge.index() as usize;
            anyhow::ensure!(
                self.matched[index / 64] & (1u64 << (index % 64)) != 0,
                "lowering: undeclared physical strand {}",
                edge.id()
            );
        }
        Ok(())
    }
}

fn compare_physical_edge(
    connection: &ConnectionDef,
    proof: Option<&PreparedMultisegmentProof<'_>>,
    edge: EdgeRef<'_>,
    a: VertexRef<'_>,
    b: VertexRef<'_>,
    unmet: &mut Vec<Unmet>,
) {
    let Some(attrs) = edge.attrs_ref() else {
        unmet.push(Unmet::PhysicalEdgeFactMismatch {
            endpoint_pair: pair_key(a.path(), b.path()),
            cable_identity: canonical_identity_diagnostic(connection, proof),
            strand_index: 0,
            field: "relation kind",
            expected: "physical_cable".into(),
            actual: format!("{:?}", edge.relation()),
        });
        return;
    };
    let strand_index = attrs.strand_index;
    let mut mismatch = |field: &'static str, expected: String, actual: String| {
        unmet.push(Unmet::PhysicalEdgeFactMismatch {
            endpoint_pair: pair_key(a.path(), b.path()),
            cable_identity: canonical_identity_diagnostic(connection, proof),
            strand_index,
            field,
            expected,
            actual,
        });
    };

    let segments_match = segment_membership_matches(connection, proof, attrs.segment_cable_names);
    let actual_identity = attrs.cable_name.unwrap_or("<missing>");
    let identity_is_structurally_checkable =
        connection.segment_cable_ids.len() <= 1 || segments_match;
    if identity_is_structurally_checkable
        && !canonical_identity_matches(connection, proof, actual_identity)
    {
        mismatch(
            "logical cable identity",
            format!("{:?}", canonical_identity_diagnostic(connection, proof)),
            format!("{actual_identity:?}"),
        );
    }
    let expected_medium = match connection.medium {
        fabric_model::CableMedium::Fiber => fabric_graph::physical::CableMedium::Fiber,
        fabric_model::CableMedium::Copper => fabric_graph::physical::CableMedium::Copper,
    };
    if attrs.medium != expected_medium {
        mismatch(
            "medium",
            format!("{expected_medium:?}"),
            format!("{:?}", attrs.medium),
        );
    }
    // RT-ARCH-794: an explicitly unknown length lowers to an unknown edge.
    let expected_length = connection.length_nm.map(fabric_model::Length::nm);
    if attrs.length_nm != expected_length {
        let text =
            |length: Option<u64>| length.map_or_else(|| "unknown".to_string(), |nm| nm.to_string());
        mismatch("length_nm", text(expected_length), text(attrs.length_nm));
    }
    if attrs.strand_index >= connection.positions {
        mismatch(
            "strand ordinal",
            format!("0..{}", connection.positions),
            attrs.strand_index.to_string(),
        );
    }
    let expected_edge_id = EdgeId::from_vertices(a.id(), b.id(), attrs.strand_index);
    if edge.id() != expected_edge_id {
        mismatch(
            "stable edge identity",
            expected_edge_id.to_string(),
            edge.id().to_string(),
        );
    }
    if !segments_match {
        mismatch(
            "public segment membership",
            segment_membership_diagnostic(connection, proof),
            observed_segment_membership_diagnostic(attrs.segment_cable_names),
        );
    }
    if attrs.status != StrandStatus::Active {
        mismatch(
            "strand status",
            format!("{:?}", StrandStatus::Active),
            format!("{:?}", attrs.status),
        );
    }
    if attrs.wavelength_nm.is_some() {
        mismatch(
            "wavelength_nm",
            "None".into(),
            format!("{:?}", attrs.wavelength_nm),
        );
    }
}

/// Registry kind and capabilities of an internal component in a lowered graph.
pub fn expected_component_kind(
    name: &str,
    forwarding_owner: bool,
) -> (HierarchyKind, fabric_graph::HierarchyKindFlags) {
    match HierarchyKind::from_name(name) {
        Some(kind) => (kind, kind.capabilities()),
        None => (
            HierarchyKind::Other,
            fabric_graph::HierarchyKindFlags {
                forwarding_owner,
                owns_ports: true,
            },
        ),
    }
}

// Independently specify the admitted model -> persisted kind relation. Do not
// import engine lowering: it is the producer whose result this boundary checks.
pub fn expected_hierarchy_kind(
    kind: &NodeKind,
    role: Option<&fabric_model::topology_scope::TopologyScopeRole>,
) -> Option<HierarchyKind> {
    use fabric_model::topology_scope::TopologyScopeRole;
    Some(match kind {
        NodeKind::TopologyScope => match role? {
            TopologyScopeRole::DragonflyGroup => HierarchyKind::DragonflyGroup,
            TopologyScopeRole::HypercubeNode => HierarchyKind::HypercubeNode,
            TopologyScopeRole::TorusNode => HierarchyKind::TorusNode,
            TopologyScopeRole::TorusGroup => HierarchyKind::TorusGroup,
        },
        NodeKind::Region => HierarchyKind::Region,
        NodeKind::Campus => HierarchyKind::Campus,
        NodeKind::Datacenter => HierarchyKind::Datacenter,
        NodeKind::Floor => HierarchyKind::Floor,
        NodeKind::Hall => HierarchyKind::Hall,
        NodeKind::Plane => HierarchyKind::Plane,
        NodeKind::Row => HierarchyKind::Row,
        NodeKind::Rack => HierarchyKind::Rack,
        NodeKind::Tray => HierarchyKind::Tray,
        NodeKind::Switch => HierarchyKind::Switch,
        NodeKind::Compute => HierarchyKind::Compute,
        NodeKind::PatchPanel => HierarchyKind::PatchPanel,
        NodeKind::PanelFrame => HierarchyKind::PanelFrame,
        NodeKind::Nic => HierarchyKind::Nic,
        NodeKind::Transceiver => HierarchyKind::Transceiver,
        NodeKind::Connector => HierarchyKind::Connector,
        NodeKind::Gpu => HierarchyKind::Gpu,
        NodeKind::NvSwitch => HierarchyKind::NvSwitch,
        NodeKind::RackEquipment => HierarchyKind::RackEquipment,
    })
}

/// Validate that `graph` faithfully realizes `fabric`.
pub fn validate_lower(
    fabric: &FabricDef,
    graph: &FabricGraph,
) -> Result<Vec<Unmet>, LowerValidationError> {
    crate::count_lower_validation();
    let internal =
        fabric
            .internal_graph()
            .map_err(|reason| LowerValidationError::GraphEvidence {
                context: "internal topology rows",
                reason,
            })?;
    // RT-ARCH-846: the five groups of obligations read the same fabric and graph and each
    // reports into its own list; the lists are joined, and a hard error is taken, in the order
    // the groups used to run one after another. The two that read the NVLink projection use
    // the caller's thread-local `TopologyScope` and stay on the calling thread.
    let mut bijection = Vec::new();
    let mut hierarchy = Vec::new();
    let mut domains = Vec::new();
    let mut forwarding = Vec::new();
    let mut edges = Vec::new();
    {
        let internal = &internal;
        let mut groups = fabric_model::serial_order::Ordered::<LowerValidationError>::new();
        groups.push_local(|| {
            bijection = validate_port_bijection(fabric, internal, graph)?;
            Ok(())
        });
        groups.push(|| {
            validate_hierarchy(fabric, internal, graph, &mut hierarchy)?;
            Ok(())
        });
        groups.push(|| {
            domains = validate_reachability_domains(fabric, graph)?;
            Ok(())
        });
        groups.push_local(|| {
            forwarding = validate_forwarding(fabric, graph)?;
            Ok(())
        });
        groups.push(|| {
            edges = validate_edges(fabric, internal, graph)?;
            Ok(())
        });
        groups.run()?;
    }
    let mut unmet = bijection;
    unmet.extend(hierarchy);
    unmet.extend(domains);
    unmet.extend(forwarding);
    unmet.extend(edges);
    Ok(unmet)
}

fn validate_reachability_domains(
    fabric: &FabricDef,
    graph: &FabricGraph,
) -> Result<Vec<Unmet>, LowerValidationError> {
    let mut unmet = Vec::new();
    if !fabric.required_reachability_domains.is_empty() {
        if let Err(reason) = fabric.validate_required_reachability_domains() {
            unmet.push(Unmet::ReachabilityDomainMismatch { reason });
        } else {
            let mut comparison =
                fabric_graph::DomainMembershipComparison::new(graph).map_err(|error| {
                    LowerValidationError::GraphEvidence {
                        context: "explicit reachability domains",
                        reason: error.to_string(),
                    }
                })?;
            if !fabric
                .required_reachability_domains
                .values()
                .all(|members| comparison.match_domain(members))
                || !comparison.complete()
            {
                unmet.push(Unmet::ReachabilityDomainMismatch {
                    reason:
                        "persisted GraphIR domain membership differs from explicit source contract"
                            .into(),
                });
            }
        }
    }
    Ok(unmet)
}

fn validate_edges(
    fabric: &FabricDef,
    internal: &InternalGraph,
    graph: &FabricGraph,
) -> Result<Vec<Unmet>, LowerValidationError> {
    let mut unmet = Vec::new();
    let mut logical_expected: BTreeMap<_, _> = fabric
        .internal_topology
        .iter()
        .flat_map(|v| &v.logical_links)
        .map(|l| (l.id.as_cow(), l))
        .collect();

    // Resolve each exact FabricDef endpoint to the graph's authoritative row
    // once, then count both sides in one compact ordinal-pair index. The value
    // retains only the source connection ordinal needed to compare exact
    // physical facts. Only true multisegment rows retain one sparse exact set
    // and canonical identity string; common rows match borrowed source facts
    // structurally. Per-edge success allocates nothing. Other strings are
    // mismatch-only.
    // Stable IDs accelerate lookup, but exact persisted path equality is still
    // required so a hash collision cannot satisfy a lowering obligation.
    let graph_edges = usize::try_from(graph.num_edges()).map_err(|_| {
        LowerValidationError::CardinalityOverflow {
            context: "graph-edge",
        }
    })?;
    let mut counts: FxHashMap<(u32, u32), EdgePairState> = FxHashMap::default();
    counts.reserve(fabric.connections.len());
    let mut multisegment_proofs: FxHashMap<usize, PreparedMultisegmentProof<'_>> =
        FxHashMap::default();
    let mut unresolved_expected = BTreeMap::<(String, String), usize>::new();
    let mut expected_total = 0usize;
    for (connection_index, connection) in fabric.connections.iter().enumerate() {
        let physical_evidence_valid = match prepare_multisegment_proof(connection) {
            Ok(Some(proof)) => {
                multisegment_proofs.insert(connection_index, proof);
                true
            }
            Ok(None) => true,
            Err(reason) => {
                unmet.push(Unmet::InvalidSourcePhysicalEvidence {
                    endpoint_pair: pair_key(&connection.src_path, &connection.dst_path),
                    reason,
                });
                false
            }
        };
        let strands = connection.positions as usize;
        expected_total = expected_total.checked_add(strands).ok_or(
            LowerValidationError::CardinalityOverflow {
                context: "expected design-edge",
            },
        )?;
        let endpoints = [
            exact_graph_vertex_index(graph, &connection.src_path),
            exact_graph_vertex_index(graph, &connection.dst_path),
        ];
        if let [Some(a), Some(b)] = endpoints {
            let entry = counts.entry(index_pair(a, b)).or_default();
            entry.expected = entry.expected.checked_add(strands).ok_or(
                LowerValidationError::CardinalityOverflow {
                    context: "expected endpoint-pair",
                },
            )?;
            if strands != 0 {
                entry.source_connections = entry.source_connections.checked_add(1).ok_or(
                    LowerValidationError::CardinalityOverflow {
                        context: "source connection multiplicity",
                    },
                )?;
                if entry.connection_index.is_none() {
                    entry.connection_index = Some(connection_index);
                    entry.physical_evidence_valid = physical_evidence_valid;
                } else {
                    entry.physical_evidence_valid = false;
                }
            }
        } else {
            let entry = unresolved_expected
                .entry(pair_key(&connection.src_path, &connection.dst_path))
                .or_default();
            *entry =
                entry
                    .checked_add(strands)
                    .ok_or(LowerValidationError::CardinalityOverflow {
                        context: "unresolved expected endpoint-pair",
                    })?;
        }
    }

    for link in fabric
        .internal_topology
        .iter()
        .flat_map(|v| &v.logical_links)
    {
        expected_total =
            expected_total
                .checked_add(1)
                .ok_or(LowerValidationError::CardinalityOverflow {
                    context: "logical link",
                })?;
        if let (Some(a), Some(b)) = (
            exact_graph_vertex_index(graph, &link.from_port.as_cow()),
            exact_graph_vertex_index(graph, &link.to_port.as_cow()),
        ) {
            counts.entry(index_pair(a, b)).or_default().expected += 1;
        } else {
            *unresolved_expected
                .entry(pair_key(&link.from_port.as_cow(), &link.to_port.as_cow()))
                .or_default() += 1;
        }
    }

    for state in counts.values().filter(|state| state.source_connections > 1) {
        let connection = &fabric.connections[state
            .connection_index
            .expect("a nonzero source connection retains its source ordinal")];
        unmet.push(Unmet::AmbiguousSourceConnections {
            endpoint_pair: pair_key(&connection.src_path, &connection.dst_path),
            connections: state.source_connections,
        });
    }

    // The internal topology's links and net forwarding edges are matched exactly by
    // identity, owner and ends, and are not physical strands.
    let mut internal_links: FxHashMap<&str, &ComponentEdge> = internal
        .links
        .iter()
        .map(|link| (link.identity.as_str(), link))
        .collect();
    let mut internal_spokes: FxHashMap<(String, String), &ComponentEdge> = internal
        .spokes
        .iter()
        .map(|spoke| (pair_key(&spoke.a, &spoke.b), spoke))
        .collect();
    let mut internal_edges = 0usize;
    let mut observed_total = 0usize;
    let mut crossbar_edges = 0usize;
    for edge in graph.edges() {
        let (a, b) = edge
            .endpoints()
            .ok_or(LowerValidationError::CorruptGraphEdge {
                edge_index: edge.index(),
            })?;
        if is_crossbar(a.node_type()) || is_crossbar(b.node_type()) {
            crossbar_edges =
                crossbar_edges
                    .checked_add(1)
                    .ok_or(LowerValidationError::CardinalityOverflow {
                        context: "crossbar-edge",
                    })?;
            continue;
        }

        match edge.relation() {
            fabric_graph::EdgeRelation::InternalLink { owner, identity }
                if internal_links.contains_key(identity.as_str()) =>
            {
                let link = internal_links
                    .remove(identity.as_str())
                    .expect("membership was just checked");
                let same_ends = (link.a == a.path() && link.b == b.path())
                    || (link.b == a.path() && link.a == b.path());
                if !same_ends || owner != HierarchyNodeId::from_stable_name(&link.owner) {
                    unmet.push(Unmet::LogicalLinkMismatch {
                        identity,
                        reason: "changed owner or terminals of an internal link".into(),
                    });
                }
                internal_edges += 1;
                continue;
            }
            fabric_graph::EdgeRelation::InternalForwarding { owner } => {
                match internal_spokes.remove(&pair_key(a.path(), b.path())) {
                    Some(spoke) if owner == HierarchyNodeId::from_stable_name(&spoke.owner) => {}
                    _ => unmet.push(Unmet::UnexpectedForwardingEdge {
                        owner: owner.raw().to_string(),
                        endpoint: b.path().to_string(),
                    }),
                }
                internal_edges += 1;
                continue;
            }
            _ => {}
        }

        if let fabric_graph::EdgeRelation::InternalLink { owner, identity } = edge.relation() {
            match logical_expected.remove(identity.as_str()) {
                Some(link)
                    if owner == HierarchyNodeId::from_stable_name(link.owner_path)
                        && ((link.from_port == a.path() && link.to_port == b.path())
                            || (link.to_port == a.path() && link.from_port == b.path())) => {}
                _ => unmet.push(Unmet::LogicalLinkMismatch {
                    identity,
                    reason: "missing declaration or changed rack/terminal ownership".into(),
                }),
            }
        }

        observed_total =
            observed_total
                .checked_add(1)
                .ok_or(LowerValidationError::CardinalityOverflow {
                    context: "observed design-edge",
                })?;
        let entry = counts.entry(index_pair(a.index(), b.index())).or_default();
        entry.observed =
            entry
                .observed
                .checked_add(1)
                .ok_or(LowerValidationError::CardinalityOverflow {
                    context: "observed endpoint-pair",
                })?;

        if entry.source_connections == 1 && entry.physical_evidence_valid {
            let connection_index = entry
                .connection_index
                .expect("one source connection retains its exact source ordinal");
            let proof = multisegment_proofs.get(&connection_index);
            compare_physical_edge(
                &fabric.connections[connection_index],
                proof,
                edge,
                a,
                b,
                &mut unmet,
            );
        }
    }

    for identity in logical_expected.keys() {
        unmet.push(Unmet::LogicalLinkMismatch {
            identity: (*identity).to_string(),
            reason: "declared logical incidence missing from graph".into(),
        });
    }
    for identity in internal_links.keys() {
        unmet.push(Unmet::LogicalLinkMismatch {
            identity: (*identity).to_string(),
            reason: "declared internal link missing from graph".into(),
        });
    }
    for spoke in internal_spokes.into_values() {
        unmet.push(Unmet::MissingForwardingEdge {
            owner: spoke.owner.clone(),
            port: spoke.a.clone(),
        });
    }

    if expected_total != observed_total {
        unmet.push(Unmet::EdgeTotalMismatch {
            expected_design_edges: expected_total,
            actual_design_edges: observed_total,
        });
    }

    let accounted_edges = observed_total.checked_add(crossbar_edges).ok_or(
        LowerValidationError::CardinalityOverflow {
            context: "accounted graph-edge",
        },
    )?;
    let accounted_edges = accounted_edges.checked_add(internal_edges).ok_or(
        LowerValidationError::CardinalityOverflow {
            context: "accounted internal graph-edge",
        },
    )?;
    if accounted_edges != graph_edges {
        unmet.push(Unmet::UnaccountedEdges {
            design_edges: observed_total,
            crossbar_edges,
            internal_edges,
            graph_edges,
        });
    }

    let mut edge_unmet = BTreeMap::new();
    for (key, expected_count) in unresolved_expected {
        edge_unmet.insert(
            key.clone(),
            Unmet::MissingEdge {
                endpoint_pair: key,
                expected: expected_count,
                actual: 0,
            },
        );
    }
    for ((a_index, b_index), state) in counts {
        let expected_count = state.expected;
        let observed_count = state.observed;
        if expected_count != observed_count {
            let a = graph
                .vertex(a_index)
                .expect("lower edge index came from a validated graph endpoint");
            let b = graph
                .vertex(b_index)
                .expect("lower edge index came from a validated graph endpoint");
            let key = pair_key(a.path(), b.path());
            let item = if observed_count < expected_count {
                Unmet::MissingEdge {
                    endpoint_pair: key.clone(),
                    expected: expected_count,
                    actual: observed_count,
                }
            } else {
                Unmet::PhantomEdge {
                    endpoint_pair: key.clone(),
                    expected: expected_count,
                    actual: observed_count,
                }
            };
            edge_unmet.insert(key, item);
        }
    }
    unmet.extend(edge_unmet.into_values());

    Ok(unmet)
}

fn validate_hierarchy(
    fabric: &FabricDef,
    internal: &InternalGraph,
    graph: &FabricGraph,
    unmet: &mut Vec<Unmet>,
) -> Result<(), LowerValidationError> {
    validate_switch_tier_table(fabric, graph, unmet)?;
    let tier_ordinals = expected_switch_tier_ordinals(fabric);
    let mut expected = BTreeMap::new();
    for node in internal.lowered_hierarchy(&fabric.graph_hierarchy) {
        // The registry name and capabilities of the node's kind: a physical row's
        // built-in kind, or a component node named after its component kind.
        let (kind, kind_name, flags) = match &node.kind {
            LoweredKind::Physical(physical) => {
                let Some(kind) =
                    expected_hierarchy_kind(physical, fabric.topology_scopes.get(&node.path))
                else {
                    unmet.push(Unmet::HierarchyMismatch {
                        reason: format!(
                            "source hierarchy '{}' lacks a topology-scope role",
                            node.path
                        ),
                    });
                    continue;
                };
                (kind, kind.name(), kind.capabilities())
            }
            LoweredKind::Component {
                name,
                forwarding_owner,
            } => {
                let (kind, flags) = expected_component_kind(name, *forwarding_owner);
                (kind, *name, flags)
            }
        };
        let id = HierarchyNodeId::from_stable_name(&node.path);
        let relation = (
            kind,
            kind_name.to_string(),
            flags,
            node.parent_path
                .as_deref()
                .map(HierarchyNodeId::from_stable_name),
            node.logical_plane_ordinal,
            (node.kind == LoweredKind::Physical(NodeKind::Switch))
                .then(|| tier_ordinals.get(node.path.as_str()).copied())
                .flatten(),
            node.sibling_order,
            node.traversal_order,
        );
        if expected.insert(id, relation).is_some() {
            unmet.push(Unmet::HierarchyMismatch {
                reason: format!(
                    "duplicate or colliding source hierarchy ID {:016x}",
                    id.raw()
                ),
            });
        }
    }
    let actual = graph
        .hierarchy_nodes()
        .map_err(|error| LowerValidationError::GraphEvidence {
            context: "complete typed hierarchy",
            reason: error.to_string(),
        })?;
    for node in actual {
        let relation = (
            node.kind(),
            node.kind_name().to_string(),
            node.kind_flags(),
            node.parent().map(|p| p.id()),
            node.logical_plane_ordinal(),
            node.switch_tier_ordinal(),
            node.sibling_order(),
            node.traversal_order(),
        );
        match expected.remove(&node.id()) {
            Some(wanted) if wanted == relation => {}
            Some(wanted) => unmet.push(Unmet::HierarchyMismatch {
                reason: format!(
                    "node {:016x}: expected {wanted:?}, found {relation:?}",
                    node.id().raw()
                ),
            }),
            None => unmet.push(Unmet::HierarchyMismatch {
                reason: format!("unexpected hierarchy ID {:016x}", node.id().raw()),
            }),
        }
    }
    for id in expected.keys() {
        unmet.push(Unmet::HierarchyMismatch {
            reason: format!("missing hierarchy ID {:016x}", id.raw()),
        });
    }
    Ok(())
}

pub(crate) fn graph_contract_hash(graph: &FabricGraph) -> Result<TrustHash, LowerValidationError> {
    crate::graph_artifact_digest(graph)
        .map(TrustHash::new)
        .map_err(|error| LowerValidationError::ArtifactDigest(error.to_string()))
}

fn pair_key(a: &str, b: &str) -> (String, String) {
    if a <= b {
        (a.to_string(), b.to_string())
    } else {
        (b.to_string(), a.to_string())
    }
}

fn exact_graph_vertex_index(graph: &FabricGraph, path: &str) -> Option<u32> {
    let vertex = graph.vertex_by_path(path)?;
    (vertex.path() == path).then(|| vertex.index())
}

fn index_pair(a: u32, b: u32) -> (u32, u32) {
    if a <= b {
        (a, b)
    } else {
        (b, a)
    }
}

fn is_crossbar(node_type: NodeType) -> bool {
    node_type == NodeType::CrossbarPort
}

#[cfg(test)]
mod allocation_tests {
    use super::*;
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;
    use std::hint::black_box;

    use fabric_graph::{
        EdgeAttrs, EdgeSink, GraphBuilder, HierarchyKind, HierarchyNodeSpec,
        ReachabilityScopeContract, TopologyMetadata, VertexAttrs, VertexId,
    };
    use fabric_model::CableMedium;
    use tempfile::TempDir;

    struct ThreadCountingAllocator;

    thread_local! {
        static TRACK_ALLOCATIONS: Cell<bool> = const { Cell::new(false) };
        static ALLOCATION_COUNT: Cell<usize> = const { Cell::new(0) };
    }

    fn record_test_thread_allocation() {
        let _ = TRACK_ALLOCATIONS.try_with(|tracking| {
            if tracking.get() {
                let _ = ALLOCATION_COUNT.try_with(|count| {
                    count.set(count.get().saturating_add(1));
                });
            }
        });
    }

    unsafe impl GlobalAlloc for ThreadCountingAllocator {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            record_test_thread_allocation();
            unsafe { System.alloc(layout) }
        }

        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            record_test_thread_allocation();
            unsafe { System.alloc_zeroed(layout) }
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            unsafe { System.dealloc(ptr, layout) }
        }

        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            record_test_thread_allocation();
            unsafe { System.realloc(ptr, layout, new_size) }
        }
    }

    #[global_allocator]
    static TEST_ALLOCATOR: ThreadCountingAllocator = ThreadCountingAllocator;

    struct AllocationTrackingGuard;

    impl Drop for AllocationTrackingGuard {
        fn drop(&mut self) {
            let _ = TRACK_ALLOCATIONS.try_with(|tracking| tracking.set(false));
        }
    }

    fn allocations_during<T>(operation: impl FnOnce() -> T) -> (T, usize) {
        TRACK_ALLOCATIONS.with(|tracking| tracking.set(false));
        ALLOCATION_COUNT.with(|count| count.set(0));
        TRACK_ALLOCATIONS.with(|tracking| tracking.set(true));
        let guard = AllocationTrackingGuard;
        let value = operation();
        let allocations = ALLOCATION_COUNT.with(Cell::get);
        drop(guard);
        (value, allocations)
    }

    fn multisegment_connection() -> ConnectionDef {
        ConnectionDef {
            src_path: "allocation-source.nic0".into(),
            dst_path: "allocation-leaf.p0".into(),
            positions: 1,
            length_nm: Some(fabric_model::Length::from_cm(100).unwrap()),
            length_unknown: None,
            cable_name: None,
            segment_cable_ids: vec!["segment-z".into(), "segment-a".into(), "segment-m".into()],
            bundle_name: None,
            medium: CableMedium::Fiber,
            mate_key: None,
            polarity: None,
        }
    }

    fn faithful_multisegment_fixture() -> (TempDir, FabricGraph, ConnectionDef) {
        let connection = multisegment_connection();
        let canonical_identity = prepare_multisegment_proof(&connection)
            .expect("valid multi-segment evidence")
            .expect("true multi-segment route retains a proof")
            .canonical_identity;
        faithful_multisegment_graph(connection, canonical_identity)
    }

    fn faithful_multisegment_graph(
        connection: ConnectionDef,
        canonical_identity: String,
    ) -> (TempDir, FabricGraph, ConnectionDef) {
        let dir = tempfile::tempdir().expect("temporary GraphIR");
        let source = VertexId::from_path(&connection.src_path);
        let destination = VertexId::from_path(&connection.dst_path);
        let root = HierarchyNodeId::from_stable_name("allocation-root");
        let source_device = HierarchyNodeId::from_stable_name("allocation-source");
        let destination_device = HierarchyNodeId::from_stable_name("allocation-leaf");
        let mut builder = GraphBuilder::new(
            dir.path(),
            TopologyMetadata {
                name: "allocation-free-lower-comparison".into(),
                num_vertices: 2,
                estimated_edges: 1,
            },
        )
        .expect("graph builder");
        builder
            .set_typed_identity(
                vec![
                    HierarchyNodeSpec::new(
                        root,
                        None,
                        HierarchyKind::Datacenter,
                        0,
                        0,
                        "allocation-root",
                    ),
                    HierarchyNodeSpec::new(
                        source_device,
                        Some(root),
                        HierarchyKind::Compute,
                        0,
                        1,
                        "allocation-source",
                    ),
                    // A LeafPort needs a tiered leaf owner (RT-ARCH-763).
                    HierarchyNodeSpec::new(
                        destination_device,
                        Some(root),
                        HierarchyKind::Switch,
                        1,
                        2,
                        "allocation-leaf",
                    )
                    .with_switch_tier(Some(
                        fabric_graph::SwitchTierAssignment {
                            ordinal: 0,
                            role: fabric_graph::SwitchTierRole::Leaf,
                            name: "leaf".into(),
                        },
                    )),
                ],
                ReachabilityScopeContract::Global,
            )
            .expect("typed identity");
        builder
            .add_vertex(
                source,
                VertexAttrs::new(NodeType::ComputeNic, &connection.src_path)
                    .with_parent_id(source_device),
            )
            .expect("source vertex");
        builder
            .add_vertex(
                destination,
                VertexAttrs::new(NodeType::LeafPort, &connection.dst_path)
                    .with_parent_id(destination_device),
            )
            .expect("destination vertex");
        builder.vertices_complete().expect("vertices complete");
        builder
            .add_edge(
                EdgeId::from_vertices(source, destination, 0),
                source,
                destination,
                EdgeAttrs::new(canonical_identity, 0, connection.length_nm.unwrap().nm())
                    .with_medium(fabric_graph::physical::CableMedium::Fiber)
                    .with_segment_cable_names(connection.segment_cable_ids.clone()),
            )
            .expect("faithful multi-segment edge");
        builder.finish().expect("finish GraphIR");
        let graph = FabricGraph::open(dir.path()).expect("open GraphIR");
        (dir, graph, connection)
    }

    #[test]
    fn the_segment_set_identity_is_the_v1_domain_and_any_other_is_rejected() {
        let connection = multisegment_connection();
        let mut owned_segments = connection.segment_cable_ids.clone();
        owned_segments.sort_unstable();
        let segments: Vec<&str> = owned_segments.iter().map(String::as_str).collect();
        let current = segment_set_failure_domain_identity(&segments);
        assert!(current.starts_with("computwin.graph.failure-domain.segment-set.v1|"));
        let (_dir, graph, connection) = faithful_multisegment_graph(connection, current.clone());
        let proof = prepare_multisegment_proof(&connection)
            .expect("valid source evidence")
            .expect("true multi-segment route retains a proof");
        let edge = graph.edge(0).expect("one v1 edge");
        let (a, b) = edge.endpoints().expect("v1 endpoints");
        let mut unmet = Vec::new();
        compare_physical_edge(&connection, Some(&proof), edge, a, b, &mut unmet);
        assert!(
            unmet.is_empty(),
            "the v1 segment-set identity must match: {unmet:?}"
        );

        for domain in [
            "racktwin.graph.failure-domain.segment-set.v1",
            "computwin.graph.failure-domain.segment-set.v2",
            "computwin.graph.failure-domain.segment-set.v0",
        ] {
            let probe = segment_set_identity(domain, &segments);
            let (_dir, graph, connection) =
                faithful_multisegment_graph(multisegment_connection(), probe);
            let proof = prepare_multisegment_proof(&connection)
                .expect("valid source evidence")
                .expect("true multi-segment route retains a proof");
            let edge = graph.edge(0).expect("one probe edge");
            let (a, b) = edge.endpoints().expect("probe endpoints");
            let mut unmet = Vec::new();
            compare_physical_edge(&connection, Some(&proof), edge, a, b, &mut unmet);
            assert!(!unmet.is_empty(), "{domain} must be rejected");
        }
    }

    #[test]
    fn faithful_multisegment_physical_edge_comparison_allocates_nothing() {
        let (_dir, graph, connection) = faithful_multisegment_fixture();
        let proof = prepare_multisegment_proof(&connection)
            .expect("valid source evidence")
            .expect("true multi-segment route retains a proof");
        let edge = graph.edge(0).expect("one faithful edge");
        let (a, b) = edge.endpoints().expect("faithful endpoints");
        let mut unmet = Vec::new();

        let (_, allocations) = allocations_during(|| {
            black_box(compare_physical_edge(
                &connection,
                Some(&proof),
                edge,
                a,
                b,
                &mut unmet,
            ));
        });
        let (_, owned_allocations) = allocations_during(|| black_box(edge.attrs()));

        assert!(
            unmet.is_empty(),
            "faithful comparison must succeed: {unmet:?}"
        );
        assert_eq!(
            allocations, 0,
            "faithful multi-segment physical comparison must not allocate"
        );
        assert!(
            owned_allocations > 0,
            "allocation counter must observe owned edge reconstruction"
        );
    }

    #[test]
    fn common_physical_rows_prepare_no_multisegment_proof_or_allocation() {
        let direct = ConnectionDef {
            src_path: "direct-source.nic0".into(),
            dst_path: "direct-leaf.p0".into(),
            positions: 1,
            length_nm: Some(fabric_model::Length::from_cm(100).unwrap()),
            length_unknown: None,
            cable_name: None,
            segment_cable_ids: Vec::new(),
            bundle_name: None,
            medium: CableMedium::Fiber,
            mate_key: Some("direct-mate".into()),
            polarity: None,
        };
        let single_segment = ConnectionDef {
            src_path: "single-source.nic0".into(),
            dst_path: "single-leaf.p0".into(),
            positions: 1,
            length_nm: Some(fabric_model::Length::from_cm(100).unwrap()),
            length_unknown: None,
            cable_name: None,
            segment_cable_ids: vec!["one-segment".into()],
            bundle_name: None,
            medium: CableMedium::Fiber,
            mate_key: None,
            polarity: None,
        };

        let ((direct_proof, single_proof), allocations) = allocations_during(|| {
            (
                prepare_multisegment_proof(black_box(&direct))
                    .expect("valid direct physical evidence"),
                prepare_multisegment_proof(black_box(&single_segment))
                    .expect("valid single-segment evidence"),
            )
        });

        assert!(direct_proof.is_none(), "direct rows retain no proof slot");
        assert!(
            single_proof.is_none(),
            "single-segment rows retain no proof slot"
        );
        assert_eq!(
            allocations, 0,
            "common physical rows must prepare without allocating proof state"
        );
    }
}

#[cfg(test)]
mod auto_cable_identity_tests {
    use super::auto_cable_identity_matches;
    use fabric_model::types::canonical_unnamed_cable_identity;
    use fabric_model::{CableMedium, ConnectionDef};

    fn unnamed(src: &str, dst: &str, mate: &str) -> ConnectionDef {
        ConnectionDef {
            src_path: src.into(),
            dst_path: dst.into(),
            positions: 1,
            length_nm: Some(fabric_model::Length::from_cm(100).unwrap()),
            length_unknown: None,
            cable_name: None,
            segment_cable_ids: Vec::new(),
            bundle_name: None,
            medium: CableMedium::Fiber,
            mate_key: Some(mate.into()),
            polarity: None,
        }
    }

    #[test]
    fn the_auto_cable_identity_is_the_v1_domain_and_any_other_is_rejected() {
        let connection = unnamed("Lab.B.machine.host.nic0", "Lab.N.leaf.p1", "rr-1");
        let current = canonical_unnamed_cable_identity(
            &connection.src_path,
            &connection.dst_path,
            connection.mate_key.as_deref(),
        );
        assert_eq!(connection.canonical_cable_identity(), current);
        assert_eq!(
            current,
            "computwin.auto-cable.v1|23:Lab.B.machine.host.nic0|13:Lab.N.leaf.p1|4:rr-1"
        );
        assert!(auto_cable_identity_matches(&connection, &current));
        for other in [
            "racktwin.auto-cable.v1",
            "computwin.auto-cable.v2",
            "computwin.auto-cable.v0",
        ] {
            let identity = current.replacen("computwin.auto-cable.v1", other, 1);
            assert!(
                !auto_cable_identity_matches(&connection, &identity),
                "{other}"
            );
        }
    }
}
