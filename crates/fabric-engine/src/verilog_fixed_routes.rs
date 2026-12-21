//! Authored facility geometry and exact physical connector/route obligations.
//! Captured pin bindings are producer context, not independent HDL refinement.
use crate::{verilog::BoundComponents, verilog_hops::TerminalBindingEvidence};
use anyhow::{ensure, Context, Result};
use fabric_model::connector_id::ConnectorId;
use fabric_model::{CableRouteAssignment, FabricDef, PhysicalContext, PositionDef};
use fabric_verilog::{
    constraints::{ConstraintProperty as P, ConstraintSet, ConstraintValue, ObjectKind},
    elaborate::ElaboratedDesign,
    identity::escape,
    specification::{ComponentKind, TerminalBinding},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Exact selected pin bindings required to reproject authored connector positions.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PhysicalRouteContext {
    pub pins: BTreeMap<String, TerminalBindingEvidence>,
}
pub(crate) fn relevant(property: P) -> bool {
    matches!(
        property,
        P::ConnectorPositionMm
            | P::RoutePolicy
            | P::RouteSegments
            | P::RequiredRoute
            | P::PreferredRoute
    )
}
fn context(components: &BoundComponents) -> Result<Option<PhysicalContext>> {
    Ok(owned_context(components)?.map(|(_, context)| context))
}
fn owned_context(components: &BoundComponents) -> Result<Option<(String, PhysicalContext)>> {
    let mut result = None;
    for (owner, bound) in components {
        if let Some(value) = &bound.specification.physical_context {
            ensure!(
                bound.specification.kind == ComponentKind::Datacenter,
                "physical context requires a Datacenter owner"
            );
            ensure!(
                result.is_none(),
                "only one explicit world physical context is supported"
            );
            value.validate().map_err(anyhow::Error::msg)?;
            result = Some((owner.clone(), value.clone()));
        }
    }
    Ok(result)
}
/// The pins the `RT_CONNECTOR_POSITION_MM` clauses name.
pub(crate) fn required_pins(constraints: &ConstraintSet) -> BTreeSet<&str> {
    constraints
        .obligations
        .iter()
        .filter(|o| o.property == P::ConnectorPositionMm)
        .map(|o| o.target.as_str())
        .collect()
}

/// The pin bindings one instance contributes to `captured`: the selectors of its interfaces that a
/// clause names. The flat loop calls it per instance of the design and the term track once for
/// the owner each clause names, so one function decides what a selector means.
pub(crate) fn capture_instance<'t>(
    captured: &mut PhysicalRouteContext,
    required: &BTreeSet<&str>,
    owner: &str,
    path: &fabric_verilog::identity::HierarchyPath,
    ports: &BTreeMap<String, fabric_verilog::elaborate::Port>,
    component: &fabric_verilog::specification::BoundSpecification,
    terminals_of: impl Fn(&str) -> Option<&'t Vec<String>>,
) -> Result<()> {
    for (interface, port) in ports {
        if !component.specification.interfaces.contains_key(interface) {
            continue;
        }
        let Some(terminals) = terminals_of(interface) else {
            continue;
        };
        for (position, terminal) in terminals.iter().enumerate() {
            let ordinal = if port.upto == 0 {
                position
            } else {
                terminals.len() - 1 - position
            };
            let index = port
                .offset
                .checked_add(i64::try_from(ordinal)?)
                .context("HDL pin index overflow")?;
            let base = format!("{owner}/{}", escape(interface));
            let mut selectors = vec![(format!("{base}[{index}]"), Some(index))];
            if terminals.len() == 1 {
                selectors.push((base, None));
            }
            for (selector, hdl_index) in selectors {
                if required.contains(selector.as_str()) {
                    captured.pins.insert(
                        selector,
                        TerminalBindingEvidence {
                            owner: path.clone(),
                            interface: interface.clone(),
                            position,
                            hdl_index,
                            terminal: terminal.clone(),
                        },
                    );
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn apply(
    design: &ElaboratedDesign,
    components: &BoundComponents,
    constraints: &ConstraintSet,
    bindings: &crate::verilog_constraints::PortBindings,
    fabric: &mut FabricDef,
) -> Result<PhysicalRouteContext> {
    let required = required_pins(constraints);
    let mut captured = PhysicalRouteContext::default();
    if !required.is_empty() {
        for instance in &design.instances {
            let owner = instance.path.canonical();
            let Some(component) = components.get(&owner) else {
                continue;
            };
            capture_instance(
                &mut captured,
                &required,
                &owner,
                &instance.path,
                &design.modules[&instance.module_type].ports,
                component,
                |interface| bindings.get(&(owner.clone(), interface.to_owned())),
            )?;
        }
    }
    apply_captured(components, constraints, captured, fabric, None)
}

/// The physical context, connector positions and route assignments of the clauses, written into
/// `fabric`, given the pin bindings `captured`. `components` holds at least the instances the
/// clauses and the context name, `fabric` at least the connectors of the cables the clauses name:
/// the flat lowering gives every instance and connector, the term track only those.
pub(crate) fn apply_captured(
    components: &BoundComponents,
    constraints: &ConstraintSet,
    captured: PhysicalRouteContext,
    fabric: &mut FabricDef,
    bound_geometry: Option<&FabricDef>,
) -> Result<PhysicalRouteContext> {
    if let Some((owner, geometry)) = owned_context(components)? {
        let (classes, trunks) = mechanics(&owner, &geometry, components)?;
        fabric.facility = Some(geometry.facility);
        fabric.pathways = geometry.pathways;
        fabric.route_policies = geometry.route_policies;
        fabric.cable_classes = classes;
        fabric.trunk_overrides = trunks;
    }
    // Explicitly permitted routes of the current resolution candidate.
    let chosen = crate::verilog_route_choice::select(constraints, components)?;
    let projection = project(&captured, components, constraints, fabric, &chosen)?;
    for connector in &mut fabric.connectors {
        connector.position = projection.positions.get(&connector.id).copied();
    }
    let assignments = complete_assignments(
        constraints,
        fabric,
        projection.assignments,
        projection.to_select,
    )?;
    fabric.cable_route_assignments = assignments;
    assess(
        constraints,
        fabric,
        &projection.positioned_by,
        bound_geometry.unwrap_or(fabric),
    )?;
    Ok(captured)
}
/// Fixed assignments plus the native `shortest_valid` selections, in cable
/// order. Selection reads only the fabric's authored geometry and connector
/// positions, so a reopened model re-derives the same routes.
fn complete_assignments(
    constraints: &ConstraintSet,
    fabric: &FabricDef,
    mut assignments: Vec<CableRouteAssignment>,
    to_select: Vec<(String, String)>,
) -> Result<Vec<CableRouteAssignment>> {
    for (cable_id, policy) in to_select {
        use fabric_verilog::constraint_diagnostics::{ConstraintFailure, ConstraintFailureClass};
        let clauses = constraints
            .obligations
            .iter()
            .filter(|o| relevant(o.property) && o.target == cable_id);
        match fabric_model::fixed_routes::shortest_valid_route(fabric, &cable_id, &policy)? {
            Some((pathway_segments, _)) => assignments.push(CableRouteAssignment {
                cable_id,
                policy,
                pathway_segments,
            }),
            None => {
                let positioned = fabric
                    .connectors
                    .iter()
                    .filter(|c| c.authored_cable_id.as_deref() == Some(cable_id.as_str()))
                    .all(|c| c.position.is_some());
                let message = format!(
                    "physical route {cable_id}: policy {policy} (shortest_valid) found no valid pathway route between the authored connector positions"
                );
                return Err(if positioned {
                    crate::verilog_constraints::ConstraintRejection::new(message)
                        .with_obligations(clauses, constraints)
                        .into()
                } else {
                    ConstraintFailure::message(
                        ConstraintFailureClass::IncompleteFacts,
                        format!("{message}: an end has no RT_CONNECTOR_POSITION_MM"),
                    )
                    .with_obligations(clauses, constraints)
                    .into()
                });
            }
        }
    }
    assignments.sort_by(|a, b| a.cable_id.cmp(&b.cable_id));
    Ok(assignments)
}
/// Authored connector coordinates, the exact pin clauses behind each, and
/// the cable route assignments of one candidate.
struct Projection {
    positions: HashMap<ConnectorId, PositionDef>,
    positioned_by: HashMap<ConnectorId, BTreeSet<String>>,
    assignments: Vec<CableRouteAssignment>,
    /// `(cable, policy)` pairs whose route the native router selects.
    to_select: Vec<(String, String)>,
}
fn selected_policies(
    constraints: &ConstraintSet,
    selected: &BTreeSet<String>,
) -> Vec<(String, String)> {
    constraints
        .obligations
        .iter()
        .filter(|o| o.property == P::RoutePolicy && selected.contains(&o.target))
        .filter_map(|o| match &o.value {
            ConstraintValue::Text(policy) => Some((o.target.clone(), policy.clone())),
            _ => None,
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}
/// Connectors found by id (cable terminals) or by bound outer port (device terminals). Each
/// index is built on first use and shared by every clause, not scanned per clause.
struct ConnectorLookup<'a> {
    connectors: &'a [fabric_model::ConnectorDef],
    by_id: std::cell::OnceCell<HashMap<&'a ConnectorId, Vec<&'a fabric_model::ConnectorDef>>>,
    by_bind_port: std::cell::OnceCell<HashMap<&'a str, Vec<&'a fabric_model::ConnectorDef>>>,
    /// Connectors visited while building indexes (the guard for RT-ARCH-760).
    visited: std::cell::Cell<usize>,
}

impl<'a> ConnectorLookup<'a> {
    fn new(fabric: &'a FabricDef) -> Self {
        Self {
            connectors: &fabric.connectors,
            by_id: Default::default(),
            by_bind_port: Default::default(),
            visited: Default::default(),
        }
    }

    fn find(&self, cable: bool, terminal: &str) -> &[&'a fabric_model::ConnectorDef] {
        let found = if cable {
            self.by_id
                .get_or_init(|| {
                    let mut map = HashMap::<&ConnectorId, Vec<_>>::new();
                    for c in self.connectors {
                        self.visited.set(self.visited.get() + 1);
                        map.entry(&c.id).or_default().push(c);
                    }
                    map
                })
                .get(&ConnectorId::Opaque(terminal.into()))
        } else {
            self.by_bind_port
                .get_or_init(|| {
                    let mut map = HashMap::<&str, Vec<_>>::new();
                    for c in self.connectors {
                        self.visited.set(self.visited.get() + 1);
                        if let Some(port) = c.bind_port.as_deref() {
                            map.entry(port).or_default().push(c);
                        }
                    }
                    map
                })
                .get(terminal)
        };
        found.map_or(&[], Vec::as_slice)
    }
}

fn project(
    captured: &PhysicalRouteContext,
    components: &BoundComponents,
    constraints: &ConstraintSet,
    fabric: &FabricDef,
    chosen: &BTreeMap<String, Vec<String>>,
) -> Result<Projection> {
    let relevant_clauses = constraints
        .obligations
        .iter()
        .filter(|o| relevant(o.property))
        .collect::<Vec<_>>();
    if !relevant_clauses.is_empty() {
        ensure!(
            context(components)?.is_some(),
            "physical route obligations require explicit world physical context: add a `physical_context` (rooms and pathways) to the world specification"
        );
    }
    let lookup = ConnectorLookup::new(fabric);
    let mut positions = HashMap::<ConnectorId, PositionDef>::new();
    let mut positioned_by = HashMap::<ConnectorId, BTreeSet<String>>::new();
    let mut seen_pins = BTreeSet::new();
    let mut policies = BTreeMap::new();
    let mut segments = BTreeMap::new();
    for clause in relevant_clauses {
        match (&clause.property, &clause.value) {
            (
                P::ConnectorPositionMm,
                ConstraintValue::PositionNm {
                    coordinates_nm: coordinates,
                },
            ) => {
                ensure!(
                    clause.kind == ObjectKind::Pin,
                    "connector position requires an exact pin"
                );
                ensure!(
                    coordinates
                        .iter()
                        .all(|v| (-4_503_599_627_370_495..=4_503_599_627_370_495).contains(v)),
                    "connector coordinate outside exact nanometer projection range"
                );
                let binding = captured
                    .pins
                    .get(&clause.target)
                    .context("connector position pin has no exact supported physical binding")?;
                seen_pins.insert(clause.target.clone());
                let owner = binding.owner.canonical();
                let component = components
                    .get(&owner)
                    .context("missing connector pin owner")?;
                let interface = component
                    .specification
                    .interfaces
                    .get(&binding.interface)
                    .context("missing connector interface")?;
                let base = format!("{owner}/{}", escape(&binding.interface));
                ensure!(
                    binding
                        .hdl_index
                        .map_or(base.clone(), |i| format!("{base}[{i}]"))
                        == clause.target,
                    "connector pin identity mismatch"
                );
                ensure!(
                    binding.position < interface.binding.width(),
                    "connector pin position outside interface"
                );
                if binding.hdl_index.is_none() {
                    ensure!(
                        interface.binding.width() == 1,
                        "unindexed vector position is ambiguous"
                    );
                }
                match &interface.binding {
                    TerminalBinding::Fixed { terminals } => ensure!(
                        terminals[binding.position] == binding.terminal,
                        "connector pin differs from fixed terminal mapping"
                    ),
                    TerminalBinding::Template { .. } => {
                        anyhow::bail!("an unexpanded terminal template reached the engine")
                    }
                    TerminalBinding::Pool { .. } => anyhow::bail!(
                        "connector positions require explicit fixed terminal bindings"
                    ),
                }
                let terminal = format!("{owner}/{}", escape(&binding.terminal));
                // A specified exported interface is accepted only when lowering retained
                // this exact terminal as one physical connector's bound outer port.
                // Both lookups are built once for all clauses, not scanned per clause.
                let matches = lookup.find(
                    component.specification.kind == ComponentKind::Cable,
                    &terminal,
                );
                ensure!(matches.len()==1, "connector pin must identify exactly one realized physical connector; unmapped or ambiguous exported pins are unsupported");
                let [x, y, z] = coordinates.map(fabric_model::numeric::nanometers_to_meters);
                let position = PositionDef { x, y, z };
                positioned_by
                    .entry(matches[0].id.clone())
                    .or_default()
                    .insert(clause.target.clone());
                if let Some(old) = positions.insert(matches[0].id.clone(), position) {
                    ensure!(
                        old.exact_finite_key() == position.exact_finite_key(),
                        "conflicting connector coordinates"
                    );
                }
            }
            (P::RoutePolicy, ConstraintValue::Text(value)) => {
                cable_target(components, clause.kind, &clause.target)?;
                ensure!(!value.is_empty(), "route policy identity must be nonempty");
                if let Some(old) = policies.insert(clause.target.clone(), value.clone()) {
                    ensure!(old == *value, "conflicting route policies");
                }
            }
            (P::RouteSegments, ConstraintValue::Alternatives(value)) => {
                cable_target(components, clause.kind, &clause.target)?;
                ensure!(
                    !value.is_empty()
                        && value.iter().all(|v| !v.is_empty())
                        && value.iter().collect::<BTreeSet<_>>().len() == value.len(),
                    "route requires distinct nonempty ordered segments"
                );
                if let Some(old) = segments.insert(clause.target.clone(), value.clone()) {
                    ensure!(old == *value, "conflicting ordered route segments");
                }
            }
            // Permitted routes and their ranking are resolved by verilog_route_choice;
            // the selected route arrives in `chosen` and is checked like a fixed one.
            (P::RequiredRoute | P::PreferredRoute, ConstraintValue::Alternatives(_)) => {
                cable_target(components, clause.kind, &clause.target)?;
            }
            (property, value) => anyhow::bail!(
                "incorrect typed physical route obligation: {} = {value:?}",
                property.name()
            ),
        }
    }
    ensure!(
        seen_pins == captured.pins.keys().cloned().collect(),
        "extraneous captured connector pin binding"
    );
    if crate::verilog_route_choice::has_permitted_routes(constraints) {
        ensure!(
            !fabric
                .pathways
                .iter()
                .flat_map(|p| &p.segments)
                .filter_map(|s| s.id.as_deref())
                .any(|id| id.chars().any(char::is_whitespace)),
            "permitted routes cannot name pathway segment identities containing whitespace"
        );
    }
    for (cable_id, route) in chosen {
        ensure!(
            segments.insert(cable_id.clone(), route.clone()).is_none(),
            "permitted route on {cable_id} conflicts with an explicit route pin"
        );
    }
    use fabric_model::physical::RouteObjective;
    let objective_of = |policy_id: &str| {
        fabric
            .route_policies
            .iter()
            .find(|p| p.id == policy_id)
            .map(|p| p.objective)
    };
    // A `shortest_valid` policy without explicit segments asks the native
    // pathway router to select the route (RT-ARCH-796); every other cable
    // needs both companions.
    let selected: BTreeSet<String> = policies
        .iter()
        .filter(|(cable, policy)| {
            !segments.contains_key(*cable)
                && objective_of(policy) == Some(RouteObjective::ShortestValid)
        })
        .map(|(cable, _)| cable.clone())
        .collect();
    ensure!(
        policies
            .keys()
            .filter(|cable| !selected.contains(*cable))
            .eq(segments.keys()),
        "RT_ROUTE_POLICY and RT_ROUTE_SEGMENTS (or a resolved RT_REQUIRED_ROUTE) are required companions on each exact physical cable, unless the policy objective is shortest_valid"
    );
    // Manual routes are inspected as authored and shortest_valid routes are
    // selected or checked for optimality. The capacity-aware objectives are
    // not implemented, so naming one is an input error, not missing facts.
    // Unknown policy identities keep the validator's error.
    for (cable_id, policy_id) in &policies {
        if let Some(objective) = objective_of(policy_id) {
            if !matches!(
                objective,
                RouteObjective::Manual | RouteObjective::ShortestValid
            ) {
                let objective = serde_json::to_value(objective)
                    .ok()
                    .and_then(|value| value.as_str().map(str::to_owned))
                    .unwrap_or_else(|| format!("{objective:?}"));
                anyhow::bail!(
                    "RT_ROUTE_POLICY {policy_id} on {cable_id}: objective \"{objective}\" is not implemented; use \"manual\" with RT_ROUTE_SEGMENTS, or \"shortest_valid\""
                );
            }
        }
    }
    let assignments = policies
        .into_iter()
        .filter(|(cable_id, _)| !selected.contains(cable_id))
        .map(|(cable_id, policy)| CableRouteAssignment {
            pathway_segments: segments.remove(&cable_id).expect("checked matching keys"),
            cable_id,
            policy,
        })
        .collect();
    let to_select = selected_policies(constraints, &selected);
    Ok(Projection {
        positions,
        positioned_by,
        assignments,
        to_select,
    })
}
fn cable_target(components: &BoundComponents, kind: ObjectKind, target: &str) -> Result<()> {
    ensure!(
        kind == ObjectKind::Cell
            && components
                .get(target)
                .is_some_and(|c| c.specification.kind == ComponentKind::Cable),
        "physical route target must be an exact specified Cable cell"
    );
    Ok(())
}
fn assess(
    constraints: &ConstraintSet,
    fabric: &FabricDef,
    positioned_by: &HashMap<ConnectorId, BTreeSet<String>>,
    bound_geometry: &FabricDef,
) -> Result<()> {
    assess_assigned_routes(constraints, fabric)?;
    straight_line_reach(constraints, fabric, positioned_by, bound_geometry)
}

pub(crate) fn assess_assigned_routes(
    constraints: &ConstraintSet,
    fabric: &FabricDef,
) -> Result<()> {
    use fabric_model::materialized::MvRouteStatus;
    use fabric_verilog::constraint_diagnostics::{ConstraintFailure, ConstraintFailureClass};
    let (routes, _) = fabric_model::fixed_routes::assess(fabric)?;
    for route in routes {
        let clauses = constraints
            .obligations
            .iter()
            .filter(|o| relevant(o.property) && o.target == route.cable_id);
        let message = format!(
            "physical route {}: {}",
            route.cable_id,
            route.violations.join("; ")
        );
        match route.status {
            MvRouteStatus::Valid => {}
            MvRouteStatus::Blocked | MvRouteStatus::Invalid => {
                let error = crate::verilog_constraints::ConstraintRejection::new(message)
                    .with_obligations(clauses, constraints)
                    .into();
                if constraints.obligations.iter().any(|clause| {
                    clause.target == route.cable_id
                        && (clause.property == P::RequiredRoute
                            || (clause.property == P::RouteSegments
                                && crate::verilog_link_requests::fixed_route_stock_proved()))
                }) {
                    crate::verilog_link_requests::record_checked_stock_rejection(
                        &route.cable_id,
                        &error,
                    );
                }
                return Err(error);
            }
            _ => {
                return Err(ConstraintFailure::message(
                    ConstraintFailureClass::IncompleteFacts,
                    message,
                )
                .with_obligations(clauses, constraints)
                .into())
            }
        }
    }
    Ok(())
}

/// A cable is never shorter than the straight-line distance between its ends.
/// Each end is located by the shared [`CableReachIndex`]: an authored
/// connector position is a point, otherwise the placed envelope of the end's
/// rack bounds it (RT-ARCH-754). Strand-form cable assemblies are bounded by
/// their farthest located mated strand pair. For a cable without an assigned
/// route this lower bound is the only geometric claim: a shorter known stock
/// is a hard contradiction naming the position clauses behind each end, while
/// a sufficient stock leaves routing unassessed and never becomes a route. An
/// assigned route is assessed above against its own, never shorter, length.
/// An unlocated end or unknown stock makes no claim.
///
/// [`CableReachIndex`]: fabric_model::cable_reach::CableReachIndex
/// Whether an `RT_POSITION_MM` or `RT_ROTATION_DEG` clause on `target` contributes to the position of one of `racks`: the
/// rack itself or a cell above it, whose position is the frame of the positions authored below it.
fn positions_rack(target: &str, racks: &BTreeSet<String>) -> bool {
    racks.iter().any(|rack| {
        rack == target
            || rack
                .strip_prefix(target)
                .is_some_and(|rest| rest.starts_with('/'))
    })
}

/// The words of one end inside a rack envelope (shared by the flat reach and the term fold of
/// `build::rack_reach`, RT-ARCH-1021).
pub(crate) fn describe_rack_end(
    what: &str,
    rack: &str,
    center_nm: [i64; 3],
    envelope: fabric_model::RackEnvelopeMm,
) -> String {
    use fabric_model::length::format_signed;
    use fabric_model::LengthUnit::Millimeters;
    format!(
        "{what} inside the rack envelope of rack {rack} (RT_POSITION_MM {{{} {} {}}}, {} x {} x {} mm)",
        format_signed(center_nm[0], Millimeters),
        format_signed(center_nm[1], Millimeters),
        format_signed(center_nm[2], Millimeters),
        envelope.width_mm,
        envelope.depth_mm,
        envelope.height_mm
    )
}

/// The words of a cable whose authored stock is shorter than the straight-line distance between
/// its two located ends, `a` and `b` being the words of each end.
pub(crate) fn reach_message(
    cable: &str,
    stock: fabric_model::Length,
    span: fabric_model::Length,
    a: &str,
    b: &str,
) -> String {
    format!(
        "physical reach {cable}: authored cable stock {stock} is shorter than the {span} minimum straight-line distance between {a} and {b}"
    )
}

pub(crate) fn straight_line_reach(
    constraints: &ConstraintSet,
    fabric: &FabricDef,
    positioned_by: &HashMap<ConnectorId, BTreeSet<String>>,
    bound_geometry: &FabricDef,
) -> Result<()> {
    use fabric_model::cable_geometry::exact_authored_pair_length;
    use fabric_model::cable_reach::{
        minimum_reach, two_ended_cables, AssemblyReach, CableReachError, CableReachIndex, ReachEnd,
    };
    use fabric_model::length::format_signed;
    use fabric_model::LengthUnit::Millimeters;
    let routed: BTreeSet<&str> = fabric
        .cable_route_assignments
        .iter()
        .map(|a| a.cable_id.as_str())
        .collect();
    let index = CableReachIndex::build(bound_geometry)?;
    // The source clauses that located one end.
    let clauses_of =
        |end: &ReachEnd, pins: &mut BTreeSet<String>, racks: &mut BTreeSet<String>| match end {
            ReachEnd::Exact { connector, .. } => pins.extend(
                positioned_by
                    .get(&connector.id)
                    .into_iter()
                    .flatten()
                    .cloned(),
            ),
            ReachEnd::Rack { rack, .. } => {
                racks.insert(rack.id.clone());
            }
            // A derived point rests on the rack position and the device's U.
            ReachEnd::Derived { rack, port, .. } => {
                racks.insert(rack.id.clone());
                racks.insert(
                    port.rsplit_once('/')
                        .map_or(*port, |(device, _)| device)
                        .to_owned(),
                );
            }
        };
    let describe = |what: String, end: &ReachEnd| match end {
        ReachEnd::Exact { nm, .. } => {
            format!(
                "{what} at authored position {{{} {} {}}} mm",
                format_signed(nm[0], Millimeters),
                format_signed(nm[1], Millimeters),
                format_signed(nm[2], Millimeters)
            )
        }
        ReachEnd::Derived { rack, nm, port } => {
            format!(
                "{what} at the position derived from the authored face geometry of port {port} in rack {} {{{} {} {}}} mm",
                rack.id,
                format_signed(nm[0], Millimeters),
                format_signed(nm[1], Millimeters),
                format_signed(nm[2], Millimeters)
            )
        }
        ReachEnd::Rack {
            rack, center_nm, ..
        } => {
            let envelope = rack.envelope_mm.expect("indexed racks are enveloped");
            describe_rack_end(&what, &rack.id, *center_nm, envelope)
        }
    };
    let reject = |message: String, ends: [&ReachEnd; 2]| -> anyhow::Error {
        let (mut pins, mut racks) = (BTreeSet::new(), BTreeSet::new());
        for end in ends {
            clauses_of(end, &mut pins, &mut racks);
        }
        let clauses = constraints.obligations.iter().filter(|o| {
            (o.property == P::ConnectorPositionMm && pins.contains(&o.target))
                || (o.property == P::RackU && racks.contains(&o.target))
                || (crate::verilog_placement::is_frame_property(o.property)
                    && positions_rack(&o.target, &racks))
        });
        crate::verilog_constraints::ConstraintRejection::new(message)
            .with_obligations(clauses, constraints)
            .into()
    };
    let locate = |connector| {
        index
            .connector_end(connector)
            .map_err(|error| match &error {
                CableReachError::OutsideRackEnvelope { rack, .. } => {
                    let pins = positioned_by.get(&connector.id);
                    let clauses = constraints.obligations.iter().filter(|o| {
                        (o.property == P::ConnectorPositionMm
                            && pins.is_some_and(|pins| pins.contains(&o.target)))
                            || (crate::verilog_placement::is_frame_property(o.property)
                                && positions_rack(&o.target, &BTreeSet::from([rack.clone()])))
                    });
                    crate::verilog_constraints::ConstraintRejection::new(format!(
                        "physical reach: {error}"
                    ))
                    .with_obligations(clauses, constraints)
                    .into()
                }
                _ => anyhow::Error::from(error),
            })
    };
    for cable in two_ended_cables(fabric)? {
        // Every exact end must agree with its rack, routed or not.
        let ends = (locate(cable.a)?, locate(cable.b)?);
        if routed.contains(cable.id) {
            continue;
        }
        let Some(stock) = exact_authored_pair_length(cable.a, cable.b)? else {
            continue;
        };
        let (Some(a), Some(b)) = ends else {
            continue;
        };
        let reach = minimum_reach(&a, &b);
        if reach.minimum_reach() <= stock {
            continue;
        }
        let exact_positions = matches!((&a, &b), (ReachEnd::Exact { .. }, ReachEnd::Exact { .. }));
        let message = if exact_positions {
            format!(
                "physical reach {}: authored cable stock {} is shorter than the straight-line span {} between authored connector positions {} and {}",
                cable.id,
                stock,
                reach.span(),
                cable.a.id,
                cable.b.id
            )
        } else {
            reach_message(
                cable.id,
                stock,
                reach.span(),
                &describe(format!("connector {}", cable.a.id), &a),
                &describe(format!("connector {}", cable.b.id), &b),
            )
        };
        let error = reject(message, [&a, &b]);
        if exact_positions {
            crate::verilog_link_requests::record_checked_stock_rejection(cable.id, &error);
        }
        return Err(error);
    }
    for assembly in &fabric.cable_assemblies {
        if routed.contains(assembly.id.as_str()) {
            continue;
        }
        let Some(length) = assembly.length_nm else {
            continue;
        };
        // A known pair over the length rejects even when other strand pairs
        // of the same assembly are unknown.
        let AssemblyReach::Strands {
            reach: Some(reach),
            ends: Some(((ta, a), (tb, b))),
            ..
        } = index.assembly_reach(assembly)
        else {
            continue;
        };
        if reach.minimum_reach() <= length {
            continue;
        }
        return Err(reject(
            format!(
                "physical reach cable assembly {}: authored stock {} is shorter than the {} minimum straight-line distance between {} and {}",
                assembly.id,
                length,
                reach.span(),
                describe(format!("terminal {ta}"), &a),
                describe(format!("terminal {tb}"), &b)
            ),
            [&a, &b],
        ));
    }
    Ok(())
}
/// Lower authored cable classes and rack-pair trunk masses. Trunk racks must
/// be exact Rack instances under the context owner; the materializer matches
/// the resulting `a->b` selector in either direction and only exactly.
fn mechanics(
    owner: &str,
    geometry: &PhysicalContext,
    components: &BoundComponents,
) -> Result<(
    BTreeMap<String, fabric_model::CableClassSpec>,
    Vec<fabric_model::TrunkWeightOverrideSpec>,
)> {
    let mut trunks = Vec::new();
    for trunk in &geometry.trunk_overrides {
        let racks = trunk
            .racks
            .iter()
            .map(|rack| {
                let path = format!("{owner}/{rack}");
                ensure!(
                    components
                        .get(&path)
                        .is_some_and(|b| b.specification.kind == ComponentKind::Rack),
                    "trunk override names {path}, which is not a rack instance"
                );
                Ok(path)
            })
            .collect::<Result<Vec<_>>>()?;
        trunks.push(fabric_model::TrunkWeightOverrideSpec {
            selector: format!("{}->{}", racks[0], racks[1]),
            weight_kg_per_m: Some(trunk.weight_kg_per_m),
            source: Some(trunk.source.clone()),
        });
    }
    Ok((geometry.cable_classes.clone(), trunks))
}
#[doc(hidden)]
pub fn validate_persisted(
    captured: &PhysicalRouteContext,
    components: &BoundComponents,
    constraints: &ConstraintSet,
    fabric: &FabricDef,
) -> Result<()> {
    validate_persisted_positions(captured, components, constraints, fabric).map(drop)
}

pub(crate) fn validate_persisted_positions(
    captured: &PhysicalRouteContext,
    components: &BoundComponents,
    constraints: &ConstraintSet,
    fabric: &FabricDef,
) -> Result<HashMap<ConnectorId, BTreeSet<String>>> {
    let owned = owned_context(components)?;
    let (classes, trunks) = match &owned {
        Some((owner, geometry)) => mechanics(owner, geometry, components)?,
        None => Default::default(),
    };
    ensure!(
        fabric.cable_classes == classes
            && fabric.trunk_overrides == trunks
            && fabric.cable_overrides.is_empty(),
        "persisted cable mechanics differ from authored physical context"
    );
    let geometry = owned.map(|(_, geometry)| geometry);
    ensure!(
        fabric.facility.as_ref() == geometry.as_ref().map(|g| &g.facility),
        "persisted facility differs from authored physical context"
    );
    ensure!(
        fabric.pathways.as_slice() == geometry.as_ref().map_or(&[][..], |g| g.pathways.as_slice())
            && fabric.route_policies.as_slice()
                == geometry
                    .as_ref()
                    .map_or(&[][..], |g| g.route_policies.as_slice()),
        "persisted pathways or policies differ from authored physical context"
    );
    let chosen = crate::verilog_route_choice::realized(constraints, fabric)?;
    let projection = project(captured, components, constraints, fabric, &chosen)?;
    let assignments = complete_assignments(
        constraints,
        fabric,
        projection.assignments,
        projection.to_select,
    )?;
    ensure!(
        assignments == fabric.cable_route_assignments,
        "persisted route assignments differ from exact native clauses"
    );
    for connector in &fabric.connectors {
        ensure!(
            exact_position_matches(
                connector.position,
                projection.positions.get(&connector.id).copied()
            ),
            "persisted connector position differs from authored world coordinates"
        );
    }
    assess(constraints, fabric, &projection.positioned_by, fabric)?;
    Ok(projection.positioned_by)
}

// Exact comparison deliberately distinguishes a missing position from an invalid one.
fn exact_position_matches(actual: Option<PositionDef>, expected: Option<PositionDef>) -> bool {
    match (actual, expected) {
        (None, None) => true,
        (Some(actual), Some(expected)) => {
            match (actual.exact_finite_key(), expected.exact_finite_key()) {
                (Some(actual), Some(expected)) => actual == expected,
                _ => false,
            }
        }
        _ => false,
    }
}

#[cfg(test)]
mod position_tests {
    use super::*;

    #[test]
    fn persisted_positions_match_only_identical_finite_coordinates_or_both_absent() {
        let position = |x, y, z| Some(PositionDef { x, y, z });
        let cases = [
            None,
            position(0.0, 0.0, 0.0),
            position(-0.0, 0.0, -0.0),
            position(1.0, 2.0, 3.0),
            position(f64::from_bits(1.0f64.to_bits() + 1), 2.0, 3.0),
            position(1.0, f64::from_bits(2.0f64.to_bits() + 1), 3.0),
            position(1.0, 2.0, f64::from_bits(3.0f64.to_bits() + 1)),
            position(f64::MIN_POSITIVE, 0.0, 0.0),
            position(-f64::MIN_POSITIVE, 0.0, 0.0),
            position(f64::MAX, -f64::MAX, 0.0),
            position(f64::NAN, 0.0, 0.0),
            position(0.0, f64::INFINITY, 0.0),
            position(0.0, 0.0, f64::NEG_INFINITY),
        ];
        let mut checked = 0;
        for actual in cases {
            for expected in cases {
                // Independent numeric oracle, without bit keys or production helper reuse.
                let admitted = match (actual, expected) {
                    (None, None) => true,
                    (Some(a), Some(b)) => {
                        [a.x, a.y, a.z, b.x, b.y, b.z]
                            .into_iter()
                            .all(f64::is_finite)
                            && a.x == b.x
                            && a.y == b.y
                            && a.z == b.z
                    }
                    _ => false,
                };
                assert_eq!(
                    exact_position_matches(actual, expected),
                    admitted,
                    "actual={actual:?}, expected={expected:?}"
                );
                checked += 1;
            }
        }
        assert_eq!(checked, 169);
    }
}

#[cfg(test)]
mod connector_lookup_tests {
    use super::*;
    use fabric_model::{CableMedium, ConnectorDef};

    fn connector(id: ConnectorId, bind_port: Option<&str>) -> ConnectorDef {
        ConnectorDef {
            authored_cable_id: None,
            id,
            connector_type: "Mpo8".into(),
            bind_port: bind_port.map(str::to_string),
            parent: None,
            parent_index: None,
            position: None,
            mate_key: None,
            bundle_name: None,
            label: None,
            label_positions: None,
            length_m: Some(1.0),
            part: None,
            medium: Some(CableMedium::Fiber),
        }
    }

    /// RT-ARCH-760: many connector-position clauses cost one pass over the connectors per index,
    /// not one per clause, and find what a scan per clause finds.
    #[test]
    fn many_clauses_share_one_connector_pass_and_match_a_scan_per_clause() {
        let mut fabric = FabricDef::new("lookup");
        for i in 0..500 {
            fabric.connectors.push(connector(
                ConnectorId::Opaque(format!("cable{i}/a").into()),
                None,
            ));
            fabric.connectors.push(connector(
                ConnectorId::Opaque(format!("dev{i}/p").into()),
                Some(&format!("dev{i}/p")),
            ));
        }
        // A duplicate bound port and an unmapped terminal keep the ambiguity checks reachable.
        fabric
            .connectors
            .push(connector(ConnectorId::Direct(7), Some("dev3/p")));
        let lookup = ConnectorLookup::new(&fabric);
        for i in (0..500).chain(0..500) {
            for (cable, terminal) in [(true, format!("cable{i}/a")), (false, format!("dev{i}/p"))] {
                let scanned: Vec<_> = fabric
                    .connectors
                    .iter()
                    .filter(|c| {
                        if cable {
                            c.id == ConnectorId::Opaque(terminal.clone().into())
                        } else {
                            c.bind_port.as_deref() == Some(terminal.as_str())
                        }
                    })
                    .collect();
                let found = lookup.find(cable, &terminal);
                assert_eq!(found.len(), scanned.len(), "{terminal}");
                assert!(found
                    .iter()
                    .zip(&scanned)
                    .all(|(a, b)| std::ptr::eq(*a, *b)));
            }
        }
        assert!(lookup.find(true, "nowhere/x").is_empty());
        assert!(lookup.find(false, "nowhere/x").is_empty());
        // 2002 clauses over 1001 connectors: one pass for each of the two indexes.
        assert_eq!(lookup.visited.get(), 2 * fabric.connectors.len());
    }
}
