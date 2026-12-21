//! Native enforcement for the explicitly enabled structural HDL constraints.
use anyhow::{bail, ensure, Context, Result};
use fabric_model::FabricDef;
#[cfg(test)]
use fabric_verilog::elaborate::Bit;
use fabric_verilog::{
    block_tree::BlockTree,
    constraints::{
        BlockBus, BlockInventory, BlockTermObjects, ConstraintLimits, ConstraintObligation,
        ConstraintProperty, ConstraintScript, ConstraintSet, ConstraintValue, ObjectInventory,
        ObjectKind,
    },
    elaborate::{Bits, ElaboratedDesign, Module},
    identity::{escape, HierarchyPath},
    project::Project,
    specification::{BoundSpecification, ComponentKind, TerminalBinding},
};
use std::collections::{BTreeMap, BTreeSet};

/// A fully known candidate contradicts an authored hard physical requirement.
/// Missing facts, malformed inputs and unsupported validators never use this type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstraintRejection(pub fabric_verilog::constraint_diagnostics::ConstraintFailure);
impl ConstraintRejection {
    pub fn new(message: impl Into<String>) -> Self {
        Self(
            fabric_verilog::constraint_diagnostics::ConstraintFailure::message(
                fabric_verilog::constraint_diagnostics::ConstraintFailureClass::HardRequirement,
                message,
            ),
        )
    }
    pub fn with_obligations<'a>(
        mut self,
        obligations: impl IntoIterator<Item = &'a fabric_verilog::constraints::ConstraintObligation>,
        constraints: &ConstraintSet,
    ) -> Self {
        self.0 = self.0.with_obligations(obligations, constraints);
        self
    }
}
impl std::fmt::Display for ConstraintRejection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.0, f)
    }
}
impl std::error::Error for ConstraintRejection {}

macro_rules! ensure_feasible {
    ($condition:expr, $($message:tt)*) => {
        if !$condition { return Err(ConstraintRejection::new(format!($($message)*)).into()); }
    };
}

/// An exact net selector and the elaborated bits it denotes before alias union.
#[derive(Debug, Clone)]
pub struct NetSelector<'a> {
    pub path: String,
    pub scope: &'a HierarchyPath,
    pub bits: Bits,
}
pub use fabric_verilog::constraints::ConfiguredCable;
/// Native wiring supplies this index after alias normalization and realization.
#[derive(Debug, Default, Clone)]
pub struct NetworkContext {
    pub net_cables: BTreeMap<String, BTreeSet<String>>,
    pub cables: BTreeMap<String, ConfiguredCable>,
    /// Authored reasons for cables whose length is explicitly unknown
    /// (RT-ARCH-794), so a length constraint names why it cannot be checked.
    pub length_unknown: BTreeMap<String, String>,
}

pub(crate) fn missing_rate(
    cable_id: &str,
) -> fabric_verilog::constraint_diagnostics::ConstraintFailure {
    fabric_verilog::constraint_diagnostics::ConstraintFailure::message(
        fabric_verilog::constraint_diagnostics::ConstraintFailureClass::IncompleteFacts,
        format!(
            "missing configured link rate fact for {cable_id}; fix the component specification"
        ),
    )
}

/// A cable without a known length fact: missing facts, never an
/// infeasibility or an authoring error (RT-ARCH-766).
pub(crate) fn missing_length(
    cable_id: &str,
) -> fabric_verilog::constraint_diagnostics::ConstraintFailure {
    fabric_verilog::constraint_diagnostics::ConstraintFailure::message(
        fabric_verilog::constraint_diagnostics::ConstraintFailureClass::IncompleteFacts,
        format!("missing cable length fact at {cable_id}; fix the component specification"),
    )
}

/// A length constraint on a cable without a length: incomplete facts. An
/// explicitly unknown length (RT-ARCH-794) says so with its authored reason
/// rather than reading as an omitted fact.
fn length_fact_failure(
    cable_id: &str,
    unknown_reason: Option<&str>,
) -> fabric_verilog::constraint_diagnostics::ConstraintFailure {
    match unknown_reason {
        Some(reason) => fabric_verilog::constraint_diagnostics::ConstraintFailure::message(
            fabric_verilog::constraint_diagnostics::ConstraintFailureClass::IncompleteFacts,
            format!(
                "cable {cable_id} length is explicitly unknown ({reason}); a length \
                 constraint cannot be checked until the length is known"
            ),
        ),
        None => missing_length(cable_id),
    }
}

pub(crate) fn validate_cable_requirement(
    obligation: &fabric_verilog::constraints::ConstraintObligation,
    cable_id: &str,
    cable: &ConfiguredCable,
    unknown_reason: Option<&str>,
) -> Result<()> {
    match (&obligation.property, &obligation.value) {
        (ConstraintProperty::RequireRateBps, ConstraintValue::Unsigned(rate)) => {
            let actual = cable.rate_bps.ok_or_else(|| missing_rate(cable_id))?;
            ensure_feasible!(
                actual == *rate,
                "cable {cable_id} rate {actual} does not satisfy required {rate}"
            );
        }
        (ConstraintProperty::MinRateBps, ConstraintValue::Unsigned(rate)) => {
            ensure!(*rate > 0, "minimum configured rate must be positive");
            let actual = cable.rate_bps.ok_or_else(|| missing_rate(cable_id))?;
            ensure_feasible!(
                actual >= *rate,
                "cable {cable_id} rate {actual} is below minimum {rate}"
            );
        }
        (ConstraintProperty::RequireMode, ConstraintValue::Text(mode)) => {
            ensure_feasible!(
                cable.mode == *mode,
                "cable {cable_id} mode {} does not satisfy required {mode}",
                cable.mode
            );
        }
        (ConstraintProperty::MaxLengthMm, ConstraintValue::Unsigned(maximum)) => {
            let actual = cable
                .length_nm
                .map(fabric_model::Length::from_nm)
                .ok_or_else(|| length_fact_failure(cable_id, unknown_reason))?;
            let limit = fabric_model::Length::from_mm(*maximum)
                .context("RT_MAX_LENGTH_MM maximum is too large")?;
            ensure_feasible!(
                actual <= limit,
                "cable {cable_id} length {actual} exceeds {limit}"
            );
        }
        _ => bail!("incorrect typed value for network requirement"),
    }
    Ok(())
}

pub(crate) fn installed_stock_in(cable: &str, stock: &str, allowed: &[String]) -> Result<()> {
    ensure_feasible!(
        allowed.iter().any(|candidate| candidate == stock),
        "cable {cable} stock {stock} is outside allowed stock set {allowed:?}"
    );
    Ok(())
}

/// Check root net assertions against the physical cable identities supplied
/// by the source or saved wiring. An absent binding leaves the scope unproved.
pub(crate) fn check_installed_stock(
    constraints: &ConstraintSet,
    mut cables: impl FnMut(&str) -> Result<Option<BTreeMap<String, String>>>,
) -> Result<bool> {
    use ConstraintProperty::AllowedCableStock;

    let mut clauses: Vec<_> = constraints
        .obligations
        .iter()
        .filter(|clause| clause.kind == ObjectKind::Net && clause.property == AllowedCableStock)
        .collect();
    clauses.sort_by(|a, b| fabric_model::path_order::compare_paths(&a.target, &b.target));
    for clause in clauses {
        let Some(installed) = cables(&clause.target)? else {
            return Ok(false);
        };
        let assess = || -> Result<()> {
            let ConstraintValue::Alternatives(allowed) = &clause.value else {
                bail!("allowed cable stock requires a set of specification IDs");
            };
            ensure!(
                !allowed.is_empty() && allowed.iter().all(|id| !id.is_empty()),
                "allowed cable stock set must be nonempty"
            );
            ensure!(
                !installed.is_empty(),
                "allowed-stock target has no realized physical cable"
            );
            for (cable, stock) in &installed {
                installed_stock_in(cable, stock, allowed)?;
            }
            Ok(())
        };
        assess()
            .map_err(|error| {
                if let Some(rejection) = error.downcast_ref::<ConstraintRejection>() {
                    rejection
                        .clone()
                        .with_obligations([clause], constraints)
                        .into()
                } else {
                    error
                }
            })
            .with_context(|| {
                format!(
                    "{}: {} on {}",
                    clause.source_description(),
                    clause.property.name(),
                    clause.target
                )
            })?;
    }
    Ok(true)
}
/// Resolved terminal IDs, in HDL port bit order, preserving immutable specifications.
pub type PortBindings = BTreeMap<(String, String), Vec<String>>;

/// The empty top scope, shared so every borrowed scope outlives the design walk.
fn top_scope() -> &'static HierarchyPath {
    static TOP: std::sync::OnceLock<HierarchyPath> = std::sync::OnceLock::new();
    TOP.get_or_init(HierarchyPath::default)
}
/// Borrow every selected scope with its module: top first, then instances.
fn modules(design: &ElaboratedDesign) -> Result<Vec<(&HierarchyPath, &Module)>> {
    let mut result = vec![(
        top_scope(),
        design
            .modules
            .get(&design.top)
            .context("missing selected top module")?,
    )];
    for instance in &design.instances {
        result.push((
            &instance.path,
            design
                .modules
                .get(&instance.module_type)
                .context("missing instance module")?,
        ));
    }
    Ok(result)
}
fn scoped(scope: &HierarchyPath, name: &str) -> String {
    let mut path = String::new();
    write_scoped(&mut path, &scope.canonical(), name);
    path
}
/// Write `prefix/name` (or `name` at the top) into a reused buffer. The
/// canonical prefix is rendered once per scope, never once per net or bit.
fn write_scoped(buffer: &mut String, prefix: &str, name: &str) {
    buffer.clear();
    if !prefix.is_empty() {
        buffer.push_str(prefix);
        buffer.push('/');
    }
    buffer.push_str(&escape(name));
}
pub(crate) fn index(offset: i64, upto: u8, width: usize, position: usize) -> Result<i64> {
    let ordinal = if upto == 0 {
        position
    } else {
        width - 1 - position
    };
    offset
        .checked_add(i64::try_from(ordinal)?)
        .context("HDL attachment index overflow")
}
/// -pwires retains parameter observations for typed elaboration. Ordinary constants remain
/// selectable; only physical use rejects them.
fn is_parameter_net(net: &fabric_verilog::elaborate::Net) -> bool {
    ["parameter", "localparam"].iter().any(|key| {
        net.attributes
            .get(*key)
            .and_then(serde_json::Value::as_str)
            .is_some_and(|value| {
                value.bytes().all(|c| c == b'0' || c == b'1') && value.contains('1')
            })
    })
}

/// The block structure of a design for `current_block` (RT-ARCH-814 step 4b.3): per term of the
/// block tree (a derived module type, in type-name order) its authored module, own cells with their
/// child term, the pins of those cells (every port of the cell's module, with bits), its own nets
/// and, for the top term, its ports. The size is the sum of the terms' own objects, never the
/// number of instances.
pub fn block_inventory(design: &ElaboratedDesign, tree: &BlockTree) -> Result<BlockInventory> {
    block_inventory_of(&design.top, &design.modules, &design.declarations, tree)
}

/// [`block_inventory`] from the parts of a design every front end has, so the flat path (an
/// elaborated design and its tree) and the term path (a block design) build it with one function.
/// A pin, net or port is one bus object with its width and range (step 4b.3d); no bit is listed.
pub fn block_inventory_of(
    top: &str,
    modules: &BTreeMap<String, fabric_verilog::elaborate::Module>,
    declarations: &BTreeMap<String, fabric_verilog::elaborate::ModuleDeclaration>,
    tree: &BlockTree,
) -> Result<BlockInventory> {
    block_inventory_with(top, modules, declarations, tree, |bus| Ok(vec![bus]))
}

/// The inventory of the step before 4b.3d, kept as the oracle of the law test: every bit of every
/// pin, net and port is listed as an object of its own (a width-0 bus named `path[i]`), so the
/// evaluator sees what it saw when it was handed one string per bit.
#[doc(hidden)]
pub fn per_bit_block_inventory(
    top: &str,
    modules: &BTreeMap<String, fabric_verilog::elaborate::Module>,
    declarations: &BTreeMap<String, fabric_verilog::elaborate::ModuleDeclaration>,
    tree: &BlockTree,
) -> Result<BlockInventory> {
    block_inventory_with(top, modules, declarations, tree, |bus| {
        let mut objects = Vec::with_capacity(bus.width as usize + 1);
        for position in 0..bus.width as usize {
            objects.push(BlockBus {
                path: format!(
                    "{}[{}]",
                    bus.path,
                    index(bus.offset, u8::from(bus.upto), bus.width as usize, position)?
                ),
                width: 0,
                offset: 0,
                upto: false,
            });
        }
        objects.push(BlockBus { width: 0, ..bus });
        Ok(objects)
    })
}

fn bus_of(path: &str, offset: i64, upto: u8, bits: usize) -> Result<BlockBus> {
    Ok(BlockBus {
        path: path.to_owned(),
        width: u32::try_from(bits).context("HDL vector wider than 2^32 - 1 bits")?,
        offset,
        upto: upto != 0,
    })
}

fn block_inventory_with(
    top: &str,
    modules: &BTreeMap<String, fabric_verilog::elaborate::Module>,
    declarations: &BTreeMap<String, fabric_verilog::elaborate::ModuleDeclaration>,
    tree: &BlockTree,
    mut objects_of: impl FnMut(BlockBus) -> Result<Vec<BlockBus>>,
) -> Result<BlockInventory> {
    let term_of: BTreeMap<&str, u32> = tree
        .types
        .keys()
        .enumerate()
        .map(|(i, name)| (name.as_str(), i as u32))
        .collect();
    let mut terms = Vec::with_capacity(tree.types.len());
    let mut path = String::new();
    for (name, ty) in &tree.types {
        let module = modules.get(name).context("missing block tree module")?;
        let mut cells = Vec::with_capacity(ty.cells.len());
        let mut pins = Vec::new();
        for cell in &ty.cells {
            let relative = HierarchyPath(cell.segments.clone()).canonical();
            let child = modules
                .get(&cell.module_type)
                .context("missing block tree cell module")?;
            for (port_name, port) in &child.ports {
                write_scoped(&mut path, &relative, port_name);
                pins.extend(objects_of(bus_of(
                    &path,
                    port.offset,
                    port.upto,
                    port.bits.len(),
                )?)?);
            }
            cells.push((relative, Some(term_of[cell.module_type.as_str()])));
        }
        let mut nets = Vec::new();
        for (net_name, net) in &module.netnames {
            if is_parameter_net(net) {
                continue;
            }
            write_scoped(&mut path, "", net_name);
            nets.extend(objects_of(bus_of(
                &path,
                net.offset,
                net.upto,
                net.bits.len(),
            )?)?);
        }
        let mut ports = Vec::new();
        if name == top {
            for (port_name, port) in &module.ports {
                write_scoped(&mut path, "", port_name);
                ports.extend(objects_of(bus_of(
                    &path,
                    port.offset,
                    port.upto,
                    port.bits.len(),
                )?)?);
            }
        }
        cells.sort();
        for list in [&mut pins, &mut nets, &mut ports] {
            list.sort_unstable_by(|a, b| a.path.cmp(&b.path));
            list.dedup_by(|a, b| a.path == b.path);
        }
        terms.push(BlockTermObjects {
            label: name.clone(),
            module: ty.original_module.clone(),
            cells,
            pins,
            nets,
            ports,
        });
    }
    Ok(BlockInventory {
        terms,
        declared: declarations.keys().cloned().collect(),
        top: term_of.get(top).copied().unwrap_or(0),
    })
}

/// The bits a visited selector denotes: a whole net, or one bit of it. Nothing is built until
/// [`Selected::bits`] is asked.
#[derive(Clone, Copy)]
enum Selected<'a> {
    Net(&'a Bits),
    Bit(&'a Bits, usize),
}
impl Selected<'_> {
    fn bits(self) -> Bits {
        match self {
            Selected::Net(bits) => bits.clone(),
            Selected::Bit(bits, position) => bits.slice(position..position + 1),
        }
    }
}

/// Visit canonical net selectors without decoding or splitting display paths.
/// Borrow scopes, bits and a reused path buffer so neither a filtered
/// projection nor the full inventory allocates per net or per net bit.
fn visit_net_selectors<'a>(
    design: &'a ElaboratedDesign,
    mut visit: impl FnMut(&str, &'a HierarchyPath, Selected<'a>),
) -> Result<()> {
    let scopes = std::iter::once((top_scope(), design.top.as_str())).chain(
        design
            .instances
            .iter()
            .map(|instance| (&instance.path, instance.module_type.as_str())),
    );
    let mut path = String::new();
    let mut bit_path = String::new();
    for (scope, module_type) in scopes {
        let module = design
            .modules
            .get(module_type)
            .context("missing selected or instance module")?;
        let prefix = scope.canonical();
        for (name, net) in &module.netnames {
            if is_parameter_net(net) {
                continue;
            }
            write_scoped(&mut path, &prefix, name);
            visit(&path, scope, Selected::Net(&net.bits));
            for position in 0..net.bits.len() {
                use std::fmt::Write;
                bit_path.clear();
                write!(
                    bit_path,
                    "{path}[{}]",
                    index(net.offset, net.upto, net.bits.len(), position)?
                )?;
                visit(&bit_path, scope, Selected::Bit(&net.bits, position));
            }
        }
    }
    Ok(())
}

/// Build all canonical selectors for the general Tcl query inventory.
pub fn net_selectors(design: &ElaboratedDesign) -> Result<Vec<NetSelector<'_>>> {
    let mut result = Vec::new();
    visit_net_selectors(design, |path, scope, bits| {
        result.push(NetSelector {
            path: path.to_owned(),
            scope,
            bits: bits.bits(),
        });
    })?;
    Ok(result)
}

/// Project only exact Net targets used by evaluated obligations into cable lookup.
/// Cell/domain obligations never make similarly spelled nets physical attachments.
#[cfg(test)]
pub(crate) fn constraint_net_selectors<'a>(
    design: &'a ElaboratedDesign,
    constraints: &ConstraintSet,
) -> Result<Vec<NetSelector<'a>>> {
    let targets: BTreeSet<_> = constraints
        .obligations
        .iter()
        .filter(|clause| clause.kind == ObjectKind::Net)
        .map(|clause| clause.target.as_str())
        .collect();
    if targets.is_empty() {
        return Ok(Vec::new());
    }
    let mut result = Vec::new();
    visit_net_selectors(design, |path, scope, bits| {
        if targets.contains(path) {
            result.push(NetSelector {
                path: path.to_owned(),
                scope,
                bits: bits.bits(),
            });
        }
    })?;
    Ok(result)
}

/// The complete general Tcl query inventory of one elaborated candidate:
/// every cell, port/pin (and bit) and net (and bit), interned once.
pub fn constraint_inventory(design: &ElaboratedDesign) -> Result<ObjectInventory> {
    let mut inventory = ObjectInventory::new();
    let mut path = String::new();
    for (scope, module) in modules(design)? {
        let prefix = scope.canonical();
        if !scope.0.is_empty() {
            inventory.push(ObjectKind::Cell, &prefix);
        }
        let kind = if scope.0.is_empty() {
            ObjectKind::Port
        } else {
            ObjectKind::Pin
        };
        for (name, port) in &module.ports {
            write_scoped(&mut path, &prefix, name);
            inventory.push(kind, &path);
            for position in 0..port.bits.len() {
                inventory.push_fmt(
                    kind,
                    format_args!(
                        "{path}[{}]",
                        index(port.offset, port.upto, port.bits.len(), position)?
                    ),
                );
            }
        }
    }
    visit_net_selectors(design, |path, _, _| inventory.push(ObjectKind::Net, path))?;
    Ok(inventory)
}

/// A hard conflict between two clauses is a rejection of the candidate; any other error stays.
pub(crate) fn as_rejection(error: anyhow::Error) -> anyhow::Error {
    if let Some(conflict) =
        error.downcast_ref::<fabric_verilog::constraints::ConflictingRequirements>()
    {
        ConstraintRejection(conflict.0.clone()).into()
    } else {
        error
    }
}

/// The constraint scripts a project authors, read and checked against the elaboration evidence.
pub(crate) fn authored_scripts(
    project: &Project,
    evidence: &fabric_verilog::elaborate::Evidence,
) -> Result<Vec<ConstraintScript>> {
    project
        .manifest
        .constraints
        .iter()
        .map(|file| {
            let (digest, bytes) = fabric_verilog::project::read_input(&project.root.join(file))
                .with_context(|| format!("cannot read constraint input {file}"))?;
            ensure!(
                evidence.inputs.contains(&digest),
                "constraint input {file} changed since elaboration or is missing from elaboration evidence"
            );
            Ok(ConstraintScript {
                path: file.clone(),
                source: String::from_utf8(bytes)
                    .with_context(|| format!("constraint input {file} is not UTF-8"))?,
            })
        })
        .collect::<Result<Vec<_>>>()
}

/// The properties every evaluation of a design's constraints enables.
pub(crate) fn enabled_properties() -> BTreeSet<ConstraintProperty> {
    [
        ConstraintProperty::ConnectorPositionMm,
        ConstraintProperty::RoutePolicy,
        ConstraintProperty::RouteSegments,
        ConstraintProperty::RackU,
        ConstraintProperty::SiblingOrder,
        ConstraintProperty::PositionMm,
        ConstraintProperty::RotationDeg,
        ConstraintProperty::Row,
        ConstraintProperty::ReachabilityTerminals,
        ConstraintProperty::ProveCableFailures,
        ConstraintProperty::MaxHopCount,
        ConstraintProperty::MaxLatencyPs,
        ConstraintProperty::MaxLatencyPathSpreadPs,
        ConstraintProperty::MaxLatencyPairSpreadPs,
        ConstraintProperty::SwitchTier,
        ConstraintProperty::PlaneElements,
        ConstraintProperty::PlaneFromDomain,
        ConstraintProperty::ContractPlanes,
        ConstraintProperty::ContractDisjoint,
        ConstraintProperty::ContractAllowShared,
        ConstraintProperty::ContractSeverity,
        ConstraintProperty::ContractJudgeEndpointLocal,
        ConstraintProperty::ContractMinPlanes,
        ConstraintProperty::ContractMaxPlanesLost,
        ConstraintProperty::ContractEndpoints,
        ConstraintProperty::ContractFailureKinds,
        ConstraintProperty::WiringFrom,
        ConstraintProperty::WiringTo,
        ConstraintProperty::WiringPattern,
        ConstraintProperty::WiringMap,
        ConstraintProperty::WiringPairs,
        ConstraintProperty::WiringSeverity,
        ConstraintProperty::PowerMembers,
        ConstraintProperty::MaxPowerMilliwatts,
        ConstraintProperty::PhysicalPort,
        ConstraintProperty::RequireRateBps,
        ConstraintProperty::MinRateBps,
        ConstraintProperty::BandwidthDownlinks,
        ConstraintProperty::BandwidthUplinks,
        ConstraintProperty::MaxOversubscription,
        ConstraintProperty::BandwidthDownlinkCells,
        ConstraintProperty::BandwidthUplinkCells,
        ConstraintProperty::RequireMode,
        ConstraintProperty::MaxLengthMm,
        ConstraintProperty::AllowedCableStock,
        ConstraintProperty::PreferredMode,
        ConstraintProperty::PreferredCableStock,
        ConstraintProperty::AllowedDevices,
        ConstraintProperty::PreferredDevice,
        ConstraintProperty::PreferredPort,
        ConstraintProperty::AllowedRackU,
        ConstraintProperty::PreferredRackU,
        ConstraintProperty::RequiredRoute,
        ConstraintProperty::PreferredRoute,
        ConstraintProperty::ReferenceDesignator,
        ConstraintProperty::Placement,
        ConstraintProperty::NoConnect,
        ConstraintProperty::OrientationAxes,
    ]
    .into_iter()
    .collect()
}

/// The tier a `RT_SWITCH_TIER` clause names, or the rejection of its value: one of the tiers of the
/// specification vocabulary (an NVLink enclosure is a different kind of node, so that tier is the
/// specification's to give, never a constraint's).
pub(crate) fn switch_tier_of_clause(
    obligation: &ConstraintObligation,
) -> Result<fabric_verilog::specification::SwitchTier> {
    use fabric_verilog::specification::SwitchTier;
    ensure!(
        obligation.kind == ObjectKind::Cell,
        "RT_SWITCH_TIER requires a cell"
    );
    let ConstraintValue::Text(name) = &obligation.value else {
        bail!("RT_SWITCH_TIER must be text")
    };
    let settable = || {
        crate::verilog::SWITCH_TIER_ORDER
            .into_iter()
            .filter(|tier| *tier != SwitchTier::Nvlink)
    };
    for tier in settable() {
        if crate::verilog::switch_tier_name(tier)? == *name {
            return Ok(tier);
        }
    }
    let valid = settable()
        .map(crate::verilog::switch_tier_name)
        .collect::<Result<Vec<_>>>()?
        .join(", ");
    bail!(
        "unknown switch tier {name} for {}: expected one of {valid}",
        obligation.target
    )
}

/// Evaluate author constraints only against objects in this elaborated candidate.
pub fn prepare(
    project: &Project,
    design: &ElaboratedDesign,
    _components: &crate::verilog::BoundComponents,
) -> Result<ConstraintSet> {
    prepare_design(project, design)
}

pub(crate) fn uninvoked() -> ConstraintSet {
    ConstraintSet {
        profile: fabric_verilog::tcl_tool::TCL_PROFILE.into(),
        tcl_version: "not_invoked".into(),
        source_documents: Default::default(),
        domains: Default::default(),
        planes: Default::default(),
        contracts: Default::default(),
        wiring_rules: Default::default(),
        obligations: Vec::new(),
    }
}

/// [`prepare`] without the bound components it never reads: the constraint set is a function of
/// the project and the elaborated design.
pub(crate) fn prepare_design(
    project: &Project,
    design: &ElaboratedDesign,
) -> Result<ConstraintSet> {
    project.verify_configuration()?;
    if project.manifest.constraints.is_empty() {
        // Native objects currently supply no implicit Tcl defaults. With no
        // authored scripts there are no obligations to evaluate, and building
        // the selector inventory would impose an unrelated size limit.
        return Ok(uninvoked());
    }
    let inventory = constraint_inventory(design)?;
    fabric_model::stage_timing::mark("constraint_inventory_built");
    let scripts = authored_scripts(project, &design.evidence)?;
    let enabled_properties = enabled_properties();
    let limits = constraint_limits(&project.manifest.resource_budgets, enabled_properties);
    // The block structure is built only for a script that names `current_block`, so every other
    // design is evaluated exactly as before. It is a few milliseconds from the elaborated modules;
    // the tree is not carried on the design.
    let uses_blocks = scripts
        .iter()
        .any(|script| script.source.contains("current_block"));
    if !uses_blocks {
        let evaluated = fabric_verilog::constraints::evaluate_inventory_with_blocks(
            &inventory, None, &scripts, &limits,
        )
        .map_err(as_rejection)?;
        mark_evaluation(&evaluated);
        return Ok(evaluated.root);
    }
    let tree = BlockTree::build(
        &design.top,
        &design.modules,
        &design.declarations,
        usize::MAX,
        usize::MAX,
    )?;
    let blocks = block_inventory(design, &tree)?;
    fabric_model::stage_timing::mark(&format!(
        "constraint_blocks terms={} own_cells={}",
        blocks.terms.len(),
        blocks
            .terms
            .iter()
            .map(|term| term.cells.len())
            .sum::<usize>()
    ));
    let evaluated = fabric_verilog::constraints::evaluate_inventory_with_blocks(
        &inventory,
        Some(&blocks),
        &scripts,
        &limits,
    )
    .map_err(as_rejection)?;
    mark_evaluation(&evaluated);
    let commands = evaluated.commands;
    let expanded = crate::constraint_blocks::expand(evaluated, &tree, &design.instances)
        .map_err(as_rejection)?;
    fabric_model::stage_timing::mark(&format!(
        "constraint_expand commands={commands} obligations={} domains={}",
        expanded.obligations.len(),
        expanded.domains.len()
    ));
    Ok(expanded)
}

/// One `stage_timing` mark of the Tcl evaluation: commands run, bodies run, clauses and domains
/// written in bodies, the process's wall time and its peak resident memory.
fn mark_evaluation(evaluated: &fabric_verilog::constraints::Evaluated) {
    fabric_model::stage_timing::mark(&format!(
        "constraint_tcl commands={} bodies={} root_obligations={} scoped_clauses={} scoped_domains={} tcl_seconds={:.3} tcl_peak_rss_mb={}",
        evaluated.commands,
        evaluated.bodies,
        evaluated.root.obligations.len(),
        evaluated.scoped.len(),
        evaluated.scoped_domains.len(),
        evaluated.elapsed.as_secs_f64(),
        evaluated.peak_memory_bytes / (1024 * 1024)
    ));
}

/// Default Tcl limits with any authored manifest budgets applied. Shared with
/// trusted replay through `ConstraintLimits::with_budgets`.
pub(crate) fn constraint_limits(
    budgets: &fabric_verilog::project::ResourceBudgets,
    enabled_properties: BTreeSet<ConstraintProperty>,
) -> ConstraintLimits {
    ConstraintLimits {
        enabled_properties,
        ..ConstraintLimits::default()
    }
    .with_budgets(budgets)
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct PinTarget {
    pub owner: String,
    pub interface: String,
    pub position: Option<usize>,
}
thread_local! {
    static PORT_BINDING_RESOLUTIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many times the calling thread has resolved port bindings. One lowering resolves them
/// once and hands the result to every pass (RT-ARCH-760).
pub fn port_binding_resolutions() -> usize {
    PORT_BINDING_RESOLUTIONS.with(|count| count.get())
}

pub(crate) fn require_fixed_port(target: &str, actual: &str, requested: &str) -> Result<()> {
    ensure_feasible!(
        actual == requested,
        "immutable pin map {target} binds to {actual}, not {requested}"
    );
    Ok(())
}

pub(crate) fn port_binding_error(
    error: anyhow::Error,
    obligation: &fabric_verilog::constraints::ConstraintObligation,
    constraints: &ConstraintSet,
) -> anyhow::Error {
    let error: anyhow::Error = if let Some(rejection) = error.downcast_ref::<ConstraintRejection>()
    {
        rejection
            .clone()
            .with_obligations([obligation], constraints)
            .into()
    } else if let Some(failure) =
        error.downcast_ref::<fabric_verilog::constraint_diagnostics::ConstraintFailure>()
    {
        failure
            .clone()
            .with_obligations([obligation], constraints)
            .into()
    } else {
        error
    };
    error.context(format!(
        "{}: {} on {}",
        obligation.source_description(),
        obligation.property.name(),
        obligation.target
    ))
}

/// Bind exact HDL interface bits to declared physical terminals. Pool choices
/// reserve all explicit selections before deterministic remaining assignments.
pub fn resolve_port_bindings(
    design: &ElaboratedDesign,
    components: &crate::verilog::BoundComponents,
    constraints: &ConstraintSet,
) -> Result<PortBindings> {
    PORT_BINDING_RESOLUTIONS.with(|count| count.set(count.get() + 1));
    // The pin index is read only by the clauses that name an instance pin as a port binding or a
    // port preference (below and in `assess_port_preferences`), always by its target spelling:
    // only those spellings are indexed, so a design without such a clause builds no index.
    let wanted_pins: BTreeSet<&str> = constraints
        .obligations
        .iter()
        .filter(|o| {
            (o.property == ConstraintProperty::PhysicalPort && o.kind == ObjectKind::Pin)
                || o.property == ConstraintProperty::PreferredPort
        })
        .map(|o| o.target.as_str())
        .collect();
    let mut pins = BTreeMap::new();
    let mut bindings = PortBindings::new();
    for instance in &design.instances {
        let owner = instance.path.canonical();
        let Some(bound) = components.get(&owner) else {
            continue;
        };
        let module = design
            .modules
            .get(&instance.module_type)
            .context("missing physical module")?;
        for (name, interface) in &bound.specification.interfaces {
            let port = module
                .ports
                .get(name)
                .context("missing physical HDL port")?;
            ensure!(
                port.bits.len() == interface.binding.width(),
                "wrong-width binding {owner}/{name}"
            );
            if wanted_pins.is_empty() {
                // No clause reads a pin: only the failure of the index arithmetic is kept.
                for position in 0..port.bits.len() {
                    index(port.offset, port.upto, port.bits.len(), position)?;
                }
            } else {
                let path = scoped(&instance.path, name);
                if wanted_pins.contains(path.as_str()) {
                    pins.insert(
                        path.clone(),
                        PinTarget {
                            owner: owner.clone(),
                            interface: name.clone(),
                            position: if port.bits.len() == 1 { Some(0) } else { None },
                        },
                    );
                }
                for position in 0..port.bits.len() {
                    let bit = format!(
                        "{path}[{}]",
                        index(port.offset, port.upto, port.bits.len(), position)?
                    );
                    if wanted_pins.contains(bit.as_str()) {
                        pins.insert(
                            bit,
                            PinTarget {
                                owner: owner.clone(),
                                interface: name.clone(),
                                position: Some(position),
                            },
                        );
                    }
                }
            }
            if let TerminalBinding::Fixed { terminals } = &interface.binding {
                bindings.insert((owner.clone(), name.clone()), terminals.clone());
            }
        }
    }
    let top_aliases = if constraints.obligations.iter().any(|obligation| {
        obligation.property == ConstraintProperty::PhysicalPort
            && obligation.kind == ObjectKind::Port
    }) {
        Some(TopPortAliases::new(design, components)?)
    } else {
        None
    };
    let ordinal = port_candidate_ordinal();
    let (bindings, observation) = select_port_bindings(
        components,
        constraints,
        &pins,
        top_aliases.as_ref(),
        ordinal,
        bindings,
    )?;
    observe_port_choices(observation);
    Ok(bindings)
}

pub(crate) fn select_named_pool_bindings(
    components: &crate::verilog::BoundComponents,
    constraints: &ConstraintSet,
    pins: &BTreeMap<String, PinTarget>,
    ordinal: usize,
) -> Result<(PortBindings, PortObservation)> {
    let mut bindings = PortBindings::new();
    for (owner, bound) in components {
        for (name, interface) in &bound.specification.interfaces {
            if let TerminalBinding::Fixed { terminals } = &interface.binding {
                bindings.insert((owner.clone(), name.clone()), terminals.clone());
            }
        }
    }
    select_port_bindings(components, constraints, pins, None, Some(ordinal), bindings)
}

pub(crate) fn port_candidate_ordinal() -> Option<usize> {
    PORT_SEARCH.with(|search| search.borrow().as_ref().map(|state| state.0))
}

fn select_port_bindings(
    components: &crate::verilog::BoundComponents,
    constraints: &ConstraintSet,
    pins: &BTreeMap<String, PinTarget>,
    top_aliases: Option<&TopPortAliases>,
    ordinal: Option<usize>,
    mut bindings: PortBindings,
) -> Result<(PortBindings, PortObservation)> {
    let mut selected: BTreeMap<(String, String, usize), String> = BTreeMap::new();
    let mut selected_clauses: BTreeMap<
        (String, String, usize),
        Vec<&fabric_verilog::constraints::ConstraintObligation>,
    > = BTreeMap::new();
    for obligation in &constraints.obligations {
        if obligation.property != ConstraintProperty::PhysicalPort {
            continue;
        }
        let outcome = (|| -> Result<()> {
            let pin = match obligation.kind {
                ObjectKind::Pin => pins
                    .get(&obligation.target)
                    .cloned()
                    .context("pin has no physical specification binding")?,
                ObjectKind::Port => match top_aliases {
                    Some(aliases) => aliases.resolve(&obligation.target)?,
                    None => pins
                        .get(&obligation.target)
                        .cloned()
                        .context("pin has no physical specification binding")?,
                },
                _ => bail!("physical port binding requires a top-level port or instance pin"),
            };
            let position = pin.position.context(
                "physical port binding requires one indexed attachment, not an entire vector",
            )?;
            let ConstraintValue::Text(value) = &obligation.value else {
                bail!("physical port binding requires a terminal ID")
            };
            let binding = &components[&pin.owner].specification.interfaces[&pin.interface].binding;
            match binding {
                TerminalBinding::Fixed { terminals } => {
                    require_fixed_port(&obligation.target, &terminals[position], value)?;
                }
                TerminalBinding::Pool { allowed, .. } => ensure_feasible!(
                    allowed.contains(value),
                    "terminal {value} is outside the declared port pool on {}",
                    obligation.target
                ),
                TerminalBinding::Template { .. } => {
                    anyhow::bail!("an unexpanded terminal template reached the engine")
                }
            }
            let key = (pin.owner.clone(), pin.interface.clone(), position);
            if let Some(old) = selected.insert(key.clone(), value.clone()) {
                ensure_feasible!(
                    old == *value,
                    "conflicting alias pin bindings on {}",
                    obligation.target
                );
            }
            selected_clauses.entry(key).or_default().push(obligation);
            Ok(())
        })();
        outcome.map_err(|error| port_binding_error(error, obligation, constraints))?;
    }
    let mut occupied: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for ((owner, _), terminals) in &bindings {
        for terminal in terminals {
            ensure!(
                occupied
                    .entry(owner.clone())
                    .or_default()
                    .insert(terminal.clone()),
                "duplicate fixed terminal {owner}/{terminal}"
            );
        }
    }
    for ((owner, interface, _), terminal) in &selected {
        if matches!(
            components[owner].specification.interfaces[interface].binding,
            TerminalBinding::Pool { .. }
        ) {
            if !occupied
                .entry(owner.clone())
                .or_default()
                .insert(terminal.clone())
            {
                let clauses = selected
                    .iter()
                    .filter(|((selected_owner, _, _), selected_terminal)| {
                        selected_owner == owner && *selected_terminal == terminal
                    })
                    .flat_map(|(key, _)| selected_clauses.get(key).into_iter().flatten().copied());
                return Err(ConstraintRejection::new(format!(
                    "duplicate physical port use at {owner}/{terminal}"
                ))
                .with_obligations(clauses, constraints)
                .into());
            }
        }
    }
    // Collect unpinned pool slots in canonical (owner, interface, position)
    // order. Each owner's lexicographically first matching proves feasibility
    // or names the exact slot whose declared pool cannot be completed.
    let mut pending: Vec<(String, (String, usize, Vec<String>))> = Vec::new();
    for (owner, bound) in components {
        for (name, interface) in &bound.specification.interfaces {
            if let TerminalBinding::Pool { allowed, width } = &interface.binding {
                for position in 0..*width {
                    if !selected.contains_key(&(owner.clone(), name.clone(), position)) {
                        let choices = allowed
                            .iter()
                            .cloned()
                            .collect::<BTreeSet<_>>()
                            .into_iter()
                            .collect::<Vec<_>>();
                        pending.push((owner.clone(), (name.clone(), position, choices)));
                    }
                }
            }
        }
    }
    let mut first = Vec::with_capacity(pending.len());
    let mut start = 0;
    let count_limit = crate::build::bandwidth::candidate_budget().saturating_add(2);
    let mut total_candidates = if ordinal == Some(0) {
        Some(Some(1usize))
    } else {
        None
    };
    while start < pending.len() {
        let owner = pending[start].0.clone();
        let end = start
            + pending[start..]
                .iter()
                .take_while(|slot| slot.0 == owner)
                .count();
        let group: Vec<_> = pending[start..end]
            .iter()
            .map(|slot| slot.1.clone())
            .collect();
        let used = occupied.get(&owner).cloned().unwrap_or_default();
        let picked = first_pool_matching(&group, used.clone()).map_err(|ordinal| {
            let (name, position, _) = &group[ordinal];
            ConstraintRejection::new(format!(
                "no feasible declared port-pool assignment at {owner}/{name}[{position}]"
            ))
            .with_obligations(
                selected_clauses
                    .iter()
                    .filter(|((selected_owner, _, _), _)| *selected_owner == owner)
                    .flat_map(|(_, clauses)| clauses.iter().copied()),
                constraints,
            )
        })?;
        if let Some(Some(total)) = total_candidates {
            let owner_pending: Vec<_> = pending[start..end].to_vec();
            let owner_occupied = BTreeMap::from([(owner.clone(), used)]);
            let owner_count =
                enumerate_pool_assignments(&owner_pending, &owner_occupied, count_limit).len();
            total_candidates = Some(if owner_count >= count_limit {
                None
            } else {
                total.checked_mul(owner_count)
            });
        }
        first.extend(picked);
        start = end;
    }
    // Later explicit port-assignment candidates come from the resolver. Every
    // candidate is a complete feasible matching in canonical lexicographic order.
    let (assignment, has_more) = match ordinal {
        None => (first, false),
        Some(ordinal) => {
            let mut found = enumerate_pool_assignments(&pending, &occupied, ordinal + 2);
            ensure!(
                found.first() == Some(&first),
                "canonical port-pool enumeration differs from its first matching"
            );
            let has_more = found.len() > ordinal + 1;
            found.truncate(ordinal + 1);
            ensure!(
                found.len() == ordinal + 1,
                "port-pool candidate {ordinal} does not exist"
            );
            (found.pop().expect("nonempty candidate list"), has_more)
        }
    };
    if !has_more && ordinal == Some(0) {
        total_candidates = Some(Some(1));
    }
    let pinned: BTreeSet<_> = selected.keys().cloned().collect();
    for ((owner, (name, position, _)), terminal) in pending.iter().zip(assignment) {
        selected.insert((owner.clone(), name.clone(), *position), terminal);
    }
    let mut choices = Vec::new();
    for (owner, bound) in components {
        for (name, interface) in &bound.specification.interfaces {
            if let TerminalBinding::Pool { width, .. } = &interface.binding {
                let terminals: Vec<String> = (0..*width)
                    .map(|position| selected[&(owner.clone(), name.clone(), position)].clone())
                    .collect();
                for (position, terminal) in terminals.iter().enumerate() {
                    let key = (owner.clone(), name.clone(), position);
                    choices.push(PortChoice {
                        owner: owner.clone(),
                        interface: name.clone(),
                        position,
                        terminal: terminal.clone(),
                        pinned: pinned.contains(&key),
                        specification: bound.specification.id.clone(),
                        sources: crate::verilog_route_choice::clause_sources(
                            selected_clauses.get(&key).into_iter().flatten().copied(),
                        ),
                    });
                }
                bindings.insert((owner.clone(), name.clone()), terminals);
            }
        }
    }
    let assessments = assess_port_preferences(constraints, components, pins, &selected)?;
    Ok((
        bindings,
        PortObservation {
            choices,
            assessments,
            has_more,
            total_candidates,
        },
    ))
}

pub(crate) fn observe_port_choices(observation: PortObservation) {
    PORT_SEARCH.with(|search| {
        if let Some(state) = search.borrow_mut().as_mut() {
            state.1 = Some(observation);
        }
    });
}
/// The lexicographically first globally feasible assignment of the slots of one component, in slot
/// order, not a greedy choice that may consume another interface's only terminal; `occupied` are
/// the terminals taken before. `Err(i)` is the slot that cannot be completed. The flat lowering
/// and the term track (per component, [`default_pool_selection`]) share it.
pub(crate) fn first_pool_matching(
    group: &[(String, usize, Vec<String>)],
    mut used: BTreeSet<String>,
) -> std::result::Result<Vec<String>, usize> {
    let mut picked = Vec::with_capacity(group.len());
    for ordinal in 0..group.len() {
        let (_, _, choices) = &group[ordinal];
        let mut chosen = None;
        for terminal in choices {
            if used.contains(terminal) {
                continue;
            }
            used.insert(terminal.clone());
            if feasible_pool_matching(&group[ordinal + 1..], &used) {
                chosen = Some(terminal.clone());
                break;
            }
            used.remove(terminal);
        }
        picked.push(chosen.ok_or(ordinal)?);
    }
    Ok(picked)
}

/// The pooled interfaces of a component with the terminals the default selection gives them
/// (every slot unpinned): the first complete matching of the component's own pool slots in
/// canonical (interface, position) order. It depends on the specification alone, so it is one
/// answer per component term whatever the number of its placements.
pub(crate) fn default_pool_selection(
    specification: &fabric_verilog::specification::ComponentSpecification,
) -> Result<BTreeMap<String, Vec<String>>> {
    let group = unpinned_pool_slots(specification);
    let picked = first_pool_matching(&group, BTreeSet::new()).map_err(|ordinal| {
        let (name, position, _) = &group[ordinal];
        anyhow::anyhow!(
            "no feasible declared port-pool assignment at {}/{name}[{position}]",
            specification.id
        )
    })?;
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for ((name, _, _), terminal) in group.iter().zip(picked) {
        out.entry(name.clone()).or_default().push(terminal);
    }
    Ok(out)
}

pub(crate) fn pool_has_multiple_matchings(
    specification: &fabric_verilog::specification::ComponentSpecification,
) -> bool {
    let slots = unpinned_pool_slots(specification);
    if slots.is_empty() {
        return false;
    }
    let pending: Vec<_> = slots
        .into_iter()
        .map(|slot| (String::new(), slot))
        .collect();
    enumerate_pool_assignments(&pending, &BTreeMap::new(), 2).len() > 1
}

fn unpinned_pool_slots(
    specification: &fabric_verilog::specification::ComponentSpecification,
) -> Vec<(String, usize, Vec<String>)> {
    let mut group: Vec<(String, usize, Vec<String>)> = Vec::new();
    for (name, interface) in &specification.interfaces {
        if let TerminalBinding::Pool { allowed, width } = &interface.binding {
            let choices: Vec<String> = allowed
                .iter()
                .cloned()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            for position in 0..*width {
                group.push((name.clone(), position, choices.clone()));
            }
        }
    }
    group
}

/// Record whether the resolver's first unpinned port choice had an alternative. Components
/// choose independently, so a second matching for any placed type is sufficient.
pub(crate) fn observe_unpinned_term_choices(cx: &crate::build::BuildCx<'_>) -> Result<()> {
    use crate::build::parts::{bound_of, Bound};
    if !PORT_SEARCH.with(|search| search.borrow().is_some()) {
        return Ok(());
    }
    let pinned = |property| {
        matches!(
            property,
            ConstraintProperty::PhysicalPort | ConstraintProperty::PreferredPort
        )
    };
    if cx.scoped().is_some_and(|scoped| {
        scoped.root.obligations.iter().any(|o| pinned(o.property))
            || scoped.scoped.iter().any(|o| pinned(o.obligation.property))
    }) || cx
        .constraints()
        .is_some_and(|set| set.obligations.iter().any(|o| pinned(o.property)))
    {
        return Ok(());
    }
    for term in cx.ids().keys() {
        let binding = cx.get::<Bound>(term)?;
        let Some(bound) = bound_of(&binding) else {
            continue;
        };
        let slots = unpinned_pool_slots(&bound.specification);
        if slots.is_empty() {
            continue;
        }
        let pending = slots
            .into_iter()
            .map(|slot| (String::new(), slot))
            .collect::<Vec<_>>();
        if enumerate_pool_assignments(&pending, &BTreeMap::new(), 2).len() == 2 {
            PORT_SEARCH.with(|search| {
                if let Some((_, observation)) = search.borrow_mut().as_mut() {
                    observation
                        .get_or_insert_with(PortObservation::default)
                        .has_more = true;
                }
            });
            break;
        }
    }
    Ok(())
}

fn feasible_pool_matching(
    pending: &[(String, usize, Vec<String>)],
    occupied: &BTreeSet<String>,
) -> bool {
    fn augment(
        slot: usize,
        pending: &[(String, usize, Vec<String>)],
        occupied: &BTreeSet<String>,
        seen: &mut BTreeSet<String>,
        owners: &mut BTreeMap<String, usize>,
    ) -> bool {
        for terminal in &pending[slot].2 {
            if occupied.contains(terminal) || !seen.insert(terminal.clone()) {
                continue;
            }
            if owners
                .get(terminal)
                .copied()
                .is_none_or(|other| augment(other, pending, occupied, seen, owners))
            {
                owners.insert(terminal.clone(), slot);
                return true;
            }
        }
        false
    }
    let mut owners = BTreeMap::new();
    (0..pending.len())
        .all(|slot| augment(slot, pending, occupied, &mut BTreeSet::new(), &mut owners))
}
/// One selected terminal for a declared selectable pool slot. `pinned` records
/// an authored `RT_PHYSICAL_PORT`; otherwise the engine chose it among the
/// explicitly permitted alternatives. Position is HDL interface bit order.
///
/// Source-bound explanation: `specification` names the immutable component
/// specification whose declared pool permits the terminal (the pool is a
/// specification fact, not a constraint clause), and `sources` are the sorted
/// distinct origins of the `RT_PHYSICAL_PORT` clauses that pinned this slot,
/// empty exactly when the engine chose it. Both are rechecked on reload.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortChoice {
    pub owner: String,
    pub interface: String,
    pub position: usize,
    pub terminal: String,
    pub pinned: bool,
    pub specification: String,
    pub sources: Vec<fabric_verilog::constraints::ConstraintOrigin>,
}

/// Rank of the selected terminal in one authored `RT_PREFERRED_PORT` list.
/// A permitted terminal absent from the list has rank equal to its length.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortPreferenceAssessment {
    pub target: String,
    pub owner: String,
    pub interface: String,
    pub position: usize,
    pub terminal: String,
    pub rank: u64,
    /// Origins of the one `RT_PREFERRED_PORT` clause that ranked this slot.
    pub sources: Vec<fabric_verilog::constraints::ConstraintOrigin>,
}

/// What one lowering observed about its port-pool candidate.
#[derive(Debug, Clone, Default)]
pub(crate) struct PortObservation {
    pub choices: Vec<PortChoice>,
    pub assessments: Vec<PortPreferenceAssessment>,
    pub has_more: bool,
    pub total_candidates: Option<Option<usize>>,
}

type PortSearchState = (usize, Option<PortObservation>);
thread_local! {
    /// The resolver's selected port-pool candidate for the lowering running on
    /// this thread. Every binding query inside one lowering must observe the
    /// same complete assignment, so the selector is scoped rather than threaded
    /// through each validator. Absent outside the resolver: candidate zero.
    static PORT_SEARCH: std::cell::RefCell<Option<PortSearchState>> =
        const { std::cell::RefCell::new(None) };
}

/// Run one lowering against canonical port-pool candidate `ordinal`.
pub(crate) fn with_port_candidate<T>(
    ordinal: usize,
    lower: impl FnOnce() -> T,
) -> (T, Option<PortObservation>) {
    struct Restore(Option<PortSearchState>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let previous = self.0.take();
            PORT_SEARCH.with(|search| *search.borrow_mut() = previous);
        }
    }
    let _restore = Restore(PORT_SEARCH.with(|search| search.replace(Some((ordinal, None)))));
    let value = lower();
    let observation = PORT_SEARCH.with(|search| {
        search
            .borrow_mut()
            .as_mut()
            .and_then(|state| state.1.take())
    });
    (value, observation)
}

/// The first `limit` complete pool matchings in lexicographic slot order.
/// Each step keeps the owner's remaining slots matchable, so no branch dead-ends.
fn enumerate_pool_assignments(
    pending: &[(String, (String, usize, Vec<String>))],
    occupied: &BTreeMap<String, BTreeSet<String>>,
    limit: usize,
) -> Vec<Vec<String>> {
    #[allow(clippy::too_many_arguments)]
    fn walk(
        slot: usize,
        pending: &[(String, (String, usize, Vec<String>))],
        locals: &[Vec<(String, usize, Vec<String>)>],
        group_of: &[(usize, usize)],
        used: &mut BTreeMap<String, BTreeSet<String>>,
        current: &mut Vec<String>,
        out: &mut Vec<Vec<String>>,
        limit: usize,
    ) {
        if out.len() >= limit {
            return;
        }
        if slot == pending.len() {
            out.push(current.clone());
            return;
        }
        let (owner, (_, _, choices)) = &pending[slot];
        let (group, offset) = group_of[slot];
        for terminal in choices {
            let owner_used = used.entry(owner.clone()).or_default();
            if !owner_used.insert(terminal.clone()) {
                continue;
            }
            if feasible_pool_matching(&locals[group][offset + 1..], owner_used) {
                current.push(terminal.clone());
                walk(
                    slot + 1,
                    pending,
                    locals,
                    group_of,
                    used,
                    current,
                    out,
                    limit,
                );
                current.pop();
            }
            used.get_mut(owner).expect("owner entry").remove(terminal);
            if out.len() >= limit {
                return;
            }
        }
    }
    let mut locals: Vec<Vec<(String, usize, Vec<String>)>> = Vec::new();
    let mut group_of = Vec::with_capacity(pending.len());
    for (index, (owner, slot)) in pending.iter().enumerate() {
        if index == 0 || pending[index - 1].0 != *owner {
            locals.push(Vec::new());
        }
        let group = locals.len() - 1;
        group_of.push((group, locals[group].len()));
        locals[group].push(slot.clone());
    }
    let mut used = occupied.clone();
    let mut out = Vec::new();
    walk(
        0,
        pending,
        &locals,
        &group_of,
        &mut used,
        &mut Vec::new(),
        &mut out,
        limit,
    );
    out
}

/// Validate and rank authored port preferences against the selected pool
/// terminals. Alternatives must be permitted pool members; preferences never
/// exclude a permitted terminal or override a pin.
fn assess_port_preferences(
    constraints: &ConstraintSet,
    components: &crate::verilog::BoundComponents,
    pins: &BTreeMap<String, PinTarget>,
    selected: &BTreeMap<(String, String, usize), String>,
) -> Result<Vec<PortPreferenceAssessment>> {
    let mut assessments = Vec::new();
    for obligation in &constraints.obligations {
        if obligation.property != ConstraintProperty::PreferredPort {
            continue;
        }
        let assessment = (|| -> Result<PortPreferenceAssessment> {
            ensure!(
                obligation.kind == ObjectKind::Pin,
                "port preference requires an instance pin"
            );
            let pin = pins
                .get(&obligation.target)
                .context("port preference target has no physical specification binding")?;
            let position = pin
                .position
                .context("port preference requires one indexed attachment, not an entire vector")?;
            let TerminalBinding::Pool { allowed, .. } =
                &components[&pin.owner].specification.interfaces[&pin.interface].binding
            else {
                bail!("port preference requires a selectable port pool, not an immutable pin map")
            };
            let ConstraintValue::Alternatives(alternatives) = &obligation.value else {
                bail!("port preference requires ordered terminal IDs")
            };
            for alternative in alternatives {
                ensure!(
                    allowed.contains(alternative),
                    "preferred terminal {alternative} is outside the declared port pool on {}",
                    obligation.target
                );
            }
            let terminal = selected
                .get(&(pin.owner.clone(), pin.interface.clone(), position))
                .context("unresolved port-pool slot")?;
            Ok(PortPreferenceAssessment {
                target: obligation.target.clone(),
                owner: pin.owner.clone(),
                interface: pin.interface.clone(),
                position,
                terminal: terminal.clone(),
                rank: preference_rank(&obligation.value, terminal)?,
                sources: crate::verilog_route_choice::clause_sources([obligation]),
            })
        })()
        .with_context(|| {
            format!(
                "{}: {} on {}",
                obligation.source_description(),
                obligation.property.name(),
                obligation.target
            )
        })?;
        assessments.push(assessment);
    }
    assessments.sort_by(|a, b| a.target.cmp(&b.target));
    Ok(assessments)
}

fn quantity(bound: &BoundSpecification, key: &str, owner: &str) -> Result<u64> {
    bound.facts.get(key).and_then(|q| q.value).ok_or_else(|| {
        fabric_verilog::constraint_diagnostics::ConstraintFailure::message(
            fabric_verilog::constraint_diagnostics::ConstraintFailureClass::IncompleteFacts,
            format!("missing {key} fact at {owner}; fix the component specification"),
        )
        .into()
    })
}
/// Validate hard obligations against realized, source-bound native facts, then
/// persist exact rack placement. No partially validated placements are published.
pub fn validate(
    constraints: &ConstraintSet,
    design: &ElaboratedDesign,
    components: &crate::verilog::BoundComponents,
    fabric: &mut FabricDef,
    network: &NetworkContext,
    root: &std::path::Path,
) -> Result<()> {
    let hierarchy = crate::verilog_placement_lookup::PlacementLookup::new(&design.instances)?;
    let mut placements = fabric.device_rack_placements.clone();
    let mut designators = crate::verilog_reference_designators::Designators::default();
    let mut spans: BTreeMap<String, Vec<(u64, u64, String)>> = BTreeMap::new();
    let origins = constraints
        .obligations
        .iter()
        .filter(|o| o.property == ConstraintProperty::RackU)
        .map(|o| (o.target.clone(), o.source_description()))
        .collect::<BTreeMap<_, _>>();
    // The clauses are checked in natural path order of their targets (`gx[2]` before `gx[10]`), so
    // the first fault worded is the one at the first placement in that order; the persisted order
    // of the obligations (by target string) is not touched.
    let mut checked: Vec<_> = constraints.obligations.iter().collect();
    checked.sort_by(|a, b| {
        fabric_model::path_order::compare_paths(&a.target, &b.target)
            .then_with(|| (a.kind, a.property).cmp(&(b.kind, b.property)))
    });
    for obligation in checked {
        let outcome = (|| -> Result<()> {
            // Exhaustive: each registered property has an explicit native decision,
            // so a new registry entry cannot compile without one.
            match obligation.property {
                ConstraintProperty::ConnectorPositionMm
                | ConstraintProperty::RoutePolicy
                | ConstraintProperty::RouteSegments => {} // Reprojected by verilog_fixed_routes before publishing.

                ConstraintProperty::BandwidthDownlinks
                | ConstraintProperty::BandwidthUplinks
                | ConstraintProperty::BandwidthDownlinkCells
                | ConstraintProperty::BandwidthUplinkCells
                | ConstraintProperty::MaxOversubscription => {} // Joint exact configured bandwidth validator.
                ConstraintProperty::ProveCableFailures => {} // Discharged against the sealed model by Lean at publication.
                ConstraintProperty::ReachabilityTerminals
                | ConstraintProperty::MaxHopCount
                | ConstraintProperty::MaxLatencyPs
                | ConstraintProperty::MaxLatencyPathSpreadPs
                | ConstraintProperty::MaxLatencyPairSpreadPs
                | ConstraintProperty::PlaneElements
                | ConstraintProperty::PlaneFromDomain
                | ConstraintProperty::ContractPlanes
                | ConstraintProperty::ContractDisjoint
                | ConstraintProperty::ContractAllowShared
                | ConstraintProperty::ContractSeverity
                | ConstraintProperty::ContractJudgeEndpointLocal
                | ConstraintProperty::ContractMinPlanes
                | ConstraintProperty::ContractMaxPlanesLost
                | ConstraintProperty::ContractEndpoints
                | ConstraintProperty::ContractFailureKinds
                | ConstraintProperty::WiringFrom
                | ConstraintProperty::WiringTo
                | ConstraintProperty::WiringPattern
                | ConstraintProperty::WiringMap
                | ConstraintProperty::WiringPairs
                | ConstraintProperty::WiringSeverity => {} // discharged against actual GraphIR lowering.
                ConstraintProperty::PowerMembers | ConstraintProperty::MaxPowerMilliwatts => {} // evaluated together below with typed membership.
                ConstraintProperty::PositionMm
                | ConstraintProperty::RotationDeg
                | ConstraintProperty::OrientationAxes
                | ConstraintProperty::Row
                | ConstraintProperty::SiblingOrder => {} // applied and independently revalidated by verilog_placement.
                ConstraintProperty::PhysicalPort => {} // resolve_port_bindings performs authoritative checks.
                ConstraintProperty::Placement | ConstraintProperty::NoConnect => {} // validated by verilog_board::capture, held to the built connectivity by verilog_board::check.
                ConstraintProperty::ReferenceDesignator => {
                    ensure!(
                        obligation.kind == ObjectKind::Cell,
                        "a reference designator requires a cell"
                    );
                    let ConstraintValue::Text(designator) = &obligation.value else {
                        bail!("a reference designator must be text")
                    };
                    designators.record(&obligation.target, designator, components, &hierarchy)?;
                }
                ConstraintProperty::SwitchTier => {} // applied to the bound components by apply_switch_tiers, before every reader of the tier.
                ConstraintProperty::PreferredMode
                | ConstraintProperty::PreferredCableStock
                | ConstraintProperty::AllowedDevices
                | ConstraintProperty::PreferredDevice
                | ConstraintProperty::PreferredPort => {} // Assessed below against actual realization; root ranks candidates.
                ConstraintProperty::AllowedRackU | ConstraintProperty::PreferredRackU => {} // Resolved by verilog_placement_choice and applied below.
                ConstraintProperty::RequiredRoute | ConstraintProperty::PreferredRoute => {} // Resolved by verilog_route_choice and reprojected by verilog_fixed_routes.
                ConstraintProperty::RackU => {
                    ensure!(
                        obligation.kind == ObjectKind::Cell,
                        "rack placement requires a cell"
                    );
                    let ConstraintValue::Unsigned(start) = obligation.value else {
                        bail!("rack start must be an integer")
                    };
                    let placement =
                        rack_placement(&obligation.target, start, components, &hierarchy)?;
                    if let Some(old) =
                        placements.insert(obligation.target.clone(), placement.clone())
                    {
                        ensure_feasible!(
                            old == placement,
                            "conflicting placements on {}",
                            obligation.target
                        );
                    }
                }
                ConstraintProperty::AllowedCableStock => {
                    let ConstraintValue::Alternatives(allowed) = &obligation.value else {
                        bail!("allowed cable stock requires a set of specification IDs")
                    };
                    ensure!(
                        !allowed.is_empty() && allowed.iter().all(|id| !id.is_empty()),
                        "allowed cable stock set must be nonempty"
                    );
                    if obligation.kind == ObjectKind::Cell {
                        // A link_request cell (RT-ARCH-122) was realized from
                        // this set by verilog_link_requests; recheck the result.
                        let bound = components.get(&obligation.target).with_context(|| {
                            format!("link_request {} was not realized", obligation.target)
                        })?;
                        ensure!(
                            bound.specification.kind == ComponentKind::Cable,
                            "link_request {} was not realized as cable stock",
                            obligation.target
                        );
                        ensure_feasible!(
                            allowed.contains(&bound.specification.id),
                            "link_request {} stock {} is outside allowed stock set {:?}",
                            obligation.target,
                            bound.specification.id,
                            allowed
                        );
                        return Ok(());
                    }
                    ensure!(
                        obligation.kind == ObjectKind::Net,
                        "allowed cable stock requires a net or a link_request cell"
                    );
                    let cables = network
                        .net_cables
                        .get(&obligation.target)
                        .filter(|cables| !cables.is_empty())
                        .context("allowed-stock target has no realized physical cable")?;
                    for cable_id in cables {
                        let bound = components.get(cable_id).with_context(|| {
                            format!("missing actual cable stock specification for {cable_id}")
                        })?;
                        ensure!(
                            matches!(
                                bound.specification.kind,
                                ComponentKind::Cable | ComponentKind::Assembly
                            ),
                            "stock requirement target {cable_id} is not cable stock"
                        );
                        installed_stock_in(cable_id, &bound.specification.id, allowed)?;
                    }
                }
                ConstraintProperty::RequireRateBps
                | ConstraintProperty::MinRateBps
                | ConstraintProperty::RequireMode
                | ConstraintProperty::MaxLengthMm => {
                    ensure!(
                        obligation.kind == ObjectKind::Net,
                        "network requirement requires a net"
                    );
                    let cables=network.net_cables.get(&obligation.target).filter(|v|!v.is_empty()).context("net has no realized physical cable; cannot enforce network requirement")?;
                    for cable_id in cables {
                        let cable = network.cables.get(cable_id).with_context(|| {
                            format!("missing native cable configuration {cable_id}")
                        })?;
                        validate_cable_requirement(
                            obligation,
                            cable_id,
                            cable,
                            network.length_unknown.get(cable_id).map(String::as_str),
                        )?;
                    }
                }
            }
            Ok(())
        })();
        outcome
            .map_err(|error| {
                if obligation.property == ConstraintProperty::RackU {
                    return crate::verilog_rack_diagnostics::annotate(
                        error,
                        crate::verilog_rack_diagnostics::clause_context(
                            obligation, design, root, components,
                        ),
                        [obligation],
                        constraints,
                    );
                }
                if let Some(rejection) = error.downcast_ref::<ConstraintRejection>() {
                    rejection
                        .clone()
                        .with_obligations([obligation], constraints)
                        .into()
                } else {
                    error
                }
            })
            .with_context(|| {
                format!(
                    "{}: {} on {}",
                    obligation.source_description(),
                    obligation.property.name(),
                    obligation.target
                )
            })?;
    }
    // Explicitly permitted placements of the current resolution candidate.
    for (target, start) in crate::verilog_placement_choice::select(constraints)? {
        let placement = rack_placement(&target, start, components, &hierarchy)
            .map_err(|error| {
                if let Some(rejection) = error.downcast_ref::<ConstraintRejection>() {
                    crate::verilog_rack_diagnostics::permitted_rejection(
                        rejection,
                        &target,
                        constraints,
                    )
                    .into()
                } else {
                    error
                }
            })
            .with_context(|| format!("permitted rack placement on {target}"))?;
        ensure!(
            placements.insert(target.clone(), placement).is_none(),
            "duplicate permitted placement on {target}"
        );
    }
    assess_preferences(constraints, network, components)?;
    for (path, placement) in &placements {
        ensure!(
            placement.start_u > 0 && placement.height_u > 0,
            "invalid persisted rack placement at {path}"
        );
        spans.entry(placement.rack_path.clone()).or_default().push((
            u64::from(placement.start_u),
            u64::from(placement.start_u) + u64::from(placement.height_u) - 1,
            path.clone(),
        ));
    }
    // The first rack in natural path order names the fault (`rack[2]` before `rack[10]`), the order
    // the term track names it in.
    let mut spans: Vec<_> = spans.into_iter().collect();
    spans.sort_by(|a, b| fabric_model::path_order::compare_paths(&a.0, &b.0));
    for (rack, mut rows) in spans {
        rows.sort();
        for pair in rows.windows(2) {
            if pair[1].0 <= pair[0].1 {
                let origin = |path: &String| {
                    origins
                        .get(path)
                        .map(String::as_str)
                        .unwrap_or("persisted placement")
                };
                let rejection = rack_overlap(
                    &rack,
                    (&pair[0].2, pair[0].0, pair[0].1, origin(&pair[0].2)),
                    (&pair[1].2, pair[1].0, pair[1].1, origin(&pair[1].2)),
                );
                let clauses = constraints.obligations.iter().filter(|clause| {
                    matches!(
                        clause.property,
                        ConstraintProperty::RackU | ConstraintProperty::AllowedRackU
                    ) && (clause.target == pair[0].2 || clause.target == pair[1].2)
                });
                let context = crate::verilog_rack_diagnostics::context(
                    Some(&rack),
                    [
                        (pair[0].2.as_str(), Some(pair[0].0)),
                        (pair[1].2.as_str(), Some(pair[1].0)),
                    ],
                    design,
                    root,
                    components,
                );
                return Err(crate::verilog_rack_diagnostics::annotate(
                    rejection.into(),
                    context,
                    clauses,
                    constraints,
                ));
            }
        }
    }
    crate::verilog_power::evaluate(design, components, constraints)?;
    fabric.device_rack_placements = placements;
    Ok(())
}

/// Native rack-unit placement of one rack-equipment target at an exact start.
/// Exceeding the rack's capacity is a hard rejection; missing facts are errors.
fn rack_placement(
    target: &str,
    start: u64,
    components: &crate::verilog::BoundComponents,
    hierarchy: &crate::verilog_placement_lookup::PlacementLookup,
) -> Result<fabric_model::RackPlacement> {
    let component = components
        .get(target)
        .context("rack placement target is not a physical component")?;
    ensure_rack_equipment(component)?;
    let instance = hierarchy
        .target(target)
        .context("rack target missing from authored hierarchy")?;
    let rack = hierarchy
        .rack_owner(&instance.path, |instance| {
            components
                .get(&instance.path.canonical())
                .is_some_and(|component| component.specification.kind == ComponentKind::Rack)
        })
        .context("rack placement requires an explicit physical rack ancestor")?;
    let rack_path = rack.path.canonical();
    let (start_u, height_u) = place_in_rack(
        target,
        start,
        component,
        &rack_path,
        &components[&rack_path],
        // A module of a tray has no rack height of its own: its tray is placed.
        || {
            components
                .iter()
                .find(|(path, bound)| {
                    crate::verilog_panels::is_module_tray(bound)
                        && target.starts_with(&format!("{path}/"))
                })
                .map(|(path, _)| path.clone())
        },
    )?;
    Ok(fabric_model::RackPlacement {
        rack_path,
        start_u,
        height_u,
    })
}

/// A target that can occupy rack units (the words of the flat and the composed placement).
pub(crate) fn ensure_rack_equipment(
    component: &fabric_verilog::specification::BoundSpecification,
) -> Result<()> {
    ensure!(
        crate::verilog_placement::is_rack_equipment(component),
        "component kind {:?} cannot occupy rack units",
        component.specification.kind
    );
    Ok(())
}

/// The rack units of `device` at `start` in `rack`, with the words of the flat build: the capacity
/// and height facts, the tray that has no height of its module, a positive start and a device
/// that fits. `target` and `rack_path` are the absolute paths the words name; `tray` finds the path
/// of the first module tray that holds the target, if any, when the height is missing. Shared by the flat validation and the
/// per-term composition (RT-ARCH-814 step 6b), so a fault is worded one way.
pub(crate) fn place_in_rack(
    target: &str,
    start: u64,
    device: &fabric_verilog::specification::BoundSpecification,
    rack_path: &str,
    rack: &fabric_verilog::specification::BoundSpecification,
    tray: impl FnOnce() -> Option<String>,
) -> Result<(u32, u32)> {
    let capacity = quantity(rack, "rack_units", rack_path)?;
    let height = match quantity(device, "rack_units", target) {
        Ok(height) => height,
        Err(error) => {
            if let Some(tray) = tray() {
                anyhow::bail!(
                    "RT_RACK_U on {target}: it sits in tray {tray} and has no rack height of its own; place the tray"
                );
            }
            return Err(error);
        }
    };
    rack_unit_end(target, start, height, rack_path, capacity)?;
    Ok((start.try_into()?, height.try_into()?))
}

/// Check the exact scalar bounds of one rack assignment, with its typed capacity rejection.
pub(crate) fn rack_unit_end(
    target: &str,
    start: u64,
    height: u64,
    rack_path: &str,
    capacity: u64,
) -> Result<u64> {
    ensure!(
        capacity > 0 && height > 0,
        "rack capacity and device height must be positive"
    );
    ensure!(start > 0, "rack start must be positive");
    let end = start
        .checked_add(height - 1)
        .context("rack placement arithmetic overflow")?;
    ensure_feasible!(
        end <= capacity,
        "{target} occupies U{start}..U{end}, exceeding {rack_path} capacity {capacity}"
    );
    Ok(end)
}

/// The rejection of two devices on one rack unit, with where each clause was written.
pub(crate) fn rack_overlap(
    rack: &str,
    first: (&str, u64, u64, &str),
    second: (&str, u64, u64, &str),
) -> ConstraintRejection {
    ConstraintRejection::new(format!(
        "rack {rack} overlap: {} at U{}..U{} ({}) and {} at U{}..U{} ({})",
        first.0, first.1, first.2, first.3, second.0, second.1, second.2, second.3
    ))
}

/// An evaluated preference; alternatives never exclude otherwise valid choices.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PreferenceAssessment {
    pub property: ConstraintProperty,
    pub target: String,
    pub cable: String,
    pub rank: u64,
    /// Producer origin of the one `RT_PREFERRED_MODE` or
    /// `RT_PREFERRED_CABLE_STOCK` clause that ranked it (RT-ARCH-124);
    /// rechecked on reload.
    pub sources: Vec<fabric_verilog::constraints::ConstraintOrigin>,
}

/// Persisted cable mode/stock assessments must equal a recomputation from the
/// captured net membership, selected configurations, bound specifications and
/// authored clauses, including each assessment's cited clause origin.
pub(crate) fn validate_persisted_preferences(
    assessments: &[PreferenceAssessment],
    constraints: &ConstraintSet,
    components: &crate::verilog::BoundComponents,
    net_cables: &BTreeMap<String, BTreeSet<String>>,
    configurations: &BTreeMap<String, ConfiguredCable>,
) -> Result<()> {
    let network = NetworkContext {
        net_cables: net_cables.clone(),
        cables: configurations.clone(),
        length_unknown: BTreeMap::new(),
    };
    ensure!(
        assessments == assess_preferences(constraints, &network, components)?,
        "persisted cable mode/stock preference assessments differ from selected cables or authored constraints"
    );
    Ok(())
}
/// Choose a feasible actual cable mode using authored preferences and stable ties.
pub fn select_cable_mode(
    cable_id: &str,
    candidates: &[ConfiguredCable],
    constraints: &ConstraintSet,
    network: &NetworkContext,
    objectives: &[String],
) -> Result<ConfiguredCable> {
    CableModeConstraints::new(constraints, objectives).select(cable_id, candidates, network)
}

/// Selection state tied to one immutable set of authored constraints/objectives.
pub(crate) struct CableModeConstraints<'a> {
    constraints: &'a ConstraintSet,
    objectives: &'a [String],
    validation_error: Option<String>,
    nets_by_target: std::collections::HashMap<&'a str, Vec<&'a ConstraintObligation>>,
    #[cfg(test)]
    visited_obligations: std::sync::atomic::AtomicUsize,
}

/// Pre-indexed `net_cables` view for `O(1)` repeated [`CableModeIndex::select`] calls
/// when `net_cables` is immutable.
pub(crate) struct CableModeIndex<'a> {
    base: &'a CableModeConstraints<'a>,
    cable_targets: std::collections::HashMap<&'a str, Vec<&'a str>>,
}

impl<'a> CableModeConstraints<'a> {
    pub(crate) fn new(constraints: &'a ConstraintSet, objectives: &'a [String]) -> Self {
        Self::for_obligations(constraints, objectives, &constraints.obligations)
    }

    fn for_obligations(
        constraints: &'a ConstraintSet,
        objectives: &'a [String],
        obligations: impl IntoIterator<Item = &'a ConstraintObligation>,
    ) -> Self {
        // Retain authored order and the original clauses for diagnostics. Construction is
        // infallible; any objective/preference error is captured and reported on selection.
        let mut validation_error: Option<String> = None;
        let mut objective_set = BTreeSet::new();
        for objective in objectives {
            if !matches!(
                objective.as_str(),
                "RT_PREFERRED_MODE"
                    | "RT_PREFERRED_CABLE_STOCK"
                    | "RT_PREFERRED_DEVICE"
                    | "RT_PREFERRED_PORT"
                    | "RT_PREFERRED_RACK_U"
                    | "RT_PREFERRED_ROUTE"
            ) {
                validation_error
                    .get_or_insert_with(|| format!("unsupported preference objective {objective}"));
            } else if !objective_set.insert(objective.as_str()) {
                validation_error
                    .get_or_insert_with(|| format!("duplicate preference objective {objective}"));
            }
        }
        let mut selection = Self {
            constraints,
            objectives,
            validation_error,
            nets_by_target: std::collections::HashMap::new(),
            #[cfg(test)]
            visited_obligations: std::sync::atomic::AtomicUsize::new(0),
        };
        for obligation in obligations {
            selection.record_visit();
            if matches!(
                obligation.property,
                ConstraintProperty::PreferredMode
                    | ConstraintProperty::PreferredCableStock
                    | ConstraintProperty::PreferredDevice
                    | ConstraintProperty::PreferredPort
                    | ConstraintProperty::PreferredRackU
                    | ConstraintProperty::PreferredRoute
            ) && selection.validation_error.is_none()
                && !objective_set.contains(obligation.property.name())
            {
                selection.validation_error = Some(format!(
                    "authored preference {} requires its manifest objective",
                    obligation.property.name()
                ));
            }
            if obligation.kind == ObjectKind::Net {
                selection
                    .nets_by_target
                    .entry(obligation.target.as_str())
                    .or_default()
                    .push(obligation);
            }
        }
        selection
    }

    #[inline]
    fn record_visit(&self) {
        #[cfg(test)]
        self.visited_obligations
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    pub(crate) fn index_net_cables(
        &'a self,
        net_cables: &'a BTreeMap<String, BTreeSet<String>>,
    ) -> CableModeIndex<'a> {
        let mut cable_targets: std::collections::HashMap<&'a str, Vec<&'a str>> =
            std::collections::HashMap::new();
        if !self.nets_by_target.is_empty() && !net_cables.is_empty() {
            if net_cables.len() <= self.nets_by_target.len() {
                for (target, cables) in net_cables {
                    if self.nets_by_target.contains_key(target.as_str()) {
                        for cable in cables {
                            cable_targets
                                .entry(cable.as_str())
                                .or_default()
                                .push(target.as_str());
                        }
                    }
                }
            } else {
                for &target in self.nets_by_target.keys() {
                    if let Some(cables) = net_cables.get(target) {
                        for cable in cables {
                            cable_targets
                                .entry(cable.as_str())
                                .or_default()
                                .push(target);
                        }
                    }
                }
            }
        }
        CableModeIndex {
            base: self,
            cable_targets,
        }
    }

    pub(crate) fn select(
        &self,
        cable_id: &str,
        candidates: &[ConfiguredCable],
        network: &NetworkContext,
    ) -> Result<ConfiguredCable> {
        self.select_with(
            cable_id,
            candidates,
            &network.net_cables,
            network.length_unknown.get(cable_id).map(String::as_str),
        )
    }

    /// [`Self::select`] over the net membership and the reason this cable's length is unknown
    /// (the only two things it reads of the network), so a caller that lowers many cables side
    /// by side needs no network of its own.
    pub(crate) fn select_with(
        &self,
        cable_id: &str,
        candidates: &[ConfiguredCable],
        net_cables: &BTreeMap<String, BTreeSet<String>>,
        length_unknown: Option<&str>,
    ) -> Result<ConfiguredCable> {
        let prefs_span = fabric_model::stage_timing::span("select.preferences_scan");
        if let Some(msg) = &self.validation_error {
            bail!("{msg}");
        }
        drop(prefs_span);
        let nets_span = fabric_model::stage_timing::span("select.nets_scan");
        let mut relevant: Vec<&'a ConstraintObligation> = Vec::new();
        if !self.nets_by_target.is_empty() && !net_cables.is_empty() {
            if net_cables.len() <= self.nets_by_target.len() {
                for (target, cables) in net_cables {
                    if cables.contains(cable_id) {
                        if let Some(obs) = self.nets_by_target.get(target.as_str()) {
                            for &ob in obs {
                                self.record_visit();
                                relevant.push(ob);
                            }
                        }
                    }
                }
            } else {
                for (&target, obs) in &self.nets_by_target {
                    if net_cables
                        .get(target)
                        .is_some_and(|cables| cables.contains(cable_id))
                    {
                        for &ob in obs {
                            self.record_visit();
                            relevant.push(ob);
                        }
                    }
                }
            }
        }
        relevant.sort_by(|a, b| (&a.target, a.property).cmp(&(&b.target, b.property)));
        drop(nets_span);
        self.select_relevant(cable_id, candidates, &relevant, length_unknown)
    }

    fn select_relevant(
        &self,
        cable_id: &str,
        candidates: &[ConfiguredCable],
        relevant: &[&'a ConstraintObligation],
        length_unknown: Option<&str>,
    ) -> Result<ConfiguredCable> {
        let constraints = self.constraints;
        let objectives = self.objectives;
        let mut required_modes = BTreeSet::new();
        let mut required_rates = BTreeSet::new();
        let mut min_rate = None;
        let mut max_length = None;
        for &obligation in relevant {
            match (&obligation.property, &obligation.value) {
                (ConstraintProperty::RequireMode, ConstraintValue::Text(mode)) => {
                    required_modes.insert(mode.as_str());
                }
                (ConstraintProperty::RequireRateBps, ConstraintValue::Unsigned(rate)) => {
                    required_rates.insert(*rate);
                }
                (ConstraintProperty::MinRateBps, ConstraintValue::Unsigned(rate)) => {
                    ensure!(*rate > 0, "minimum configured rate must be positive");
                    min_rate = Some(min_rate.map_or(*rate, |old: u64| old.max(*rate)));
                }
                (ConstraintProperty::MaxLengthMm, ConstraintValue::Unsigned(length)) => {
                    max_length = Some(max_length.map_or(*length, |old: u64| old.min(*length)));
                }
                (
                    ConstraintProperty::RequireMode
                    | ConstraintProperty::RequireRateBps
                    | ConstraintProperty::MinRateBps
                    | ConstraintProperty::MaxLengthMm,
                    _,
                ) => bail!("invalid typed hard requirement on cable {cable_id}"),
                _ => {}
            }
        }
        if required_modes.len() > 1
            || required_rates.len() > 1
            || required_rates
                .first()
                .is_some_and(|exact| min_rate.is_some_and(|minimum| *exact < minimum))
        {
            return Err(ConstraintRejection::new(format!(
                "conflicting exact mode/rate requirements on cable {cable_id}"
            ))
            .with_obligations(
                relevant.iter().copied().filter(|item| {
                    matches!(
                        item.property,
                        ConstraintProperty::RequireMode
                            | ConstraintProperty::RequireRateBps
                            | ConstraintProperty::MinRateBps
                    )
                }),
                constraints,
            )
            .into());
        }
        let mut seen = BTreeMap::new();
        let mut feasible = Vec::new();
        for candidate in candidates {
            ensure!(
                !candidate.mode.is_empty(),
                "missing configured mode ID on cable {cable_id}"
            );
            if let Some(previous) = seen.insert(&candidate.mode, candidate) {
                ensure!(
                    previous == candidate,
                    "inconsistent configured candidates for mode {}",
                    candidate.mode
                );
                continue;
            }
            if !required_modes.is_empty() && !required_modes.contains(candidate.mode.as_str()) {
                continue;
            }
            if let Some(rate) = required_rates.first() {
                let actual = candidate.rate_bps.ok_or_else(|| {
                    missing_rate(&format!("{cable_id} mode {}", candidate.mode)).with_obligations(
                        relevant
                            .iter()
                            .copied()
                            .filter(|clause| clause.property == ConstraintProperty::RequireRateBps),
                        constraints,
                    )
                })?;
                if actual != *rate {
                    continue;
                }
            }
            if let Some(minimum) = min_rate {
                let actual = candidate.rate_bps.ok_or_else(|| {
                    missing_rate(cable_id).with_obligations(
                        relevant
                            .iter()
                            .copied()
                            .filter(|clause| clause.property == ConstraintProperty::MinRateBps),
                        constraints,
                    )
                })?;
                if actual < minimum {
                    continue;
                }
            }
            if let Some(maximum) = max_length {
                let actual = candidate.length_nm.ok_or_else(|| {
                    length_fact_failure(cable_id, length_unknown).with_obligations(
                        relevant
                            .iter()
                            .copied()
                            .filter(|clause| clause.property == ConstraintProperty::MaxLengthMm),
                        constraints,
                    )
                })?;
                if u128::from(actual) > u128::from(maximum) * 1_000_000 {
                    continue;
                }
            }
            let mut ranks = Vec::new();
            for objective in objectives {
                // Stock identity is fixed for these mode choices and is ranked by
                // the root resolver across realized candidates, never inferred here.
                if objective != "RT_PREFERRED_MODE" {
                    continue;
                }
                for &obligation in relevant {
                    if obligation.property == ConstraintProperty::PreferredMode {
                        ranks.push(preference_rank(&obligation.value, &candidate.mode)?);
                    }
                }
            }
            feasible.push((ranks, candidate.mode.clone(), candidate));
        }
        feasible.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
        feasible
            .first()
            .map(|(_, _, candidate)| (*candidate).clone())
            .ok_or_else(|| {
                ConstraintRejection::new(format!(
                    "no compatible configured mode/rate satisfies hard requirements on cable {cable_id}: {}",
                    relevant.iter().filter(|obligation|matches!(obligation.property,ConstraintProperty::RequireMode|ConstraintProperty::RequireRateBps|ConstraintProperty::MinRateBps|ConstraintProperty::MaxLengthMm))
                        .map(|obligation|format!("{} {:?} on {} at {}",obligation.property.name(),obligation.value,obligation.target,obligation.source_description())).collect::<Vec<_>>().join("; ")
                )).with_obligations(relevant.iter().copied().filter(|item| matches!(item.property, ConstraintProperty::RequireMode | ConstraintProperty::RequireRateBps
                        | ConstraintProperty::MinRateBps | ConstraintProperty::MaxLengthMm)), constraints)
                .into()
            })
    }
}

impl<'a> CableModeIndex<'a> {
    pub(crate) fn select(
        &self,
        cable_id: &str,
        candidates: &[ConfiguredCable],
        length_unknown: Option<&str>,
    ) -> Result<ConfiguredCable> {
        let prefs_span = fabric_model::stage_timing::span("select.preferences_scan");
        if let Some(msg) = &self.base.validation_error {
            bail!("{msg}");
        }
        drop(prefs_span);
        let nets_span = fabric_model::stage_timing::span("select.nets_scan");
        let mut relevant: Vec<&'a ConstraintObligation> = Vec::new();
        if let Some(targets) = self.cable_targets.get(cable_id) {
            for &target in targets {
                if let Some(obs) = self.base.nets_by_target.get(target) {
                    for &ob in obs {
                        self.base.record_visit();
                        relevant.push(ob);
                    }
                }
            }
        }
        relevant.sort_by(|a, b| (&a.target, a.property).cmp(&(&b.target, b.property)));
        drop(nets_span);
        self.base
            .select_relevant(cable_id, candidates, &relevant, length_unknown)
    }
}

/// Resolve a passive path by intersecting finite physical tuple domains. Mode IDs
/// remain cable-local, and preference vectors use the root resolver's ordering.
#[cfg(test)]
pub(crate) fn select_passive_path_modes(
    cable_ids: &[String],
    candidates: &BTreeMap<String, Vec<ConfiguredCable>>,
    constraints: &ConstraintSet,
    network: &mut NetworkContext,
    components: &crate::verilog::BoundComponents,
    objectives: &[String],
) -> Result<()> {
    if let Some(choices) = passive_path_choices(
        cable_ids,
        candidates,
        constraints,
        &network.net_cables,
        None,
        components,
        objectives,
    )? {
        network.cables.extend(choices);
    }
    Ok(())
}

/// The net clauses of a design by net, and the nets of each cable, for the choices of many
/// passive paths over the same constraints and net membership.
pub(crate) struct PassivePathIndex<'a> {
    /// The positions in the constraint set's obligations of each net's clauses, in order.
    by_target: std::collections::HashMap<&'a str, Vec<usize>>,
    /// The nets that hold each cable and have clauses.
    cable_targets: std::collections::HashMap<&'a str, Vec<&'a str>>,
}

impl<'a> PassivePathIndex<'a> {
    pub(crate) fn new(
        constraints: &'a ConstraintSet,
        net_cables: &'a BTreeMap<String, BTreeSet<String>>,
    ) -> Self {
        let mut by_target: std::collections::HashMap<&str, Vec<usize>> = Default::default();
        for (position, clause) in constraints.obligations.iter().enumerate() {
            if clause.kind == ObjectKind::Net {
                by_target
                    .entry(clause.target.as_str())
                    .or_default()
                    .push(position);
            }
        }
        let mut cable_targets: std::collections::HashMap<&str, Vec<&str>> = Default::default();
        for (net, cables) in net_cables {
            if by_target.contains_key(net.as_str()) {
                for cable in cables {
                    cable_targets
                        .entry(cable.as_str())
                        .or_default()
                        .push(net.as_str());
                }
            }
        }
        Self {
            by_target,
            cable_targets,
        }
    }

    /// Check an addressed cable using exactly its authored net clauses.
    pub(crate) fn cable_selection(
        &self,
        constraints: &'a ConstraintSet,
        objectives: &'a [String],
        cable: &str,
    ) -> Option<CableModeConstraints<'a>> {
        let mut positions: Vec<_> = self
            .cable_targets
            .get(cable)?
            .iter()
            .flat_map(|target| self.by_target[target].iter().copied())
            .collect();
        positions.sort_unstable();
        Some(CableModeConstraints::for_obligations(
            constraints,
            objectives,
            positions
                .into_iter()
                .map(|position| &constraints.obligations[position]),
        ))
    }
}

/// The cable choices [`select_passive_path_modes`] makes for one passive path (none for a path
/// of fewer than two cables). It reads the net membership of the cables and writes nothing, so
/// the choices of many paths may be made side by side and applied in path order.
pub(crate) fn passive_path_choices(
    cable_ids: &[String],
    candidates: &BTreeMap<String, Vec<ConfiguredCable>>,
    constraints: &ConstraintSet,
    net_cables: &BTreeMap<String, BTreeSet<String>>,
    index: Option<&PassivePathIndex<'_>>,
    components: &crate::verilog::BoundComponents,
    objectives: &[String],
) -> Result<Option<BTreeMap<String, ConfiguredCable>>> {
    if cable_ids.len() < 2 {
        return Ok(None);
    }
    let ids: BTreeSet<_> = cable_ids.iter().cloned().collect();
    let mut local = NetworkContext::default();
    let mut obligations = Vec::new();
    let scan_span = fabric_model::stage_timing::span("compose.check_scan_obligations");
    if let Some(index) = index {
        // The same clauses, in the same authored order, found by the nets the path's cables are
        // on instead of by a scan of every clause.
        let mut targets: BTreeSet<&str> = BTreeSet::new();
        for id in &ids {
            if let Some(nets) = index.cable_targets.get(id.as_str()) {
                targets.extend(nets.iter().copied());
            }
        }
        let mut picked: Vec<usize> = Vec::new();
        for target in targets {
            local.net_cables.insert(
                target.to_owned(),
                net_cables[target].intersection(&ids).cloned().collect(),
            );
            picked.extend(index.by_target[target].iter().copied());
        }
        picked.sort_unstable();
        obligations.extend(
            picked
                .into_iter()
                .map(|i| constraints.obligations[i].clone()),
        );
    } else {
        for clause in constraints
            .obligations
            .iter()
            .filter(|clause| clause.kind == ObjectKind::Net)
        {
            let Some(cables) = net_cables.get(&clause.target) else {
                continue;
            };
            let relevant: BTreeSet<_> = cables.intersection(&ids).cloned().collect();
            if !relevant.is_empty() {
                local.net_cables.insert(clause.target.clone(), relevant);
                obligations.push(clause.clone());
            }
        }
    }
    let local_constraints = ConstraintSet {
        profile: constraints.profile.clone(),
        tcl_version: constraints.tcl_version.clone(),
        source_documents: constraints.source_documents.clone(),
        domains: Default::default(),
        planes: Default::default(),
        contracts: Default::default(),
        wiring_rules: Default::default(),
        obligations,
    };
    drop(scan_span);
    let _domains_span = fabric_model::stage_timing::span("compose.check_domains");
    let ids_vec: Vec<String> = ids.into_iter().collect();
    let id_index: BTreeMap<&str, usize> = ids_vec
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i))
        .collect();
    let mut targets_sorted: Vec<&str> = local_constraints
        .obligations
        .iter()
        .map(|o| o.target.as_str())
        .collect();
    targets_sorted.sort_unstable();
    targets_sorted.dedup();
    let target_rank_of: BTreeMap<&str, usize> = targets_sorted
        .into_iter()
        .enumerate()
        .map(|(i, t)| (t, i))
        .collect();

    let mut path_cables = Vec::with_capacity(ids_vec.len());
    for id in &ids_vec {
        let bound = components
            .get(id)
            .context("missing declared passive cable specification")?;
        let mut cands = Vec::new();
        for candidate in candidates
            .get(id)
            .context("missing passive cable candidate domain")?
        {
            let mode = bound
                .modes
                .get(&candidate.mode)
                .context("missing declared passive cable mode")?;
            cands.push(
                crate::build::passive_requirements::path_modes::PassiveModeCandidate {
                    mode: candidate.mode.clone(),
                    mode_key: crate::verilog_internal::mode_key(mode),
                    rate_bps: candidate.rate_bps,
                    length_nm: candidate.length_nm,
                },
            );
        }
        path_cables.push(
            crate::build::passive_requirements::path_modes::PassiveCableClassSig {
                stock_id: bound.specification.id.clone(),
                length_unknown: local.length_unknown.get(id).cloned(),
                candidates: cands,
            },
        );
    }
    let net_clauses: Vec<crate::build::passive_requirements::path_modes::PassiveNetClause> =
        local_constraints
            .obligations
            .iter()
            .map(|clause| {
                let mut cable_indices: Vec<usize> = local
                    .net_cables
                    .get(&clause.target)
                    .into_iter()
                    .flatten()
                    .filter_map(|cid| id_index.get(cid.as_str()).copied())
                    .collect();
                cable_indices.sort_unstable();
                cable_indices.dedup();
                crate::build::passive_requirements::path_modes::PassiveNetClause {
                    target_rank: target_rank_of[clause.target.as_str()],
                    property: crate::build::passive_requirements::path_modes::PassiveClauseProperty::from_constraint(clause.property),
                    value: crate::build::passive_requirements::path_modes::PassiveClauseValue::from_constraint(clause.property, &clause.value),
                    cable_indices,
                }
            })
            .collect();
    let class_key = crate::build::passive_requirements::path_modes::PassivePathClassKey {
        cables: path_cables,
        tie_order: (0..ids_vec.len()).collect(),
        net_clauses,
        objectives: objectives.to_vec(),
    };
    let solution =
        crate::build::passive_requirements::path_modes::choose_passive_path_modes(&class_key)
            .map_err(|err| {
                format_passive_mode_error(
                    err,
                    cable_ids,
                    &ids_vec,
                    &local_constraints.obligations,
                    constraints,
                )
            })?;
    let choices: BTreeMap<String, ConfiguredCable> =
        ids_vec.into_iter().zip(solution.cable_modes).collect();
    Ok(Some(choices))
}

pub(crate) fn format_passive_mode_error(
    err: crate::build::passive_requirements::path_modes::PassiveModeError,
    path_cable_ids: &[String],
    sorted_cable_ids: &[String],
    obligations: &[ConstraintObligation],
    constraints: &ConstraintSet,
) -> anyhow::Error {
    use crate::build::passive_requirements::path_modes::PassiveModeError;
    let pick_obligations = |indices: &[usize]| -> Vec<&ConstraintObligation> {
        indices.iter().filter_map(|&i| obligations.get(i)).collect()
    };
    match err {
        PassiveModeError::InvalidObjective(objective) => {
            anyhow::anyhow!("unsupported preference objective {objective}")
        }
        PassiveModeError::DuplicateObjective(objective) => {
            anyhow::anyhow!("duplicate preference objective {objective}")
        }
        PassiveModeError::MissingObjective(property) => anyhow::anyhow!(
            "authored preference {} requires its manifest objective",
            property.name()
        ),
        PassiveModeError::InvalidHardRequirement {
            cable_index,
            message,
        } => {
            if message == "minimum configured rate must be positive" {
                anyhow::anyhow!(message)
            } else {
                let cable_id = sorted_cable_ids
                    .get(cable_index)
                    .map_or("<unknown>", String::as_str);
                anyhow::anyhow!("invalid typed hard requirement on cable {cable_id}")
            }
        }
        PassiveModeError::ConflictingHard {
            cable_index,
            clause_indices,
        } => {
            let cable_id = sorted_cable_ids
                .get(cable_index)
                .map_or("<unknown>", String::as_str);
            ConstraintRejection::new(format!(
                "conflicting exact mode/rate requirements on cable {cable_id}"
            ))
            .with_obligations(pick_obligations(&clause_indices), constraints)
            .into()
        }
        PassiveModeError::MissingRate {
            cable_index,
            mode,
            clause_indices,
        } => {
            let cable_id = sorted_cable_ids
                .get(cable_index)
                .map_or("<unknown>", String::as_str);
            let label = match mode {
                Some(m) => format!("{cable_id} mode {m}"),
                None => cable_id.to_owned(),
            };
            missing_rate(&label)
                .with_obligations(pick_obligations(&clause_indices), constraints)
                .into()
        }
        PassiveModeError::MissingLength {
            cable_index,
            reason,
            clause_indices,
        } => {
            let cable_id = sorted_cable_ids
                .get(cable_index)
                .map_or("<unknown>", String::as_str);
            length_fact_failure(cable_id, reason.as_deref())
                .with_obligations(pick_obligations(&clause_indices), constraints)
                .into()
        }
        PassiveModeError::InconsistentCandidate { mode, .. } => {
            anyhow::anyhow!("inconsistent configured candidates for mode {mode}")
        }
        PassiveModeError::MissingModeId { cable_index } => {
            let cable_id = sorted_cable_ids
                .get(cable_index)
                .map_or("<unknown>", String::as_str);
            anyhow::anyhow!("missing configured mode ID on cable {cable_id}")
        }
        PassiveModeError::IncompleteFacts {
            field_name,
            clause_indices,
        } => fabric_verilog::constraint_diagnostics::ConstraintFailure::message(
            fabric_verilog::constraint_diagnostics::ConstraintFailureClass::IncompleteFacts,
            format!(
                "missing physical mode facts ({field_name}) across passive path {path_cable_ids:?}; fix the component specifications before claiming infeasibility"
            ),
        )
        .with_obligations(pick_obligations(&clause_indices), constraints)
        .into(),
        PassiveModeError::NoCommonMode { clause_indices } => {
            let hard_desc = pick_obligations(&clause_indices)
                .into_iter()
                .map(|clause| {
                    format!(
                        "{} {:?} on {} at {}",
                        clause.property.name(),
                        clause.value,
                        clause.target,
                        clause.source_description()
                    )
                })
                .collect::<Vec<_>>()
                .join("; ");
            ConstraintRejection::new(format!(
                "no common configured physical mode across passive path {:?}; hard clauses: {}",
                path_cable_ids, hard_desc
            ))
            .with_obligations(pick_obligations(&clause_indices), constraints)
            .into()
        }
        PassiveModeError::PreferenceError {
            clause_index,
            message,
        } => {
            if let Some(ob) = obligations.get(clause_index) {
                if ob.property == ConstraintProperty::PreferredCableStock {
                    return anyhow::anyhow!(message).context(format!(
                        "{}: {} on {}",
                        ob.source_description(),
                        ob.property.name(),
                        ob.target
                    ));
                }
            }
            anyhow::anyhow!(message)
        }
    }
}

pub(crate) fn preference_rank(value: &ConstraintValue, actual: &str) -> Result<u64> {
    let ConstraintValue::Alternatives(alternatives) = value else {
        bail!("preference requires an ordered alternatives list")
    };
    ensure!(
        !alternatives.is_empty(),
        "preference alternatives must be nonempty"
    );
    ensure!(
        alternatives.iter().all(|value| !value.is_empty())
            && alternatives.iter().collect::<BTreeSet<_>>().len() == alternatives.len(),
        "preference alternatives must be distinct and nonempty"
    );
    Ok(alternatives
        .iter()
        .position(|value| value == actual)
        .unwrap_or(alternatives.len())
        .try_into()?)
}

pub(crate) fn assess_named_stock(
    obligation: &ConstraintObligation,
    stock: &str,
) -> Result<PreferenceAssessment> {
    assess_network_preference(obligation, &obligation.target, stock)
}

pub(crate) fn assess_network_preference(
    obligation: &ConstraintObligation,
    cable: &str,
    actual: &str,
) -> Result<PreferenceAssessment> {
    Ok(PreferenceAssessment {
        property: obligation.property,
        target: obligation.target.clone(),
        cable: cable.to_owned(),
        rank: preference_rank(&obligation.value, actual)?,
        sources: crate::verilog_route_choice::clause_sources([obligation]),
    })
}

pub(crate) fn assess_installed_stock_preferences(
    constraints: &ConstraintSet,
    mut installed: impl FnMut(&str) -> Result<Option<BTreeMap<String, String>>>,
) -> Result<Option<Vec<PreferenceAssessment>>> {
    let mut assessments = Vec::new();
    for clause in constraints.obligations.iter().filter(|clause| {
        clause.kind == ObjectKind::Net && clause.property == ConstraintProperty::PreferredCableStock
    }) {
        let Some(stocks) = installed(&clause.target)? else {
            return Ok(None);
        };
        let evaluate = || -> Result<Vec<_>> {
            ensure!(
                !stocks.is_empty(),
                "preference target has no realized physical cables"
            );
            stocks
                .iter()
                .map(|(cable, stock)| assess_network_preference(clause, cable, stock))
                .collect()
        };
        assessments.extend(evaluate().with_context(|| {
            format!(
                "{}: {} on {}",
                clause.source_description(),
                clause.property.name(),
                clause.target
            )
        })?);
    }
    crate::build::passive_requirements::sort_assessments(&mut assessments);
    Ok(Some(assessments))
}

/// Assess actual choices. Results are ordered by property, canonical target and
/// cable identity. Root resolution compares each named objective's rank vector
/// lexicographically; ranks are never summed or allowed to weaken hard clauses.
pub fn assess_preferences(
    constraints: &ConstraintSet,
    network: &NetworkContext,
    components: &crate::verilog::BoundComponents,
) -> Result<Vec<PreferenceAssessment>> {
    let mut assessments = Vec::new();
    for obligation in &constraints.obligations {
        if !matches!(
            obligation.property,
            ConstraintProperty::PreferredMode | ConstraintProperty::PreferredCableStock
        ) {
            continue;
        }
        let outcome = (|| -> Result<()> {
            if obligation.kind == ObjectKind::Cell
                && obligation.property == ConstraintProperty::PreferredCableStock
            {
                // A realized link_request (RT-ARCH-122): its own cell is the cable.
                let bound = components
                    .get(&obligation.target)
                    .filter(|b| b.specification.kind == ComponentKind::Cable)
                    .with_context(|| {
                        format!(
                            "stock preference on cell {} requires a realized link_request",
                            obligation.target
                        )
                    })?;
                assessments.push(assess_named_stock(obligation, &bound.specification.id)?);
                return Ok(());
            }
            ensure!(
                obligation.kind == ObjectKind::Net,
                "network preference requires a net"
            );
            let cables = network
                .net_cables
                .get(&obligation.target)
                .filter(|cables| !cables.is_empty())
                .context("preference target has no realized physical cables")?;
            for cable in cables {
                let actual = if obligation.property == ConstraintProperty::PreferredMode {
                    let configured = network
                        .cables
                        .get(cable)
                        .context("missing actual configured cable mode for preference")?;
                    ensure!(
                        !configured.mode.is_empty(),
                        "missing actual mode ID for preference"
                    );
                    &configured.mode
                } else {
                    &components
                        .get(cable)
                        .context("missing actual cable stock specification for preference")?
                        .specification
                        .id
                };
                assessments.push(assess_network_preference(obligation, cable, actual)?);
            }
            Ok(())
        })();
        outcome
            .map_err(|error| {
                if let Some(rejection) = error.downcast_ref::<ConstraintRejection>() {
                    rejection
                        .clone()
                        .with_obligations([obligation], constraints)
                        .into()
                } else {
                    error
                }
            })
            .with_context(|| {
                format!(
                    "{}: {} on {}",
                    obligation.source_description(),
                    obligation.property.name(),
                    obligation.target
                )
            })?;
    }
    assessments
        .sort_by(|a, b| (a.property, &a.target, &a.cable).cmp(&(b.property, &b.target, &b.cable)));
    Ok(assessments)
}

/// The native alias union is shared with physical lowering. Top-level selectors
/// identify one exact interface bit; explicit exported-pin aliases can describe
/// that same physical attachment at several containment boundaries.
struct TopPortAliases {
    ports: BTreeMap<String, Option<usize>>,
    owners: BTreeMap<usize, Vec<PinTarget>>,
    exports: BTreeMap<PinTarget, PinTarget>,
}
impl TopPortAliases {
    fn new(
        design: &ElaboratedDesign,
        components: &crate::verilog::BoundComponents,
    ) -> Result<Self> {
        let mut nets = crate::verilog::Nets::from_design(design)?;
        let mut pin_nets = BTreeMap::new();
        let mut owners: BTreeMap<usize, Vec<PinTarget>> = BTreeMap::new();
        for instance in &design.instances {
            let owner = instance.path.canonical();
            let Some(bound) = components.get(&owner) else {
                continue;
            };
            // A link's own assembly terminals do not own an exported device
            // pin. Two actual devices on the same attachment remain ambiguous.
            if matches!(
                bound.specification.kind,
                ComponentKind::Cable | ComponentKind::InternalLink | ComponentKind::Assembly
            ) {
                continue;
            }
            let module = &design.modules[&instance.module_type];
            for (name, interface) in &bound.specification.interfaces {
                let port = module
                    .ports
                    .get(name)
                    .context("physical interface missing HDL port")?;
                ensure!(
                    port.bits.len() == interface.binding.width(),
                    "wrong-width physical interface at {owner}/{name}"
                );
                for (position, bit) in port.bits.iter().enumerate() {
                    let id = nets.bit(&instance.path, &bit)?;
                    let id = nets.root(id);
                    let pin = PinTarget {
                        owner: owner.clone(),
                        interface: name.clone(),
                        position: Some(position),
                    };
                    pin_nets.insert(pin.clone(), id);
                    owners.entry(id).or_default().push(pin);
                }
            }
        }
        let mut exports = BTreeMap::new();
        for instance in &design.instances {
            let owner = instance.path.canonical();
            let Some(bound) = components.get(&owner) else {
                continue;
            };
            for (name, interface) in &bound.specification.interfaces {
                let TerminalBinding::Fixed { terminals } = &interface.binding else {
                    continue;
                };
                for (position, terminal) in terminals.iter().enumerate() {
                    let Some(export) = bound
                        .specification
                        .terminals
                        .iter()
                        .find(|t| t.id == *terminal)
                        .and_then(|t| t.export.as_ref())
                    else {
                        continue;
                    };
                    let relative = export.instance.join("/");
                    let children = design
                        .instances
                        .iter()
                        .filter(|child| {
                            child.path.0.len() > instance.path.0.len()
                                && child.path.0.starts_with(&instance.path.0)
                        })
                        .filter(|child| {
                            HierarchyPath(child.path.0[instance.path.0.len()..].to_vec())
                                .canonical()
                                == relative
                        })
                        .collect::<Vec<_>>();
                    ensure!(
                        children.len() == 1,
                        "missing or ambiguous exported physical pin {owner}/{terminal}"
                    );
                    let source = PinTarget {
                        owner: owner.clone(),
                        interface: name.clone(),
                        position: Some(position),
                    };
                    let target = PinTarget {
                        owner: children[0].path.canonical(),
                        interface: export.interface.clone(),
                        position: Some(export.bit),
                    };
                    if !pin_nets.contains_key(&source) {
                        continue;
                    }
                    let source_net = pin_nets[&source];
                    let target_net = pin_nets
                        .get(&target)
                        .context("export references a missing device interface bit")?;
                    ensure!(
                        source_net == *target_net,
                        "export {owner}/{terminal} disagrees with HDL alias wiring"
                    );
                    exports.insert(source, target);
                }
            }
        }
        let top = design
            .modules
            .get(&design.top)
            .context("missing top module")?;
        let mut ports = BTreeMap::new();
        for (name, port) in &top.ports {
            let path = escape(name);
            let mut ids = Vec::new();
            for (position, bit) in port.bits.iter().enumerate() {
                let id = nets.bit(&HierarchyPath::default(), &bit)?;
                let id = nets.root(id);
                ids.push(id);
                ports.insert(
                    format!(
                        "{path}[{}]",
                        index(port.offset, port.upto, port.bits.len(), position)?
                    ),
                    Some(id),
                );
            }
            ports.insert(path, if ids.len() == 1 { Some(ids[0]) } else { None });
        }
        Ok(Self {
            ports,
            owners,
            exports,
        })
    }
    fn canonical(&self, pin: &PinTarget) -> Result<PinTarget> {
        let mut pin = pin.clone();
        let mut seen = BTreeSet::new();
        while let Some(next) = self.exports.get(&pin) {
            ensure!(seen.insert(pin), "cyclic physical pin export");
            pin = next.clone();
        }
        Ok(pin)
    }
    fn resolve(&self, selector: &str) -> Result<PinTarget> {
        let id = self
            .ports
            .get(selector)
            .context("unknown top-level port selector")?
            .context(
                "top-level physical binding requires one indexed attachment, not an entire vector",
            )?;
        let candidates = self
            .owners
            .get(&id)
            .filter(|owners| !owners.is_empty())
            .context("top-level port has no owning physical device pin")?;
        let mut classes = BTreeSet::new();
        for pin in candidates {
            classes.insert(self.canonical(pin)?);
        }
        ensure!(
            classes.len() == 1,
            "ambiguous top-level port {selector} connects multiple physical device pins: {:?}",
            candidates
        );
        let child_pins = candidates
            .iter()
            .filter_map(|pin| self.exports.get(pin))
            .collect::<BTreeSet<_>>();
        let boundaries = candidates
            .iter()
            .filter(|pin| !child_pins.contains(pin))
            .collect::<Vec<_>>();
        ensure!(
            boundaries.len() == 1,
            "ambiguous top-level port {selector} is exported by multiple physical owners"
        );
        Ok(boundaries[0].clone())
    }
}

#[cfg(test)]
mod passive_mode_tests {
    use super::*;

    #[test]
    fn incomplete_passive_mode_tuple_is_not_infeasibility() {
        let specifications: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/verilog/panels/devices.json"
        ))
        .unwrap();
        let specification =
            serde_json::from_value(specifications["components"][1].clone()).unwrap();
        let mut components = BTreeMap::new();
        let mut candidates = BTreeMap::new();
        for (id, rate_bps) in [("a", None), ("b", Some(100_000_000_000))] {
            components.insert(
                id.to_owned(),
                BoundSpecification {
                    service_resources: BTreeMap::new(),
                    specification: Clone::clone(&specification),
                    facts: BTreeMap::new(),
                    modes: BTreeMap::from([(
                        "eth100".into(),
                        fabric_verilog::specification::BoundMode {
                            protocol: fabric_verilog::specification::Protocol::Ethernet,
                            rate_bps,
                            lanes: Some(1),
                            generation: None,
                            voltage_min_mv: None,
                            voltage_max_mv: None,
                            current_limit_ma: None,
                        },
                    )]),
                    cable: None,
                    numa: None,
                }
                .into(),
            );
            candidates.insert(
                id.to_owned(),
                vec![ConfiguredCable {
                    mode: "eth100".into(),
                    rate_bps,
                    length_nm: Some(1_000_000_000),
                }],
            );
        }
        let constraints = ConstraintSet {
            profile: "test".into(),
            tcl_version: "test".into(),
            source_documents: Default::default(),
            domains: Default::default(),
            planes: Default::default(),
            contracts: Default::default(),
            wiring_rules: Default::default(),
            obligations: vec![],
        };
        let error = select_passive_path_modes(
            &["a".into(), "b".into()],
            &candidates,
            &constraints,
            &mut NetworkContext::default(),
            &components,
            &[],
        )
        .unwrap_err();
        assert!(
            error.downcast_ref::<ConstraintRejection>().is_none(),
            "missing rate facts are not an infeasibility proof: {error:#}"
        );
        assert!(
            error.to_string().contains("missing physical mode facts"),
            "{error:#}"
        );
    }
}

#[cfg(test)]
mod constraint_net_projection_tests {
    use super::*;
    use fabric_verilog::constraints::{ConstraintObligation, ConstraintOrigin};

    fn design() -> ElaboratedDesign {
        ElaboratedDesign {
            terms: None,
            top: "design".into(),
            modules: BTreeMap::from([(
                "design".into(),
                serde_json::from_value(serde_json::json!({"netnames":{
                    "bus":{"bits":[10,11],"offset":8},
                    "alias":{"bits":[11]},
                    "unused":{"bits":[12]}
                }}))
                .unwrap(),
            )]),
            declarations: BTreeMap::new(),
            instances: vec![],
            evidence: fabric_verilog::elaborate::Evidence {
                profile: "test".into(),
                tool_version: "test".into(),
                inputs: vec![],
                parameters: BTreeMap::new(),
            },
        }
    }
    fn clauses(targets: &[(ObjectKind, &str)]) -> ConstraintSet {
        ConstraintSet {
            profile: "test".into(),
            tcl_version: "test".into(),
            source_documents: BTreeMap::new(),
            domains: BTreeMap::new(),
            planes: Default::default(),
            contracts: Default::default(),
            wiring_rules: Default::default(),
            obligations: targets
                .iter()
                .map(|(kind, target)| ConstraintObligation {
                    target: (*target).into(),
                    kind: *kind,
                    property: match kind {
                        ObjectKind::Cell => ConstraintProperty::RackU,
                        ObjectKind::Domain => ConstraintProperty::ReachabilityTerminals,
                        _ => ConstraintProperty::MaxLengthMm,
                    },
                    value: match kind {
                        ObjectKind::Domain => ConstraintValue::PinReferences {
                            pins: vec!["host/nic".into()],
                        },
                        ObjectKind::Cell => ConstraintValue::Unsigned(1),
                        _ => ConstraintValue::Unsigned(1000),
                    },
                    origins: Vec::<ConstraintOrigin>::new(),
                    is_default: false,
                    scope: None,
                })
                .collect(),
        }
    }

    #[test]
    fn cell_and_domain_only_sets_retain_no_constraint_net_inventory() {
        let design = design();
        assert!(!net_selectors(&design).unwrap().is_empty());
        for targets in [
            vec![],
            vec![(ObjectKind::Cell, "bus"), (ObjectKind::Domain, "alias")],
        ] {
            assert!(
                constraint_net_selectors(&design, &clauses(&targets))
                    .unwrap()
                    .is_empty(),
                "unreferenced net inventory must not be retained for cell/domain obligations"
            );
        }
    }

    #[test]
    fn net_projection_keeps_exact_bus_bits_aliases_and_deduplicates_targets() {
        let design = design();
        let selected = constraint_net_selectors(
            &design,
            &clauses(&[
                (ObjectKind::Net, "bus[9]"),
                (ObjectKind::Net, "alias"),
                (ObjectKind::Net, "bus"),
                (ObjectKind::Net, "alias"),
                (ObjectKind::Cell, "unused"),
            ]),
        )
        .unwrap();
        let observed = selected
            .into_iter()
            .map(|s| (s.path, s.bits.iter().collect::<Vec<_>>()))
            .collect::<BTreeMap<_, _>>();
        assert_eq!(
            observed,
            BTreeMap::from([
                ("alias".into(), vec![Bit::Wire(11)]),
                ("bus".into(), vec![Bit::Wire(10), Bit::Wire(11)]),
                ("bus[9]".into(), vec![Bit::Wire(11)]),
            ])
        );
    }
}

#[cfg(test)]
mod cable_mode_index_tests {
    use super::*;

    fn clause(
        target: &str,
        kind: ObjectKind,
        property: ConstraintProperty,
        value: ConstraintValue,
    ) -> ConstraintObligation {
        ConstraintObligation {
            target: target.into(),
            kind,
            property,
            value,
            origins: vec![],
            is_default: false,
            scope: None,
        }
    }

    fn constraints(obligations: Vec<ConstraintObligation>) -> ConstraintSet {
        ConstraintSet {
            profile: "test".into(),
            tcl_version: "test".into(),
            source_documents: BTreeMap::new(),
            domains: Default::default(),
            planes: Default::default(),
            contracts: Default::default(),
            wiring_rules: Default::default(),
            obligations,
        }
    }

    fn candidates() -> Vec<ConfiguredCable> {
        vec![
            ConfiguredCable {
                mode: "a".into(),
                rate_bps: Some(100),
                length_nm: Some(1_000_000_000),
            },
            ConfiguredCable {
                mode: "b".into(),
                rate_bps: Some(200),
                length_nm: Some(1_000_000_000),
            },
        ]
    }

    #[test]
    fn repeated_cable_selection_visits_unrelated_constraints_once() {
        let mut clauses: Vec<_> = (0..512)
            .map(|i| {
                clause(
                    &format!("rack/server{i}"),
                    ObjectKind::Cell,
                    ConstraintProperty::RackU,
                    ConstraintValue::Unsigned(1),
                )
            })
            .collect();
        clauses.push(clause(
            "link",
            ObjectKind::Net,
            ConstraintProperty::RequireRateBps,
            ConstraintValue::Unsigned(100),
        ));
        let constraints = constraints(clauses);
        let network = NetworkContext {
            net_cables: BTreeMap::from([(
                "link".into(),
                (0..64).map(|i| format!("cable{i}")).collect(),
            )]),
            cables: BTreeMap::new(),
            length_unknown: BTreeMap::new(),
        };
        let selection = CableModeConstraints::new(&constraints, &[]);
        for i in 0..64 {
            assert_eq!(
                selection
                    .select(&format!("cable{i}"), &candidates(), &network)
                    .unwrap()
                    .mode,
                "a"
            );
        }
        assert!(
            selection
                .visited_obligations
                .load(std::sync::atomic::Ordering::Relaxed)
                <= constraints.obligations.len() + 64,
            "unrelated authored rows were revisited: {} visits for {} rows and 64 cables",
            selection
                .visited_obligations
                .load(std::sync::atomic::Ordering::Relaxed),
            constraints.obligations.len()
        );
    }

    #[test]
    fn reused_cable_constraints_observe_current_network_membership() {
        let constraints = constraints(vec![clause(
            "link",
            ObjectKind::Net,
            ConstraintProperty::RequireRateBps,
            ConstraintValue::Unsigned(200),
        )]);
        let selection = CableModeConstraints::new(&constraints, &[]);
        let mut network = NetworkContext::default();
        assert_eq!(
            selection
                .select("cable", &candidates(), &network)
                .unwrap()
                .mode,
            "a"
        );
        network
            .net_cables
            .insert("link".into(), BTreeSet::from(["cable".into()]));
        assert_eq!(
            selection
                .select("cable", &candidates(), &network)
                .unwrap()
                .mode,
            "b"
        );
        network.net_cables.clear();
        assert_eq!(
            selection
                .select("cable", &candidates(), &network)
                .unwrap()
                .mode,
            "a"
        );
    }

    #[test]
    fn reused_cable_constraints_keep_authored_order_for_equal_sort_keys() {
        for first in ["a", "b"] {
            let second = if first == "a" { "b" } else { "a" };
            let constraints = constraints(vec![
                clause(
                    "link",
                    ObjectKind::Net,
                    ConstraintProperty::PreferredMode,
                    ConstraintValue::Alternatives(vec![first.into(), second.into()]),
                ),
                clause(
                    "link",
                    ObjectKind::Net,
                    ConstraintProperty::PreferredMode,
                    ConstraintValue::Alternatives(vec![second.into(), first.into()]),
                ),
            ]);
            let objectives = vec!["RT_PREFERRED_MODE".into()];
            let selection = CableModeConstraints::new(&constraints, &objectives);
            let network = NetworkContext {
                net_cables: BTreeMap::from([("link".into(), BTreeSet::from(["cable".into()]))]),
                cables: BTreeMap::new(),
                length_unknown: BTreeMap::new(),
            };
            let mut candidates = candidates();
            for _ in 0..2 {
                assert_eq!(
                    selection
                        .select("cable", &candidates, &network)
                        .unwrap()
                        .mode,
                    first
                );
                candidates.reverse();
            }
        }
    }

    #[test]
    fn reused_cable_constraints_preserve_global_preference_error_order() {
        let constraints = constraints(vec![
            clause(
                "unrelated-cell",
                ObjectKind::Cell,
                ConstraintProperty::PreferredRackU,
                ConstraintValue::Alternatives(vec!["1".into()]),
            ),
            clause(
                "unrelated-net",
                ObjectKind::Net,
                ConstraintProperty::PreferredMode,
                ConstraintValue::Alternatives(vec!["a".into()]),
            ),
        ]);
        // Construction is infallible: a phase selecting no cables must not introduce an error.
        let selection = CableModeConstraints::new(&constraints, &[]);
        for _ in 0..2 {
            let error = selection
                .select("cable", &[], &NetworkContext::default())
                .unwrap_err();
            assert_eq!(
                error.to_string(),
                "authored preference RT_PREFERRED_RACK_U requires its manifest objective"
            );
        }
        let objectives = vec!["RT_PREFERRED_MODE".into(), "unsupported".into()];
        let selection = CableModeConstraints::new(&constraints, &objectives);
        assert_eq!(
            selection
                .select("cable", &[], &NetworkContext::default())
                .unwrap_err()
                .to_string(),
            "unsupported preference objective unsupported"
        );
    }

    #[test]
    fn cable_mode_index_matches_select_with_across_4200_nets_and_cables() {
        let mut clauses = Vec::with_capacity(8400);
        let mut net_cables = BTreeMap::new();
        for i in 0..4200usize {
            let target = format!("r[{i}]/p/w0");
            let cable = format!("r[{i}]/p/c0");
            clauses.push(clause(
                &target,
                ObjectKind::Net,
                ConstraintProperty::PreferredMode,
                ConstraintValue::Alternatives(if i % 2 == 0 {
                    vec!["a".into(), "b".into()]
                } else {
                    vec!["b".into(), "a".into()]
                }),
            ));
            clauses.push(clause(
                &target,
                ObjectKind::Net,
                ConstraintProperty::MinRateBps,
                ConstraintValue::Unsigned(if i % 3 == 0 { 200 } else { 100 }),
            ));
            net_cables.insert(target, BTreeSet::from([cable]));
        }
        // Multi-clause tie-break & conflicting-clause probe on specific cables.
        clauses.push(clause(
            "r[7]/p/w0",
            ObjectKind::Net,
            ConstraintProperty::PreferredMode,
            ConstraintValue::Alternatives(vec!["a".into(), "b".into()]),
        ));
        clauses.push(clause(
            "r[9]/p/w0",
            ObjectKind::Net,
            ConstraintProperty::RequireMode,
            ConstraintValue::Text("a".into()),
        ));
        clauses.push(clause(
            "r[9]/p/w0",
            ObjectKind::Net,
            ConstraintProperty::RequireMode,
            ConstraintValue::Text("b".into()),
        ));

        let set = constraints(clauses);
        let objectives = vec!["RT_PREFERRED_MODE".to_owned()];
        let cands = candidates();
        let selector = CableModeConstraints::new(&set, &objectives);
        let indexed = selector.index_net_cables(&net_cables);

        let started = std::time::Instant::now();
        for i in 0..4200usize {
            let cable = format!("r[{i}]/p/c0");
            let got = indexed.select(&cable, &cands, None);
            if i == 9 {
                assert!(got.is_err());
            } else {
                let expected = if i % 3 == 0 || i % 2 == 1 { "b" } else { "a" };
                assert_eq!(got.unwrap().mode, expected);
            }
        }
        let elapsed = started.elapsed();
        assert!(
            elapsed < std::time::Duration::from_millis(500),
            "indexed 4200-cable selection took {elapsed:?}"
        );
        let visits = selector
            .visited_obligations
            .load(std::sync::atomic::Ordering::Relaxed);
        assert!(
            visits <= set.obligations.len() * 3,
            "excessive obligation visits: {visits} vs {}",
            set.obligations.len()
        );

        // Spot-check exact equivalence with `select_with` including tie-breaks & errors.
        for i in [0usize, 1, 2, 3, 7, 9, 4199] {
            let cable = format!("r[{i}]/p/c0");
            let a = indexed.select(&cable, &cands, None);
            let b = selector.select_with(&cable, &cands, &net_cables, None);
            assert_eq!(
                a.as_ref().map(|c| &c.mode).map_err(|e| e.to_string()),
                b.as_ref().map(|c| &c.mode).map_err(|e| e.to_string()),
                "index/select_with mismatch at {cable}"
            );
        }

        // Missing manifest objective error matches identically.
        let bad_selector = CableModeConstraints::new(&set, &[]);
        let bad_indexed = bad_selector.index_net_cables(&net_cables);
        assert_eq!(
            bad_indexed
                .select("r[0]/p/c0", &cands, None)
                .unwrap_err()
                .to_string(),
            bad_selector
                .select_with("r[0]/p/c0", &cands, &net_cables, None)
                .unwrap_err()
                .to_string()
        );
    }

    #[test]
    fn cable_mode_index_matches_select_with_multinet_and_non_alpha_4200() {
        let cands = vec![
            ConfiguredCable {
                mode: "m200".into(),
                rate_bps: Some(200_000_000_000),
                length_nm: Some(10_000_000_000),
            },
            ConfiguredCable {
                mode: "m100".into(),
                rate_bps: Some(100_000_000_000),
                length_nm: Some(10_000_000_000),
            },
            ConfiguredCable {
                mode: "m50".into(),
                rate_bps: Some(50_000_000_000),
                length_nm: Some(10_000_000_000),
            },
        ];
        let mut clauses = Vec::with_capacity(8410);
        let mut net_cables = BTreeMap::new();
        for i in 0..4200usize {
            let exp_net = format!("bay/exp_a[{i}]");
            let root_net = format!("r[{i}]/wn");
            let cable = format!("r[{i}]/p/c0");
            clauses.push(clause(
                &exp_net,
                ObjectKind::Net,
                ConstraintProperty::PreferredMode,
                ConstraintValue::Alternatives(vec!["m50".into(), "m100".into(), "m200".into()]),
            ));
            if i % 3 == 0 {
                clauses.push(clause(
                    &root_net,
                    ObjectKind::Net,
                    ConstraintProperty::MinRateBps,
                    ConstraintValue::Unsigned(200_000_000_000),
                ));
            } else if i % 3 == 1 {
                clauses.push(clause(
                    &root_net,
                    ObjectKind::Net,
                    ConstraintProperty::MinRateBps,
                    ConstraintValue::Unsigned(100_000_000_000),
                ));
            }
            net_cables.insert(exp_net, BTreeSet::from([cable.clone()]));
            net_cables.insert(root_net, BTreeSet::from([cable]));
        }
        // Sparse overrides exercising non-alpha tie-breaking ("m100" < "m200" < "m50") & conflicts.
        clauses.push(clause(
            "r[5]/wn",
            ObjectKind::Net,
            ConstraintProperty::RequireMode,
            ConstraintValue::Text("m100".into()),
        ));
        clauses.push(clause(
            "r[9]/wn",
            ObjectKind::Net,
            ConstraintProperty::RequireMode,
            ConstraintValue::Text("m50".into()),
        ));
        clauses.push(clause(
            "r[9]/wn",
            ObjectKind::Net,
            ConstraintProperty::RequireMode,
            ConstraintValue::Text("m200".into()),
        ));
        clauses.push(clause(
            "r[10]/wn",
            ObjectKind::Net,
            ConstraintProperty::PreferredMode,
            ConstraintValue::Alternatives(vec!["m200".into(), "m100".into(), "m50".into()]),
        ));
        clauses.push(clause(
            "r[13]/wn",
            ObjectKind::Net,
            ConstraintProperty::RequireMode,
            ConstraintValue::Text("m200".into()),
        ));

        let set = constraints(clauses);
        let objectives = vec!["RT_PREFERRED_MODE".to_owned()];
        let selector = CableModeConstraints::new(&set, &objectives);
        let indexed = selector.index_net_cables(&net_cables);

        let started = std::time::Instant::now();
        for i in 0..4200usize {
            let cable = format!("r[{i}]/p/c0");
            let got = indexed.select(&cable, &cands, None);
            if i == 9 {
                assert!(got.is_err());
            } else if i == 5 || i == 10 {
                assert_eq!(got.unwrap().mode, "m100", "at {cable}");
            } else if i == 13 {
                assert_eq!(got.unwrap().mode, "m200", "at {cable}");
            } else {
                let expected = match i % 3 {
                    0 => "m200",
                    1 => "m100",
                    _ => "m50",
                };
                assert_eq!(got.unwrap().mode, expected, "at {cable}");
            }
        }
        let elapsed = started.elapsed();
        assert!(
            elapsed < std::time::Duration::from_millis(500),
            "multinet non-alpha 4200-cable selection took {elapsed:?}"
        );
        let visits = selector
            .visited_obligations
            .load(std::sync::atomic::Ordering::Relaxed);
        assert!(
            visits <= set.obligations.len() * 3,
            "excessive obligation visits: {visits} vs {}",
            set.obligations.len()
        );

        for i in [0usize, 1, 2, 5, 9, 11, 13, 4199] {
            let cable = format!("r[{i}]/p/c0");
            let a = indexed.select(&cable, &cands, None);
            let b = selector.select_with(&cable, &cands, &net_cables, None);
            assert_eq!(
                a.as_ref().map(|c| &c.mode).map_err(|e| e.to_string()),
                b.as_ref().map(|c| &c.mode).map_err(|e| e.to_string()),
                "index/select_with mismatch at {cable}"
            );
        }
    }
}

/// The constraint evaluation runs beside the binding of the specifications and stops when the
/// binding refuses the design (RT-ARCH-926).
#[cfg(test)]
mod evaluation_beside_binding_tests {
    use fabric_verilog::constraints::{
        evaluate_inventory_with_blocks, evaluations_started, with_cancellation, ConstraintLimits,
        ObjectInventory,
    };
    use std::sync::{atomic::AtomicBool, Arc};

    #[test]
    fn a_cancelled_evaluation_ends_before_it_writes_or_runs_anything() {
        let limits = ConstraintLimits::default();
        let before = evaluations_started();
        let cancelled = with_cancellation(Arc::new(AtomicBool::new(true)), || {
            evaluate_inventory_with_blocks(&ObjectInventory::new(), None, &[], &limits)
        });
        assert_eq!(
            cancelled.unwrap_err().to_string(),
            "constraint evaluation cancelled"
        );
        assert_eq!(evaluations_started(), before, "no evaluation was started");
        // The same call with the flag down evaluates, and the flag is scoped to the call.
        let _ = with_cancellation(Arc::new(AtomicBool::new(false)), || {
            evaluate_inventory_with_blocks(&ObjectInventory::new(), None, &[], &limits)
        });
        assert_eq!(evaluations_started(), before + 1);
        let _ = evaluate_inventory_with_blocks(&ObjectInventory::new(), None, &[], &limits);
        assert_eq!(evaluations_started(), before + 2);
    }

    /// A design whose specification binding fails (the instance names a specification the
    /// registry does not hold), with or without a constraint file.
    fn refusal(constraints: bool) -> (String, usize) {
        let source = serde_json::json!({"title":"fixture","reference":"fixture","revision":"1"});
        let specs = serde_json::json!({"format":"computwin.specifications.v1","components":[
            {"id":"rack.v1","revision":"1","kind":"rack","source":source,"modes":[],
             "facts":{"rack_units":{"value":{"literal":6},"unit":"rack_units"}}}
        ]});
        let dir = tempfile::tempdir().unwrap();
        let hdl = "module design; rack_type rack(); endmodule\n\
            (* rt_spec=\"rack.v1\" *) module rack_type; ghost_type ghost(); endmodule\n\
            (* blackbox, rt_spec=\"ghost.v1\" *) module ghost_type; endmodule\n";
        std::fs::write(dir.path().join("design.v"), hdl).unwrap();
        std::fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
        std::fs::write(
            dir.path().join("constraints.tcl"),
            "set_property RT_ALLOWED_RACK_U {1} [get_cells rack/ghost]\n",
        )
        .unwrap();
        let scripts = if constraints {
            serde_json::json!(["constraints.tcl"])
        } else {
            serde_json::json!([])
        };
        std::fs::write(
            dir.path().join("design.json"),
            serde_json::json!({"format":"computwin.design.v1","top":"design",
                "sources":["design.v"],"specifications":["specifications.json"],
                "constraints":scripts,"parameters":{},"parameter_domains":{},"objectives":[]})
            .to_string(),
        )
        .unwrap();
        let out = tempfile::tempdir().unwrap();
        let before = evaluations_started();
        let error = crate::model_store::physical::build_archive(
            &dir.path().join("design.v"),
            out.path(),
            Default::default(),
            false,
        )
        .err()
        .unwrap();
        (format!("{error:#}"), evaluations_started() - before)
    }

    #[test]
    fn a_refused_binding_reports_its_own_error_whether_or_not_a_script_is_authored() {
        let (plain, _) = refusal(false);
        let (with_script, _) = refusal(true);
        assert!(plain.contains("ghost.v1"), "{plain}");
        assert_eq!(with_script, plain, "the binding's error, unchanged");
    }
}
