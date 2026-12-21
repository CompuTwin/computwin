//! Partial independent root refinement; never a source certificate or full model witness.
use anyhow::{bail, ensure, Context, Result};
use fabric_design::{
    attachments::{Attachments, PortBit},
    constraints::{
        ConfiguredCable, ConstraintProperty, ConstraintSet, ConstraintValue, ObjectKind,
    },
    hierarchy::{HierarchyOrderDecision, HierarchyOrderProvenance},
    identity::{escape, HierarchyPath},
    project::{Manifest, ParameterValue},
    root::StructuralRoot,
    specification::{
        self as spec, BoundCable, BoundMode, BoundQuantity, BoundSpecification, ComponentFacts,
        ComponentKind, ComponentSpecification, Granularity, Scalar, TerminalBinding,
    },
};
use fabric_model::{
    ComputeDef, ConnectionDef, ConnectorDef, FabricDef, PartSpec, PortDef, SwitchDef,
};
use std::collections::{BTreeMap, BTreeSet};

#[path = "native_refinement_ports.rs"]
mod physical_ports;
#[path = "native_refinement_placement.rs"]
mod placement;

/// Captured semantic inputs and separately untrusted output claims.
pub struct NativeInventoryInputs<'a> {
    pub root: &'a StructuralRoot,
    pub manifest: &'a Manifest,
    pub specifications: &'a BTreeMap<String, ComponentSpecification>,
    pub constraints: &'a ConstraintSet,
    pub observed_bindings: &'a BTreeMap<String, BoundSpecification>,
    pub observed_order: &'a BTreeMap<String, HierarchyOrderDecision>,
    pub observed_cables: &'a BTreeMap<String, ConfiguredCable>,
}
/// Private construction prevents callers from manufacturing even this partial result.
/// This does not implement serialization and cannot become checked source authority.
#[derive(Debug)]
pub struct NativeDirectInventory {
    _checked: (),
}
impl NativeDirectInventory {
    pub fn scope(&self) -> &'static str {
        "partial_native_inventory_direct_incidence_and_resolved_hierarchy"
    }
}

/// Composition of captured registry binding and the supported direct semantic slice.
/// Captured HDL/Tcl authenticity and complete native capabilities remain unproven.
/// This result is deliberately private to construction and has no serialization.
#[derive(Debug)]
pub struct NativeCapturedDirectInventory {
    _checked: (),
}
impl NativeCapturedDirectInventory {
    pub fn scope(&self) -> &'static str {
        "partial_captured_registry_direct_inventory_and_resolved_hierarchy"
    }
}

/// Coverage decision this partial checker makes for one authored source capability.
/// It is a fail-closed manifest, not a claim that any capability is fully refined.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefinementCoverage {
    /// Independently checked against captured source by this partial slice.
    Checked,
    /// Consumed only through the captured elaborated root; the frontend replay owns it.
    FrontendReplay,
    /// Bounds producer work only. A budget stop publishes no model, so it cannot add
    /// or change facts; authored values must still be valid.
    NonSemantic,
    /// No independent checker; any authored use fails closed.
    Unsupported,
}

/// Exhaustive per-property decision; a newly registered property cannot compile
/// until it receives an explicit coverage decision.
pub fn constraint_property_coverage(property: ConstraintProperty) -> RefinementCoverage {
    use ConstraintProperty::*;
    match property {
        SiblingOrder | PhysicalPort | RackU | SwitchTier => RefinementCoverage::Checked,
        PositionMm
        | RotationDeg
        | OrientationAxes
        | ConnectorPositionMm
        | RoutePolicy
        | RouteSegments
        | Row
        | RequireRateBps
        | MinRateBps
        | BandwidthDownlinks
        | BandwidthUplinks
        | BandwidthDownlinkCells
        | BandwidthUplinkCells
        | MaxOversubscription
        | RequireMode
        | AllowedCableStock
        | MaxLengthMm
        | ReachabilityTerminals
        | ProveCableFailures
        | MaxHopCount
        | MaxLatencyPs
        | MaxLatencyPathSpreadPs
        | MaxLatencyPairSpreadPs
        | PowerMembers
        | MaxPowerMilliwatts
        | RequiredRoute
        | PlaneElements
        | PlaneFromDomain
        | ContractPlanes
        | ContractDisjoint
        | ContractAllowShared
        | ContractSeverity
        | ContractJudgeEndpointLocal
        | ContractMinPlanes
        | ContractMaxPlanesLost
        | ContractEndpoints
        | ContractFailureKinds
        | WiringFrom
        | WiringTo
        | WiringPattern
        | WiringMap
        | WiringPairs
        | WiringSeverity
        | PreferredMode
        | PreferredCableStock
        | AllowedDevices
        | PreferredDevice
        | PreferredRoute
        | PreferredPort
        | AllowedRackU
        | PreferredRackU
        | ReferenceDesignator
        | Placement
        | NoConnect => RefinementCoverage::Unsupported,
    }
}

/// The recorded decision for a property this partial checker does not refine
/// (RT-ARCH-128 box 4). It names the semantic family, the producer module that
/// enforces the property while resolving, and why no independent check exists
/// here. It is an explicit `Unsupported` decision, not a weaker form of
/// `Checked`: any authored use of the property still fails closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnsupportedDecision {
    pub family: &'static str,
    pub enforced_by: &'static str,
    pub reason: &'static str,
}

/// `Some` exactly for the `Unsupported` properties; exhaustive so a newly
/// registered property cannot compile without a decision.
pub fn unsupported_property_decision(property: ConstraintProperty) -> Option<UnsupportedDecision> {
    use ConstraintProperty::*;
    let decision = |family, enforced_by, reason| {
        Some(UnsupportedDecision {
            family,
            enforced_by,
            reason,
        })
    };
    match property {
        SiblingOrder | PhysicalPort | RackU | SwitchTier => None,
        PositionMm | RotationDeg | OrientationAxes | ConnectorPositionMm | Row => decision(
            "physical_geometry",
            "fabric-engine verilog_placement / verilog_constraints",
            "needs a captured geometry model; this checker refines inventory, incidence and rack units only",
        ),
        RoutePolicy | RouteSegments | RequiredRoute => decision(
            "route",
            "fabric-engine verilog_route_choice / verilog_constraints",
            "needs the captured pathway graph and route evidence, which this checker does not consume",
        ),
        RequireRateBps | MinRateBps | RequireMode | MaxLengthMm | AllowedCableStock => decision(
            "link_requirement",
            "fabric-engine verilog_constraints (validate_persisted_network on reload)",
            "needs the configured cable, mode and stock catalog; this checker binds terminals, not link modes",
        ),
        BandwidthDownlinks | BandwidthUplinks | BandwidthDownlinkCells | BandwidthUplinkCells
        | MaxOversubscription => decision(
            "bandwidth",
            "fabric-engine verilog_bandwidth / verilog_constraints",
            "needs exact port-capacity arithmetic over selected modes, which this checker does not model",
        ),
        ProveCableFailures => decision(
            "survivable_reachability",
            "fabric-cli survivability",
            "the opt-in Lean theorem is verified against sealed domain and cable facts separately",
        ),
        ReachabilityTerminals
        | MaxHopCount
        | MaxLatencyPs
        | MaxLatencyPathSpreadPs
        | MaxLatencyPairSpreadPs => decision(
            "reachability",
            "fabric-engine verilog_constraints / verilog_hops",
            "needs GraphIR path semantics; the GraphIR refinement is open under RT-ARCH-133",
        ),
        PowerMembers | MaxPowerMilliwatts => decision(
            "power",
            "fabric-engine verilog_power",
            "needs captured power facts and domain membership, which this checker does not consume",
        ),
        PlaneElements | PlaneFromDomain | ContractPlanes | ContractDisjoint | ContractAllowShared
        | ContractSeverity | ContractJudgeEndpointLocal | ContractMinPlanes
        | ContractMaxPlanesLost | ContractEndpoints | ContractFailureKinds => decision(
            "isolation",
            "fabric-engine verilog_isolation / verilog_constraints",
            "needs GraphIR path semantics; the GraphIR refinement is open under RT-ARCH-133",
        ),
        WiringFrom | WiringTo | WiringPattern | WiringMap | WiringPairs | WiringSeverity => decision(
            "wiring",
            "fabric-engine verilog_wiring",
            "compares the built port-to-port connectivity with the intended pattern, which needs the lowered graph; the GraphIR refinement is open under RT-ARCH-133",
        ),
        AllowedDevices | AllowedRackU => decision(
            "selection_domain",
            "fabric-engine verilog_devices / verilog_placement_choice (resolution evidence rechecked on reload)",
            "constrains a resolver choice; refining it needs the resolution evidence, not the captured root",
        ),
        ReferenceDesignator => decision(
            "reference_designator",
            "fabric-engine verilog_reference_designators",
            "names a part of the routed board for the as-built comparison; uniqueness within a board needs the typed hierarchy, which this checker does not consume",
        ),
        Placement | NoConnect => decision(
            "board",
            "fabric-engine verilog_board",
            "states where a part sits on its board and which pads are left open; the checks need the lowered terminal connectivity and the typed hierarchy, which this checker does not consume",
        ),
        PreferredMode | PreferredCableStock | PreferredDevice | PreferredRoute | PreferredPort
        | PreferredRackU => decision(
            "preference",
            "fabric-engine verilog_constraints assess_preferences (validate_persisted_preferences on reload)",
            "ranks feasible candidates; optimality is a resolver claim, not a structural fact of the root",
        ),
    }
}

/// Exhaustive per-field decision for the project manifest. Every field is named so
/// a new manifest field cannot be silently ignored by this checker.
pub fn manifest_field_coverage() -> [(&'static str, RefinementCoverage); 14] {
    use RefinementCoverage::*;
    [
        ("format", Checked),
        ("top", Checked),
        ("sources", FrontendReplay),
        ("include_dirs", FrontendReplay),
        ("library_dirs", FrontendReplay),
        ("defines", FrontendReplay),
        ("specifications", FrontendReplay),
        ("constraints", Checked),
        ("generation_locks", FrontendReplay),
        // A comparison of package pins with a vendor file: it can reject a design and never
        // adds or changes a fact of the model.
        ("vendor_pin_tables", NonSemantic),
        ("parameters", Checked),
        ("parameter_domains", Unsupported),
        ("objectives", Unsupported),
        ("resource_budgets", NonSemantic),
    ]
}

fn check_manifest_coverage(manifest: &Manifest) -> Result<()> {
    // Exhaustive destructuring forces new manifest fields to receive a decision
    // that is mirrored in `manifest_field_coverage`.
    let Manifest {
        format,
        top: _,
        sources: _,
        include_dirs: _,
        library_dirs: _,
        defines: _,
        specifications: _,
        constraints: _,
        generation_locks: _,
        vendor_pin_tables: _,
        parameters: _,
        parameter_domains,
        objectives,
        resource_budgets,
    } = manifest;
    fabric_design::project::check_manifest_format("manifest", &format)
        .map_err(anyhow::Error::msg)?;
    ensure!(
        parameter_domains.is_empty() && objectives.is_empty(),
        "unsupported refinement coverage: constraints or finite resolution"
    );
    let fabric_design::project::ResourceBudgets {
        elaboration_seconds: _,
        elaboration_output_bytes: _,
        constraint_seconds: _,
        constraint_commands: _,
        constraint_memory_bytes: _,
        constraint_output_bytes: _,
        constraint_pattern_bits: _,
        resolution_seconds: _,
    } = resource_budgets;
    resource_budgets.validate().map_err(anyhow::Error::msg)?;
    Ok(())
}

/// Use the same root, manifest and complete registry for byte binding and semantic checking.
/// The returned partial result cannot be used as checked source/model authority.
pub fn check_captured_direct_inventory(
    inputs: NativeInventoryInputs<'_>,
    capture: &fabric_design::capture::CapturedProject,
    fabric: &FabricDef,
) -> Result<NativeCapturedDirectInventory> {
    capture.bind_specifications(inputs.root, inputs.manifest, inputs.specifications)?;
    check_direct_inventory(inputs, fabric)?;
    Ok(NativeCapturedDirectInventory { _checked: () })
}

fn scalar(value: &Scalar, parameters: &BTreeMap<String, ParameterValue>) -> Result<Option<u64>> {
    Ok(match value {
        Scalar::Literal { literal } => Some(*literal),
        Scalar::Unknown { .. } => None,
        Scalar::Parameter { parameter } => match parameters.get(parameter) {
            Some(ParameterValue::Integer(value)) if *value >= 0 => Some((*value).try_into()?),
            _ => bail!("missing or nonnumeric captured parameter {parameter}"),
        },
    })
}
fn mode_quantity(
    value: Option<&Scalar>,
    parameters: &BTreeMap<String, ParameterValue>,
) -> Result<Option<u64>> {
    let resolved = value
        .map(|value| scalar(value, parameters))
        .transpose()?
        .flatten();
    ensure!(
        resolved.is_none_or(|quantity| quantity > 0),
        "known advertised mode quantity must be positive"
    );
    Ok(resolved)
}

/// Deliberately independent of ComponentSpecification::bind and all engine lowering.
fn derive(
    specification: &ComponentSpecification,
    parameters: &BTreeMap<String, ParameterValue>,
) -> Result<BoundSpecification> {
    specification.validate()?;
    // Exhaustive destructuring forces new source fields to receive a coverage decision.
    let ComponentSpecification {
        physical_context,
        service_resources,
        service_link,
        fabric_service_resources,
        pcie,
        transceivers,
        part_number: _,
        part_model: _,
        rack_equipment,
        rack_geometry,
        rack_facing,
        port_geometry,
        faceplate_numbering,
        package,
        port_capacity_partitions,
        forwarding,
        inventory_complete,
        id: _,
        revision: _,
        kind,
        topology_scope,
        source: _,
        stand_ins: _,
        omissions: _, // Provenance carried to model outputs; binds no fact.
        switch_tier,
        cable,
        panel,
        internal_link,
        numa,
        containment: _, // Independently checked against typed parents after binding.
        interfaces: _,
        terminals: _,
        modes: _,
        lane_groups,
        breakouts,
        terminal_templates,
        expanded_under: _, // Set by binding from a template, which is refused above.
        // Set by binding from a tier clause on a bound copy; this is the captured authored
        // specification, and the clauses are read again below.
        tier_overridden: _,
        facts,
    } = specification;
    ensure!(
        kind.is_device() || matches!(kind, ComponentKind::Cable | ComponentKind::Rack),
        "unsupported refinement coverage: component role {kind:?}"
    );
    ensure!(
        rack_equipment.is_none()
            && rack_geometry.is_none()
            && rack_facing.is_none()
            && port_geometry.is_empty()
            && faceplate_numbering.is_empty()
            && package.is_none()
            && topology_scope.is_none()
            && physical_context.is_none()
            && service_resources.is_empty()
            && service_link.is_none()
            && fabric_service_resources.is_empty()
            && pcie.is_none()
            && transceivers.is_empty()
            && port_capacity_partitions.is_empty()
            && forwarding.is_none()
            && !inventory_complete
            && panel.is_none()
            && internal_link.is_none()
            && numa.is_none()
            && lane_groups.is_empty()
            && breakouts.is_empty()
            && terminal_templates.is_empty(),
        "unsupported refinement coverage: component capabilities"
    );
    if *kind == ComponentKind::Rack {
        ensure!(
            specification.interfaces.is_empty()
                && specification.terminals.is_empty()
                && specification.modes.is_empty(),
            "unsupported refinement coverage: rack physical terminals or modes"
        );
    }
    ensure!(
        !matches!(switch_tier, Some(spec::SwitchTier::Nvlink)),
        "unsupported refinement coverage: NVLink switch"
    );
    let mut allowed = ComponentFacts::default();
    if *kind == ComponentKind::Cable {
        allowed.length = facts.length.clone();
    } else {
        allowed.rack_units = facts.rack_units.clone();
    }
    ensure!(
        *facts == allowed,
        "unsupported refinement coverage: component facts"
    );
    let mut resolved_facts = BTreeMap::new();
    for (name, fact) in [("rack_units", &facts.rack_units), ("length", &facts.length)] {
        if let Some(fact) = fact {
            resolved_facts.insert(
                name.into(),
                BoundQuantity {
                    value: scalar(&fact.value, parameters)?,
                    unit: fact.unit,
                },
            );
        }
    }
    let mut modes = BTreeMap::new();
    for mode in &specification.modes {
        ensure!(
            mode.protocol == spec::Protocol::Ethernet,
            "unsupported refinement coverage: non-Ethernet mode"
        );
        // RT-ARCH-817: the optical loss budget is refused, not covered.
        ensure!(
            mode.max_channel_insertion_loss.is_none()
                && mode.reach.is_none()
                && mode.fiber_type.is_none(),
            "unsupported refinement coverage: optical loss budget, reach or fiber type of a mode"
        );
        // RT-ARCH-818: latency facts are refused, not covered.
        ensure!(
            mode.forwarding_latency.is_none() && mode.optic_latency.is_none(),
            "unsupported refinement coverage: forwarding or optic latency of a mode"
        );
        modes.insert(
            mode.id.clone(),
            BoundMode {
                protocol: mode.protocol,
                generation: mode.generation,
                rate_bps: mode_quantity(mode.rate_bps.as_ref(), parameters)?,
                lanes: mode_quantity(mode.lanes.as_ref(), parameters)?,
                voltage_min_mv: mode.voltage_min_mv,
                voltage_max_mv: mode.voltage_max_mv,
                current_limit_ma: mode.current_limit_ma,
            },
        );
    }
    let cable = cable
        .as_ref()
        .map(|c| -> Result<_> {
            ensure!(
                matches!(
                    c.medium,
                    spec::CableMedium::Fiber | spec::CableMedium::Copper
                ),
                "unsupported refinement coverage: cable medium"
            );
            // RT-ARCH-817: the optical loss budget is refused, not covered.
            ensure!(
                c.attenuation.is_none(),
                "unsupported refinement coverage: cable attenuation"
            );
            // RT-ARCH-817: fiber type, grade and polarity are refused, not covered.
            ensure!(
                c.fiber.is_none() && c.polarity.is_none(),
                "unsupported refinement coverage: cable fiber type, grade or polarity"
            );
            // RT-ARCH-818: latency facts are refused, not covered.
            ensure!(
                c.propagation_delay.is_none(),
                "unsupported refinement coverage: cable propagation delay"
            );
            Ok(BoundCable {
                medium: c.medium,
                positions: scalar(&c.positions, parameters)?,
                fiber_strands: c
                    .fiber_strands
                    .as_ref()
                    .map(|v| scalar(v, parameters))
                    .transpose()?
                    .flatten(),
                copper_lanes: c
                    .copper_lanes
                    .as_ref()
                    .map(|v| scalar(v, parameters))
                    .transpose()?
                    .flatten(),
            })
        })
        .transpose()?;
    Ok(BoundSpecification {
        specification: specification.clone(),
        facts: resolved_facts,
        modes,
        cable,
        numa: None,
        service_resources: BTreeMap::new(),
    })
}
fn part(specification: &ComponentSpecification) -> Option<PartSpec> {
    specification.part_number.as_ref().map(|number| PartSpec {
        manufacturer: String::new(),
        part_number: number.clone(),
        sku: None,
        vendor: None,
        model: specification.part_model.clone(),
        description: None,
        uom: "each".into(),
        qty: 1,
        tags: vec![],
        unit_price: None,
        currency: None,
    })
}
struct Endpoint<'a> {
    owner: String,
    terminal: &'a spec::Terminal,
    bit: PortBit,
    required: bool,
    cable: bool,
}

/// Derive exact ownership from typed source. Order is separately checked as an
/// authored pin or explicit resolution choice, never inferred from storage order.
fn check_hierarchy_ownership(inputs: &NativeInventoryInputs<'_>, fabric: &FabricDef) -> Result<()> {
    use fabric_model::schema::NodeKind;
    let mut modeled = BTreeMap::new();
    for instance in &inputs.root.design.instances {
        let Some(id) = &instance.specification else {
            continue;
        };
        let specification = inputs
            .specifications
            .get(id)
            .context("missing captured hierarchy specification")?;
        let kind = match specification.kind {
            ComponentKind::Computer => NodeKind::Compute,
            ComponentKind::Switch => NodeKind::Switch,
            ComponentKind::Rack => NodeKind::Rack,
            ComponentKind::Cable => continue,
            _ => bail!("unsupported refinement coverage: hierarchy role"),
        };
        modeled.insert(instance.path.clone(), (instance.local_name.as_str(), kind));
    }
    let mut expected = BTreeMap::new();
    for (path, (local, kind)) in &modeled {
        let parent = (1..path.0.len()).rev().find_map(|length| {
            let ancestor = HierarchyPath(path.0[..length].to_vec());
            modeled
                .contains_key(&ancestor)
                .then(|| ancestor.canonical())
        });
        expected.insert(path.canonical(), (*local, kind, parent));
    }
    for row in &fabric.graph_hierarchy {
        let (local, kind, parent) = expected.remove(&row.path).with_context(|| {
            format!("extra or duplicate native hierarchy identity {}", row.path)
        })?;
        ensure!(
            row.local_id == local
                && &row.kind == kind
                && row.parent_path == parent
                && row.logical_plane_ordinal.is_none(),
            "native hierarchy identity/kind/parent differs from captured source at {}",
            row.path
        );
    }
    ensure!(
        expected.is_empty(),
        "missing native hierarchy identities from captured source"
    );
    check_resolved_order(inputs, fabric)?;
    fabric_model::MateScopeIndex::build(fabric).map_err(anyhow::Error::msg)?;
    // No supported source capability in this slice can author an internal population.
    ensure!(
        fabric.internal_topology.is_none(),
        "unsupported refinement coverage: unexpected internal topology projection"
    );
    Ok(())
}

/// Independent validator of chosen order. It never runs the producer's tie-break.
fn check_resolved_order(inputs: &NativeInventoryInputs<'_>, fabric: &FabricDef) -> Result<()> {
    let nodes = fabric
        .graph_hierarchy
        .iter()
        .map(|n| (&n.path, n))
        .collect::<BTreeMap<_, _>>();
    let mut pins = BTreeMap::new();
    for clause in inputs
        .constraints
        .obligations
        .iter()
        .filter(|clause| clause.property == ConstraintProperty::SiblingOrder)
    {
        ensure!(
            clause.property == ConstraintProperty::SiblingOrder
                && clause.kind == ObjectKind::Cell
                && !clause.is_default
                && !clause.origins.is_empty(),
            "unsupported hierarchy pin clause"
        );
        ensure!(
            nodes.contains_key(&clause.target),
            "hierarchy pin target is not a modeled source node"
        );
        let ConstraintValue::Unsigned(slot) = clause.value else {
            bail!("hierarchy pin requires a nonnegative integer");
        };
        let expected = HierarchyOrderDecision {
            sibling_order: u32::try_from(slot)?,
            provenance: HierarchyOrderProvenance::Authored {
                obligation_id: clause.id(),
            },
        };
        if let Some(previous) = pins.insert(&clause.target, expected.clone()) {
            ensure!(previous == expected, "conflicting hierarchy pin clauses");
        }
    }
    ensure!(
        inputs.observed_order.len() == nodes.len(),
        "hierarchy order witness inventory mismatch"
    );
    let mut children =
        BTreeMap::<Option<&String>, BTreeMap<u32, &fabric_model::GraphHierarchyNodeDef>>::new();
    for node in nodes.values() {
        let decision = inputs
            .observed_order
            .get(&node.path)
            .context("missing hierarchy order witness")?;
        ensure!(
            decision.sibling_order == node.sibling_order,
            "hierarchy sibling fact differs from selected witness"
        );
        match pins.get(&node.path) {
            Some(pin) => ensure!(
                decision == pin,
                "hierarchy order violates authored pin or provenance"
            ),
            None => ensure!(
                decision.provenance == HierarchyOrderProvenance::Selected {},
                "unpinned hierarchy order forges authored provenance"
            ),
        }
        ensure!(
            children
                .entry(node.parent_path.as_ref())
                .or_default()
                .insert(node.sibling_order, node)
                .is_none(),
            "duplicate sibling order under exact parent"
        );
    }
    for group in children.values() {
        ensure!(
            group.keys().copied().eq(0..u32::try_from(group.len())?),
            "sibling order is not dense under exact parent"
        );
    }
    let mut stack = children
        .get(&None)
        .into_iter()
        .flat_map(|group| group.values().rev().copied())
        .collect::<Vec<_>>();
    let mut visited = BTreeSet::new();
    let mut next = 0u32;
    while let Some(node) = stack.pop() {
        ensure!(visited.insert(&node.path), "hierarchy traversal cycle");
        ensure!(
            node.traversal_order == next,
            "traversal fact differs from canonical parent/sibling preorder"
        );
        next = next
            .checked_add(1)
            .context("hierarchy traversal overflow")?;
        if let Some(group) = children.get(&Some(&node.path)) {
            stack.extend(group.values().rev().copied());
        }
    }
    ensure!(
        visited.len() == nodes.len(),
        "hierarchy traversal does not cover exact source node inventory"
    );
    Ok(())
}

/// Check only the explicitly supported inventory/attachment subset, never a complete certificate.
/// Source/Tcl replay, producer origins and GraphIR are not certified here.
pub fn check_direct_inventory(
    inputs: NativeInventoryInputs<'_>,
    fabric: &FabricDef,
) -> Result<NativeDirectInventory> {
    // Admission uses the project's authored instance budget, as elaboration
    // did; a malformed (zero) budget is rejected before it can bound anything.
    inputs
        .manifest
        .resource_budgets
        .validate()
        .map_err(anyhow::Error::msg)?;
    let root_limits = fabric_design::root::RootLimits::default();
    inputs.root.validate_with_limits(root_limits)?;
    let design = &inputs.root.design;
    ensure!(
        inputs.manifest.top == design.top
            && inputs.manifest.parameters == design.evidence.parameters,
        "manifest disagrees with captured elaborated root"
    );
    check_manifest_coverage(inputs.manifest)?;
    ensure!(
        inputs.constraints.domains.is_empty(),
        "unsupported refinement coverage: constraints or finite resolution"
    );
    for clause in &inputs.constraints.obligations {
        ensure!(
            constraint_property_coverage(clause.property) == RefinementCoverage::Checked,
            "unsupported refinement coverage: constraint property {} ({})",
            clause.property.name(),
            unsupported_property_decision(clause.property)
                .map_or("no recorded decision", |decision| decision.family)
        );
    }
    inputs.constraints.validate_source_origins()?;
    ensure!(
        inputs.manifest.constraints.iter().collect::<BTreeSet<_>>()
            == inputs
                .constraints
                .source_documents
                .keys()
                .collect::<BTreeSet<_>>(),
        "constraint document inventory differs from manifest"
    );
    for digest in inputs.constraints.source_documents.values() {
        ensure!(
            design
                .evidence
                .inputs
                .iter()
                .any(|input| &input.sha256 == digest),
            "constraint document lacks captured input digest"
        );
    }
    ensure!(
        design.modules[&design.top].specification_id().is_none(),
        "unsupported refinement coverage: physical top module"
    );
    ensure!(fabric.name == design.top, "model identity mismatch");
    // This subset compares connector spellings exactly; a connector a design authors may mate a
    // different spelling (RT-ARCH-740), which is outside what it re-derives.
    ensure!(
        fabric.authored_connectors.is_empty(),
        "unsupported refinement coverage: design-authored connector catalog"
    );
    let catalog = fabric.connector_profiles()?;
    // The tier of a switch instance is the specification's unless a clause sets it (RT-ARCH-744);
    // the clause's own words are read here again, apart from the producer's reading.
    let mut switch_tiers: BTreeMap<&str, spec::SwitchTier> = BTreeMap::new();
    for clause in &inputs.constraints.obligations {
        if clause.property != ConstraintProperty::SwitchTier {
            continue;
        }
        let ConstraintValue::Text(name) = &clause.value else {
            bail!("a switch tier must be text")
        };
        let tier: spec::SwitchTier =
            serde_json::from_value(serde_json::Value::String(name.clone()))
                .with_context(|| format!("unknown switch tier {name} on {}", clause.target))?;
        ensure!(
            clause.kind == ObjectKind::Cell && tier != spec::SwitchTier::Nvlink,
            "unsupported refinement coverage: switch tier clause on {}",
            clause.target
        );
        if let Some(previous) = switch_tiers.insert(&clause.target, tier) {
            ensure!(previous == tier, "conflicting switch tier clauses");
        }
    }
    let mut derived = BTreeMap::new();
    let mut endpoints = Vec::new();
    let mut expected = FabricDef::new(&design.top);
    for instance in &design.instances {
        let Some(id) = &instance.specification else {
            continue;
        };
        let specification = inputs
            .specifications
            .get(id)
            .context("missing captured specification")?;
        ensure!(
            &specification.id == id,
            "specification registry key mismatch"
        );
        let module = &design.modules[&instance.module_type];
        let bound = derive(specification, &module.typed_parameters)?;
        let path = instance.path.canonical();
        ensure!(
            module.ports.len() == specification.interfaces.len(),
            "physical interface inventory mismatch at {path}"
        );
        let mut bound_terminals = BTreeSet::new();
        for (name, interface) in &specification.interfaces {
            ensure!(
                interface.granularity == Granularity::Link,
                "unsupported refinement coverage: non-link granularity"
            );
            let TerminalBinding::Fixed { terminals } = &interface.binding else {
                bail!("unsupported refinement coverage: selectable terminal pool")
            };
            let port = module
                .ports
                .get(name)
                .context("missing captured physical port")?;
            let direction = match interface.direction {
                spec::PortDirection::Input => "input",
                spec::PortDirection::Output => "output",
                spec::PortDirection::Inout => "inout",
            };
            ensure!(
                port.direction == direction && port.bits.len() == terminals.len(),
                "physical interface shape mismatch at {path}/{name}"
            );
            for (ordinal, terminal_id) in terminals.iter().enumerate() {
                ensure!(
                    bound_terminals.insert(terminal_id),
                    "repeated fixed terminal binding"
                );
                let terminal = specification
                    .terminals
                    .iter()
                    .find(|t| &t.id == terminal_id)
                    .context("unknown bound terminal")?;
                ensure!(
                    terminal.export.is_none() && terminal.lane_group.is_none(),
                    "unsupported refinement coverage: exported/lane terminal"
                );
                endpoints.push(Endpoint {
                    owner: path.clone(),
                    terminal,
                    bit: PortBit {
                        instance: instance.path.clone(),
                        port: name.clone(),
                        ordinal,
                    },
                    required: interface.required,
                    cable: specification.kind == ComponentKind::Cable,
                });
            }
        }
        ensure!(
            bound_terminals.len() == specification.terminals.len(),
            "unbound physical terminal at {path}"
        );
        if specification.kind == ComponentKind::Rack {
            expected.racks.push(fabric_model::RackDef {
                id: path.clone(),
                row: None,
                position: None,
                position_3d: None,
                rack_type: specification.id.clone(),
                template: None,
                part: part(specification),
                rotation_udeg: None,
                orientation: None,
                envelope_mm: None,
            });
        } else if specification.kind != ComponentKind::Cable {
            let mut ports = Vec::new();
            for terminal in &specification.terminals {
                ports.push(PortDef {
                    index: terminal
                        .logical_index
                        .context("missing logical port identity")?,
                    path: format!("{path}/{}", escape(&terminal.id)),
                    direction: match terminal.topology_direction {
                        Some(spec::TopologyDirection::Up) => fabric_model::PortDirection::Up,
                        Some(spec::TopologyDirection::Down) => fabric_model::PortDirection::Down,
                        _ => fabric_model::PortDirection::Fabric,
                    },
                });
            }
            ports.sort_by_key(|p| p.index);
            // RT-ARCH-138: logical indices order the bank; `PortDef.index`
            // is the 0-based ordinal within it, matching native lowering.
            for (ordinal, port) in ports.iter_mut().enumerate() {
                port.index = ordinal.try_into()?;
            }
            let height_u = bound
                .facts
                .get("rack_units")
                .and_then(|f| f.value)
                .map(u32::try_from)
                .transpose()?;
            let count = ports.len().try_into()?;
            match specification.kind {
                ComponentKind::Computer => expected.computes.push(ComputeDef {
                    name: instance.local_name.clone(),
                    path: path.clone(),
                    num_nics: count,
                    ports,
                    height_u,
                    part: part(specification),
                    ..Default::default()
                }),
                ComponentKind::Switch => expected.switches.push(SwitchDef {
                    name: instance.local_name.clone(),
                    path: path.clone(),
                    num_ports: count,
                    ports,
                    height_u,
                    part: part(specification),
                    tier: serde_json::to_value(
                        switch_tiers
                            .get(path.as_str())
                            .copied()
                            .or(specification.switch_tier)
                            .context("missing switch tier")?,
                    )?
                    .as_str()
                    .context("invalid tier")?
                    .into(),
                    ..Default::default()
                }),
                _ => unreachable!(),
            }
            expected.device_hardware_facts.insert(
                path.clone(),
                fabric_model::DeviceHardwareFacts {
                    specification_id: specification.id.clone(),
                    configured_gpu_count: None,
                    capacity_bytes: None,
                    inventory_complete: false,
                    port_capacity_partitions: vec![],
                    source: Some(fabric_model::HardwareFactSource {
                        title: specification.source.title.clone(),
                        reference: specification.source.reference.clone(),
                        revision: specification.source.revision.clone(),
                    }),
                },
            );
        }
        derived.insert(path, bound);
    }
    ensure!(
        &derived == inputs.observed_bindings,
        "bound specification claims differ from captured root/specifications"
    );
    placement::check_containment(inputs.root, &derived)?;
    expected.device_rack_placements = placement::rack_units(&inputs, &derived)?;
    let attachments = Attachments::from_root_with_limits(inputs.root, root_limits)?;
    physical_ports::check(&inputs, &endpoints, &attachments)?;
    let partitions =
        attachments.partition(&endpoints.iter().map(|e| e.bit.clone()).collect::<Vec<_>>())?;
    let mut peers = BTreeMap::new();
    let endpoint_indices: BTreeMap<_, _> = endpoints
        .iter()
        .enumerate()
        .map(|(index, endpoint)| {
            (
                (endpoint.owner.as_str(), endpoint.terminal.id.as_str()),
                index,
            )
        })
        .collect();
    for group in partitions {
        match group.as_slice() {
            [a] if !endpoints[*a].cable && !endpoints[*a].required => {},
            [a,b] if endpoints[*a].cable != endpoints[*b].cable => {
                peers.insert(*a,*b); peers.insert(*b,*a);
            },
            _ => bail!("direct incidence requires exactly one cable end and one electronic terminal, or an unused optional port"),
        }
    }
    let cable_paths: BTreeSet<_> = derived
        .iter()
        .filter(|(_, b)| b.specification.kind == ComponentKind::Cable)
        .map(|(p, _)| p.as_str())
        .collect();
    ensure!(
        cable_paths == inputs.observed_cables.keys().map(String::as_str).collect(),
        "configured cable inventory mismatch"
    );
    for path in cable_paths {
        let bound = &derived[path];
        let cable = bound.cable.as_ref().context("missing cable stock facts")?;
        ensure!(
            bound.specification.terminals.len() == 2,
            "unsupported refinement coverage: multi-ended cable"
        );
        let length = bound
            .facts
            .get("length")
            .and_then(|f| f.exact_length().ok().flatten())
            .context("unsupported refinement coverage: unknown cable length")?;
        let selected = &inputs.observed_cables[path];
        let mode = bound
            .modes
            .get(&selected.mode)
            .context("selected cable mode absent from specification")?;
        ensure!(
            mode.rate_bps.is_some_and(|r| r > 0) && mode.lanes.is_some_and(|l| l > 0),
            "unsupported refinement coverage: incomplete selected mode"
        );
        ensure!(
            selected.rate_bps == mode.rate_bps && selected.length_nm == Some(length.nm()),
            "configured cable claims disagree with source facts"
        );
        let mut connected = Vec::new();
        for terminal in &bound.specification.terminals {
            ensure!(
                terminal.modes.contains(&selected.mode),
                "selected mode absent from cable terminal"
            );
            let index = *endpoint_indices
                .get(&(path, terminal.id.as_str()))
                .context("missing cable attachment")?;
            let peer = &endpoints[*peers.get(&index).context("unattached cable end")?];
            let peer_bound = &derived[&peer.owner];
            ensure!(
                peer.terminal
                    .modes
                    .iter()
                    .any(|id| peer_bound.modes.get(id) == Some(mode)),
                "no complete correlated endpoint mode admits selected cable tuple"
            );
            // The connector of a cable end is its terminal's (RT-ARCH-974); this subset compares
            // spellings exactly, so the peer terminal states the same one.
            let own = terminal
                .connector
                .as_ref()
                .context("cable terminal states no connector")?;
            ensure!(
                peer.terminal.connector.as_ref() == Some(own),
                "connector contract mismatch"
            );
            let capacity =
                fabric_model::connector_geometry::connector_position_count(&catalog, own)?;
            ensure!(
                cable.positions == Some(u64::from(capacity)),
                "position count disagrees with connector capacity"
            );
            let endpoint = format!("{}/{}", peer.owner, escape(&peer.terminal.id));
            connected.push(endpoint.clone());
            expected.connectors.push(ConnectorDef {
                id: fabric_model::connector_id::ConnectorId::Opaque(
                    format!("{path}/{}", escape(&terminal.id)).into(),
                ),
                connector_type: own.clone(),
                bind_port: Some(endpoint),
                parent: None,
                parent_index: None,
                position: None,
                mate_key: Some(path.into()),
                authored_cable_id: Some(path.into()),
                bundle_name: None,
                label: None,
                label_positions: None,
                length_m: Some(length.meters()),
                part: part(&bound.specification),
                medium: Some(match cable.medium {
                    spec::CableMedium::Fiber => fabric_model::CableMedium::Fiber,
                    spec::CableMedium::Copper => fabric_model::CableMedium::Copper,
                }),
            });
        }
        ensure!(
            connected[0] != connected[1],
            "self-connected cable terminal"
        );
        let strands: u16 = cable
            .positions
            .context("unknown position count")?
            .try_into()?;
        expected.connections.push(ConnectionDef {
            src_path: connected[0].clone(),
            dst_path: connected[1].clone(),
            positions: strands,
            length_nm: Some(length),
            length_unknown: None,
            cable_name: Some(path.into()),
            segment_cable_ids: vec![path.into()],
            bundle_name: None,
            medium: match cable.medium {
                spec::CableMedium::Fiber => fabric_model::CableMedium::Fiber,
                spec::CableMedium::Copper => fabric_model::CableMedium::Copper,
            },
            mate_key: None,
            polarity: None,
        });
    }
    check_hierarchy_ownership(&inputs, fabric)?;
    // Compare named inventory independently of storage ordering. Only explicitly unclaimed
    // projections are removed; all other unsupported model fields must remain absent.
    let mut observed = fabric.clone();
    observed.source_origins = None;
    observed.graph_hierarchy.clear();
    observed.internal_topology = None;
    // Hierarchy semantics were checked above; its order/source correspondence and producer
    // origins remain unproven. Internal topology was required absent for this source subset.
    for model in [&mut expected, &mut observed] {
        model.racks.sort_by(|a, b| a.id.cmp(&b.id));
        model.computes.sort_by(|a, b| a.path.cmp(&b.path));
        model.switches.sort_by(|a, b| a.path.cmp(&b.path));
        model
            .connections
            .sort_by(|a, b| a.cable_name.cmp(&b.cable_name));
        model.connectors.sort_by_key(|c| c.id.to_string());
    }
    ensure!(
        serde_json::to_value(&observed)? == serde_json::to_value(&expected)?,
        "native inventory or direct cable projection differs from captured source"
    );
    Ok(NativeDirectInventory { _checked: () })
}
