//! The owning `FabricDef` to GraphIR integration boundary.
//!
//! DSL types remain graph-format independent. This module validates and
//! converts those neutral facts, installs explicit hierarchy/reachability
//! evidence, and streams the resulting vertices and edges to GraphIR.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};

use fabric_graph::types::{EdgeBatchRow, EdgeCableEvidence};
use fabric_graph::{
    ConnectorType as GraphConnectorType, EdgeId, EdgeSink, GraphError, HierarchyKind,
    HierarchyKindDef, HierarchyKindFlags, HierarchyNodeId, HierarchyNodeSpec, NodeType,
    ReachabilityScopeContract, VertexAttrs, VertexId, VertexKindDef, VertexKindFlags,
};
use fabric_model::internal_graph::{
    InternalGraph, LoweredKind, ENDPOINT_TERMINAL_KIND, NET_KIND, TERMINAL_KIND,
};
use fabric_model::nvlink_projection::NvlinkProjectionContext;
use fabric_model::schema::NodeKind;
use fabric_model::{FabricDef, SwitchDef};

const MAX_CROSSBAR_PORTS: usize = 2048;

/// The reachability contract of a design, from its own content (RT-ARCH-799).
///
/// There is no scope to select. The contract is the authored reachability
/// domains when the design has any. Otherwise the global obligation holds
/// among the NIC endpoints that are attached to at least one cable or link;
/// an endpoint with no attachment at all carries no pair obligation, so it
/// keeps its identity as a domain of its own. When every endpoint is attached
/// the contract is `Global`, and when there are no endpoints it is `Global`
/// over nothing, which the reachability check reports as having no subject.
pub fn native_reachability_scope_contract(
    fabric: &FabricDef,
) -> fabric_graph::Result<ReachabilityScopeContract> {
    fabric
        .validate_required_reachability_domains()
        .map_err(builder_error)?;
    if !fabric.required_reachability_domains.is_empty() {
        return Ok(ReachabilityScopeContract::Domains(
            fabric
                .required_reachability_domains
                .values()
                .map(|members| {
                    fabric_graph::ReachabilityDomain::new(
                        members.iter().map(|p| VertexId::from_path(p)).collect(),
                    )
                })
                .collect(),
        ));
    }
    Ok(inferred_nic_scope(
        fabric.nic_port_paths(),
        &fabric.connections,
    ))
}

/// Scope for designs without explicit domains, using their NIC paths and physical connections.
pub fn inferred_nic_scope<'a>(
    ports: impl Iterator<Item = &'a str>,
    connections: &[fabric_model::ConnectionDef],
) -> ReachabilityScopeContract {
    let attached_ends: HashSet<&str> = connections
        .iter()
        .flat_map(|connection| [connection.src_path.as_str(), connection.dst_path.as_str()])
        .collect();
    let (attached, unattached): (Vec<&str>, Vec<&str>) =
        ports.partition(|path| attached_ends.contains(path));
    // Global over an empty or fully attached NIC set is the whole obligation.
    // Explicit Domains requires nonempty evidence; do not invent a domain
    // member for an interface-free host.
    if unattached.is_empty() {
        return ReachabilityScopeContract::Global;
    }
    let domain = |paths: Vec<&str>| {
        fabric_graph::ReachabilityDomain::new(paths.into_iter().map(VertexId::from_path).collect())
    };
    let mut domains = Vec::with_capacity(unattached.len() + 1);
    if !attached.is_empty() {
        domains.push(domain(attached));
    }
    domains.extend(unattached.into_iter().map(|path| domain(vec![path])));
    ReachabilityScopeContract::Domains(domains)
}

/// Exact number of GraphIR rows emitted by [`lower_fabric_to_graph`].
///
/// All three values are bounded by GraphIR's `u32` dense-index space. Callers can
/// pass them directly to `TopologyMetadata` without a growth factor or other
/// allocation margin.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct GraphLoweringCardinality {
    /// Exact number of emitted vertex rows, including crossbar vertices.
    pub num_vertices: u64,
    /// Exact number of emitted edge rows, including crossbar star edges.
    pub num_edges: u64,
    /// Exact number of unique stable cable-identity registry rows.
    ///
    /// This includes non-public logical failure domains, public physical
    /// segments, and synthetic crossbar identities, but excludes identities
    /// attached only to zero-strand connections because those emit no edge.
    pub num_cables: u64,
}

impl GraphLoweringCardinality {
    fn checked_add_vertices(&mut self, rows: u64) -> fabric_graph::Result<()> {
        self.num_vertices = checked_graph_row_addition(self.num_vertices, rows, "vertex")?;
        Ok(())
    }

    fn checked_add_edges(&mut self, rows: u64) -> fabric_graph::Result<()> {
        self.num_edges = checked_graph_row_addition(self.num_edges, rows, "edge")?;
        Ok(())
    }
}

fn checked_graph_row_addition(current: u64, rows: u64, kind: &str) -> fabric_graph::Result<u64> {
    let total = current.checked_add(rows).ok_or_else(|| {
        builder_error(format!(
            "GraphIR {kind} cardinality overflows u64 while adding {rows} rows"
        ))
    })?;
    if total > u64::from(u32::MAX) {
        return Err(builder_error(format!(
            "GraphIR {kind} cardinality {total} exceeds u32 row capacity"
        )));
    }
    Ok(total)
}

fn row_count(count: usize, context: &str) -> fabric_graph::Result<u64> {
    u64::try_from(count)
        .map_err(|_| builder_error(format!("GraphIR {context} cardinality {count} exceeds u64")))
}

fn switch_port_count(switch: &SwitchDef) -> usize {
    switch.ports.len()
}

/// RT-ARCH-049: lowering consumes complete explicit endpoint banks.
///
/// A declared scalar count is redundant cardinality evidence, never authority
/// to manufacture port identities. Every switch/compute bank must contain
/// exactly its declared number of `PortDef`s, each with a unique in-range
/// index and a nonempty path, and every port path must have exactly one owner.
/// This runs before any GraphIR row is written or sized.
fn validate_explicit_port_banks(fabric: &FabricDef) -> fabric_graph::Result<()> {
    fn bank<'a>(
        owner: &'a str,
        bank: &'static str,
        declared: u32,
        ports: &'a [fabric_model::PortDef],
        owners: &mut HashMap<&'a str, (&'a str, &'static str)>,
    ) -> fabric_graph::Result<()> {
        if ports.len() != declared as usize {
            return Err(builder_error(format!(
                "{bank} bank of '{owner}' declares {declared} ports but has {} explicit PortDef \
                 records; GraphIR lowering requires the complete explicit endpoint bank",
                ports.len()
            )));
        }
        let mut indices = HashSet::with_capacity(ports.len());
        for port in ports {
            if port.path.is_empty() {
                return Err(builder_error(format!(
                    "{bank} bank of '{owner}' has an empty PortDef path at index {}",
                    port.index
                )));
            }
            if port.index >= declared {
                return Err(builder_error(format!(
                    "{bank} PortDef '{}' of '{owner}' has index {} outside 0..{declared}",
                    port.path, port.index
                )));
            }
            if !indices.insert(port.index) {
                return Err(builder_error(format!(
                    "{bank} bank of '{owner}' has duplicate PortDef index {}",
                    port.index
                )));
            }
            if let Some((previous_owner, previous_bank)) =
                owners.insert(port.path.as_str(), (owner, bank))
            {
                return Err(builder_error(format!(
                    "duplicate PortDef path '{}' is claimed by the {previous_bank} bank of \
                     '{previous_owner}' and the {bank} bank of '{owner}'",
                    port.path
                )));
            }
        }
        Ok(())
    }

    let mut owners = HashMap::new();
    let switches = fabric
        .groups
        .iter()
        .flat_map(|group| &group.switches)
        .chain(&fabric.switches);
    for switch in switches {
        bank(
            &switch.path,
            "switch",
            switch.num_ports,
            &switch.ports,
            &mut owners,
        )?;
    }
    let computes = fabric
        .groups
        .iter()
        .flat_map(|group| &group.computes)
        .chain(&fabric.computes);
    for compute in computes {
        bank(
            &compute.path,
            "compute NIC",
            compute.num_nics,
            &compute.ports,
            &mut owners,
        )?;
        bank(
            &compute.path,
            "compute NVLink",
            compute.num_nvlink_ports,
            &compute.nvlink_ports,
            &mut owners,
        )?;
    }
    Ok(())
}

fn compute_port_count(compute: &fabric_model::ComputeDef) -> fabric_graph::Result<usize> {
    compute
        .ports
        .len()
        .checked_add(compute.nvlink_ports.len())
        .ok_or_else(|| {
            builder_error(format!(
                "compute '{}' port cardinality exceeds usize",
                compute.path
            ))
        })
}

fn crossbar_port_count(port_count: usize, enabled: bool) -> Option<usize> {
    (enabled && port_count >= 2).then_some(port_count)
}

fn switch_crossbar_port_count(
    switch: &SwitchDef,
    projection: &fabric_model::nvlink_projection::NvlinkProjection,
) -> Option<usize> {
    if projection.envelopes.contains(&switch.path) || projection.composites.contains(&switch.path) {
        return None;
    }
    crossbar_port_count(switch_port_count(switch), true)
}

fn compute_crossbar_port_count(
    compute: &fabric_model::ComputeDef,
    projection: &fabric_model::nvlink_projection::NvlinkProjection,
) -> fabric_graph::Result<Option<usize>> {
    if projection.envelopes.contains(&compute.path) {
        return Ok(None);
    }
    Ok(crossbar_port_count(
        compute_port_count(compute)?,
        compute.num_nvlink_ports > 0,
    ))
}

fn validate_crossbar_port_count(device_path: &str, port_count: usize) -> fabric_graph::Result<()> {
    if port_count > MAX_CROSSBAR_PORTS {
        return Err(builder_error(format!(
            "Switch '{}' has {} ports, exceeding the 2048-port maximum",
            device_path, port_count
        )));
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PhysicalEdgeSource {
    Connections,
    Connectors,
    None,
}

fn physical_edge_source(fabric: &FabricDef) -> PhysicalEdgeSource {
    if !fabric.connections.is_empty() {
        PhysicalEdgeSource::Connections
    } else if !fabric.connectors.is_empty() {
        PhysicalEdgeSource::Connectors
    } else {
        PhysicalEdgeSource::None
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct AutoCableKey<'a> {
    left: &'a str,
    right: &'a str,
    mate_key: &'a str,
}

impl<'a> AutoCableKey<'a> {
    fn from_connection(connection: &'a fabric_model::ConnectionDef) -> Self {
        let (left, right) = if connection.src_path <= connection.dst_path {
            (connection.src_path.as_str(), connection.dst_path.as_str())
        } else {
            (connection.dst_path.as_str(), connection.src_path.as_str())
        };
        Self {
            left,
            right,
            mate_key: connection.mate_key.as_deref().unwrap_or(""),
        }
    }
}

fn checked_identity_count(count: usize, context: &str) -> fabric_graph::Result<u64> {
    let count = row_count(count, context)?;
    checked_graph_row_addition(0, count, "cable identity")
}

fn sorted_connection_segments<'a>(
    connection: &'a fabric_model::ConnectionDef,
) -> fabric_graph::Result<Vec<&'a str>> {
    sorted_segment_names(connection.segment_cable_ids.iter().map(String::as_str))
}

fn sorted_segment_names<'a>(
    names: impl Iterator<Item = &'a str>,
) -> fabric_graph::Result<Vec<&'a str>> {
    let mut segments: Vec<_> = names.collect();
    for segment in &segments {
        if segment.is_empty() || segment.contains(['\n', '\r']) {
            return Err(builder_error(
                "physical cable segment identity must be non-empty and single-line",
            ));
        }
    }
    segments.sort_unstable();
    if let Some(duplicate) = segments
        .windows(2)
        .find_map(|pair| (pair[0] == pair[1]).then_some(pair[0]))
    {
        return Err(builder_error(format!(
            "connection declares duplicate physical cable segment '{duplicate}'"
        )));
    }
    Ok(segments)
}

fn segment_set_failure_domain_identity(segments: &[&str]) -> String {
    let mut identity = format!(
        "computwin.graph.failure-domain.segment-set.v1|{}",
        segments.len()
    );
    for segment in segments {
        use std::fmt::Write as _;
        write!(identity, "|{}:{segment}", segment.len())
            .expect("writing to an in-memory String cannot fail");
    }
    identity
}

/// Physical paths always name their segments. Use their original stable
/// failure-domain identity without constructing a connection disclosure.
#[cfg(feature = "verilog")]
pub(crate) fn segment_failure_domain_id(
    names: &[String],
) -> fabric_graph::Result<fabric_graph::CableId> {
    let segments = sorted_segment_names(names.iter().map(String::as_str))?;
    let identity = segment_domain_identity(&segments)
        .ok_or_else(|| builder_error("physical path has no cable segments"))?;
    Ok(fabric_graph::CableId::from_name(&identity))
}

fn segment_domain_identity<'a>(segments: &[&'a str]) -> Option<Cow<'a, str>> {
    match segments {
        [] => None,
        [only] => Some(Cow::Borrowed(*only)),
        many => Some(Cow::Owned(segment_set_failure_domain_identity(many))),
    }
}

fn connection_cable_plan(fabric: &FabricDef) -> fabric_graph::Result<u64> {
    let mut literal_names = HashSet::<&str>::new();
    let mut auto_identities = HashMap::<AutoCableKey<'_>, &fabric_model::ConnectionDef>::new();
    let mut segment_sets = HashSet::<Vec<&str>>::new();

    for connection in &fabric.connections {
        // Lowering validates authored segment evidence before entering the
        // strand loop, including for an explicit zero-strand row.
        let segments = sorted_connection_segments(connection)?;
        if connection.positions == 0 {
            continue;
        }

        match segments.len() {
            0 => {
                if let Some(name) = connection.cable_name.as_deref() {
                    literal_names.insert(name);
                } else {
                    auto_identities
                        .entry(AutoCableKey::from_connection(connection))
                        .or_insert(connection);
                }
            }
            1 => {
                literal_names.insert(segments[0]);
            }
            _ => {
                literal_names.extend(segments.iter().copied());
                segment_sets.insert(segments);
            }
        }
    }

    let mut count = checked_identity_count(literal_names.len(), "literal cable identity")?;
    for connection in auto_identities.into_values() {
        let generated = connection.canonical_cable_identity();
        if !literal_names.contains(generated.as_str()) {
            count = checked_graph_row_addition(count, 1, "cable identity")?;
        }
    }
    for segments in segment_sets {
        let generated = segment_set_failure_domain_identity(&segments);
        if !literal_names.contains(generated.as_str()) {
            count = checked_graph_row_addition(count, 1, "cable identity")?;
        }
    }

    Ok(count)
}

/// Compute the exact GraphIR cardinality emitted for `fabric`.
///
/// This follows the lowering implementation's connection precedence and its
/// switch/compute crossbar predicates exactly. Arithmetic and the final row
/// counts are checked against GraphIR's `u32` dense-index contract.
pub fn graph_lowering_cardinality(
    fabric: &FabricDef,
) -> fabric_graph::Result<GraphLoweringCardinality> {
    graph_lowering_cardinality_with_projection(&NvlinkProjectionContext::new(fabric))
}

/// The checks that precede every sizing and lowering pass, in their original order: explicit port
/// banks, then the (memoized) topology projection. Callers that lower without sizing run this
/// first so the same input fails with the same error.
#[cfg(feature = "verilog")]
pub(crate) fn check_lowering_preconditions(
    context: &NvlinkProjectionContext<'_>,
) -> fabric_graph::Result<()> {
    validate_explicit_port_banks(context.fabric())?;
    context.nvlink_projection().map_err(builder_error)?;
    Ok(())
}

pub(crate) fn graph_lowering_cardinality_with_projection(
    context: &NvlinkProjectionContext<'_>,
) -> fabric_graph::Result<GraphLoweringCardinality> {
    let fabric = context.fabric();
    validate_explicit_port_banks(fabric)?;
    let projection = context.nvlink_projection().map_err(builder_error)?;
    let mut cardinality = GraphLoweringCardinality::default();

    for group in &fabric.groups {
        for switch in &group.switches {
            cardinality
                .checked_add_vertices(row_count(switch_port_count(switch), "switch port")?)?;
            if switch_crossbar_port_count(switch, projection).is_some() {
                cardinality.checked_add_vertices(1)?;
            }
        }
        for compute in &group.computes {
            cardinality
                .checked_add_vertices(row_count(compute_port_count(compute)?, "compute port")?)?;
            if compute_crossbar_port_count(compute, projection)?.is_some() {
                cardinality.checked_add_vertices(1)?;
            }
        }
    }
    for switch in &fabric.switches {
        cardinality.checked_add_vertices(row_count(switch_port_count(switch), "switch port")?)?;
        if switch_crossbar_port_count(switch, projection).is_some() {
            cardinality.checked_add_vertices(1)?;
        }
    }
    for compute in &fabric.computes {
        cardinality
            .checked_add_vertices(row_count(compute_port_count(compute)?, "compute port")?)?;
        if compute_crossbar_port_count(compute, projection)?.is_some() {
            cardinality.checked_add_vertices(1)?;
        }
    }

    let physical_cable_count = match physical_edge_source(fabric) {
        PhysicalEdgeSource::Connections => {
            for connection in &fabric.connections {
                cardinality.checked_add_edges(u64::from(connection.positions))?;
            }
            connection_cable_plan(fabric)?
        }
        PhysicalEdgeSource::Connectors => {
            let connector_plan = connector_backed_plan(fabric)?;
            cardinality.checked_add_edges(connector_plan.edges)?;
            connector_plan.cables
        }
        PhysicalEdgeSource::None => 0,
    };

    for group in &fabric.groups {
        for switch in &group.switches {
            add_switch_crossbar_cardinality(switch, projection, &mut cardinality)?;
        }
        for compute in &group.computes {
            add_compute_crossbar_cardinality(compute, projection, &mut cardinality)?;
        }
    }
    for switch in &fabric.switches {
        add_switch_crossbar_cardinality(switch, projection, &mut cardinality)?;
    }
    for compute in &fabric.computes {
        add_compute_crossbar_cardinality(compute, projection, &mut cardinality)?;
    }

    for (owner, ports) in &projection.forwarding {
        if ports.len() >= 2 {
            validate_crossbar_port_count(owner, ports.len())?;
            cardinality.checked_add_vertices(1)?;
            cardinality.checked_add_edges(row_count(ports.len(), "ASIC forwarding edge")?)?;
        }
    }
    cardinality.num_cables = physical_cable_count;
    if let Some(view) = &fabric.internal_topology {
        cardinality.checked_add_edges(row_count(
            view.logical_links.len(),
            "logical internal link",
        )?)?;
    }
    // Internal topology lowered into the same graph (RT-ARCH-799).
    let internal = fabric.internal_graph().map_err(builder_error)?;
    cardinality.checked_add_vertices(internal.vertex_count())?;
    cardinality.checked_add_edges(internal.edge_count())?;

    Ok(cardinality)
}

fn add_switch_crossbar_cardinality(
    switch: &SwitchDef,
    projection: &fabric_model::nvlink_projection::NvlinkProjection,
    cardinality: &mut GraphLoweringCardinality,
) -> fabric_graph::Result<()> {
    if let Some(port_count) = switch_crossbar_port_count(switch, projection) {
        validate_crossbar_port_count(&switch.path, port_count)?;
        cardinality.checked_add_edges(row_count(port_count, "switch crossbar edge")?)?;
    }
    Ok(())
}

fn add_compute_crossbar_cardinality(
    compute: &fabric_model::ComputeDef,
    projection: &fabric_model::nvlink_projection::NvlinkProjection,
    cardinality: &mut GraphLoweringCardinality,
) -> fabric_graph::Result<()> {
    if let Some(port_count) = compute_crossbar_port_count(compute, projection)? {
        validate_crossbar_port_count(&compute.path, port_count)?;
        cardinality.checked_add_edges(row_count(port_count, "compute crossbar edge")?)?;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct ConnectorBackedPlan {
    edges: u64,
    cables: u64,
}

fn connector_backed_plan(fabric: &FabricDef) -> fabric_graph::Result<ConnectorBackedPlan> {
    let mut mate_groups = BTreeMap::<&str, Vec<&fabric_model::ConnectorDef>>::new();
    for connector in &fabric.connectors {
        if let Some(mate_key) = connector.mate_key.as_deref() {
            mate_groups.entry(mate_key).or_default().push(connector);
        }
    }

    let catalog = fabric
        .connector_profiles()
        .map_err(|error| builder_error(error.to_string()))?;
    let mut plan = ConnectorBackedPlan::default();
    for (mate_key, group) in mate_groups {
        if group.len() != 2 {
            return Err(builder_error(format!(
                "mate_key '{}' has {} connectors (expected 2)",
                mate_key,
                group.len()
            )));
        }
        let a_capacity = graph_connector_capacity(group[0], &catalog)?;
        let b_capacity = graph_connector_capacity(group[1], &catalog)?;
        if a_capacity != b_capacity {
            return Err(builder_error(format!(
                "mate_key '{}' connector capacities differ: {} vs {}",
                mate_key, a_capacity, b_capacity
            )));
        }
        plan.edges = plan
            .edges
            .checked_add(u64::from(a_capacity))
            .ok_or_else(|| {
                builder_error("connector-backed GraphIR edge cardinality overflows u64")
            })?;
        if a_capacity != 0 {
            plan.cables = checked_graph_row_addition(plan.cables, 1, "cable identity")?;
        }
    }
    Ok(plan)
}

thread_local! {
    static GRAPH_LOWERINGS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many times the calling thread has lowered a fabric to GraphIR. A command that validates
/// and certifies a design lowers it once (RT-ARCH-760); a guard reads this before and after.
pub fn graph_lowerings_started() -> usize {
    GRAPH_LOWERINGS.with(|count| count.get())
}

/// Process-wide GraphIR lowering count for callers that use worker threads.
pub fn graph_lowerings_in_process() -> usize {
    GRAPH_LOWERINGS_TOTAL.load(std::sync::atomic::Ordering::Relaxed)
}

static GRAPH_LOWERINGS_TOTAL: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

/// Lower a neutral expanded fabric into GraphIR with explicit identity and
/// reachability evidence.
///
/// Missing hierarchy evidence is an error. There is deliberately no
/// unscoped/legacy writer: callers must supply the exact scope selected by the
/// producer that owns isolation policy.
pub fn lower_fabric_to_graph(
    fabric: &FabricDef,
    reachability_scope: ReachabilityScopeContract,
    sink: &mut dyn EdgeSink,
) -> fabric_graph::Result<()> {
    GRAPH_LOWERINGS.with(|count| count.set(count.get() + 1));
    GRAPH_LOWERINGS_TOTAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    lower_fabric_to_graph_with_projection(
        &NvlinkProjectionContext::new(fabric),
        reachability_scope,
        sink,
    )
}

pub(crate) fn lower_fabric_to_graph_with_projection(
    context: &NvlinkProjectionContext<'_>,
    reachability_scope: ReachabilityScopeContract,
    sink: &mut dyn EdgeSink,
) -> fabric_graph::Result<()> {
    let fabric = context.fabric();
    fabric
        .validate_required_reachability_domains()
        .map_err(builder_error)?;
    if !fabric.required_reachability_domains.is_empty() {
        let normalize = |scope: &ReachabilityScopeContract| -> Option<Vec<Vec<VertexId>>> {
            let ReachabilityScopeContract::Domains(domains) = scope else {
                return None;
            };
            let mut result: Vec<_> = domains
                .iter()
                .map(|d| {
                    let mut members = d.compute_vertices.clone();
                    members.sort();
                    members
                })
                .collect();
            result.sort();
            Some(result)
        };
        if normalize(&reachability_scope) != normalize(&native_reachability_scope_contract(fabric)?)
        {
            return Err(builder_error(
                "supplied graph scope disagrees with authored reachability domains",
            ));
        }
    }
    validate_explicit_port_banks(fabric)?;
    validate_connector_conversion(fabric)?;
    fabric.validate_switch_tiers().map_err(builder_error)?;
    let internal = fabric.internal_graph().map_err(builder_error)?;
    let hierarchy = graph_hierarchy(fabric, &internal)?;
    sink.set_typed_identity(hierarchy, reachability_scope)?;
    lower_fabric_contents(context, &internal, physical_edge_source(fabric), sink)
}

/// Lower the contents of a fabric that is one unit of a larger design (RT-ARCH-814 step 7m): the
/// vertices and edges of its devices, connections and internal graph, with no domain, tier or
/// hierarchy step, because a unit lacks its ancestors (its reachability domains and switch tiers
/// are the root's). Not a graph lowering of a design: it does not count as one.
#[cfg(feature = "verilog")]
pub(crate) fn lower_unit_contents(
    fabric: &FabricDef,
    sink: &mut dyn EdgeSink,
) -> fabric_graph::Result<()> {
    let context = NvlinkProjectionContext::new(fabric);
    check_lowering_preconditions(&context)?;
    let internal = fabric.internal_graph().map_err(builder_error)?;
    // The cables of a unit are its connections, however few: a unit whose cables all leave it has
    // none, and the connectors left in it must not be materialized in their place.
    lower_fabric_contents(&context, &internal, PhysicalEdgeSource::Connections, sink)
}

fn switch_tier_role(fabric: &FabricDef, switch: &SwitchDef) -> fabric_model::SwitchTierRole {
    fabric
        .switch_tier_ordinal(&switch.tier)
        .map(|ordinal| fabric.switch_tiers[ordinal as usize].role)
        .expect("switch tier validated against the tier table")
}

fn builder_error(message: impl Into<String>) -> GraphError {
    GraphError::BuilderError(message.into())
}

fn graph_hierarchy(
    fabric: &FabricDef,
    internal: &InternalGraph,
) -> fabric_graph::Result<Vec<HierarchyNodeSpec>> {
    let rows = internal.lowered_hierarchy(&fabric.graph_hierarchy);
    if rows.is_empty() {
        return Err(builder_error(
            "authoritative expanded hierarchy evidence is missing",
        ));
    }
    {
        let index = fabric_model::GraphHierarchyIndex::build(&fabric.graph_hierarchy)
            .map_err(builder_error)?;
        fabric_model::topology_scope::validate_topology_scopes(&index, &fabric.topology_scopes)
            .map_err(builder_error)?;
    }
    let mut switch_tiers = HashMap::new();
    for switch in fabric
        .switches
        .iter()
        .chain(fabric.groups.iter().flat_map(|group| group.switches.iter()))
    {
        if let Some(tier) = switch_tier(fabric, switch) {
            switch_tiers.insert(switch.path.as_str(), tier);
        }
    }
    hierarchy_specs(
        &rows,
        |path| fabric.topology_scopes.get(path).copied(),
        &switch_tiers,
    )
}

/// Bind normalized hierarchy rows to the public graph identities.
pub fn hierarchy_specs(
    rows: &[fabric_model::internal_graph::LoweredNode],
    scope_of: impl Fn(&str) -> Option<fabric_model::topology_scope::TopologyScopeRole>,
    switch_tiers: &HashMap<&str, fabric_graph::SwitchTierAssignment>,
) -> fabric_graph::Result<Vec<HierarchyNodeSpec>> {
    let mut bound = 0usize;
    let hierarchy = rows
        .iter()
        .map(|node| {
            let kind = match &node.kind {
                LoweredKind::Physical(kind) => graph_hierarchy_kind(kind, scope_of(&node.path))
                    .map(HierarchyKindDef::from)
                    .ok_or_else(|| {
                        builder_error(format!(
                            "topology-scope hierarchy node '{}' has no persisted role",
                            node.path
                        ))
                    })?,
                LoweredKind::Component {
                    name,
                    forwarding_owner,
                } => component_hierarchy_kind(name, *forwarding_owner),
            };
            let switch_tier = if node.kind == LoweredKind::Physical(NodeKind::Switch) {
                switch_tiers.get(node.path.as_str()).cloned()
            } else {
                None
            };
            bound += usize::from(switch_tier.is_some());
            Ok(HierarchyNodeSpec::new(
                HierarchyNodeId::from_stable_name(&node.path),
                node.parent_path
                    .as_deref()
                    .map(HierarchyNodeId::from_stable_name),
                kind,
                node.sibling_order,
                node.traversal_order,
                &node.path,
            )
            .with_logical_plane_ordinal(node.logical_plane_ordinal)
            .with_switch_tier(switch_tier))
        })
        .collect::<fabric_graph::Result<Vec<_>>>()?;
    if bound != switch_tiers.len() {
        return Err(builder_error(format!(
            "{} of {} tiered switches have no typed Switch hierarchy node",
            switch_tiers.len() - bound,
            switch_tiers.len()
        )));
    }
    Ok(hierarchy)
}

/// The hierarchy kind of an internal-topology component: its component kind's
/// name. A component always owns its terminals; a net also owns its hub. The
/// built-in kinds of the same name carry their canonical flags.
pub fn component_hierarchy_kind(name: &'static str, forwarding_owner: bool) -> HierarchyKindDef {
    HierarchyKind::from_name(name).map_or_else(
        || {
            HierarchyKindDef::custom(
                name,
                HierarchyKindFlags {
                    forwarding_owner,
                    owns_ports: true,
                },
            )
        },
        HierarchyKindDef::from,
    )
}

/// The vertex kind of a terminal, a terminal that a reachability domain names, or a net hub of
/// an internal topology. An endpoint is what a domain names, so the same terminal differs
/// between the two kinds only in being one.
pub fn component_vertex_kind(hub: bool, endpoint: bool) -> VertexKindDef {
    let (name, flags) = if hub {
        (
            NET_KIND,
            VertexKindFlags {
                endpoint: false,
                forwarding_hub: true,
            },
        )
    } else if endpoint {
        (
            ENDPOINT_TERMINAL_KIND,
            VertexKindFlags {
                endpoint: true,
                forwarding_hub: false,
            },
        )
    } else {
        (
            TERMINAL_KIND,
            VertexKindFlags {
                endpoint: false,
                forwarding_hub: false,
            },
        )
    };
    VertexKindDef::custom(name, flags)
}

/// Map one expanded hierarchy kind, with its persisted topology-scope role,
/// to the GraphIR kind. Both axes are explicit: a logical container lowers to
/// its role-specific kind (RT-ARCH-099) and never to `Row`; `None` means a
/// `TopologyScope` node without a role, which the caller rejects.
pub fn graph_hierarchy_kind(
    kind: &NodeKind,
    role: Option<fabric_model::topology_scope::TopologyScopeRole>,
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

/// GraphIR position capacity of one connector through the lowering's
/// catalog (the design's catalog, passed explicitly). GraphIR stores capacity
/// only, so electrical cage connectors lower like optical ones (RT-ARCH-766).
fn graph_connector_capacity(
    connector: &fabric_model::ConnectorDef,
    catalog: &BTreeMap<String, fabric_model::breakout::ConnectorSpec>,
) -> fabric_graph::Result<u8> {
    fabric_model::connector_geometry::connector_position_count(catalog, &connector.connector_type)
        .map_err(|error| {
            builder_error(format!(
                "connector '{}' cannot be lowered to GraphIR: {error}",
                connector.id
            ))
        })
}

fn validate_connector_conversion(fabric: &FabricDef) -> fabric_graph::Result<()> {
    let catalog = fabric
        .connector_profiles()
        .map_err(|error| builder_error(error.to_string()))?;
    for connector in &fabric.connectors {
        let capacity = graph_connector_capacity(connector, &catalog)?;
        if GraphConnectorType::from_capacity(capacity).capacity() != capacity {
            return Err(builder_error(format!(
                "connector '{}' changes position capacity while lowering to GraphIR",
                connector.id
            )));
        }
    }
    Ok(())
}

/// Physical port kind of a switch. A fabric switch takes its typed resolved
/// tier role (RT-ARCH-056); the tier's display name is never parsed. A switch
/// without typed tier identity is a generic switch port.
pub fn switch_node_type(
    tier_role: Option<fabric_model::SwitchTierRole>,
    auxiliary_kind: Option<&NodeKind>,
) -> NodeType {
    match auxiliary_kind {
        Some(NodeKind::NvSwitch) => return NodeType::NvSwitchPort,
        Some(_) => return NodeType::GenericPort,
        None => {}
    }
    graph_switch_tier_role(tier_role.unwrap_or(fabric_model::SwitchTierRole::Generic))
        .port_node_type()
}

pub fn graph_switch_tier_role(role: fabric_model::SwitchTierRole) -> fabric_graph::SwitchTierRole {
    match role {
        fabric_model::SwitchTierRole::Leaf => fabric_graph::SwitchTierRole::Leaf,
        fabric_model::SwitchTierRole::Spine => fabric_graph::SwitchTierRole::Spine,
        fabric_model::SwitchTierRole::Core => fabric_graph::SwitchTierRole::Core,
        fabric_model::SwitchTierRole::Generic => fabric_graph::SwitchTierRole::Generic,
    }
}

/// Exact resolved tier of one fabric switch, or `None` for an auxiliary
/// switch or a fabric without typed tier identity.
fn switch_tier(
    fabric: &FabricDef,
    switch: &SwitchDef,
) -> Option<fabric_graph::SwitchTierAssignment> {
    if fabric.auxiliary_switch_kinds.contains_key(&switch.path) {
        return None;
    }
    let ordinal = fabric.switch_tier_ordinal(&switch.tier)?;
    let tier = &fabric.switch_tiers[ordinal as usize];
    Some(fabric_graph::SwitchTierAssignment {
        ordinal,
        role: graph_switch_tier_role(tier.role),
        name: tier.name.clone(),
    })
}

pub fn projected_node_type(kind: &NodeKind) -> NodeType {
    if *kind == NodeKind::NvSwitch {
        NodeType::NvSwitchPort
    } else {
        NodeType::GenericPort
    }
}

pub fn add_switch_ports<'a>(
    switch: &'a SwitchDef,
    tier_role: Option<fabric_model::SwitchTierRole>,
    auxiliary_kind: Option<&NodeKind>,
    projection: &'a fabric_model::nvlink_projection::NvlinkProjection,
    sink: &mut dyn EdgeSink,
    crossbar_ports: &mut Vec<(&'a str, Vec<VertexId>)>,
) -> fabric_graph::Result<()> {
    let node_type = switch_node_type(tier_role, auxiliary_kind);
    let effective_port_count = switch_port_count(switch);
    let mut port_ids = Vec::with_capacity(effective_port_count);
    for port in &switch.ports {
        let id = VertexId::from_path(&port.path);
        sink.add_vertex(
            id,
            VertexAttrs::new(
                projection
                    .ports
                    .get(&port.path)
                    .map_or(node_type, |owner| projected_node_type(&owner.kind)),
                &port.path,
            )
            .with_parent(
                projection
                    .ports
                    .get(&port.path)
                    .map_or(switch.path.as_str(), |owner| owner.path.as_str()),
            ),
        )?;
        port_ids.push(id);
    }
    if switch_crossbar_port_count(switch, projection).is_some() {
        debug_assert_eq!(port_ids.len(), effective_port_count);
        let crossbar_path = format!("{}#crossbar", switch.path);
        sink.add_vertex(
            VertexId::from_path(&crossbar_path),
            VertexAttrs::new(NodeType::CrossbarPort, &crossbar_path).with_parent(&switch.path),
        )?;
        crossbar_ports.push((switch.path.as_str(), port_ids));
    }
    Ok(())
}

pub fn add_compute_ports<'a>(
    compute: &'a fabric_model::ComputeDef,
    projection: &'a fabric_model::nvlink_projection::NvlinkProjection,
    sink: &mut dyn EdgeSink,
    crossbar_ports: &mut Vec<(&'a str, Vec<VertexId>)>,
) -> fabric_graph::Result<()> {
    let effective_port_count = compute_port_count(compute)?;
    let mut port_ids = Vec::with_capacity(effective_port_count);
    for (port, node_type) in compute
        .ports
        .iter()
        .map(|port| (port, NodeType::ComputeNic))
        .chain(
            compute
                .nvlink_ports
                .iter()
                .map(|port| (port, NodeType::GenericPort)),
        )
    {
        let id = VertexId::from_path(&port.path);
        sink.add_vertex(
            id,
            VertexAttrs::new(
                projection
                    .ports
                    .get(&port.path)
                    .map_or(node_type, |owner| projected_node_type(&owner.kind)),
                &port.path,
            )
            .with_parent(
                projection
                    .ports
                    .get(&port.path)
                    .map_or(compute.path.as_str(), |owner| owner.path.as_str()),
            ),
        )?;
        port_ids.push(id);
    }
    if compute_crossbar_port_count(compute, projection)?.is_some() {
        debug_assert_eq!(port_ids.len(), effective_port_count);
        let crossbar_path = format!("{}#crossbar", compute.path);
        sink.add_vertex(
            VertexId::from_path(&crossbar_path),
            VertexAttrs::new(NodeType::CrossbarPort, &crossbar_path).with_parent(&compute.path),
        )?;
        crossbar_ports.push((compute.path.as_str(), port_ids));
    }
    Ok(())
}

enum LoweredDevice<'a> {
    Switch(&'a SwitchDef),
    Compute(&'a fabric_model::ComputeDef),
}

/// Devices in authored order, stably grouped so each graph tier occupies one
/// contiguous vertex run (RT-ARCH-743). Tiers keep the order of their first
/// appearance and untiered devices stay with the tier before them, so a fabric
/// whose tiers were already contiguous lowers in exactly its authored order.
fn tier_grouped_devices(fabric: &FabricDef) -> Vec<LoweredDevice<'_>> {
    let mut devices = Vec::new();
    for group in &fabric.groups {
        devices.extend(group.switches.iter().map(LoweredDevice::Switch));
        devices.extend(group.computes.iter().map(LoweredDevice::Compute));
    }
    devices.extend(fabric.switches.iter().map(LoweredDevice::Switch));
    devices.extend(fabric.computes.iter().map(LoweredDevice::Compute));

    stable_tier_order(devices.into_iter().map(|device| {
        let tier = match device {
            LoweredDevice::Switch(switch) => switch_node_type(
                switch_tier(fabric, switch).map(|_| switch_tier_role(fabric, switch)),
                fabric.auxiliary_switch_kinds.get(&switch.path),
            )
            .tier(),
            LoweredDevice::Compute(compute) => {
                (!compute.ports.is_empty()).then_some(fabric_graph::Tier::Compute)
            }
        };
        (tier, device)
    }))
}

/// Keep devices within each graph tier contiguous in first-seen order.
pub fn stable_tier_order<T>(
    devices: impl IntoIterator<Item = (Option<fabric_graph::Tier>, T)>,
) -> Vec<T> {
    let mut first_seen = Vec::new();
    let mut rank = 0;
    let mut ranked: Vec<_> = devices
        .into_iter()
        .map(|(tier, device)| {
            if let Some(tier) = tier {
                rank = first_seen
                    .iter()
                    .position(|seen| *seen == tier)
                    .unwrap_or_else(|| {
                        first_seen.push(tier);
                        first_seen.len() - 1
                    });
            }
            (rank, device)
        })
        .collect::<Vec<_>>();
    ranked.sort_by_key(|(rank, _)| *rank);
    ranked.into_iter().map(|(_, device)| device).collect()
}

fn lower_fabric_contents(
    context: &NvlinkProjectionContext<'_>,
    internal: &InternalGraph,
    source: PhysicalEdgeSource,
    sink: &mut dyn EdgeSink,
) -> fabric_graph::Result<()> {
    let fabric = context.fabric();
    let projection = context.nvlink_projection().map_err(builder_error)?;
    let mut crossbar_ports = Vec::<(&str, Vec<VertexId>)>::new();

    for device in tier_grouped_devices(fabric) {
        match device {
            LoweredDevice::Switch(switch) => add_switch_ports(
                switch,
                switch_tier(fabric, switch).map(|_| switch_tier_role(fabric, switch)),
                fabric.auxiliary_switch_kinds.get(&switch.path),
                projection,
                sink,
                &mut crossbar_ports,
            )?,
            LoweredDevice::Compute(compute) => {
                add_compute_ports(compute, projection, sink, &mut crossbar_ports)?
            }
        }
    }

    for (owner, ports) in &projection.forwarding {
        if ports.len() >= 2 {
            validate_crossbar_port_count(owner, ports.len())?;
            let path = format!("{owner}#crossbar");
            sink.add_vertex(
                VertexId::from_path(&path),
                VertexAttrs::new(NodeType::CrossbarPort, &path).with_parent(owner),
            )?;
            crossbar_ports.push((
                owner.as_str(),
                ports.iter().map(|p| VertexId::from_path(&p.path)).collect(),
            ));
        }
    }
    for vertex in &internal.vertices {
        sink.add_vertex(
            VertexId::from_path(&vertex.path),
            VertexAttrs::new(
                component_vertex_kind(vertex.hub, vertex.endpoint),
                &vertex.path,
            )
            .with_parent(&vertex.parent_path),
        )?;
    }
    sink.vertices_complete()?;

    match source {
        PhysicalEdgeSource::Connections => {
            for connection in &fabric.connections {
                write_connection(connection, sink)?;
            }
        }
        PhysicalEdgeSource::Connectors => lower_materialized_strands(fabric, sink)?,
        PhysicalEdgeSource::None => {}
    }

    if let Some(view) = &fabric.internal_topology {
        for link in &view.logical_links {
            sink.add_internal_link(
                VertexId::from_path(&link.from_port.as_cow()),
                VertexId::from_path(&link.to_port.as_cow()),
                HierarchyNodeId::from_stable_name(link.owner_path),
                &link.id.as_cow(),
            )?;
        }
    }
    for link in &internal.links {
        sink.add_internal_link(
            VertexId::from_path(&link.a),
            VertexId::from_path(&link.b),
            HierarchyNodeId::from_stable_name(&link.owner),
            &link.identity,
        )?;
    }

    for (switch_path, ports) in &crossbar_ports {
        write_forwarding(switch_path, ports, sink)?;
    }
    for spoke in &internal.spokes {
        let (port, hub) = (VertexId::from_path(&spoke.a), VertexId::from_path(&spoke.b));
        sink.add_forwarding_edge(
            EdgeId::from_vertices(port, hub, 0),
            port,
            hub,
            HierarchyNodeId::from_stable_name(&spoke.owner),
        )?;
    }

    Ok(())
}

/// Derive one exact GraphIR failure-domain identity.
///
/// When physical segment membership is present it is authoritative. A single
/// segment is its own domain. A multi-segment route is encoded as a sorted,
/// length-prefixed set so every logical lane traversing the same exact route
/// receives the same stable domain regardless of endpoint spelling, mate key,
/// or producer iteration order.
#[derive(Debug)]
struct GraphCableEvidencePlan<'a> {
    failure_domain_identity: Cow<'a, str>,
    /// Sorted borrowed authored segments. Empty means the logical identity is
    /// itself the single exact public segment.
    authored_segments: Vec<&'a str>,
}

impl GraphCableEvidencePlan<'_> {
    fn add_edge_batch(
        &self,
        sink: &mut dyn EdgeSink,
        rows: &mut dyn Iterator<Item = EdgeBatchRow>,
    ) -> fabric_graph::Result<()> {
        if self.authored_segments.is_empty() {
            let segments = [self.failure_domain_identity.as_ref()];
            sink.add_edge_batch(
                EdgeCableEvidence::new(self.failure_domain_identity.as_ref(), &segments),
                rows,
            )
        } else {
            sink.add_edge_batch(
                EdgeCableEvidence::new(
                    self.failure_domain_identity.as_ref(),
                    &self.authored_segments,
                ),
                rows,
            )
        }
    }
}

fn graph_failure_domain_identity(
    connection: &fabric_model::ConnectionDef,
) -> fabric_graph::Result<GraphCableEvidencePlan<'_>> {
    let segments = sorted_connection_segments(connection)?;
    let failure_domain_identity = segment_domain_identity(&segments)
        .unwrap_or_else(|| Cow::Owned(connection.canonical_cable_identity()));
    Ok(GraphCableEvidencePlan {
        failure_domain_identity,
        authored_segments: segments,
    })
}

/// The stable cable key shared by the graph writer and readers of physical routes.
pub fn connection_failure_domain_id(
    connection: &fabric_model::ConnectionDef,
) -> fabric_graph::Result<fabric_graph::CableId> {
    graph_failure_domain_identity(connection)
        .map(|plan| fabric_graph::CableId::from_name(&plan.failure_domain_identity))
}

/// Emit a device's internal forwarding edges with their stable strand ordinals.
pub fn write_forwarding(
    switch_path: &str,
    ports: &[VertexId],
    sink: &mut dyn EdgeSink,
) -> fabric_graph::Result<()> {
    if ports.len() < 2 {
        return Ok(());
    }
    validate_crossbar_port_count(switch_path, ports.len())?;
    let crossbar_id = VertexId::from_path(&format!("{}#crossbar", switch_path));
    for (index, &port_id) in ports.iter().enumerate() {
        let edge_id = EdgeId::from_vertices(port_id, crossbar_id, index as u16);
        sink.add_forwarding_edge(
            edge_id,
            port_id,
            crossbar_id,
            HierarchyNodeId::from_stable_name(switch_path),
        )?;
    }
    Ok(())
}

/// Stream the parallel strands of one physical route.
pub fn write_connection(
    connection: &fabric_model::ConnectionDef,
    sink: &mut dyn EdgeSink,
) -> fabric_graph::Result<()> {
    let cable = graph_failure_domain_identity(connection)?;
    let src_id = VertexId::from_path(&connection.src_path);
    let dst_id = VertexId::from_path(&connection.dst_path);
    let mut rows = (0..connection.positions).map(|strand| {
        let row = EdgeBatchRow::new(
            EdgeId::from_vertices(src_id, dst_id, strand),
            src_id,
            dst_id,
            strand,
            connection.length_nm.map_or(0, fabric_model::Length::nm),
        )
        .with_medium(graph_medium(connection.medium));
        // RT-ARCH-794: an explicitly unknown length stays unknown.
        if connection.length_nm.is_none() {
            row.with_unknown_length()
        } else {
            row
        }
    });
    cable.add_edge_batch(sink, &mut rows)?;
    Ok(())
}

fn lower_materialized_strands(
    fabric: &FabricDef,
    sink: &mut dyn EdgeSink,
) -> fabric_graph::Result<()> {
    let materialized = crate::materialization::materialize(fabric, Default::default())
        .map_err(|error| builder_error(error.to_string()))?;
    let mut connector_to_port = HashMap::new();
    for connector in &materialized.connectors {
        if let Some(port) = &connector.bind_port {
            if connector_to_port
                .insert(connector.id.clone(), port.clone())
                .is_some()
            {
                return Err(builder_error(format!(
                    "duplicate connector identity '{}' while lowering GraphIR",
                    connector.id
                )));
            }
        }
    }

    let cable_media: HashMap<&str, _> = materialized
        .cables
        .iter()
        .map(|c| (c.id.as_str(), c.medium))
        .collect();
    let mut start = 0;
    while start < materialized.strands.len() {
        let cable_name = materialized.strands[start].cable_id.as_str();
        let mut end = start + 1;
        while end < materialized.strands.len() && materialized.strands[end].cable_id == cable_name {
            end += 1;
        }
        let strands = &materialized.strands[start..end];
        let medium = graph_medium(
            *cable_media
                .get(cable_name)
                .ok_or_else(|| builder_error("position references missing cable"))?,
        );

        // Validate the complete cable batch before registering its identity or
        // writing any row. The second pass is allocation-free and cannot fail
        // because the immutable inputs and lookup index are unchanged.
        for strand in strands {
            materialized_edge_row(strand, &connector_to_port)?;
        }
        let mut rows = strands.iter().map(|strand| {
            materialized_edge_row(strand, &connector_to_port)
                .expect("materialized cable batch was validated immediately before ingestion")
                .with_medium(medium)
        });
        let segments = [cable_name];
        sink.add_edge_batch(EdgeCableEvidence::new(cable_name, &segments), &mut rows)?;
        start = end;
    }
    Ok(())
}

fn materialized_edge_row(
    strand: &fabric_model::materialized::MvStrand,
    connector_to_port: &HashMap<fabric_model::connector_id::ConnectorId, String>,
) -> fabric_graph::Result<EdgeBatchRow> {
    let a_port = connector_to_port
        .get(&strand.end_a.connector_id)
        .ok_or_else(|| {
            builder_error(format!(
                "Connector '{}' is not bound to a port",
                strand.end_a.connector_id
            ))
        })?;
    let b_port = connector_to_port
        .get(&strand.end_b.connector_id)
        .ok_or_else(|| {
            builder_error(format!(
                "Connector '{}' is not bound to a port",
                strand.end_b.connector_id
            ))
        })?;
    // RT-ARCH-794: an explicitly unknown length lowers to an unknown edge.
    let length = strand
        .length_m
        .map(|length_m| {
            fabric_model::numeric::positive_exact_length(length_m).ok_or_else(|| {
                builder_error(format!(
                    "cable '{}' length {length_m}m is not a positive whole-nanometer value",
                    strand.cable_id
                ))
            })
        })
        .transpose()?;
    let strand_index = u16::from(strand.index);
    let a_vertex = VertexId::from_path(a_port);
    let b_vertex = VertexId::from_path(b_port);
    let row = EdgeBatchRow::new(
        EdgeId::from_vertices(a_vertex, b_vertex, strand_index),
        a_vertex,
        b_vertex,
        strand_index,
        length.map_or(0, fabric_model::Length::nm),
    );
    Ok(if length.is_none() {
        row.with_unknown_length()
    } else {
        row
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RT-ARCH-766 F3a: electrical cage connectors lower to GraphIR capacity
    /// through the catalog (GraphIR stores capacity only).
    #[test]
    fn electrical_connectors_lower_to_graph_capacity() {
        let mut fabric = FabricDef::new("dac");
        for end in ["a", "b"] {
            fabric.connectors.push(fabric_model::ConnectorDef {
                authored_cable_id: None,
                id: fabric_model::connector_id::ConnectorId::Opaque(format!("dac/{end}").into()),
                connector_type: "Osfp".into(),
                bind_port: None,
                parent: None,
                parent_index: None,
                position: None,
                mate_key: Some("dac".into()),
                bundle_name: None,
                label: None,
                label_positions: None,
                length_m: None,
                part: None,
                medium: Some(fabric_model::CableMedium::Copper),
            });
        }
        validate_connector_conversion(&fabric).unwrap_or_else(|error| panic!("{error}"));
        let plan = connector_backed_plan(&fabric).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!((plan.edges, plan.cables), (16, 1));
    }

    #[test]
    fn graph_row_cardinality_rejects_u32_vertex_overflow() {
        // RT-ARCH-049 made count-only switches invalid lowering input, so the
        // former integration probe can no longer reach this arithmetic with an
        // u32::MAX scalar count. Exercise the dense-row guard directly.
        let mut cardinality = GraphLoweringCardinality::default();
        cardinality
            .checked_add_vertices(u64::from(u32::MAX))
            .expect("u32::MAX rows fit the dense index");
        let error = cardinality
            .checked_add_vertices(1)
            .expect_err("one more row exceeds GraphIR's u32 row space")
            .to_string();
        assert!(error.contains("vertex cardinality"), "{error}");
        assert!(error.contains("u32"), "{error}");
        let error = checked_graph_row_addition(u64::MAX, 1, "edge")
            .expect_err("u64 overflow is checked")
            .to_string();
        assert!(error.contains("overflows u64"), "{error}");
    }

    #[derive(Default)]
    struct BatchProbe {
        owned_edge_calls: usize,
        batch_calls: usize,
        rows: usize,
        cable_name: String,
        segments: Vec<String>,
    }

    impl EdgeSink for BatchProbe {
        fn add_vertex(&mut self, _id: VertexId, _attrs: VertexAttrs) -> fabric_graph::Result<()> {
            Ok(())
        }

        fn add_edge(
            &mut self,
            _id: EdgeId,
            _a: VertexId,
            _b: VertexId,
            _attrs: fabric_graph::EdgeAttrs,
        ) -> fabric_graph::Result<()> {
            self.owned_edge_calls += 1;
            Ok(())
        }

        fn add_edge_batch(
            &mut self,
            cable: EdgeCableEvidence<'_>,
            rows: &mut dyn Iterator<Item = EdgeBatchRow>,
        ) -> fabric_graph::Result<()> {
            self.batch_calls += 1;
            self.cable_name = cable.cable_name.to_string();
            self.segments = cable
                .segment_cable_names
                .iter()
                .map(|segment| (*segment).to_string())
                .collect();
            self.rows += rows.count();
            Ok(())
        }

        fn vertices_complete(&mut self) -> fabric_graph::Result<()> {
            Ok(())
        }

        fn finish(&mut self) -> fabric_graph::Result<fabric_graph::builder::GraphMetadata> {
            unreachable!("the lowering boundary does not finish an externally owned sink")
        }
    }

    fn connection_with_segments(segments: &[&str]) -> fabric_model::ConnectionDef {
        fabric_model::ConnectionDef {
            src_path: "source".into(),
            dst_path: "target".into(),
            positions: 1,
            length_nm: Some(fabric_model::Length::from_cm(1).unwrap()),
            length_unknown: None,
            cable_name: None,
            segment_cable_ids: segments.iter().map(|segment| (*segment).into()).collect(),
            bundle_name: None,
            medium: fabric_model::CableMedium::Fiber,
            mate_key: None,
            polarity: None,
        }
    }

    #[test]
    fn connector_conversion_preserves_catalog_capacity() {
        let catalog = fabric_model::breakout::default_connector_catalog();
        let connector = |connector_type: &str| fabric_model::ConnectorDef {
            authored_cable_id: None,
            id: fabric_model::connector_id::ConnectorId::Opaque("c".to_owned().into()),
            connector_type: connector_type.into(),
            bind_port: None,
            parent: None,
            parent_index: None,
            position: None,
            mate_key: None,
            bundle_name: None,
            label: None,
            label_positions: None,
            length_m: None,
            part: None,
            medium: None,
        };
        let mut expected: Vec<(String, u8)> = catalog
            .iter()
            .map(|(name, profile)| (name.clone(), profile.position_count))
            .collect();
        expected.push(("Strands48".into(), 48));
        for (name, positions) in expected {
            let capacity = graph_connector_capacity(&connector(&name), &catalog).unwrap();
            assert_eq!(capacity, positions, "{name}");
            assert_eq!(
                GraphConnectorType::from_capacity(capacity).capacity(),
                positions,
                "{name}"
            );
        }
        assert!(graph_connector_capacity(&connector("OsfpXd"), &catalog).is_err());
    }

    #[test]
    fn switch_port_type_uses_typed_auxiliary_kind_not_tier_label() {
        assert_eq!(
            switch_node_type(
                Some(fabric_model::SwitchTierRole::Leaf),
                Some(&NodeKind::NvSwitch)
            ),
            NodeType::NvSwitchPort,
        );
        assert_eq!(
            switch_node_type(None, None),
            NodeType::GenericPort,
            "a switch without typed tier identity is a generic switch port",
        );
        assert_eq!(
            switch_node_type(
                Some(fabric_model::SwitchTierRole::Leaf),
                Some(&NodeKind::Gpu)
            ),
            NodeType::GenericPort,
            "typed auxiliary devices must not inherit fabric-tier semantics",
        );
    }

    #[test]
    fn connection_strands_use_one_borrowed_cable_batch_without_owned_edge_attrs() {
        let mut fabric = FabricDef::default();
        let mut connection = connection_with_segments(&["patch-b", "patch-a"]);
        connection.positions = 4;
        fabric.connections.push(connection);
        let mut sink = BatchProbe::default();

        let internal = fabric.internal_graph().unwrap();
        lower_fabric_contents(
            &NvlinkProjectionContext::new(&fabric),
            &internal,
            physical_edge_source(&fabric),
            &mut sink,
        )
        .unwrap();

        assert_eq!(sink.batch_calls, 1);
        assert_eq!(sink.rows, 4);
        assert_eq!(sink.owned_edge_calls, 0);
        assert_eq!(
            sink.cable_name,
            "computwin.graph.failure-domain.segment-set.v1|2|7:patch-a|7:patch-b"
        );
        assert_eq!(sink.segments, ["patch-a", "patch-b"]);
    }

    #[test]
    fn multisegment_failure_domain_is_order_independent_and_length_prefixed() {
        let forward_connection = connection_with_segments(&["patch-a", "trunk", "patch-b"]);
        let reverse_connection = connection_with_segments(&["patch-b", "trunk", "patch-a"]);
        let forward = graph_failure_domain_identity(&forward_connection).unwrap();
        let reverse = graph_failure_domain_identity(&reverse_connection).unwrap();

        assert_eq!(
            forward.failure_domain_identity,
            reverse.failure_domain_identity
        );
        assert_eq!(forward.authored_segments, reverse.authored_segments);
        assert_eq!(
            forward.failure_domain_identity,
            "computwin.graph.failure-domain.segment-set.v1|3|7:patch-a|7:patch-b|5:trunk"
        );
        assert_eq!(forward.authored_segments, ["patch-a", "patch-b", "trunk"]);
    }

    #[test]
    fn duplicate_segment_membership_fails_closed() {
        let error = graph_failure_domain_identity(&connection_with_segments(&["same", "same"]))
            .expect_err("a set witness must not silently erase duplicate declarations")
            .to_string();
        assert!(
            error.contains("duplicate physical cable segment"),
            "{error}"
        );
    }

    #[test]
    fn edge_cardinality_addition_rejects_u32_overflow() {
        let mut cardinality = GraphLoweringCardinality {
            num_vertices: 0,
            num_edges: u64::from(u32::MAX),
            num_cables: 0,
        };
        let error = cardinality
            .checked_add_edges(1)
            .expect_err("GraphIR cannot address an edge beyond u32 cardinality")
            .to_string();
        assert!(error.contains("edge cardinality"), "{error}");
        assert!(error.contains("u32"), "{error}");
    }

    /// Records every write `lower_fabric_to_graph` makes to its sink.
    #[derive(Default)]
    struct RecordingProbe {
        typed_identity_calls: usize,
        vertex_paths: Vec<(NodeType, String)>,
        edge_calls: usize,
        vertices_complete_calls: usize,
    }

    impl RecordingProbe {
        fn writes(&self) -> usize {
            self.typed_identity_calls
                + self.vertex_paths.len()
                + self.edge_calls
                + self.vertices_complete_calls
        }
    }

    impl EdgeSink for RecordingProbe {
        fn set_typed_identity(
            &mut self,
            _hierarchy: Vec<HierarchyNodeSpec>,
            _reachability_scope: ReachabilityScopeContract,
        ) -> fabric_graph::Result<()> {
            self.typed_identity_calls += 1;
            Ok(())
        }

        fn add_vertex(&mut self, _id: VertexId, attrs: VertexAttrs) -> fabric_graph::Result<()> {
            self.vertex_paths.push((attrs.node_type(), attrs.path));
            Ok(())
        }

        fn add_edge(
            &mut self,
            _id: EdgeId,
            _a: VertexId,
            _b: VertexId,
            _attrs: fabric_graph::EdgeAttrs,
        ) -> fabric_graph::Result<()> {
            self.edge_calls += 1;
            Ok(())
        }

        fn add_forwarding_edge(
            &mut self,
            _id: EdgeId,
            _a: VertexId,
            _b: VertexId,
            _owner: HierarchyNodeId,
        ) -> fabric_graph::Result<()> {
            self.edge_calls += 1;
            Ok(())
        }

        fn add_internal_link(
            &mut self,
            _a: VertexId,
            _b: VertexId,
            _owner: HierarchyNodeId,
            _identity: &str,
        ) -> fabric_graph::Result<()> {
            self.edge_calls += 1;
            Ok(())
        }

        fn add_edge_batch(
            &mut self,
            _cable: EdgeCableEvidence<'_>,
            rows: &mut dyn Iterator<Item = EdgeBatchRow>,
        ) -> fabric_graph::Result<()> {
            self.edge_calls += 1 + rows.count();
            Ok(())
        }

        fn vertices_complete(&mut self) -> fabric_graph::Result<()> {
            self.vertices_complete_calls += 1;
            Ok(())
        }

        fn finish(&mut self) -> fabric_graph::Result<fabric_graph::builder::GraphMetadata> {
            unreachable!("the lowering boundary does not finish an externally owned sink")
        }
    }

    fn explicit_port(index: u32, path: &str) -> fabric_model::PortDef {
        fabric_model::PortDef {
            index,
            path: path.into(),
            direction: fabric_model::PortDirection::Fabric,
        }
    }

    fn hierarchy_node(
        path: &str,
        parent: Option<&str>,
        kind: NodeKind,
        order: u32,
    ) -> fabric_model::GraphHierarchyNodeDef {
        fabric_model::GraphHierarchyNodeDef {
            local_id: format!("authored-{order}"),
            path: path.into(),
            parent_path: parent.map(Into::into),
            kind,
            logical_plane_ordinal: None,
            sibling_order: order.saturating_sub(1),
            traversal_order: order,
        }
    }

    /// RT-ARCH-049 fixture with opaque port identities (mirrors
    /// `tests/explicit_port_banks.rs`).
    fn explicit_port_bank_fabric() -> FabricDef {
        let mut fabric = FabricDef::new("explicit-port-banks");
        fabric.add_switch(SwitchDef {
            name: "display switch".into(),
            path: "sw".into(),
            tier: "leaf".into(),
            num_ports: 2,
            ports: vec![
                explicit_port(0, "switch-alpha"),
                explicit_port(1, "switch-beta"),
            ],
            ..SwitchDef::default()
        });
        fabric.add_compute(fabric_model::ComputeDef {
            name: "display compute".into(),
            path: "host".into(),
            num_nics: 1,
            ports: vec![explicit_port(0, "host-omega")],
            ..fabric_model::ComputeDef::default()
        });
        fabric.graph_hierarchy = vec![
            hierarchy_node("root", None, NodeKind::Datacenter, 0),
            hierarchy_node("sw", Some("root"), NodeKind::Switch, 1),
            hierarchy_node("host", Some("root"), NodeKind::Compute, 2),
        ];
        fabric
    }

    type BankMutation = fn(&mut FabricDef);

    /// The RT-ARCH-049 invalid-bank cases, each with its expected diagnostic.
    fn invalid_port_bank_cases() -> Vec<(&'static str, BankMutation, &'static str)> {
        vec![
            (
                "count-only switch",
                |fabric| fabric.switches[0].ports.clear(),
                "explicit PortDef",
            ),
            (
                "partial switch bank",
                |fabric| fabric.switches[0].ports.truncate(1),
                "explicit PortDef",
            ),
            (
                "surplus bank contradicting num_ports",
                |fabric| fabric.switches[0].num_ports = 1,
                "explicit PortDef",
            ),
            (
                "duplicate index",
                |fabric| fabric.switches[0].ports[1].index = 0,
                "duplicate PortDef index",
            ),
            (
                "out-of-range index",
                |fabric| fabric.switches[0].ports[1].index = 2,
                "outside",
            ),
            (
                "duplicate path within a bank",
                |fabric| fabric.switches[0].ports[1].path = "switch-alpha".into(),
                "duplicate PortDef path",
            ),
            (
                "one path claimed by two owners",
                |fabric| fabric.computes[0].ports[0].path = "switch-beta".into(),
                "duplicate PortDef path",
            ),
            (
                "empty path",
                |fabric| fabric.switches[0].ports[0].path.clear(),
                "empty PortDef path",
            ),
            (
                "NIC count mismatch",
                |fabric| fabric.computes[0].num_nics = 2,
                "explicit PortDef",
            ),
            (
                "NVLink count mismatch",
                |fabric| fabric.computes[0].num_nvlink_ports = 1,
                "explicit PortDef",
            ),
            (
                "grouped count-only switch",
                |fabric| {
                    let mut switch = fabric.switches.remove(0);
                    switch.ports.clear();
                    fabric.groups.push(fabric_model::GroupDef {
                        name: "group".into(),
                        switches: vec![switch],
                        computes: Vec::new(),
                    });
                },
                "explicit PortDef",
            ),
        ]
    }

    #[test]
    fn explicit_banks_lower_one_sink_vertex_per_port_def() {
        // Positive control: the probe observes real writes for a valid bank,
        // so the zero-write assertions below are not vacuous.
        let mut sink = RecordingProbe::default();
        lower_fabric_to_graph(
            &explicit_port_bank_fabric(),
            ReachabilityScopeContract::Global,
            &mut sink,
        )
        .expect("complete explicit banks lower");
        assert_eq!(sink.typed_identity_calls, 1);
        let mut endpoints: Vec<&str> = sink
            .vertex_paths
            .iter()
            .filter(|(node_type, _)| *node_type != NodeType::CrossbarPort)
            .map(|(_, path)| path.as_str())
            .collect();
        endpoints.sort_unstable();
        assert_eq!(endpoints, ["host-omega", "switch-alpha", "switch-beta"]);
        assert!(
            sink.vertex_paths
                .iter()
                .all(|(_, path)| !path.contains(".p")),
            "lowering synthesized a `.pN` identity: {:?}",
            sink.vertex_paths
        );
    }

    #[test]
    fn shared_projection_does_not_bypass_port_banks_or_write_before_rejection() {
        for (case, mutate, needle) in invalid_port_bank_cases() {
            let mut fabric = explicit_port_bank_fabric();
            mutate(&mut fabric);
            let context = NvlinkProjectionContext::new(&fabric);
            context.nvlink_projection().unwrap();
            let error = graph_lowering_cardinality_with_projection(&context).unwrap_err();
            assert!(error.to_string().contains(needle), "{case}: {error}");
            let mut sink = RecordingProbe::default();
            let error = lower_fabric_to_graph_with_projection(
                &context,
                ReachabilityScopeContract::Global,
                &mut sink,
            )
            .unwrap_err();
            assert!(error.to_string().contains(needle), "{case}: {error}");
            assert_eq!(sink.writes(), 0, "{case}");
        }
    }

    #[test]
    fn lazy_projection_preserves_graph_precheck_error_order() {
        let mut fabric = explicit_port_bank_fabric();
        fabric.internal_topology = Some(Default::default());
        assert!(fabric.nvlink_projection().is_err());
        fabric.switches[0].ports[1].index = 0;
        let context = NvlinkProjectionContext::new(&fabric);
        let error = graph_lowering_cardinality_with_projection(&context).unwrap_err();
        assert!(
            error.to_string().contains("duplicate PortDef index"),
            "{error}"
        );
        let mut sink = RecordingProbe::default();
        let error = lower_fabric_to_graph_with_projection(
            &context,
            ReachabilityScopeContract::Global,
            &mut sink,
        )
        .unwrap_err();
        assert!(
            error.to_string().contains("duplicate PortDef index"),
            "{error}"
        );
        assert_eq!(sink.writes(), 0);
    }

    #[test]
    fn projection_failure_keeps_graph_identity_before_vertex_writes() {
        let mut fabric = explicit_port_bank_fabric();
        fabric.internal_topology = Some(Default::default());
        assert!(fabric.nvlink_projection().is_err());
        let context = NvlinkProjectionContext::new(&fabric);
        let mut sink = RecordingProbe::default();
        lower_fabric_to_graph_with_projection(
            &context,
            ReachabilityScopeContract::Global,
            &mut sink,
        )
        .unwrap_err();
        assert_eq!(sink.typed_identity_calls, 1);
        assert_eq!(sink.writes(), 1);
    }

    #[test]
    fn invalid_port_banks_are_rejected_by_lowering_before_any_sink_write() {
        // `lower_fabric_to_graph` must reject each invalid bank on its own,
        // with no capacity plan involved and before any sink write. Every case
        // is checked so a regression reports each affected case.
        let mut failures = Vec::new();
        for (case, mutate, needle) in invalid_port_bank_cases() {
            let mut fabric = explicit_port_bank_fabric();
            mutate(&mut fabric);
            let mut sink = RecordingProbe::default();
            match lower_fabric_to_graph(&fabric, ReachabilityScopeContract::Global, &mut sink) {
                Ok(()) => failures.push(format!("{case}: lowered ({} sink writes)", sink.writes())),
                Err(error) if !error.to_string().contains(needle) => {
                    failures.push(format!("{case}: wrong rejection: {error}"))
                }
                Err(_) if sink.writes() != 0 => failures.push(format!(
                    "{case}: rejected after {} sink writes",
                    sink.writes()
                )),
                Err(_) => {}
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn invalid_port_banks_have_no_lowering_cardinality() {
        let mut failures = Vec::new();
        for (case, mutate, needle) in invalid_port_bank_cases() {
            let mut fabric = explicit_port_bank_fabric();
            mutate(&mut fabric);
            match graph_lowering_cardinality(&fabric) {
                Ok(plan) => failures.push(format!("{case}: planned {plan:?}")),
                Err(error) if !error.to_string().contains(needle) => {
                    failures.push(format!("{case}: wrong rejection: {error}"))
                }
                Err(_) => {}
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}

fn graph_medium(medium: fabric_model::CableMedium) -> fabric_graph::physical::CableMedium {
    match medium {
        fabric_model::CableMedium::Fiber => fabric_graph::physical::CableMedium::Fiber,
        fabric_model::CableMedium::Copper => fabric_graph::physical::CableMedium::Copper,
    }
}
