//! Native structural HDL lowering. Nets connect typed physical attachments;
//! they never manufacture device facts or an implicit purchased cable.

pub(crate) const NO_PHYSICAL_INVENTORY: &str =
    "design has no supported physical inventory: inventory is a device or part instantiated \
         below the top module that a specification describes, such as a server, switch or cable \
         from the bundled library, or a board, package or die; an empty top or one that only \
         wires nets has none. `computwin library list` lists the bundled modules that provide it \
         (declare their directories in library_dirs), and `computwin init DIR` writes a design \
         that uses them";

/// Both selected and direct installations require a top that places physical hardware.
pub fn check_physical_top(blocks: &fabric_verilog::elaborate::BlockDesign) -> anyhow::Result<()> {
    anyhow::ensure!(
        blocks.modules[&blocks.top].specification_id().is_none(),
        "physical top module requires an explicit enclosing instance"
    );
    anyhow::ensure!(
        !blocks.tree.types[&blocks.tree.top].cells.is_empty(),
        NO_PHYSICAL_INVENTORY
    );
    Ok(())
}

use anyhow::{bail, ensure, Context, Result};
use fabric_model::{schema::NodeKind, ComputeDef, PortDef, PortDirection, RackDef, SwitchDef};
use fabric_verilog::{
    elaborate::{Bit, ElaboratedDesign, Module},
    identity::{escape, HierarchyPath},
    net_classes::{per_bit::PerBit, NetClasses, StepError},
    project::Project,
    specification::{
        self as spec, BoundSpecification, ComponentKind, HdlPort, ParameterValue,
        SpecificationRegistry,
    },
};
#[cfg(test)]
use std::path::Path;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

/// Immutable instance bindings shared by specialized HDL module identity.
/// Copy-on-write edits must replace a binding rather than mutate another instance.
pub type BoundComponents = BTreeMap<String, Arc<BoundSpecification>>;

/// A declared specification file that could not be read, parsed or merged,
/// located by its manifest entry as written (RT-ARCH-771). It has no source,
/// so it is the root cause of any chain that carries it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpecificationReadError {
    /// The manifest entry as written, for example `cables.json`.
    pub path: String,
    /// Digest of the bytes read, when the file was read.
    pub sha256: Option<String>,
    pub line: Option<usize>,
    pub column: Option<usize>,
    /// The id of the component that failed, when known.
    pub component: Option<String>,
    pub message: String,
    /// The io::Error kind when the file could not be read (RT-ARCH-771), so
    /// a missing file still classifies as unavailable input.
    pub io_kind: Option<std::io::ErrorKind>,
}
impl std::fmt::Display for SpecificationReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.path)?;
        if let (Some(line), Some(column)) = (self.line, self.column) {
            write!(f, ":{line}:{column}")?;
        }
        f.write_str(": ")?;
        if let Some(component) = &self.component {
            write!(f, "component {component}: ")?;
        }
        f.write_str(&self.message)
    }
}
impl std::error::Error for SpecificationReadError {}

/// Read, parse and merge every declared specification in manifest order,
/// with the exact input digests. Every failure is a [`SpecificationReadError`]
/// naming the manifest entry.
pub fn read_specifications(
    project: &Project,
) -> Result<(
    SpecificationRegistry,
    Vec<fabric_verilog::project::InputDigest>,
)> {
    let mut registry = SpecificationRegistry::default();
    let mut inputs = Vec::new();
    let mut connector_files: BTreeMap<String, String> = BTreeMap::new();
    let mut component_files: BTreeMap<String, String> = BTreeMap::new();
    for name in &project.manifest.specifications {
        let failure = |sha256: Option<String>, message: String| SpecificationReadError {
            path: name.clone(),
            sha256,
            line: None,
            column: None,
            component: None,
            message,
            io_kind: None,
        };
        let (input, bytes) = fabric_verilog::project::declared_path(&project.root, name, true)
            .and_then(|path| fabric_verilog::project::read_input(&path))
            .map_err(|error| SpecificationReadError {
                io_kind: error
                    .chain()
                    .find_map(|cause| cause.downcast_ref::<std::io::Error>())
                    .map(std::io::Error::kind),
                ..failure(None, error.root_cause().to_string())
            })?;
        let sha256 = Some(input.sha256.clone());
        let text = std::str::from_utf8(&bytes)
            .map_err(|error| failure(sha256.clone(), format!("not UTF-8: {error}")))?;
        let parsed = SpecificationRegistry::from_json_located(text).map_err(|parse| {
            SpecificationReadError {
                path: name.clone(),
                sha256: sha256.clone(),
                line: parse.line,
                column: parse.column,
                component: parse.component,
                message: parse.message,
                io_kind: None,
            }
        })?;
        for id in parsed.connectors.keys() {
            connector_files.insert(id.clone(), name.clone());
        }
        for id in parsed.components.keys() {
            component_files.insert(id.clone(), name.clone());
        }
        registry
            .merge(parsed)
            .map_err(|error| failure(sha256.clone(), error.to_string()))?;
        inputs.push(input);
    }
    // RT-ARCH-740: the connectors the files author extend the built-in catalog consistently, and
    // every lane group of the design fits its connector. A failure names the file that wrote the
    // entry or the component at fault.
    let located = |file: Option<&String>, message: String| {
        let file = file.or_else(|| project.manifest.specifications.first());
        let (input, _) = file
            .map(|name| {
                fabric_verilog::project::declared_path(&project.root, name, true)
                    .and_then(|path| fabric_verilog::project::read_input(&path))
            })
            .transpose()
            .ok()
            .flatten()
            .unzip();
        SpecificationReadError {
            path: file.cloned().unwrap_or_default(),
            sha256: input.map(|input| input.sha256),
            line: None,
            column: None,
            component: None,
            message,
            io_kind: None,
        }
    };
    let catalog = fabric_model::authored_connectors::design_connector_catalog(
        &registry.authored_connectors(),
    )
    .map_err(|error| {
        located(
            error.entry.as_ref().and_then(|id| connector_files.get(id)),
            error.to_string(),
        )
    })?;
    for (id, specification) in &registry.components {
        specification
            .validate_lane_faces_in(catalog.profiles())
            .map_err(|error| located(component_files.get(id), error.to_string()))?;
        specification
            .validate_optical_modes_in(catalog.authored())
            .map_err(|error| located(component_files.get(id), error.to_string()))?;
    }
    Ok((registry, inputs))
}

/// Alias normalization shared by constraints and physical lowering. The nets of the design are
/// computed once per module type ([`NetClasses`]); `from_design` expands them into the flat node
/// numbering the callers use.
#[derive(Default)]
pub struct Nets {
    parent: Vec<usize>,
    // Wire ordinals are local to a typed scope. Own each scope only once.
    // Lookup-only: hashing a path once beats ordered segment-by-segment compares.
    ids: std::collections::HashMap<HierarchyPath, std::collections::HashMap<u64, usize>>,
}
const NO_NODE: usize = usize::MAX;
impl Nets {
    /// Expand the per-type net classes in flat instance order. Nodes are numbered, and joined, in
    /// exactly the order the one global union-find over every instance port bit used.
    pub fn from_design(design: &ElaboratedDesign) -> Result<Self> {
        Self::from_classes(&NetClasses::build(&design.top, &design.modules)?, design)
    }

    /// [`Self::from_design`] over net classes the caller already built from this design.
    pub fn from_classes(classes: &NetClasses, design: &ElaboratedDesign) -> Result<Self> {
        // The flat path replays the per-bit structure, expanded from the bundles.
        let classes = classes.expand();
        let classes = &classes;
        let mut nets = Self::default();
        let top = &classes.types[&classes.top];
        let mut slots = vec![NO_NODE; top.wires.len()];
        let mut next = 0;
        nets.expand_scope(
            classes,
            top,
            &HierarchyPath::default(),
            &mut slots,
            design,
            &mut next,
        )?;
        ensure!(
            next == design.instances.len(),
            "missing cell binding for {}",
            design.instances[next].path.canonical()
        );
        Ok(nets)
    }

    fn expand_scope(
        &mut self,
        classes: &PerBit,
        scope: &fabric_verilog::net_classes::per_bit::TypeNets,
        path: &HierarchyPath,
        slots: &mut [usize],
        design: &ElaboratedDesign,
        next: &mut usize,
    ) -> Result<()> {
        for cell in &scope.cells {
            let instance = design
                .instances
                .get(*next)
                .filter(|i| {
                    i.parent == *path
                        && i.local_name == cell.name
                        && i.module_type == cell.module_type
                })
                .context("missing cell binding")?;
            *next += 1;
            let child = &classes.types[&cell.module_type];
            let mut child_slots = vec![NO_NODE; child.wires.len()];
            for &(c, p) in &cell.steps {
                let a = self.node(&mut child_slots, c);
                let b = self.node(slots, p);
                self.join(a, b);
            }
            match &cell.error {
                None => {}
                Some(StepError::WrongWidth(name)) => {
                    bail!("wrong-width binding {}/{name}", instance.path.canonical())
                }
                Some(StepError::ConstantChild) => {
                    bail!(
                        "constant on a physical attachment at {}",
                        instance.path.canonical()
                    )
                }
                Some(StepError::ConstantParent) => {
                    bail!(
                        "constant on a physical attachment at {}",
                        instance.parent.canonical()
                    )
                }
            }
            self.expand_scope(
                classes,
                child,
                &instance.path,
                &mut child_slots,
                design,
                next,
            )?;
        }
        if slots.iter().any(|slot| *slot != NO_NODE) {
            let wires = scope
                .wires
                .iter()
                .zip(slots.iter())
                .filter(|(_, slot)| **slot != NO_NODE)
                .map(|(wire, slot)| (*wire, *slot))
                .collect();
            self.ids.insert(path.clone(), wires);
        }
        Ok(())
    }

    fn node(&mut self, slots: &mut [usize], index: u32) -> usize {
        let slot = &mut slots[index as usize];
        if *slot == NO_NODE {
            *slot = self.parent.len();
            self.parent.push(*slot);
        }
        *slot
    }

    /// Nodes allocated so far.
    pub fn node_count(&self) -> usize {
        self.parent.len()
    }

    /// Distinct nets among the nodes allocated so far.
    pub fn net_count(&self) -> usize {
        self.parent
            .iter()
            .enumerate()
            .filter(|(id, parent)| id == *parent)
            .count()
    }

    pub fn bit(&mut self, path: &HierarchyPath, bit: &Bit) -> Result<usize> {
        let Bit::Wire(bit) = bit else {
            bail!("constant on a physical attachment at {}", path.canonical());
        };
        if let Some(wires) = self.ids.get_mut(path) {
            if let Some(id) = wires.get(bit) {
                return Ok(*id);
            }
            let id = self.parent.len();
            self.parent.push(id);
            wires.insert(*bit, id);
            return Ok(id);
        }
        let id = self.parent.len();
        self.parent.push(id);
        self.ids
            .insert(path.clone(), std::collections::HashMap::from([(*bit, id)]));
        Ok(id)
    }
    pub fn root(&mut self, id: usize) -> usize {
        if self.parent[id] != id {
            self.parent[id] = self.root(self.parent[id]);
        }
        self.parent[id]
    }
    pub fn join(&mut self, a: usize, b: usize) {
        let a = self.root(a);
        let b = self.root(b);
        if a != b {
            self.parent[b] = a;
        }
    }
}

pub(crate) fn parameters(
    module: &Module,
    overrides: Option<&BTreeMap<String, serde_json::Value>>,
) -> Result<BTreeMap<String, ParameterValue>> {
    ensure!(
        overrides.is_none_or(BTreeMap::is_empty),
        "elaborator left unspecialized cell parameters"
    );
    Ok(module.typed_parameters.clone())
}
pub(crate) fn port_interfaces(module: &Module) -> Result<BTreeMap<String, HdlPort>> {
    module
        .ports
        .iter()
        .map(|(name, port)| {
            let direction = match port.direction.as_str() {
                "inout" => spec::PortDirection::Inout,
                "input" => spec::PortDirection::Input,
                "output" => spec::PortDirection::Output,
                _ => bail!("unknown HDL port direction"),
            };
            Ok((
                name.clone(),
                HdlPort {
                    direction,
                    width: port.bits.len(),
                },
            ))
        })
        .collect()
}
fn property_u32(bound: &BoundSpecification, key: &str) -> Result<Option<u32>> {
    bound
        .facts
        .get(key)
        .and_then(|q| q.value)
        .map(|n| u32::try_from(n).context("physical dimension exceeds native range"))
        .transpose()
}
/// Read a typed captured Plane identity, checking declaration/binding agreement.
/// A recomputed producer content hash cannot authorize a malformed fact.
pub(crate) fn logical_plane_ordinal(bound: &BoundSpecification) -> Result<Option<u32>> {
    let declaration = bound.specification.facts.logical_plane_ordinal.as_ref();
    let resolved = bound.facts.get("logical_plane_ordinal");
    let (Some(declaration), Some(resolved)) = (declaration, resolved) else {
        ensure!(
            declaration.is_none() && resolved.is_none(),
            "logical_plane_ordinal declaration/binding presence differs"
        );
        return Ok(None);
    };
    ensure!(
        bound.specification.kind == ComponentKind::Plane,
        "logical_plane_ordinal requires a plane specification"
    );
    ensure!(
        declaration.unit == spec::Unit::Ordinal && resolved.unit == spec::Unit::Ordinal,
        "logical_plane_ordinal requires unit Ordinal"
    );
    match &declaration.value {
        spec::Scalar::Literal { literal } => ensure!(
            resolved.value == Some(*literal),
            "logical_plane_ordinal binding differs from literal declaration"
        ),
        spec::Scalar::Unknown { unknown } => ensure!(
            !unknown.trim().is_empty() && resolved.value.is_none(),
            "logical_plane_ordinal unknown declaration has a known binding"
        ),
        spec::Scalar::Parameter { parameter } => ensure!(
            !parameter.trim().is_empty() && resolved.value.is_some(),
            "logical_plane_ordinal parameter declaration lacks a known binding"
        ),
    }
    resolved
        .value
        .map(|ordinal| {
            u32::try_from(ordinal).context("logical_plane_ordinal exceeds native u32 range")
        })
        .transpose()
}

/// The stand-in and omission copies one specification contributes to every component bound to it.
pub(crate) fn specification_substitutions(
    specification: &spec::ComponentSpecification,
) -> Result<(
    Vec<fabric_model::StandInFact>,
    Vec<fabric_model::OmittedPart>,
)> {
    let facts = specification
        .resolved_stand_ins()
        .map_err(|error| anyhow::anyhow!(error.0))?
        .into_iter()
        .map(|stand_in| fabric_model::StandInFact {
            specification_id: specification.id.clone(),
            selector: stand_in.selector,
            fact: stand_in.pointer,
            display: stand_in.display,
            authored: stand_in.authored,
            actual: stand_in.actual,
            reason: stand_in.reason,
        })
        .collect();
    let parts = specification
        .omissions
        .iter()
        .map(|omission| fabric_model::OmittedPart {
            specification_id: specification.id.clone(),
            part: omission.part.clone(),
            quantity: omission.quantity,
            reason: omission.reason.clone(),
        })
        .collect();
    Ok((facts, parts))
}

pub(crate) fn physical_kind(kind: ComponentKind) -> Option<NodeKind> {
    match kind {
        ComponentKind::Datacenter => Some(NodeKind::Datacenter),
        ComponentKind::Floor => Some(NodeKind::Floor),
        ComponentKind::Hall => Some(NodeKind::Hall),
        ComponentKind::Row => Some(NodeKind::Row),
        ComponentKind::TopologyScope => Some(NodeKind::TopologyScope),
        ComponentKind::Plane => Some(NodeKind::Plane),
        ComponentKind::Tray => Some(NodeKind::Tray),
        ComponentKind::Computer => Some(NodeKind::Compute),
        ComponentKind::Switch => Some(NodeKind::Switch),
        ComponentKind::Rack => Some(NodeKind::Rack),
        ComponentKind::Panel => Some(NodeKind::PatchPanel),
        ComponentKind::RackEquipment => Some(NodeKind::RackEquipment),
        _ => None,
    }
}
/// The hierarchy node kind of a bound part, or `None` when it has no physical node. An authored
/// NVLink switch is an auxiliary NVSwitch enclosure, never a fabric tier, and device-level NVLink
/// forwarding owns the already-authored tray, never a synthetic physical ASIC child. A pure
/// function of the specification, shared by the flat instance loop and the per-term lowering.
pub(crate) fn hierarchy_node_kind(
    specification: &spec::ComponentSpecification,
) -> Option<NodeKind> {
    let kind = physical_kind(specification.kind)?;
    Some(
        if specification.kind == ComponentKind::Switch
            && specification.switch_tier == Some(fabric_verilog::specification::SwitchTier::Nvlink)
        {
            NodeKind::NvSwitch
        } else {
            kind
        },
    )
}

/// The typed kind of an authored NVLink switch: recorded from the same authored `switch_tier`
/// that gives its hierarchy node the NvSwitch role.
pub(crate) fn auxiliary_switch_kind(
    specification: &spec::ComponentSpecification,
) -> Option<NodeKind> {
    (specification.kind == ComponentKind::Switch
        && specification.switch_tier == Some(fabric_verilog::specification::SwitchTier::Nvlink))
    .then_some(NodeKind::NvSwitch)
}

/// The two port banks of a device at `path`: its fabric ports and its NVLink ports, each indexed
/// by ordinal within its own bank. Empty for anything but a computer or a switch.
pub(crate) fn port_banks(
    path: &str,
    bound: &BoundSpecification,
) -> Result<(Vec<PortDef>, Vec<PortDef>)> {
    let specification = &bound.specification;
    if !specification.kind.is_device() {
        return Ok((Vec::new(), Vec::new()));
    }
    let mut nvlink_ports = Vec::new();
    let mut indices = BTreeSet::new();
    let mut ports = Vec::new();
    for terminal in &specification.terminals {
        let nvlink = terminal
            .modes
            .iter()
            .any(|m| bound.modes[m].protocol == spec::Protocol::Nvlink);
        if nvlink {
            ensure!(
                terminal
                    .modes
                    .iter()
                    .all(|m| bound.modes[m].protocol == spec::Protocol::Nvlink),
                "NVLink terminal {path}/{} has ambiguous protocol roles",
                terminal.id
            );
            ensure!(
                terminal.export.is_some()
                    || (specification.kind == ComponentKind::Switch
                        && specification.switch_tier == Some(spec::SwitchTier::Nvlink)
                        && specification.forwarding.is_some()),
                "NVLink terminal {path}/{} requires explicit chip ownership export",
                terminal.id
            );
        }
        if specification.kind == ComponentKind::Switch {
            ensure!(nvlink == matches!(specification.switch_tier, Some(spec::SwitchTier::Nvlink)),
                "switch NVLink terminals require explicit NVLink switch role without Ethernet mixing at {path}");
        }
        // A terminal without a logical index is not a logical port. That is only
        // allowed where nothing would enumerate it: a terminal that carries power,
        // USB or a serial protocol alone (RT-ARCH-799).
        let Some(index) = terminal.logical_index else {
            ensure!(
                !terminal.modes.is_empty()
                    && terminal
                        .modes
                        .iter()
                        .all(|m| !bound.modes[m].protocol.needs_logical_index()),
                "missing logical index for {path}/{}",
                terminal.id
            );
            continue;
        };
        ensure!(
            indices.insert(index),
            "duplicate logical port index at {path}"
        );
        let port = PortDef {
            index,
            path: format!("{path}/{}", escape(&terminal.id)),
            direction: port_topology_direction(terminal),
        };
        if lowers_to_nvlink_bank(bound, terminal) {
            nvlink_ports.push(port);
        } else {
            ports.push(port);
        }
    }
    // RT-ARCH-138: configured logical indices order each bank, but
    // `PortDef.index` is the 0-based ordinal within its own bank
    // (`ports` or `nvlink_ports`), as in every system-model consumer.
    for bank in [&mut ports, &mut nvlink_ports] {
        bank.sort_by_key(|port| port.index);
        for (ordinal, port) in bank.iter_mut().enumerate() {
            port.index = ordinal.try_into()?;
        }
    }
    Ok((ports, nvlink_ports))
}

/// The hardware facts of a computer or a switch at `path`; `None` for any other part.
pub(crate) fn device_hardware_facts(
    path: &str,
    bound: &BoundSpecification,
) -> Result<Option<fabric_model::DeviceHardwareFacts>> {
    let specification = &bound.specification;
    if !specification.kind.is_device() {
        return Ok(None);
    }
    Ok(Some(fabric_model::DeviceHardwareFacts {
        port_capacity_partitions: port_capacity_partitions(path, bound)?,
        specification_id: specification.id.clone(),
        configured_gpu_count: bound.facts.get("gpu_count").and_then(|q| q.value),
        capacity_bytes: bound.facts.get("capacity").and_then(|q| q.value),
        inventory_complete: specification.inventory_complete,
        source: Some(fabric_model::HardwareFactSource {
            title: specification.source.title.clone(),
            reference: specification.source.reference.clone(),
            revision: specification.source.revision.clone(),
        }),
    }))
}

pub(crate) fn compute_def(
    path: &str,
    local_name: &str,
    bound: &BoundSpecification,
    ports: Vec<PortDef>,
    nvlink_ports: Vec<PortDef>,
) -> Result<ComputeDef> {
    Ok(ComputeDef {
        name: local_name.to_owned(),
        path: path.to_owned(),
        part: authored_device_part(&bound.specification),
        num_nics: ports.len().try_into()?,
        ports,
        num_nvlink_ports: nvlink_ports.len().try_into()?,
        nvlink_ports,
        height_u: property_u32(bound, "rack_units")?,
        ..Default::default()
    })
}

pub(crate) fn switch_def(
    path: &str,
    local_name: &str,
    bound: &BoundSpecification,
    ports: Vec<PortDef>,
) -> Result<SwitchDef> {
    let specification = &bound.specification;
    let tier = specification
        .switch_tier
        .as_ref()
        .context("switch requires explicit switch_tier")?;
    let tier = serde_json::to_value(tier)?
        .as_str()
        .context("invalid switch tier")?
        .to_owned();
    Ok(SwitchDef {
        name: local_name.to_owned(),
        path: path.to_owned(),
        tier,
        part: authored_device_part(specification),
        num_ports: ports.len().try_into()?,
        ports,
        height_u: property_u32(bound, "rack_units")?,
        ..Default::default()
    })
}

pub(crate) fn rack_def(path: String, specification: &spec::ComponentSpecification) -> RackDef {
    RackDef {
        id: path,
        row: None,
        position: None,
        position_3d: None,
        rack_type: specification.id.clone(),
        template: None,
        part: authored_device_part(specification),
        rotation_udeg: None,
        orientation: None,
        envelope_mm: None,
    }
}
#[derive(Clone)]
pub(crate) struct Attachment {
    pub(crate) owner: String,
    pub(crate) terminal: String,
    #[cfg(test)]
    pub(crate) required: bool,
}

#[cfg(test)]
type NormalizedPeers = BTreeMap<crate::verilog_internal::Endpoint, bool>;
#[cfg(not(test))]
type NormalizedPeers = BTreeMap<crate::verilog_internal::Endpoint, ()>;

fn merge_peer(
    normalized: &mut NormalizedPeers,
    aliases: &crate::verilog_internal::Aliases,
    owner: &str,
    terminal: &str,
    required: bool,
) -> Result<()> {
    let endpoint =
        crate::verilog_internal::canonical(&(owner.to_owned(), terminal.to_owned()), aliases)?;
    #[cfg(test)]
    {
        *normalized.entry(endpoint).or_default() |= required;
    }
    #[cfg(not(test))]
    {
        let _ = required;
        normalized.entry(endpoint).or_insert(());
    }
    Ok(())
}

fn ordered_peers(normalized: NormalizedPeers) -> Vec<Attachment> {
    #[cfg(test)]
    {
        normalized
            .into_iter()
            .map(|((owner, terminal), required)| Attachment {
                owner,
                terminal,
                required,
            })
            .collect()
    }
    #[cfg(not(test))]
    {
        normalized
            .into_keys()
            .map(|(owner, terminal)| Attachment { owner, terminal })
            .collect()
    }
}

/// Visit the exact raw attachment occurrences of one joined net in source order.
pub(crate) trait RawAttachmentLookup: Sync {
    fn visit_raw(
        &self,
        net: usize,
        visit: &mut dyn FnMut(&str, &str, bool) -> Result<()>,
    ) -> Result<bool>;
}

enum AttachmentRows<'a> {
    Joined(
        &'a dyn RawAttachmentLookup,
        &'a crate::verilog_internal::Aliases,
    ),
}

/// An attachment map with the same canonical peer order for flat and term readers.
/// Term readers resolve aliases only on a requested net after its child joins.
pub(crate) struct AttachmentPeers<'a> {
    rows: AttachmentRows<'a>,
    normalized: std::sync::atomic::AtomicUsize,
}

impl<'a> AttachmentPeers<'a> {
    pub(crate) fn joined(
        nets: &'a dyn RawAttachmentLookup,
        aliases: &'a crate::verilog_internal::Aliases,
    ) -> Self {
        Self {
            rows: AttachmentRows::Joined(nets, aliases),
            normalized: Default::default(),
        }
    }

    pub(crate) fn get(&self, net: usize) -> Result<Option<std::borrow::Cow<'a, [Attachment]>>> {
        use std::borrow::Cow;

        match self.rows {
            AttachmentRows::Joined(nets, aliases) => {
                let mut normalized = BTreeMap::new();
                if !nets.visit_raw(net, &mut |owner, terminal, required| {
                    merge_peer(&mut normalized, aliases, owner, terminal, required)
                })? {
                    return Ok(None);
                }
                self.normalized
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                Ok(Some(Cow::Owned(ordered_peers(normalized))))
            }
        }
    }

    pub(crate) fn on(&self, net: usize) -> Result<std::borrow::Cow<'a, [Attachment]>> {
        Ok(self
            .get(net)?
            .expect("net of a bound terminal has attachments"))
    }

    pub(crate) fn normalized_count(&self) -> usize {
        self.normalized.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// The modes of a cable's own terminals before any end narrows them.
pub(crate) fn all_cable_modes(
    bound: &BoundSpecification,
) -> BTreeSet<crate::verilog_internal::ModeKey> {
    bound
        .modes
        .values()
        .map(crate::verilog_internal::mode_key)
        .collect()
}

/// Narrow the modes a cable may take to those both terminals of one end admit: the terminal of the
/// part the cable meets and the cable's own, each also limited by the terminals that export it.
pub(crate) fn narrow_compatible(
    compatible: &mut BTreeSet<crate::verilog_internal::ModeKey>,
    ends: [(&String, &BoundSpecification, &spec::Terminal); 2],
    aliases: &crate::verilog_internal::Aliases,
    exported_modes: &crate::verilog_internal::ExportedModeLimits,
) -> Result<()> {
    for (component_path, specification, term) in ends {
        let endpoint = crate::verilog_internal::canonical(
            &(component_path.clone(), term.id.clone()),
            aliases,
        )?;
        let modes = term
            .modes
            .iter()
            .map(|id| crate::verilog_internal::mode_key(&specification.modes[id]))
            .collect::<BTreeSet<_>>();
        compatible.retain(|mode| {
            crate::verilog_internal::mode_is_admitted(
                mode,
                &modes,
                crate::verilog_internal::transparent_panel(specification),
            ) && exported_modes.get(&endpoint).is_none_or(|limits| {
                limits.iter().all(|(_, allowed)| {
                    crate::verilog_internal::mode_is_admitted(
                        mode,
                        allowed,
                        crate::verilog_internal::transparent_panel(specification),
                    )
                })
            })
        });
    }
    Ok(())
}

/// A cable with no mode left is an error, a rejection of the candidate when a pool terminal chose
/// its end.
pub(crate) fn check_compatible(
    path: &str,
    compatible: &BTreeSet<crate::verilog_internal::ModeKey>,
    pool_endpoint: bool,
) -> Result<()> {
    if compatible.is_empty() && pool_endpoint {
        return Err(
            crate::verilog_constraints::ConstraintRejection::new(format!(
            "cable {path} has no compatible physical protocol mode for its selected pool terminals"
        ))
            .into(),
        );
    }
    ensure!(
        !compatible.is_empty(),
        "{}",
        crate::verilog_cable_rows::no_compatible_mode_message(path, false)
    );
    Ok(())
}

/// Catalog modes admitted by every terminal on the cable.
pub(crate) fn cable_terminal_modes(
    bound: &BoundSpecification,
) -> impl Iterator<Item = (&String, &spec::BoundMode)> + Clone {
    bound.modes.iter().filter(|(id, _)| {
        bound
            .specification
            .terminals
            .iter()
            .all(|terminal| terminal.modes.contains(id))
    })
}

/// The configurations a plain cable may take: its modes that every terminal admits and that the
/// compatible set holds, with its length.
pub(crate) fn cable_candidates_of(
    bound: &BoundSpecification,
    compatible: &BTreeSet<crate::verilog_internal::ModeKey>,
    length: Option<fabric_model::Length>,
) -> Vec<crate::verilog_constraints::ConfiguredCable> {
    cable_terminal_modes(bound)
        .filter_map(|(id, mode)| {
            let key = crate::verilog_internal::mode_key(mode);
            compatible
                .contains(&key)
                .then(|| crate::verilog_constraints::ConfiguredCable {
                    mode: id.clone(),
                    rate_bps: mode.rate_bps,
                    length_nm: length.map(fabric_model::Length::nm),
                })
        })
        .collect()
}

/// The (HDL port bit, terminal) pairs of one bound component, in interface order: the rule that
/// maps a bound component's terminals to its module port bits. `terminals_of` gives the terminals
/// an interface binds (the resolved bindings in the flat track, the fixed ones in the term track).
pub(crate) fn port_bit_terminals<'a>(
    module: &'a Module,
    specification: &'a spec::ComponentSpecification,
    mut terminals_of: impl FnMut(&str) -> Result<Option<&'a [String]>>,
) -> Result<Vec<(Bit, &'a str, bool)>> {
    let mut out = Vec::new();
    for (name, interface) in &specification.interfaces {
        let Some(terminals) = terminals_of(name)? else {
            continue;
        };
        for (bit, terminal) in module.ports[name].bits.iter().zip(terminals) {
            out.push((bit, terminal.as_str(), interface.required));
        }
    }
    Ok(out)
}

/// The error of a required physical terminal that nothing meets, shared by the flat lowering and
/// the term track.
pub(crate) fn required_endpoint_message(owner: &str, terminal: &str) -> String {
    format!("required physical endpoint {owner}/{terminal} is unconnected")
}

/// The error of a cable end whose net does not hold the right number of physical endpoints, shared
/// by the flat lowering and the term track (`subject` names the cable terminal).
pub(crate) fn endpoint_count_message(subject: &str, wanted: &str, got: usize) -> String {
    format!("{subject} requires {wanted} one physical endpoint, got {got}")
}

/// What a cable end with several endpoints adds to that error: every end on the net, and, when the
/// shared port is a device's only port, the remedy (RT-ARCH-808). Shared by both tracks.
pub(crate) fn shared_port_suffix(ends: &[String], single_port_device: Option<&str>) -> String {
    let remedy = single_port_device.map_or(String::new(), |device| {
        format!(
            ". {device} is a module with one port, and a port takes one cable; use a module with more ports (`computwin library list FILTER` searches the bundled modules, `computwin library show MODULE` lists a module's ports)"
        )
    });
    format!(
        "; the same port or net also carries {}{remedy}",
        ends.join(", ")
    )
}

/// The error of a cable endpoint that is no explicit external device port (a chip terminal that no
/// device exports): shared by both tracks. `harness` selects the harness wording.
pub(crate) fn no_external_port_message(cable: &str, peer: &str, harness: bool) -> String {
    if harness {
        format!("cable harness {cable} endpoint {peer} has no explicit external device port")
    } else {
        format!("cable {cable} endpoint {peer} has no explicit external device port")
    }
}

/// The error of a physical port that two cable ends mate (shared by both tracks).
pub(crate) fn duplicate_port_message(owner: &str, terminal: &str) -> String {
    format!("duplicate physical port use at {owner}/{terminal}")
}

/// The bare-net error: two terminals of parts meet on a net with no cable or link between them.
pub(crate) const BARE_NET_MESSAGE: &str =
    "bare device-interface net requires an explicit physical realization policy";

/// Whether a configured terminal lowers into a computer's distinct NVLink bank.
fn lowers_to_nvlink_bank(bound: &BoundSpecification, terminal: &spec::Terminal) -> bool {
    bound.specification.kind == ComponentKind::Computer
        && terminal
            .modes
            .iter()
            .any(|m| bound.modes[m].protocol == spec::Protocol::Nvlink)
}

/// Preserve the configured topology hint independently of HDL I/O direction.
fn port_topology_direction(terminal: &spec::Terminal) -> PortDirection {
    match terminal.topology_direction {
        Some(spec::TopologyDirection::Up) => PortDirection::Up,
        Some(spec::TopologyDirection::Down) => PortDirection::Down,
        Some(spec::TopologyDirection::Fabric) | None => PortDirection::Fabric,
    }
}

/// The switch tiers of the specification vocabulary, in the order of the tier table. The one list
/// of them: the table and the names `RT_SWITCH_TIER` accepts both read it.
pub(crate) const SWITCH_TIER_ORDER: [spec::SwitchTier; 8] = [
    spec::SwitchTier::Access,
    spec::SwitchTier::Endpoint,
    spec::SwitchTier::Leaf,
    spec::SwitchTier::Spine,
    spec::SwitchTier::Core,
    spec::SwitchTier::Processor,
    spec::SwitchTier::Compute,
    spec::SwitchTier::Nvlink,
];

/// The name of a switch tier as the specification and the model spell it.
pub(crate) fn switch_tier_name(tier: spec::SwitchTier) -> Result<String> {
    Ok(serde_json::to_value(tier)?
        .as_str()
        .context("invalid switch tier")?
        .to_owned())
}

/// The tier table of the tiers some fabric switch has: in the typed order, one entry each. The
/// flat lowering and the per-term root fact both build it here.
pub(crate) fn switch_tier_table(
    tiers: impl IntoIterator<Item = spec::SwitchTier>,
) -> Result<Vec<fabric_model::SwitchTierDef>> {
    use spec::SwitchTier;
    const ORDER: [SwitchTier; 8] = SWITCH_TIER_ORDER;
    let mut present = [false; ORDER.len()];
    for tier in tiers {
        let index = ORDER
            .iter()
            .position(|candidate| *candidate == tier)
            .context("switch tier outside the typed tier order")?;
        present[index] = true;
    }
    ORDER
        .iter()
        .zip(present)
        .filter(|(_, present)| *present)
        .map(|(tier, _)| {
            let name = serde_json::to_value(tier)?
                .as_str()
                .context("invalid switch tier")?
                .to_owned();
            let role = match tier {
                SwitchTier::Leaf => fabric_model::SwitchTierRole::Leaf,
                SwitchTier::Spine => fabric_model::SwitchTierRole::Spine,
                SwitchTier::Core => fabric_model::SwitchTierRole::Core,
                SwitchTier::Access
                | SwitchTier::Endpoint
                | SwitchTier::Processor
                | SwitchTier::Compute
                | SwitchTier::Nvlink => fabric_model::SwitchTierRole::Generic,
            };
            Ok(fabric_model::SwitchTierDef { name, role })
        })
        .collect()
}

/// Project source-local fixed partition identities onto exact native terminals.
pub(crate) fn port_capacity_partitions(
    path: &str,
    bound: &BoundSpecification,
) -> Result<Vec<fabric_model::PortCapacityPartition>> {
    bound.validate_port_capacity_partitions()?;
    let mut partitions = bound.specification.port_capacity_partitions.clone();
    for partition in &mut partitions {
        partition.faces = crate::verilog_lanes::bare_cage_faces(&bound.specification, partition)?;
        partition.id = format!("{path}/{}", escape(&partition.id));
        for slice in &mut partition.slices {
            slice.terminal = format!("{path}/{}", escape(&slice.terminal));
        }
    }
    fabric_model::validate_port_capacity_partitions(&partitions).map_err(anyhow::Error::msg)?;
    Ok(partitions)
}

/// Preserve only the explicit product identifier, without treating its spelling as facts.
pub(crate) fn authored_device_part(
    specification: &spec::ComponentSpecification,
) -> Option<fabric_model::PartSpec> {
    specification.part_number.as_ref().map(|part_number| {
        let mut part = authored_part(part_number, 1);
        part.model = specification.part_model.clone();
        part
    })
}

/// Opaque identity and explicit quantity only; the identifier supplies no vendor facts.
pub(crate) fn authored_part(part_number: &str, quantity: u32) -> fabric_model::PartSpec {
    fabric_model::PartSpec {
        manufacturer: String::new(),
        part_number: part_number.to_owned(),
        sku: None,
        vendor: None,
        model: None,
        description: None,
        uom: "each".into(),
        qty: quantity,
        tags: Vec::new(),
        unit_price: None,
        currency: None,
    }
}

/// The batch width is a memory bound: the compiled bytes (or the error's whole text) of every
/// fixture are the same at width 1 (the serial order), at a width smaller than the fixture's
/// cable and path counts, and at the default.
#[cfg(test)]
mod batch_width_tests {
    use super::*;

    fn outcome(design: &Path) -> String {
        let archive = tempfile::tempdir().unwrap();
        match crate::model_store::physical::build_archive(
            design,
            archive.path(),
            Default::default(),
            false,
        ) {
            Ok(built) => format!("ok {}", built.seal.model_id),
            Err(error) => format!("err {error:#}"),
        }
    }

    #[test]
    fn output_and_errors_do_not_depend_on_the_batch_width() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog");
        let mut compared = 0;
        for name in [
            "binary-cable-shuffle",
            "cable-harness",
            "connectivity-identities",
            "direct",
            "faceplate-numbering",
            "lane-trace-direct",
            "lane-trace-panels",
            "multilane-harness",
            "panel-breakout",
            "panel-racks",
            "panels",
            "ref-torus-4x4",
            "single-panel-route",
            "two-tori",
            "warning-disclosures",
            "enterprise-air-source-invalid",
            "fat-tree-source-incomplete",
        ] {
            let design = root.join(name).join("design.v");
            let serial = crate::verilog_internal::with_batch_width(1, || outcome(&design));
            let small = crate::verilog_internal::with_batch_width(2, || outcome(&design));
            let default = outcome(&design);
            assert_eq!(serial, default, "{name}: width 1 against the default");
            assert_eq!(small, default, "{name}: width 2 against the default");
            compared += 1;
        }
        assert_eq!(compared, 17);
    }
}

#[cfg(test)]
mod shared_binding_tests {
    use super::*;

    #[test]
    fn cached_module_still_rejects_later_unspecialized_cell_overrides() {
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct");
        let project = Project::load(root.join("design.v")).unwrap();
        let registry = SpecificationRegistry::from_json(
            &std::fs::read_to_string(root.join("devices.json")).unwrap(),
        )
        .unwrap();
        let mut design = fabric_verilog::elaborate::Elaborator::default()
            .elaborate_blocks(&project, &BTreeMap::new())
            .unwrap();
        let cx = crate::build::BuildCx::for_compilation(&design, &registry).unwrap();
        crate::build::term_lower(&cx).unwrap();
        design
            .modules
            .get_mut(&design.top)
            .unwrap()
            .cells
            .get_mut("right")
            .unwrap()
            .parameters
            .insert("HEIGHT_U".into(), serde_json::json!(3));
        let cx = crate::build::BuildCx::for_compilation(&design, &registry).unwrap();
        let error = crate::build::term_lower(&cx).unwrap_err();
        assert!(
            format!("{error:#}").contains("unspecialized cell parameters"),
            "{error:#}"
        );
    }
}

#[cfg(test)]
mod net_scope_storage_tests {
    use super::{Bit, HierarchyPath, Nets};
    use fabric_verilog::identity::PathSegment;

    fn path(names: &[&str]) -> HierarchyPath {
        HierarchyPath(
            names
                .iter()
                .map(|name| PathSegment::Instance {
                    name: (*name).into(),
                })
                .collect(),
        )
    }

    #[test]
    fn owns_one_hierarchy_key_per_populated_scope() {
        let mut nets = Nets::default();
        for scope in [path(&["rack.a"]), path(&["rack", "a"])] {
            for wire in 0..128 {
                nets.bit(&scope, &Bit::Wire(wire)).unwrap();
            }
        }
        assert_eq!(nets.parent.len(), 256);
        assert_eq!(
            nets.ids.len(),
            2,
            "one owning hierarchy key per populated scope"
        );
    }

    #[test]
    fn typed_scope_identity_and_explicit_aliases_remain_exact() {
        let mut nets = Nets::default();
        let escaped = path(&["rack.a"]);
        let nested = path(&["rack", "a"]);
        let a = nets.bit(&escaped, &Bit::Wire(7)).unwrap();
        let b = nets.bit(&nested, &Bit::Wire(7)).unwrap();
        let c = nets.bit(&nested, &Bit::Wire(8)).unwrap();
        assert_eq!((a, b, c), (0, 1, 2));
        assert_eq!(nets.bit(&escaped, &Bit::Wire(7)).unwrap(), a);
        assert_eq!(nets.parent.len(), 3);
        assert_ne!(nets.root(a), nets.root(b));
        nets.join(a, c);
        assert_eq!(nets.root(c), a);
        assert_ne!(nets.root(b), a);
        for value in ["0", "1", "x", "z"] {
            let error = nets
                .bit(&escaped, &Bit::Constant(value.into()))
                .unwrap_err();
            assert!(error
                .to_string()
                .contains("constant on a physical attachment"));
        }
        assert_eq!(nets.parent.len(), 3);
    }
}

/// An `unknown specification X` error names the bundled specification file that defines X, found
/// by reading the bundled tree, so the fix is one manifest entry (RT-ARCH-808 finding 28).
pub(crate) fn unknown_specification_hint(message: String, id: &str) -> anyhow::Error {
    if !message.starts_with("unknown specification") {
        return anyhow::Error::msg(message);
    }
    let files = fabric_verilog::project::bundled_root()
        .map(|root| fabric_verilog::project::bundled_specification_files(&root, id))
        .unwrap_or_default();
    match files.first() {
        Some(file) => anyhow::anyhow!(
            "{message}: the bundled specification file bundled:specifications/{file} defines it; add it to \"specifications\" in design.json"
        ),
        None => anyhow::anyhow!(
            "{message}: add the specification file that defines it to \"specifications\" in design.json (the bundled ones are named by `computwin library show MODULE`)"
        ),
    }
}

/// A known mismatch of an actually selected pool terminal rejects its candidate.
pub(crate) fn check_pool_mating(
    catalog: &crate::verilog_harness::Catalog,
    connector: Option<&str>,
    cable_connector: &str,
    owner: &str,
    terminal: &str,
    cable: &str,
) -> Result<()> {
    if connector.is_some_and(|connector| !catalog.connectors_mate(connector, cable_connector)) {
        return Err(
            crate::verilog_constraints::ConstraintRejection::new(format!(
                "selected pool terminal {owner}/{terminal} connector does not mate cable {cable}"
            ))
            .into(),
        );
    }
    Ok(())
}
