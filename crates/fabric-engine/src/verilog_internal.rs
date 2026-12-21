//! Native chip containment, exported terminals, and authored internal link instances.
use crate::verilog::AttachmentPeers;
use anyhow::{ensure, Context, Result};
use fabric_model::{internal_topology as native, FabricDef};
use fabric_verilog::{
    identity::{escape, HierarchyPath},
    specification::{
        BoundSpecification, ComponentKind, InternalLinkScope, InternalLinkTopology, Protocol,
        TerminalBinding,
    },
};
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet, HashMap},
};

mod topology_assembly;

pub(crate) type Endpoint = (String, String);

/// The particular source endpoint hidden by an incomplete local universe,
/// or the foreign endpoint reached in the physical owner's full graph.
#[derive(Debug)]
pub(crate) enum InternalLinkPeerError {
    Missing(Endpoint),
    CrossesOwner { endpoint: String, placed: bool },
}

impl std::fmt::Display for InternalLinkPeerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing((owner, terminal)) => write!(
                f,
                "internal link {owner}/{terminal} needs exactly one endpoint, got 0"
            ),
            Self::CrossesOwner { endpoint, .. } => write!(
                f,
                "internal link endpoint crosses physical ownership at {endpoint}"
            ),
        }
    }
}

impl std::error::Error for InternalLinkPeerError {}

/// Resolve a terminal to its exact joined net in the current topology scope.
pub(crate) trait TerminalNetLookup: Sync {
    fn net_of(&self, endpoint: &Endpoint) -> Option<usize>;

    /// The mate and the base mode check of an internal link on an exact closed net.
    /// Open nets or unproved peer projections use the placed attachment map.
    fn closed_internal_mate(
        &self,
        _net: usize,
        _selected: &ModeKey,
    ) -> Option<ClosedInternalMate<'_>> {
        None
    }
}

pub(crate) enum ClosedInternalMate<'a> {
    Count(usize),
    One {
        owner: &'a str,
        terminal: std::sync::Arc<str>,
        admits_mode: bool,
    },
}

pub(crate) fn is_internal_peer(kind: ComponentKind) -> bool {
    !matches!(
        kind,
        ComponentKind::Cable | ComponentKind::InternalLink | ComponentKind::ServiceLink
    )
}

impl TerminalNetLookup for BTreeMap<Endpoint, usize> {
    fn net_of(&self, endpoint: &Endpoint) -> Option<usize> {
        self.get(endpoint).copied()
    }
}

#[cfg(test)]
thread_local! {
    static WIDTH_OVERRIDE: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
pub(crate) fn with_batch_width<R>(width: usize, f: impl FnOnce() -> R) -> R {
    let before = WIDTH_OVERRIDE.with(|w| w.replace(Some(width)));
    let result = f();
    WIDTH_OVERRIDE.with(|w| w.set(before));
    result
}

pub(crate) type Aliases = BTreeMap<Endpoint, Endpoint>;
/// Protocol, rate, lanes, generation and, for a `power` mode, its voltage range in millivolts.
/// Every protocol but `power` is compatible by equality of this tuple; a power mode's range is
/// compared by containment in the direction power flows (rule `P2:PowerLinkCompatibility`, a check
/// over the built model).
pub(crate) type ModeKey = (
    String,
    Option<u64>,
    Option<u64>,
    Option<u8>,
    Option<(u64, u64)>,
);
/// For each leaf terminal, the modes declared by every wrapper terminal that exports it, with
/// the wrapper terminal that declares them.
pub(crate) type ExportedModeLimits = BTreeMap<Endpoint, Vec<(Endpoint, BTreeSet<ModeKey>)>>;
pub(crate) fn canonical(endpoint: &Endpoint, aliases: &Aliases) -> Result<Endpoint> {
    let mut at = endpoint.clone();
    let mut seen = BTreeSet::new();
    while let Some(next) = aliases.get(&at) {
        ensure!(seen.insert(at), "cyclic physical export");
        at = next.clone();
    }
    Ok(at)
}
/// Exact typed paths used by the shared topology checks. The flat inventory
/// borrows its original map. A normalized owner can retain shared path pieces.
/// Look up bound facts in canonical path order in either source projection.
pub(crate) type BoundEntry<'a> = (&'a str, &'a std::sync::Arc<BoundSpecification>);

pub(crate) trait ComponentLookup: Sync {
    fn get(&self, path: &str) -> Option<&std::sync::Arc<BoundSpecification>>;
    fn iter(&self) -> Box<dyn Iterator<Item = BoundEntry<'_>> + '_>;

    fn contains_key(&self, path: &str) -> bool {
        self.get(path).is_some()
    }
}

impl ComponentLookup for crate::verilog::BoundComponents {
    fn get(&self, path: &str) -> Option<&std::sync::Arc<BoundSpecification>> {
        BTreeMap::get(self, path)
    }

    fn iter(&self) -> Box<dyn Iterator<Item = BoundEntry<'_>> + '_> {
        Box::new(BTreeMap::iter(self).map(|(path, bound)| (path.as_str(), bound)))
    }
}

impl std::ops::Index<&str> for dyn ComponentLookup + '_ {
    type Output = std::sync::Arc<BoundSpecification>;

    fn index(&self, path: &str) -> &Self::Output {
        self.get(path)
            .expect("a bound component has its specification")
    }
}

pub(crate) trait HierarchyLookup: Sync {
    fn typed_entry(&self, key: &str) -> Option<(&str, std::borrow::Cow<'_, HierarchyPath>)>;

    /// Retained boundary of a child whose full physical body was already checked.
    fn has_checked_interior(&self, _key: &str) -> bool {
        false
    }

    fn has_path(&self, key: &str) -> bool {
        self.typed_entry(key).is_some()
    }

    fn path(&self, key: &str) -> std::borrow::Cow<'_, HierarchyPath> {
        self.typed_entry(key)
            .expect("a topology endpoint has a typed path")
            .1
    }

    fn parent_of(&self, name: &str, eligible: &dyn Fn(&str) -> bool) -> Option<&str>;

    fn relative_to(&self, owner: &str, child: &str) -> Result<String> {
        relative(&self.path(owner), &self.path(child))
    }

    fn relative_ref<'a>(&self, owner: &str, child: &'a str) -> Result<Cow<'a, str>> {
        self.relative_to(owner, child).map(Cow::Owned)
    }
}

impl HierarchyLookup for BTreeMap<String, HierarchyPath> {
    fn typed_entry(&self, key: &str) -> Option<(&str, std::borrow::Cow<'_, HierarchyPath>)> {
        self.get_key_value(key)
            .map(|(name, path)| (name.as_str(), std::borrow::Cow::Borrowed(path)))
    }

    fn parent_of(&self, name: &str, eligible: &dyn Fn(&str) -> bool) -> Option<&str> {
        parent(self[name].clone(), self, eligible)
    }
}

/// The typed path of every instance by canonical spelling, given by the subtree caller.
pub(crate) enum Paths<'a> {
    Given(&'a dyn HierarchyLookup),
}

impl<'a> Paths<'a> {
    pub(crate) fn get(&self) -> Result<&dyn HierarchyLookup> {
        match self {
            Self::Given(all) => Ok(*all),
        }
    }
}
pub(crate) fn relative(owner: &HierarchyPath, child: &HierarchyPath) -> Result<String> {
    ensure!(
        child.0.starts_with(&owner.0) && child.0.len() > owner.0.len(),
        "component is outside its physical owner"
    );
    Ok(HierarchyPath(child.0[owner.0.len()..].to_vec()).canonical())
}
/// The id of `child` in the topology of `owner`: its path below the owner, or the reserved
/// root id when the child is the owner itself (a board or package with no container).
fn component_id(all: &dyn HierarchyLookup, owner: &str, child: &str) -> Result<String> {
    component_ref(all, owner, child).map(Cow::into_owned)
}

fn component_ref<'a>(
    all: &dyn HierarchyLookup,
    owner: &str,
    child: &'a str,
) -> Result<Cow<'a, str>> {
    if owner == child {
        return Ok(Cow::Borrowed(fabric_model::internal_graph::ROOT_ID));
    }
    all.relative_ref(owner, child)
}

fn checked_component_ref<'a>(
    all: &dyn HierarchyLookup,
    owners: &BTreeMap<String, String>,
    owner: &str,
    child: &'a str,
) -> Result<Cow<'a, str>> {
    ensure!(
        owners.get(child).is_some_and(|o| o == owner),
        InternalLinkPeerError::CrossesOwner {
            endpoint: child.to_owned(),
            placed: false,
        }
    );
    component_ref(all, owner, child)
}
/// Reference strings are exact canonical selector segments, resolved against typed paths.
pub(crate) fn reference(
    owner: &str,
    parts: &[String],
    all: &dyn HierarchyLookup,
) -> Result<String> {
    ensure!(
        !parts.is_empty() && parts.iter().all(|p| !p.is_empty() && !p.contains('/')),
        "invalid relative component selector"
    );
    let wanted = parts.join("/");
    let prefix = owner;
    let key = if prefix.is_empty() {
        wanted.clone()
    } else {
        format!("{prefix}/{wanted}")
    };
    // The key narrows the candidate; the typed path remains ancestry authority.
    ensure!(
        all.has_path(&key) && all.relative_to(owner, &key).is_ok_and(|r| r == wanted),
        "missing or ambiguous component reference {prefix}/{wanted}"
    );
    Ok(key)
}
pub(crate) fn mode_key(mode: &fabric_verilog::specification::BoundMode) -> ModeKey {
    (
        serde_json::to_string(&mode.protocol).expect("enum serialization"),
        mode.rate_bps,
        mode.lanes,
        mode.generation,
        mode.voltage_min_mv.zip(mode.voltage_max_mv),
    )
}

/// The serialized form of [`Protocol::Power`] as it appears in a [`ModeKey`].
pub(crate) fn is_power(key: &ModeKey) -> bool {
    key.0 == "\"power\""
}

/// Whether two modes are the same alternative. Equality of the whole tuple, except that a
/// power mode's voltage range is left to the directional range check, which needs to know which
/// end sources and which loads.
pub(crate) fn same_mode(a: &ModeKey, b: &ModeKey) -> bool {
    a.0 == b.0 && a.1 == b.1 && a.2 == b.2 && a.3 == b.3 && (is_power(a) || a.4 == b.4)
}
/// The authored reason a cable's `length` fact is explicitly unknown
/// (RT-ARCH-794), or `None` when the fact is absent or known.
pub(crate) fn authored_unknown_length_reason(
    specification: &fabric_verilog::specification::ComponentSpecification,
) -> Option<String> {
    match &specification.facts.length.as_ref()?.value {
        fabric_verilog::specification::Scalar::Unknown { unknown } => Some(unknown.clone()),
        _ => None,
    }
}

/// The length an internal link states, by the construct a cable's length uses
/// (RT-ARCH-797, RT-ARCH-794, RT-ARCH-799): any length unit held as whole nanometers, or an
/// explicitly unknown length with its authored reason. `(None, None)` when the part is no
/// link or states no length; a known zero length is rejected.
fn internal_link_length(
    path: &str,
    bound: &BoundSpecification,
) -> Result<(Option<fabric_model::Length>, Option<String>)> {
    if bound.specification.kind != ComponentKind::InternalLink {
        return Ok((None, None));
    }
    let Some(fact) = bound.facts.get("length") else {
        return Ok((None, None));
    };
    match fact.exact_length().map_err(anyhow::Error::msg)? {
        Some(length) => {
            ensure!(
                length > fabric_model::Length::ZERO,
                "internal link {path} length must be positive"
            );
            Ok((Some(length), None))
        }
        None => Ok((
            None,
            Some(
                authored_unknown_length_reason(&bound.specification).with_context(|| {
                    format!("internal link {path} length is unknown without a reason")
                })?,
            ),
        )),
    }
}

/// Only an explicit passive-panel contract can leave signal-rating fields unconstrained.
pub(crate) fn transparent_panel(bound: &BoundSpecification) -> bool {
    bound.specification.kind == ComponentKind::Panel
        && bound.specification.panel.as_ref().is_some_and(|panel| {
            panel.signal_model == fabric_verilog::specification::PanelSignalModel::Transparent
        })
}

/// Preserve correlation: a candidate must satisfy one whole declared alternative.
/// Missing candidate facts cannot satisfy a known pattern field.
pub(crate) fn mode_is_admitted(
    candidate: &ModeKey,
    declared: &BTreeSet<ModeKey>,
    transparent: bool,
) -> bool {
    if !transparent {
        return declared.iter().any(|mode| same_mode(candidate, mode));
    }
    declared.iter().any(|pattern| {
        pattern.0 == candidate.0
            && pattern.1.is_none_or(|v| candidate.1 == Some(v))
            && pattern.2.is_none_or(|v| candidate.2 == Some(v))
            && pattern.3.is_none_or(|v| candidate.3 == Some(v))
    })
}

/// The role of a terminal in a link: power flows out of an `output` and into an `input`
/// (RT-ARCH-387). The role is the Verilog port direction of the interface that carries the
/// terminal, so there is no separate direction field. Only a `power` mode reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EndRole {
    Source,
    Load,
    Either,
}

impl EndRole {
    pub(crate) fn of(
        specification: &fabric_verilog::specification::ComponentSpecification,
        terminal: &str,
    ) -> Self {
        use fabric_verilog::specification::PortDirection;
        specification
            .interfaces
            .values()
            .find(|interface| interface.binding.terminals().iter().any(|t| t == terminal))
            .map_or(Self::Either, |interface| match interface.direction {
                PortDirection::Output => Self::Source,
                PortDirection::Input => Self::Load,
                PortDirection::Inout => Self::Either,
            })
    }
    /// The direction the model persists for the terminal (RT-ARCH-799).
    pub(crate) fn direction(self) -> fabric_model::conductors::TerminalDirection {
        use fabric_model::conductors::TerminalDirection;
        match self {
            Self::Source => TerminalDirection::Output,
            Self::Load => TerminalDirection::Input,
            Self::Either => TerminalDirection::Inout,
        }
    }
}

/// A specification with at least this many terminals is searched through an index of its ids.
const INDEXED_TERMINALS: usize = 32;

thread_local! {
    /// Terminal id to position, per specification (keyed by where its terminal list lives). A
    /// chassis spine has 10,240 terminals and every export, alias and mode limit asks for one by
    /// id, so a linear scan was hundreds of millions of string compares. An entry is only ever used
    /// after the id found at the position is checked, so a list that moved or was freed and
    /// reused at the same address cannot give a wrong terminal.
    static TERMINAL_INDEX: std::cell::RefCell<
        std::collections::HashMap<(usize, usize), std::collections::HashMap<String, usize>>,
    > = Default::default();
}

/// The terminal `id` of a specification: by id index for a large specification, by scan for a
/// small one.
pub(crate) fn find_terminal<'a>(
    specification: &'a fabric_verilog::specification::ComponentSpecification,
    id: &str,
) -> Option<&'a fabric_verilog::specification::Terminal> {
    let terminals = &specification.terminals;
    if terminals.len() < INDEXED_TERMINALS {
        return terminals.iter().find(|t| t.id == id);
    }
    let key = (terminals.as_ptr() as usize, terminals.len());
    TERMINAL_INDEX.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(found) = cache
            .get(&key)
            .and_then(|index| index.get(id))
            .and_then(|at| terminals.get(*at))
            .filter(|t| t.id == id)
        {
            return Some(found);
        }
        // A first use, a miss, or a stale entry: index this list afresh (the first of equal ids
        // wins, as the scan did).
        if cache.len() > 256 {
            cache.clear();
        }
        let mut index = std::collections::HashMap::with_capacity(terminals.len());
        for (at, t) in terminals.iter().enumerate() {
            index.entry(t.id.clone()).or_insert(at);
        }
        let found = index.get(id).and_then(|at| terminals.get(*at));
        cache.insert(key, index);
        found
    })
}

pub(crate) fn terminal<'a>(
    components: &'a dyn ComponentLookup,
    ep: &Endpoint,
) -> Result<&'a fabric_verilog::specification::Terminal> {
    find_terminal(
        &components
            .get(&ep.0)
            .context("missing component owner")?
            .specification,
        &ep.1,
    )
    .context("missing physical terminal")
}
#[derive(Debug)]
pub(crate) struct ExportWiringError {
    pub(crate) endpoint: Endpoint,
    pub(crate) nets: (Option<usize>, Option<usize>),
}

impl std::fmt::Display for ExportWiringError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (owner, terminal) = &self.endpoint;
        write!(f, "export {owner}/{terminal} disagrees with HDL wiring")
    }
}

impl std::error::Error for ExportWiringError {}

pub(crate) fn exports_resolving_targets<'a>(
    components: &dyn ComponentLookup,
    binding: impl Fn(&str, &str) -> Option<&'a [String]>,
    nets: &dyn TerminalNetLookup,
    unwired_sources: bool,
    checked_interior: impl Fn(&str) -> bool,
    mut target_of: impl FnMut(&str, &[String]) -> Result<String>,
    mut checked: impl FnMut(&Endpoint, &Endpoint),
) -> Result<Aliases> {
    let mut aliases = Aliases::new();
    for (path, bound) in components.iter() {
        if checked_interior(path) {
            continue;
        }
        for term in &bound.specification.terminals {
            let Some(export) = &term.export else {
                continue;
            };
            let child = target_of(path, &export.instance)?;
            let mapping = binding(&child, &export.interface)
                .context("export references an unbound physical interface")?;
            let target = (
                child,
                mapping
                    .get(export.bit)
                    .context("export bit is outside declared interface")?
                    .clone(),
            );
            let source = (path.to_owned(), term.id.clone());
            let source_net = nets.net_of(&source);
            let target_net = source_net.and_then(|_| nets.net_of(&target));
            if !(unwired_sources && source_net.is_none()
                || source_net.is_some() && source_net == target_net)
            {
                return Err(ExportWiringError {
                    endpoint: source,
                    nets: (source_net, target_net),
                }
                .into());
            }
            // Either side may omit the connector; cable checks then read the
            // declared one (RT-ARCH-766). Two declared connectors must agree.
            let target_term = terminal(components, &target)?;
            if let (Some(outer), Some(inner)) = (&term.connector, &target_term.connector) {
                ensure!(
                    outer == inner,
                    "export {path}/{} connector {outer} disagrees with {}/{} connector {inner}",
                    escape(&term.id),
                    target.0,
                    escape(&target.1)
                );
            }
            checked(&source, &target);
            aliases.insert(source, target);
        }
    }
    for (source, target) in &aliases {
        let leaf = canonical(source, &aliases)?;
        let transparent = transparent_panel(&components[&leaf.0]);
        let target_terminal = terminal(components, target)?;
        let source_terminal = terminal(components, source)?;
        ensure!(
            export_modes_agree(
                (&components[&source.0], source_terminal),
                (&components[&target.0], target_terminal),
                transparent,
            ),
            "export {}/{} has incompatible protocol mode",
            source.0,
            source.1
        );
    }
    Ok(aliases)
}
pub(crate) fn export_modes_agree(
    (source, source_terminal): (
        &BoundSpecification,
        &fabric_verilog::specification::Terminal,
    ),
    (target, target_terminal): (
        &BoundSpecification,
        &fabric_verilog::specification::Terminal,
    ),
    transparent: bool,
) -> bool {
    let target_modes: BTreeSet<_> = target_terminal
        .modes
        .iter()
        .map(|id| mode_key(&target.modes[id]))
        .collect();
    source_terminal.modes.iter().all(|id| {
        let mode = mode_key(&source.modes[id]);
        // Power direction and voltage range are checked at the two ends
        // over the built model by P2:PowerLinkCompatibility.
        if is_power(&mode) && !transparent {
            return target_modes.iter().any(is_power);
        }
        if transparent {
            // A passive leaf can be constrained by a partial declaration.
            // Keep every test within one alternative at this boundary.
            target_modes.iter().any(|other| {
                mode.0 == other.0
                    && (mode.1.is_none() || other.1.is_none() || mode.1 == other.1)
                    && (mode.2.is_none() || other.2.is_none() || mode.2 == other.2)
                    && (mode.3.is_none() || other.3.is_none() || mode.3 == other.3)
            })
        } else {
            target_modes.contains(&mode)
        }
    })
}

/// Keep every exported boundary's restrictions after aliases collapse to a leaf.
pub(crate) fn exported_mode_limits(
    components: &dyn ComponentLookup,
    aliases: &Aliases,
) -> Result<ExportedModeLimits> {
    let mut limits = ExportedModeLimits::new();
    for source in aliases.keys() {
        let modes: BTreeSet<_> = terminal(components, source)?
            .modes
            .iter()
            .map(|id| mode_key(&components[&source.0].modes[id]))
            .collect();
        let leaf = canonical(source, aliases)?;
        limits
            .entry(leaf)
            .or_default()
            .push((source.clone(), modes));
    }
    Ok(limits)
}
/// Where a cable may end, as the canonical chip terminal mapped to the terminal that stands
/// for it in the fabric: the terminal of the computer or switch that exports it, or a terminal
/// that is its own end. A cable ends at any terminal of any part (RT-ARCH-799) except one inside
/// a computer or switch that does not export it: the face of a device is what it exports. A part
/// that wraps another part ends nothing; the terminal it exports belongs to the part that has it.
pub(crate) fn external_ports_in(
    paths: &Paths<'_>,
    components: &dyn ComponentLookup,
    aliases: &Aliases,
) -> Result<Aliases> {
    let mut result = Aliases::new();
    for (path, bound) in components.iter() {
        let device = bound.specification.kind.is_device();
        if device {
            for term in &bound.specification.terminals {
                let outer = (path.to_owned(), term.id.clone());
                let leaf = canonical(&outer, aliases)?;
                ensure!(
                    result.insert(leaf, outer).is_none(),
                    "two devices export one physical terminal"
                );
            }
            continue;
        }
        if bound.specification.terminals.is_empty()
            || !ends_a_cable(bound.specification.kind)
            || bound
                .specification
                .terminals
                .iter()
                .all(|t| t.export.is_some())
        {
            continue;
        }
        let all = paths.get()?;
        if enclosed_by_device(path, all, components) {
            continue;
        }
        for term in bound
            .specification
            .terminals
            .iter()
            .filter(|t| t.export.is_none())
        {
            let end = (path.to_owned(), term.id.clone());
            ensure!(
                result.insert(end.clone(), end).is_none(),
                "two parts export one physical terminal"
            );
        }
    }
    Ok(result)
}

/// A part whose terminals a cable can end on without being a device or a panel: one that the
/// internal topology can own. A link, a cable and a service relation are what joins parts.
fn ends_a_cable(kind: ComponentKind) -> bool {
    kind != ComponentKind::InternalLink && self::kind(kind, false).is_some()
}

/// Whether a computer or switch encloses the part at `path`.
fn enclosed_by_device(
    path: &str,
    all: &dyn HierarchyLookup,
    components: &dyn ComponentLookup,
) -> bool {
    let mut at = path;
    while let Some(up) = all.parent_of(at, &|p| components.contains_key(p)) {
        if components[up].specification.kind.is_device() {
            return true;
        }
        at = up;
    }
    false
}

/// Whether `outer` is a port of the fabric graph itself: a logical port of a computer or a
/// switch, or a terminal of a panel. Any other end of a cable is a terminal vertex of the part
/// that has it (RT-ARCH-799).
pub(crate) fn is_fabric_port(components: &dyn ComponentLookup, outer: &Endpoint) -> bool {
    let Some(bound) = components.get(&outer.0) else {
        return false;
    };
    match bound.specification.kind {
        ComponentKind::Panel => true,
        ComponentKind::Computer | ComponentKind::Switch => {
            find_terminal(&bound.specification, &outer.1).is_some_and(|t| t.logical_index.is_some())
        }
        _ => false,
    }
}
/// The computer or switch terminal that exports a canonical cable end: the
/// identity for an unexported device terminal, the outermost exporting
/// device terminal for a chip terminal, and `None` for a panel or for a chip
/// terminal that no computer or switch exports (RT-ARCH-766 F13). Cable ends
/// check kind, connector and lane face here, on the device face they mate.
pub(crate) fn exporting_device(
    components: &dyn ComponentLookup,
    external_ports: &Aliases,
    canonical: &Endpoint,
) -> Option<Endpoint> {
    let outer = external_ports.get(canonical)?;
    components
        .get(&outer.0)?
        .specification
        .kind
        .is_device()
        .then(|| outer.clone())
}
/// The terminal an internal link joins in the container it lies in: `leaf` itself, or, walking
/// outward through the terminals that export it, the outermost pin (`is_pin`) of a part that lies
/// in the same container as the link (`link_parent`). A terminal exported by a computer or a
/// switch is that device's face (`is_face`) and is not changed here. A terminal exported at link
/// granularity stays the leaf: only a pin is something a link ends on.
fn beside_the_link<'a>(
    leaf: &'a Endpoint,
    exporters: &BTreeMap<&'a Endpoint, &'a Endpoint>,
    parent_of: impl Fn(&str) -> Option<&'a str>,
    link_parent: Option<&'a str>,
    is_face: impl Fn(&Endpoint) -> bool,
    is_pin: impl Fn(&Endpoint) -> bool,
) -> &'a Endpoint {
    let mut shown = leaf;
    if is_face(leaf) {
        return shown;
    }
    let mut at = leaf;
    while let Some(&outer) = exporters.get(at) {
        if is_pin(outer) && parent_of(&outer.0) == link_parent {
            shown = outer;
        }
        at = outer;
    }
    shown
}

/// Record a conductor end whose connector spelling differs from the face it meets, so the check
/// over the built model (`MK7:ConnectorMating`) decides whether the two mate: the same test at a
/// cable end on a device face and at an internal link or board trace end on a terminal
/// (RT-ARCH-799). An end that meets its own spelling mates by definition and is not recorded; a
/// face that declares no connector differs from any spelling.
pub(crate) fn record_end_face(
    fabric: &mut FabricDef,
    at: String,
    face: Option<&str>,
    conductor: &str,
    end: &str,
    own: &str,
    own_mates_itself: bool,
) {
    fabric
        .end_faces
        .extend(end_face_of(at, face, conductor, end, own, own_mates_itself));
}

/// The record of [`record_end_face`] (shared with the term track): `None` when the end meets its
/// own spelling and that spelling mates itself (RT-ARCH-974: a connector that lists its mates and
/// not itself, a plug or a C13, does not mate its own spelling, so that end is recorded).
pub(crate) fn end_face_of(
    at: String,
    face: Option<&str>,
    conductor: &str,
    end: &str,
    own: &str,
    own_mates_itself: bool,
) -> Option<fabric_model::conductors::EndFace> {
    if face == Some(own) && own_mates_itself {
        return None;
    }
    Some(fabric_model::conductors::EndFace {
        conductor: conductor.to_owned(),
        end: end.to_owned(),
        at,
        own: own.to_owned(),
        face: face.map(str::to_owned),
    })
}

/// The connector a cable end mates: the device terminal's when it declares
/// one, otherwise the chip terminal's. exports() lets a device terminal omit
/// its connector, so reading only the device terminal would reject cables
/// that mate the chip's declared connector.
pub(crate) fn effective_connector<'a>(
    device: &'a fabric_verilog::specification::Terminal,
    chip: &'a fabric_verilog::specification::Terminal,
) -> Option<&'a str> {
    device.connector.as_deref().or(chip.connector.as_deref())
}
pub(crate) fn kind(kind: ComponentKind, shared: bool) -> Option<native::ComponentKind> {
    use native::ComponentKind as N;
    Some(match kind {
        ComponentKind::Socket => N::Socket,
        ComponentKind::Cpu => N::Cpu,
        ComponentKind::Memory => N::Memory,
        ComponentKind::Nic => N::Nic,
        ComponentKind::CpuPackage => N::CpuPackage,
        ComponentKind::Die => N::Die,
        ComponentKind::Core => N::Core,
        ComponentKind::MemoryModule => N::MemoryModule,
        ComponentKind::MemoryChip => N::MemoryChip,
        ComponentKind::PcieSwitch => N::PcieSwitch,
        ComponentKind::NicController => N::NicController,
        ComponentKind::StorageDevice => N::StorageDevice,
        ComponentKind::Hdd => N::Hdd,
        ComponentKind::PcieRootComplex => N::PcieRootComplex,
        ComponentKind::PcieBridge => N::PcieBridge,
        ComponentKind::MemoryController => N::MemoryController,
        ComponentKind::StorageController => N::StorageController,
        ComponentKind::NetworkAsic => N::NetworkAsic,
        ComponentKind::GpuPackage => N::GpuPackage,
        ComponentKind::Board => N::Board,
        ComponentKind::ConnectorCage => N::ConnectorCage,
        ComponentKind::Transceiver => N::Transceiver,
        ComponentKind::Connector => N::Connector,
        ComponentKind::Component => N::Component,
        ComponentKind::InternalLink => {
            if shared {
                N::SharedBus
            } else {
                N::InternalLink
            }
        }
        _ => return None,
    })
}
/// The supported modes of each terminal of a bound component, by terminal id.
fn port_modes(bound: &BoundSpecification) -> BTreeMap<String, Vec<native::InterfaceMode>> {
    bound
        .specification
        .terminals
        .iter()
        .map(|term| {
            let modes = term
                .modes
                .iter()
                .map(|m| {
                    let mode = &bound.modes[m];
                    native::InterfaceMode {
                        protocol: serde_json::to_value(mode.protocol)
                            .unwrap()
                            .as_str()
                            .unwrap()
                            .into(),
                        generation: mode.generation,
                        lanes: mode.lanes,
                        rate_bps: mode.rate_bps,
                        voltage_min_mv: mode.voltage_min_mv,
                        voltage_max_mv: mode.voltage_max_mv,
                        current_limit_ma: mode.current_limit_ma,
                    }
                })
                .collect();
            (term.id.clone(), modes)
        })
        .collect()
}

/// Whether `path` is a node of the physical hierarchy, so an internal topology can anchor to it.
/// Whether a part is a chip of a switch: a network ASIC with terminals that does not carry NVLink
/// only (an NVLink chip states its forwarding in its specification).
pub(crate) fn is_switch_chip(bound: &BoundSpecification) -> bool {
    let nvlink_only = bound.specification.terminals.iter().all(|terminal| {
        !terminal.modes.is_empty()
            && terminal.modes.iter().all(|id| {
                bound
                    .modes
                    .get(id)
                    .is_some_and(|mode| mode.protocol == Protocol::Nvlink)
            })
    });
    bound.specification.kind == ComponentKind::NetworkAsic
        && !bound.specification.terminals.is_empty()
        && !nvlink_only
}

/// Whether a component forwards (RT-ARCH-799, RT-ARCH-1003): its specification says so, or it is
/// one of two or more chips of a switch (a composite switch: the chips forward and the links
/// between them join the switch's ports). A switch with one chip is one crossbar and its chip adds
/// nothing, so it stays one. The one place the rule is written; the capture and the check of the
/// capture both read it. `chips` counts the chips of the owner's instance.
pub(crate) fn component_forwards(
    bound: &BoundSpecification,
    owner: Option<&BoundSpecification>,
    chips: usize,
) -> Option<native::PortForwarding> {
    if bound.specification.forwarding.is_some() {
        return Some(native::PortForwarding::AllPorts);
    }
    (chips >= 2
        && is_switch_chip(bound)
        && owner.is_some_and(|owner| owner.specification.kind == ComponentKind::Switch))
    .then_some(native::PortForwarding::AllPorts)
}

fn owns_topology(components: &dyn ComponentLookup, path: &str) -> bool {
    components
        .get(path)
        .is_some_and(|b| crate::verilog::physical_kind(b.specification.kind).is_some())
}

pub(crate) fn parent<'a>(
    mut ancestor: HierarchyPath,
    all: &'a dyn HierarchyLookup,
    eligible: impl Fn(&str) -> bool,
) -> Option<&'a str> {
    while ancestor.0.pop().is_some() {
        // Canonical keys only locate candidates. Typed equality prevents a
        // literal instance from becoming a same-spelled generated scope.
        if let Some((name, stored)) = all.typed_entry(&ancestor.canonical()) {
            if stored.as_ref() == &ancestor && eligible(name) {
                return Some(name);
            }
        }
    }
    None
}

/// Core and GPU children per owner, counted in one pass over the components instead of one
/// pass per owner that declares `inventory_complete` (RT-ARCH-760). A core counts for every
/// component above it, a GPU package only for the owner its internal topology belongs to.
struct InventoryCounts {
    cores: BTreeMap<String, u64>,
    gpus: BTreeMap<String, u64>,
}

impl InventoryCounts {
    fn build(
        components: &dyn ComponentLookup,
        all: &dyn HierarchyLookup,
        owners: &BTreeMap<String, String>,
    ) -> Self {
        let mut counts = Self {
            cores: BTreeMap::new(),
            gpus: BTreeMap::new(),
        };
        for (path, bound) in components.iter() {
            crate::verilog_scan_counts::inventory_scan_step(1);
            let own = all.path(path);
            match bound.specification.kind {
                ComponentKind::Core => {
                    for depth in 1..own.0.len() {
                        crate::verilog_scan_counts::inventory_scan_step(1);
                        let ancestor = HierarchyPath(own.0[..depth].to_vec());
                        // Canonical keys only locate; typed equality decides.
                        if let Some((name, stored)) = all.typed_entry(&ancestor.canonical()) {
                            if stored.as_ref() == &ancestor && components.contains_key(name) {
                                *counts.cores.entry(name.to_owned()).or_default() += 1;
                            }
                        }
                    }
                }
                ComponentKind::GpuPackage => {
                    if let Some(owner) = owners.get(path) {
                        let above = &all.path(owner).0;
                        if own.0.starts_with(above) && own.0.len() > above.len() {
                            *counts.gpus.entry(owner.clone()).or_default() += 1;
                        }
                    }
                }
                _ => {}
            }
        }
        counts
    }

    fn of(&self, fact: &str, owner: &str) -> u64 {
        let map = if fact == "gpu_count" {
            &self.gpus
        } else {
            &self.cores
        };
        map.get(owner).copied().unwrap_or(0)
    }
}

fn external_bindings<'a>(
    owner: &str,
    candidates: impl IntoIterator<Item = (&'a Endpoint, &'a Endpoint)>,
    owners: &BTreeMap<String, String>,
    mut endpoint: impl FnMut(&Endpoint, &str) -> Result<native::TopologyEndpoint>,
) -> Result<Vec<native::FabricBinding>> {
    let mut bindings = Vec::new();
    for (leaf, outer) in candidates {
        #[cfg(test)]
        alias_visit_observation::candidate();
        if outer.0 == owner && owners.get(&leaf.0).is_some_and(|o| o == owner) {
            bindings.push(native::FabricBinding {
                endpoint: endpoint(leaf, owner)?,
                fabric_port_path: format!("{}/{}", outer.0, escape(&outer.1)),
            });
        }
    }
    Ok(bindings)
}

fn external_aliases_by_owner(external: &Aliases) -> BTreeMap<&str, Vec<(&Endpoint, &Endpoint)>> {
    let mut by_owner: BTreeMap<&str, Vec<(&Endpoint, &Endpoint)>> = BTreeMap::new();
    // Preserve the existing leaf-key traversal order within each explicit owner.
    // Only borrow entries here: conversion/errors stay inside the owner loop.
    for (leaf, outer) in external {
        #[cfg(test)]
        alias_visit_observation::source();
        by_owner
            .entry(outer.0.as_str())
            .or_default()
            .push((leaf, outer));
    }
    by_owner
}

/// The terminals that face the edge of the design over the typed paths given.
pub(crate) fn boundary_terminals_in(
    all: &dyn HierarchyLookup,
    components: &dyn ComponentLookup,
    aliases: &Aliases,
) -> Result<BTreeSet<Endpoint>> {
    let mut boundary = BTreeSet::new();
    for (path, bound) in components.iter() {
        if kind(bound.specification.kind, false).is_none()
            || all
                .parent_of(path, &|p| components.contains_key(p))
                .is_some()
        {
            continue;
        }
        for term in &bound.specification.terminals {
            boundary.insert(canonical(&(path.to_owned(), term.id.clone()), aliases)?);
        }
    }
    Ok(boundary)
}

/// Lower a subtree. `root_device_ends` are terminal ends of the subtree's own root
/// device. The owner that carries that device is outside the subtree and lists the end; here it
/// only decides which exported terminals bind to the fabric (RT-ARCH-959).
pub(crate) fn lower_in_bounded(
    paths: &Paths<'_>,
    components: &dyn ComponentLookup,
    attachments: &AttachmentPeers<'_>,
    terminal_nets: &dyn TerminalNetLookup,
    aliases: &Aliases,
    exported_modes: &ExportedModeLimits,
    external: &Aliases,
    terminal_ends: &BTreeSet<Endpoint>,
    root_device_ends: &BTreeSet<Endpoint>,
    catalog: &crate::verilog_harness::Catalog,
    fabric: &mut FabricDef,
    occupied: &mut BTreeSet<Endpoint>,
    board: &crate::verilog_board::BoardFacts,
) -> Result<LoweredInternal> {
    let all = paths.get()?;
    fabric_model::stage_timing::mark("internal_paths");
    let mut owners = BTreeMap::new();
    let mut templates = topology_assembly::Templates::new(matches!(paths, Paths::Given(_)));
    for (path, bound) in components.iter() {
        if bound
            .specification
            .internal_link
            .as_ref()
            .is_some_and(|l| l.scope == InternalLinkScope::Rack)
        {
            continue;
        }
        if kind(bound.specification.kind, false).is_none() {
            continue;
        }
        // The owner is the nearest enclosing physical container that the system model
        // can anchor an internal topology to: any node of the physical hierarchy (a
        // computer, switch, rack, panel or facility scope), not only a device. A board or
        // package is not a node, so what it carries belongs to the container around it.
        // With no container at all, the top of the component's own chain is the owner and
        // the root of the hierarchy: a bare board or package owns what it carries.
        let owner = match all.parent_of(path, &|p| owns_topology(components, p)) {
            Some(owner) => owner.to_owned(),
            None => {
                let mut top = path.to_owned();
                while let Some(above) = all
                    .parent_of(&top, &|p| components.contains_key(p))
                    .map(str::to_owned)
                {
                    top = above;
                }
                ensure!(
                    kind(components[&top].specification.kind, false).is_some(),
                    "internal component {path} has no enclosing physical container to own it \
                 (a computer, switch, rack, panel or facility scope)"
                );
                top
            }
        };
        owners.insert(path.to_owned(), owner.clone());
        let id = component_id(all, &owner, path)?;
        let physical_parent = if &owner == path {
            None
        } else {
            Some(
                all.parent_of(path, &|p| components.contains_key(p))
                    .context("missing physical parent")?,
            )
        };
        if let Some(physical_parent) = physical_parent {
            components[physical_parent]
                .specification
                .validate_child(&bound.specification)?;
        }
        let parent_component = match physical_parent {
            Some(physical_parent) if physical_parent != &owner => {
                Some(all.relative_to(&owner, physical_parent)?)
            }
            _ => None,
        };
        let port_modes = port_modes(bound);
        let pcie_modes: Vec<_> = bound
            .modes
            .values()
            .filter(|m| m.protocol == Protocol::Pcie)
            .collect();
        let inferred_pcie = if !pcie_modes.is_empty()
            && pcie_modes
                .iter()
                .all(|m| m.generation == pcie_modes[0].generation && m.lanes == pcie_modes[0].lanes)
        {
            Some(native::PcieFacts {
                generation: pcie_modes[0].generation,
                lanes: pcie_modes[0]
                    .lanes
                    .map(u8::try_from)
                    .transpose()
                    .context("PCIe lane count outside native range")?,
            })
        } else {
            None
        };
        if let Some(explicit) = &bound.specification.pcie {
            for mode in &pcie_modes {
                ensure!(
                    explicit
                        .generation
                        .zip(mode.generation)
                        .is_none_or(|(a, b)| a == b)
                        && explicit
                            .lanes
                            .map(u64::from)
                            .zip(mode.lanes)
                            .is_none_or(|(a, b)| a == b),
                    "component PCIe facts contradict a declared terminal mode at {path}"
                );
            }
        }
        let pcie = bound.specification.pcie.clone().or(inferred_pcie);
        let (length_nm, length_unknown) = internal_link_length(path, bound)?;
        let forwarding = bound
            .specification
            .forwarding
            .map(|_| native::PortForwarding::AllPorts);
        templates.push_component(
            owner,
            native::TopologyComponent {
                forwarding,
                id,
                kind: kind(
                    bound.specification.kind,
                    bound
                        .specification
                        .internal_link
                        .as_ref()
                        .is_some_and(|l| l.topology == InternalLinkTopology::SharedBus),
                )
                .unwrap(),
                ports: bound
                    .specification
                    .terminals
                    .iter()
                    .map(|t| t.id.clone())
                    .collect(),
                pcie,
                parent_component,
                capacity_bytes: bound.facts.get("capacity").and_then(|q| q.value),
                core_count: bound.facts.get("core_count").and_then(|q| q.value),
                configured_cuda_ordinal: bound.facts.get("cuda_ordinal").and_then(|q| q.value),
                specification_id: Some(bound.specification.id.clone()),
                port_modes,
                length_nm,
                length_unknown,
                placement: board.placements.get(path).copied(),
                no_connect: board
                    .no_connect
                    .get(path)
                    .map(|set| set.iter().cloned().collect())
                    .unwrap_or_default(),
            },
        );
    }
    // The forwarding role uses the full count of chips of this owner.
    templates.set_forwarding(components);
    fabric_model::stage_timing::mark("internal_components_loop");
    let endpoint = |ep: &Endpoint, owner: &str| -> Result<native::TopologyEndpoint> {
        Ok(native::TopologyEndpoint {
            component: checked_component_ref(all, &owners, owner, &ep.0)?.into_owned(),
            port: Some(ep.1.clone()),
        })
    };
    // The terminal that exports each terminal, when exactly one does.
    let mut exporting: BTreeMap<&Endpoint, Vec<&Endpoint>> = BTreeMap::new();
    for (outer, inner) in aliases {
        exporting.entry(inner).or_default().push(outer);
    }
    let exporters: BTreeMap<&Endpoint, &Endpoint> = exporting
        .into_iter()
        .filter_map(|(inner, outer)| match outer[..] {
            [outer] => Some((inner, outer)),
            _ => None,
        })
        .collect();
    // One outside connection and one contained trace/bus may meet a package boundary.
    let mut occupancy: BTreeMap<(Endpoint, bool), String> = BTreeMap::new();
    let mut member_devices: BTreeSet<(String, String)> = BTreeSet::new();
    let mut link_media = HashMap::<_, String>::new();
    for (path, bound) in components.iter() {
        if bound.specification.kind != ComponentKind::InternalLink {
            continue;
        }
        let link = bound
            .specification
            .internal_link
            .as_ref()
            .context("internal link lacks its realization contract")?;
        if link.scope == InternalLinkScope::Rack {
            continue;
        }
        let count = bound.specification.terminals.len();
        ensure!(
            match link.topology {
                InternalLinkTopology::PointToPoint => count == 2,
                InternalLinkTopology::SharedBus => count >= 3,
            },
            "internal link terminal count disagrees with declared topology"
        );
        let owner = &owners[path];
        let mode = &bound.modes[&link.mode];
        let selected = mode_key(mode);
        let mut endpoints = BTreeSet::new();
        for term in &bound.specification.terminals {
            ensure!(
                term.modes.contains(&link.mode),
                "internal link terminal does not support its configured mode"
            );
            let net = terminal_nets
                .net_of(&(path.to_owned(), term.id.clone()))
                .context("internal terminal lacks interface binding")?;
            let endpoint_count = |count| {
                anyhow::anyhow!(
                    "internal link {path}/{} needs exactly one endpoint, got {count}",
                    term.id
                )
            };
            let (peer, shared_mode) = match terminal_nets.closed_internal_mate(net, &selected) {
                Some(ClosedInternalMate::Count(count)) => return Err(endpoint_count(count)),
                Some(ClosedInternalMate::One {
                    owner,
                    terminal,
                    admits_mode,
                }) => ((owner.to_owned(), terminal.to_string()), Some(admits_mode)),
                None => {
                    let attached = attachments.on(net)?;
                    let mut peers = attached
                        .iter()
                        .filter(|a| is_internal_peer(components[&a.owner].specification.kind));
                    let first = peers.next().ok_or_else(|| {
                        InternalLinkPeerError::Missing((path.to_owned(), term.id.clone()))
                    })?;
                    let remaining = peers.count();
                    ensure!(remaining == 0, endpoint_count(1 + remaining));
                    ((first.owner.clone(), first.terminal.clone()), None)
                }
            };
            ensure!(
                endpoints.insert(peer.clone()),
                "internal link has duplicate endpoint"
            );
            let peer_term = terminal(components, &peer)?;
            let admits_mode = shared_mode.unwrap_or_else(|| {
                let peer_modes = peer_term
                    .modes
                    .iter()
                    .map(|m| mode_key(&components[&peer.0].modes[m]))
                    .collect();
                mode_is_admitted(&selected, &peer_modes, false)
            });
            ensure!(
                admits_mode
                    && exported_modes.get(&peer).is_none_or(|limits| limits
                        .iter()
                        .all(|(_, modes)| mode_is_admitted(&selected, modes, false))),
                "incompatible internal protocol/lane mode at {}/{}",
                peer.0,
                peer.1
            );
            // The end's own connector meets the connector of the terminal it ends on, by the one
            // mating test a cable end takes (RT-ARCH-799), decided over the built model. An end
            // that declares no connector (a soldered trace) makes no mating claim.
            if let Some(own) = term.connector.as_deref() {
                crate::verilog_harness::authored_connector(catalog, path, &term.id, own)?;
                let device = exporting_device(components, external, &peer);
                let face_term = match &device {
                    Some(device) => terminal(components, device)?,
                    None => peer_term,
                };
                let face = effective_connector(face_term, peer_term);
                if let Some(spelling) = face {
                    crate::verilog_harness::authored_connector(
                        catalog, &peer.0, &peer.1, spelling,
                    )?;
                }
                record_end_face(
                    fabric,
                    format!("{}/{}", peer.0, peer.1),
                    face,
                    path,
                    &term.id,
                    own,
                    catalog.mates_itself(own),
                );
            }
            // An end owned by this link's owner is a part of its topology. An end owned by a
            // device that this owner carries is that device's face: the link joins the device's
            // terminal, as a board trace joins two switches, and the device becomes a member of
            // this owner's topology. Any other end belongs to a different owner.
            let carried = |part: &str| {
                all.parent_of(part, &|p| owns_topology(components, p))
                    .is_some_and(|carrier| carrier == owner)
            };
            let (shown, checked_owner) = if owners.get(&peer.0).is_some_and(|o| o == owner) {
                // A terminal that a part beside the link exports (a die port that a package
                // exports as a ball) is joined at the exporting terminal: the link ends on the
                // ball, and the package's own link joins the ball to the die port behind it.
                let shown = beside_the_link(
                    &peer,
                    &exporters,
                    |at| all.parent_of(at, &|p| components.contains_key(p)),
                    all.parent_of(path, &|p| components.contains_key(p)),
                    |at| exporting_device(components, external, at).is_some(),
                    |at| {
                        components[&at.0]
                            .specification
                            .interfaces
                            .values()
                            .find(|interface| {
                                interface.binding.terminals().iter().any(|t| *t == at.1)
                            })
                            .is_some_and(|interface| {
                                interface.granularity
                                    == fabric_verilog::specification::Granularity::Pin
                            })
                    },
                );
                (Cow::Borrowed(shown), true)
            } else if components[&peer.0].specification.kind == ComponentKind::Panel
                && carried(&peer.0)
            {
                // A pass-through part the owner carries: a coupling capacitor, a connector
                // pair, a bulkhead. It joins the owner's topology as a part with terminals and
                // wires its front to its back there (RT-ARCH-799).
                member_devices.insert((owner.clone(), peer.0.clone()));
                (Cow::Borrowed(&peer), false)
            } else {
                let face = exporting_device(components, external, &peer)
                    .filter(|(device, _)| {
                        all.parent_of(device, &|p| owns_topology(components, p))
                            .is_some_and(|carrier| carrier == owner)
                    })
                    .with_context(|| InternalLinkPeerError::CrossesOwner {
                        endpoint: peer.0.clone(),
                        placed: false,
                    })?;
                let face_term = terminal(components, &face)?;
                let face_modes: BTreeSet<_> = face_term
                    .modes
                    .iter()
                    .map(|m| mode_key(&components[&face.0].modes[m]))
                    .collect();
                ensure!(
                    mode_is_admitted(&selected, &face_modes, false),
                    "incompatible internal protocol/lane mode at {}/{}",
                    face.0,
                    face.1
                );
                member_devices.insert((owner.clone(), face.0.clone()));
                (Cow::Owned(face), false)
            };
            let to_component = if checked_owner {
                checked_component_ref(all, &owners, owner, &shown.0)?
            } else {
                all.relative_ref(owner, &shown.0)?
            };
            let inside = all.path(path).0.starts_with(&all.path(&peer.0).0);
            ensure!(
                occupancy
                    .insert((peer.clone(), inside), path.to_owned())
                    .is_none(),
                "duplicate internal physical port use at {}/{}",
                peer.0,
                peer.1
            );
            occupied.insert(peer.clone());
            let from = checked_component_ref(all, &owners, owner, path)?;
            let medium = match link_media.entry(std::mem::discriminant(&link.protocol)) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => entry.insert(
                    serde_json::to_value(link.protocol)?
                        .as_str()
                        .unwrap()
                        .to_owned(),
                ),
            };
            templates.push_link(
                owner,
                topology_assembly::Link {
                    relation: "attachment",
                    from: (&from, &term.id),
                    to: (&to_component, &shown.1),
                    medium,
                    bidirectional: link.bidirectional,
                },
            );
        }
    }
    fabric_model::stage_timing::mark("internal_links_loop");
    // A cable ends on a terminal that is no port of a device or a panel: the terminal of a
    // part the owner owns, or of a device the owner carries. It is listed in the topology of
    // that owner, and the graph gives it a vertex of its own (RT-ARCH-799).
    let mut fabric_terminals: BTreeMap<String, Vec<native::TopologyEndpoint>> = BTreeMap::new();
    for end in terminal_ends {
        let bound = components
            .get(&end.0)
            .context("a cable end names no component")?;
        let owner = if bound.specification.kind.is_device() {
            let owner = all
                .parent_of(&end.0, &|p| owns_topology(components, p))
                .with_context(|| {
                    format!(
                        "cable end {}/{} has no physical container to carry its device",
                        end.0,
                        escape(&end.1)
                    )
                })?
                .to_owned();
            member_devices.insert((owner.clone(), end.0.clone()));
            owner
        } else {
            owners
                .get(&end.0)
                .with_context(|| {
                    format!(
                        "cable end {}/{} has no physical container to own it",
                        end.0,
                        escape(&end.1)
                    )
                })?
                .clone()
        };
        fabric_terminals
            .entry(owner.clone())
            .or_default()
            .push(native::TopologyEndpoint {
                component: component_id(all, &owner, &end.0)?,
                port: Some(end.1.clone()),
            });
    }
    fabric_model::stage_timing::mark("internal_terminal_ends");
    // A device that a link or a cable joins is a member of the topology of the owner that
    // carries it.
    for (owner, device) in &member_devices {
        let bound = &components[device];
        let physical_parent = all
            .parent_of(device, &|p| components.contains_key(p))
            .context("missing physical parent")?;
        templates.push_component(
            owner.clone(),
            native::TopologyComponent {
                forwarding: None,
                id: all.relative_to(owner, device)?,
                kind: match bound.specification.kind {
                    ComponentKind::Computer => native::ComponentKind::Computer,
                    ComponentKind::Panel => native::ComponentKind::Component,
                    _ => native::ComponentKind::Switch,
                },
                ports: bound
                    .specification
                    .terminals
                    .iter()
                    .map(|t| t.id.clone())
                    .collect(),
                pcie: None,
                parent_component: if physical_parent == owner {
                    None
                } else {
                    Some(all.relative_to(owner, physical_parent)?)
                },
                capacity_bytes: None,
                core_count: None,
                configured_cuda_ordinal: None,
                placement: None,
                no_connect: Vec::new(),
                specification_id: Some(bound.specification.id.clone()),
                port_modes: port_modes(bound),
                length_nm: None,
                length_unknown: None,
            },
        );
        // A pass-through part joins each terminal on its front to the terminal its wiring map
        // names on its back, as a package joins a ball to a die port.
        if let Some(panel) = &bound.specification.panel {
            let component = all.relative_ref(owner, device)?;
            for (front, back) in panel.mapping()?.into_iter().enumerate() {
                let (front, back) = (&panel.front[front], &panel.back[back]);
                let protocols: BTreeSet<_> = [front, back]
                    .into_iter()
                    .flat_map(|id| terminal(components, &(device.clone(), id.clone())))
                    .flat_map(|term| &term.modes)
                    .map(|mode| bound.modes[mode].protocol)
                    .map(|protocol| serde_json::to_value(protocol).map(|v| v.to_string()))
                    .collect::<Result<_, _>>()?;
                ensure!(
                    protocols.len() == 1,
                    "pass-through {device}/{} must carry one protocol to {}",
                    escape(front),
                    escape(back)
                );
                templates.push_link(
                    owner,
                    topology_assembly::Link {
                        relation: "wire",
                        from: (&component, front),
                        to: (&component, back),
                        medium: protocols.first().expect("one protocol").trim_matches('"'),
                        bidirectional: true,
                    },
                );
            }
        }
    }
    fabric_model::stage_timing::mark("internal_member_devices");
    // Preserve authored package feedthrough as an alias relation, not a cable.
    for (source, target) in aliases {
        let Some(owner) = owners.get(&source.0) else {
            continue;
        };
        if !owners.contains_key(&target.0) {
            continue;
        }
        let from = checked_component_ref(all, &owners, owner, &source.0)?;
        let to = checked_component_ref(all, &owners, owner, &target.0)?;
        templates.push_link(
            owner,
            topology_assembly::Link {
                relation: "export",
                from: (&from, &source.1),
                to: (&to, &target.1),
                medium: "interface_export",
                bidirectional: true,
            },
        );
    }
    // A face a harness mates (a terminal end that exports a device terminal, RT-ARCH-956) joins
    // the terminal it exports as the aliases above do, so its vertex is no component of its own.
    // The exported device is a member of the owner's topology like any device a link joins.
    for end in terminal_ends {
        let Some(inner) = aliases.get(end) else {
            continue;
        };
        let Some(owner) = owners.get(&end.0) else {
            continue;
        };
        if owners.contains_key(&inner.0) || !components.contains_key(&inner.0) {
            continue;
        }
        let bound = &components[&inner.0];
        if !bound.specification.kind.is_device() {
            continue;
        }
        member_devices.insert((owner.clone(), inner.0.clone()));
        ensure!(
            templates.contains_owner(owner),
            "a face end has no topology"
        );
        let from = component_ref(all, owner, &end.0)?;
        let to = component_ref(all, owner, &inner.0)?;
        templates.push_link(
            owner,
            topology_assembly::Link {
                relation: "export",
                from: (&from, &end.1),
                to: (&to, &inner.1),
                medium: "interface_export",
                bidirectional: true,
            },
        );
    }
    fabric_model::stage_timing::mark("internal_aliases");
    // Built on the first owner that declares a complete inventory, then shared by every owner.
    let mut inventory: Option<InventoryCounts> = None;
    for (owner, bound) in components.iter() {
        // NUMA members and inventory belong to the checked child body.
        // Its retained boundary still participates in the enclosing checks.
        if all.has_checked_interior(owner) {
            continue;
        }
        if let Some(numa) = &bound.numa {
            let sockets: BTreeMap<_, _> = numa
                .sockets
                .iter()
                .map(|s| {
                    Ok((
                        s.id.clone(),
                        s.path
                            .as_ref()
                            .map(|path| reference(owner, path, all))
                            .transpose()?,
                    ))
                })
                .collect::<Result<_>>()?;
            let members = |members: &[Vec<String>]| -> Result<Vec<String>> {
                members
                    .iter()
                    .map(|p| {
                        let full = reference(owner, p, all)?;
                        ensure!(
                            owners.get(&full).is_some_and(|o| o == owner),
                            "NUMA member belongs to another computer"
                        );
                        all.relative_to(owner, &full)
                    })
                    .collect()
            };
            let mut domains = Vec::new();
            for domain in &numa.domains {
                domains.push(native::ConfiguredNumaDomain {
                    id: domain.id.clone(),
                    socket_id: domain.socket_id.clone(),
                    cpu_components: members(&domain.cpu)?,
                    memory_components: members(&domain.memory)?,
                    device_components: members(&domain.devices)?,
                    socket_component: sockets[&domain.socket_id]
                        .as_ref()
                        .map(|path| all.relative_to(owner, path))
                        .transpose()?,
                });
            }
            let caches = numa
                .caches
                .iter()
                .map(|cache| {
                    Ok(native::ConfiguredCpuCache {
                        id: cache.id.clone(),
                        level: cache.level,
                        kind: match cache.kind {
                            fabric_verilog::specification::CacheKind::Instruction => {
                                native::ConfiguredCacheKind::Instruction
                            }
                            fabric_verilog::specification::CacheKind::Data => {
                                native::ConfiguredCacheKind::Data
                            }
                            fabric_verilog::specification::CacheKind::Unified => {
                                native::ConfiguredCacheKind::Unified
                            }
                        },
                        cpu_components: members(&cache.cpu)?,
                        capacity_bytes: cache.capacity_bytes,
                        line_bytes: cache.line_bytes,
                        sets: cache.sets,
                        ways: cache.ways,
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            templates
                .get_mut(owner)
                .context("NUMA computer has no internal components")?
                .configured_numa = Some(native::ConfiguredNumaTopology {
                sockets: numa.sockets.iter().map(|s| s.id.clone()).collect(),
                domains,
                caches,
            });
        }
        for (fact, _child_kind) in [
            ("core_count", ComponentKind::Core),
            ("gpu_count", ComponentKind::GpuPackage),
        ] {
            if let Some(expected) = bound
                .facts
                .get(fact)
                .and_then(|q| q.value)
                .filter(|_| bound.specification.inventory_complete)
            {
                let counts = inventory
                    .get_or_insert_with(|| InventoryCounts::build(components, all, &owners));
                let count = counts.of(fact, owner);
                // An opaque computer may declare known GPU absence without internal inventory.
                ensure!(count==expected,"{fact} contradicts authored chip inventory at {owner}: declared {expected}, found {count}");
            }
        }
    }
    fabric_model::stage_timing::mark("internal_numa_inventory");
    let mut logical_links = Vec::new();
    // The endpoints of every connection (borrowed, taken on the first rack link only: a design
    // without one never reads them) and the boundary ports the rack links add; a port is occupied
    // when either holds it.
    let mut connection_ends: Option<std::collections::HashSet<&str>> = None;
    let mut boundary_ends: std::collections::HashSet<String> = std::collections::HashSet::new();
    fabric_model::stage_timing::mark("internal_rack_links_start");
    // The checks of one rack link read the design and write nothing, so those of every link run
    // side by side, one outcome per link in component order. What is order dependent (a port
    // held by an earlier link or by a connection) runs below in that order, each terminal after
    // its own outcome, as the serial loop did: a failure is reported where it was.
    type Checked = Result<(Endpoint, String)>;
    let rack_links: Vec<_> = components
        .iter()
        .filter_map(|(path, bound)| {
            let link = bound
                .specification
                .internal_link
                .as_ref()
                .filter(|l| l.scope == InternalLinkScope::Rack)?;
            Some((path, bound, link))
        })
        .collect();
    let checked: Vec<(Result<&str>, Vec<Checked>)> = {
        use rayon::prelude::*;
        rack_links
            .par_iter()
            .map(|&(path, bound, link)| {
                let owner = (|| -> Result<&str> {
                    ensure!(
                        bound.specification.terminals.len() == 2,
                        "rack internal link needs two complete terminals"
                    );
                    let owner = all
                        .parent_of(path, &|p| components.contains_key(p))
                        .context("rack internal link lacks explicit rack owner")?;
                    ensure!(
                        components[owner].specification.kind == ComponentKind::Rack,
                        "rack internal link must be directly contained by an explicit rack"
                    );
                    Ok(owner)
                })();
                let mut terms = Vec::new();
                if owner.is_ok() {
                    let key = mode_key(&bound.modes[&link.mode]);
                    for term in &bound.specification.terminals {
                        let outcome = (|| -> Checked {
                            ensure!(
                                term.modes.contains(&link.mode),
                                "rack internal link terminal does not support selected mode"
                            );
                            let net = terminal_nets
                                .net_of(&(path.to_owned(), term.id.clone()))
                                .context("rack link terminal has no HDL binding")?;
                            let attached = attachments.on(net)?;
                            let peers: Vec<_> = attached
                                .iter()
                                .filter(|a| {
                                    !matches!(
                                        components[&a.owner].specification.kind,
                                        ComponentKind::Cable
                                            | ComponentKind::InternalLink
                                            | ComponentKind::ServiceLink
                                    )
                                })
                                .collect();
                            ensure!(
                                peers.len() == 1,
                                "rack internal link terminal requires exactly one endpoint"
                            );
                            let peer = (peers[0].owner.clone(), peers[0].terminal.clone());
                            let endpoint = external
                                .get(&peer)
                                .context("rack internal link requires an exported chip terminal")?;
                            let peer_terminal = terminal(components, &peer)?;
                            ensure!(
                                peer_terminal
                                    .modes
                                    .iter()
                                    .any(|id| mode_key(&components[&peer.0].modes[id]) == key)
                                    && exported_modes.get(&peer).is_none_or(|limits| limits
                                        .iter()
                                        .all(|(_, modes)| modes.contains(&key))),
                                "incompatible rack internal link mode"
                            );
                            let boundary = format!("{}/{}", endpoint.0, escape(&endpoint.1));
                            Ok((peer, boundary))
                        })();
                        let failed = outcome.is_err();
                        terms.push(outcome);
                        if failed {
                            break;
                        }
                    }
                }
                (owner, terms)
            })
            .collect()
    };
    for (&(path, bound, link), (owner, terms)) in rack_links.iter().zip(checked) {
        let _link_span = fabric_model::stage_timing::span("rack.link");
        let owner = owner?;
        let selected = &bound.modes[&link.mode];
        let mut boundary_ports = Vec::new();
        for outcome in terms {
            let (peer, boundary) = outcome?;
            let connection_ends = connection_ends.get_or_insert_with(|| {
                fabric
                    .connections
                    .iter()
                    .flat_map(|c| [c.src_path.as_str(), c.dst_path.as_str()])
                    .collect()
            });
            ensure!(
                !connection_ends.contains(boundary.as_str())
                    && boundary_ends.insert(boundary.clone()),
                "duplicate rack internal link endpoint occupancy"
            );
            occupied.insert(peer);
            boundary_ports.push(boundary);
        }
        logical_links.push(logical_rack_link(
            path,
            owner,
            bound,
            selected,
            &boundary_ports[0],
            &boundary_ports[1],
        )?);
    }
    fabric_model::stage_timing::mark("internal_rack_links");
    let device_forwarding = device_forwarding(components)?;
    if templates.is_empty() && device_forwarding.is_empty() && logical_links.is_empty() {
        return Ok(LoweredInternal {
            projection: fabric.nvlink_projection(),
            coverage_error: None,
            template_observation: Default::default(),
            link_work: Default::default(),
        });
    }
    let mut view = native::InternalTopologyView {
        device_forwarding,
        logical_links: logical_links.into(),
        required_nvlink_ports: BTreeSet::new(),
        instances: vec![],
        fabric_links: vec![],
        fabric: Default::default(),
        hierarchy: fabric.graph_hierarchy.clone(),
    };
    fabric_model::stage_timing::mark("internal_view_start");
    let retained = templates.retained_rows();
    let link_work = templates.link_work();
    let mut materialized = 0;
    let mut validated_topologies = std::collections::HashSet::new();
    #[cfg(test)]
    alias_visit_observation::begin(templates.owners(), external, &owners, all);
    let external_by_owner = external_aliases_by_owner(external);
    for (owner, topology, _built) in templates.complete() {
        {
            materialized += usize::from(_built);
        }
        // A device terminal binds to the fabric when it is a port or a cable ends on it.
        let candidates = external_by_owner
            .get(owner.as_str())
            .into_iter()
            .flatten()
            .copied()
            // A terminal that is its own end is the vertex already; nothing is bound to it.
            .filter(|(leaf, outer)| {
                leaf != outer
                    && (is_fabric_port(components, outer)
                        || terminal_ends.contains(*outer)
                        || root_device_ends.contains(*outer))
            });
        let bindings = external_bindings(&owner, candidates, &owners, &endpoint)?;
        let mut ordinals = BTreeSet::new();
        for component in &topology.components {
            if let Some(ordinal) = component.configured_cuda_ordinal {
                ensure!(
                    ordinals.insert(ordinal),
                    "duplicate configured GPU execution ordinal {ordinal} at {owner}: {}",
                    component.id
                );
            }
        }
        if !validated_topologies.contains(&topology) {
            topology.validate().map_err(anyhow::Error::msg)?;
            validated_topologies.insert(topology.clone());
        }
        view.instances.push(native::InternalTopologyInstance {
            fabric_terminals: fabric_terminals.remove(&owner).unwrap_or_default(),
            owner_path: owner.to_owned(),
            template: components[&owner].specification.id.clone(),
            topology,
            bindings,
        });
    }
    fabric_model::stage_timing::mark("internal_owner_instances");
    drop(external_by_owner);
    {
        // One row per connection, in connection order: the rows are independent of each other.
        use rayon::prelude::*;
        view.fabric_links.par_extend(
            fabric
                .connections
                .par_iter()
                .map(crate::verilog_cable_rows::fabric_link_of),
        );
    }
    // The coverage obligations are part of this one check, so the topology is prepared once
    // for the view, its obligations and the NVLink projection (RT-ARCH-760). An unmet
    // obligation is only reported where it always was, after the connectivity checks that
    // precede it; a failure of the view itself is reported here.
    let coverage_error = match required_nvlink_ports(components, &view) {
        Ok(required) => {
            view.required_nvlink_ports = required;
            None
        }
        Err(error) => Some(error),
    };
    fabric_model::stage_timing::mark("internal_fabric_links_obligations");
    // A binding to a terminal of the subtree's own root device that a connection ends on names a
    // fabric terminal of the owner outside the subtree: the view of the subtree does not know
    // it, so the bindings wait out the validation (RT-ARCH-959).
    let mut withheld = Vec::new();
    if !root_device_ends.is_empty() {
        let spelled: BTreeSet<String> = root_device_ends
            .iter()
            .map(|(path, terminal)| {
                format!(
                    "{path}/{}",
                    fabric_model::identifier_escape::escape(terminal)
                )
            })
            .collect();
        for (at, instance) in view.instances.iter_mut().enumerate() {
            let mut kept = Vec::new();
            for (index, binding) in std::mem::take(&mut instance.bindings)
                .into_iter()
                .enumerate()
            {
                if spelled.contains(&binding.fabric_port_path) {
                    withheld.push((at, index, binding));
                } else {
                    kept.push(binding);
                }
            }
            instance.bindings = kept;
        }
    }
    fabric.internal_topology = Some(view);
    let checked = fabric
        .project_subtree_topology()
        .map_err(anyhow::Error::msg)?;
    let projection = checked.projection;
    fabric_model::stage_timing::mark("internal_validate_fabric_projection");
    if !withheld.is_empty() {
        let view = fabric.internal_topology.as_mut().expect("set above");
        for (at, index, binding) in withheld {
            view.instances[at].bindings.insert(index, binding);
        }
    }
    Ok(LoweredInternal {
        projection,
        coverage_error,
        template_observation: (
            materialized,
            retained.0,
            retained.1,
            validated_topologies.len(),
        ),
        link_work,
    })
}

/// What the internal topology lowering leaves for the passes after it.
pub(crate) struct LoweredInternal {
    /// Materialized templates, retained component and link drafts, and validated templates.
    pub(crate) template_observation: (usize, usize, usize, usize),
    pub(crate) link_work: (usize, usize),
    /// The NVLink ownership projection of the fabric as the internal topology left it, or the
    /// reason it does not resolve. It depends on the typed ports and the topology view only, so
    /// the later passes that add hierarchy nodes or placement share it instead of preparing the
    /// topology again.
    pub(crate) projection:
        Result<std::rc::Rc<fabric_model::nvlink_projection::NvlinkProjection>, String>,
    /// Failure to derive the required boundary port identities. Successful coverage is held
    /// in the view for every owner of this topology.
    pub(crate) coverage_error: Option<anyhow::Error>,
}

/// The native row of an authored rack link with its two checked boundary ends.
pub(crate) fn logical_rack_link(
    path: &str,
    owner: &str,
    bound: &BoundSpecification,
    selected: &fabric_verilog::specification::BoundMode,
    from: &str,
    to: &str,
) -> Result<native::LogicalInternalLink> {
    Ok(native::LogicalInternalLink {
        id: path.to_owned(),
        owner_path: owner.to_owned(),
        from_port: from.to_owned(),
        to_port: to.to_owned(),
        mode: native::InterfaceMode {
            protocol: "nvlink".into(),
            generation: selected.generation,
            lanes: selected.lanes,
            rate_bps: selected.rate_bps,
            ..Default::default()
        },
        physical_realization: native::InternalPhysicalRealization::Unknown,
        physical_intent: rack_link_physical_intent(bound)?,
    })
}

/// Project only an explicitly authored configured cable length. This supplies no
/// physical graph attributes, connector realization or replaceable cable ID.
fn rack_link_physical_intent(
    bound: &BoundSpecification,
) -> Result<Option<native::LogicalLinkPhysicalIntent>> {
    use fabric_verilog::specification::Scalar;
    let declared = bound.specification.facts.length.as_ref();
    let captured = bound.facts.get("length");
    match (declared, captured) {
        (None, None) => Ok(None),
        (Some(declared), Some(captured)) => {
            // Rack-internal link intent stays in whole millimeters; a length
            // unit is accepted when it names whole millimeters exactly.
            ensure!(
                declared.unit.length_unit().is_some() && captured.unit == declared.unit,
                "rack logical link cable intent requires a length unit"
            );
            match &declared.value {
                Scalar::Literal { literal } => ensure!(
                    captured.value == Some(*literal),
                    "rack logical link length binding differs from declared literal"
                ),
                Scalar::Unknown { .. } => ensure!(
                    captured.value.is_none(),
                    "unknown rack logical link length cannot become known"
                ),
                Scalar::Parameter { .. } => {} // Exact producer-bound quantity; not a checked HDL refinement.
            }
            captured
                .exact_length()
                .map_err(anyhow::Error::msg)?
                .map(|length| {
                    let length = length
                        .whole(fabric_model::LengthUnit::Millimeters)
                        .filter(|mm| *mm > 0)
                        .with_context(|| {
                            format!(
                                "rack logical link cable length intent {length} must be positive whole millimeters"
                            )
                        })?;
                    Ok(native::LogicalLinkPhysicalIntent {
                        cable_length_mm: length,
                    })
                })
                .transpose()
        }
        _ => anyhow::bail!("rack logical link cable length declaration/binding mismatch"),
    }
}

/// Capture explicit switch-level logical forwarding without synthesizing child chips.
/// Whether a part's specification gives its switch logical forwarding at device granularity.
pub(crate) fn forwards(bound: &BoundSpecification) -> bool {
    bound.specification.kind == ComponentKind::Switch && bound.specification.forwarding.is_some()
}

/// The checks of one forwarding specification against its binding (pure in the specification,
/// so the flat track runs them once per specification and the term track once per class).
pub(crate) fn check_forwarding(bound: &BoundSpecification) -> Result<()> {
    bound.specification.validate().map_err(anyhow::Error::msg)?;
    for declared in &bound.specification.modes {
        let mode = bound
            .modes
            .get(&declared.id)
            .context("device forwarding mode binding missing")?;
        ensure!(
            mode.protocol == declared.protocol && mode.generation == declared.generation,
            "device forwarding mode identity differs from source specification"
        );
        for (scalar, value) in [
            (&declared.rate_bps, mode.rate_bps),
            (&declared.lanes, mode.lanes),
        ] {
            use fabric_verilog::specification::Scalar;
            let matches = match scalar {
                Some(Scalar::Literal { literal }) => value == Some(*literal),
                Some(Scalar::Parameter { .. }) => value.is_some(),
                Some(Scalar::Unknown { .. }) | None => value.is_none(),
            };
            ensure!(
                matches,
                "device forwarding quantity differs from declared source mode"
            );
        }
    }
    Ok(())
}

/// The supported modes of each terminal of a forwarding device, by terminal id.
pub(crate) fn forwarding_port_modes(
    bound: &BoundSpecification,
) -> BTreeMap<String, Vec<native::InterfaceMode>> {
    bound
        .specification
        .terminals
        .iter()
        .map(|term| {
            let modes = term
                .modes
                .iter()
                .map(|id| {
                    let mode = &bound.modes[id];
                    native::InterfaceMode {
                        protocol: "nvlink".into(),
                        generation: mode.generation,
                        lanes: mode.lanes,
                        rate_bps: mode.rate_bps,
                        ..Default::default()
                    }
                })
                .collect();
            (term.id.clone(), modes)
        })
        .collect()
}

fn device_forwarding(
    components: &dyn ComponentLookup,
) -> Result<Vec<native::DeviceLogicalForwarding>> {
    // The specification and mode checks read the bound specification only, so they run once per
    // specification (RT-ARCH-814 slice 1c.1); the port names below carry the owner path.
    let mut checked = crate::spec_memo::SpecMemo::<()>::default();
    components
        .iter()
        .filter(|(_, bound)| forwards(bound))
        .map(|(path, bound)| {
            checked.once(bound, || check_forwarding(bound))?;
            let port_modes = forwarding_port_modes(bound)
                .into_iter()
                .map(|(id, modes)| (format!("{path}/{}", escape(&id)), modes))
                .collect();
            Ok(native::DeviceLogicalForwarding {
                owner_path: path.to_owned(),
                forwarding: native::PortForwarding::AllPorts,
                port_modes,
            })
        })
        .collect()
}

/// Recompute exported NVLink coverage obligations from bound specifications.
///
/// A boundary port is required when any interface on its exact export chain
/// (device terminal through fixed child exports to the leaf chip terminal) is
/// declared `required`. This mirrors the source compiler's OR over aliased
/// attachments. Pooled bindings select terminals at compile time and cannot be
/// recomputed from persisted facts, so a pooled NVLink terminal fails closed.
pub(crate) fn required_nvlink_ports(
    components: &dyn ComponentLookup,
    view: &native::InternalTopologyView,
) -> Result<BTreeSet<String>> {
    use std::collections::{HashMap, HashSet};

    // Escaped terminal names are local to a bound specification. The owner
    // path and each export hop remain specific to the placed device.
    let mut boundary_terminals: HashMap<*const BoundSpecification, HashMap<String, Vec<_>>> =
        HashMap::new();
    let mut required = BTreeSet::new();
    let mut check = |device: &str, port: &str| -> Result<()> {
        let bound = components.get(device).with_context(|| {
            format!("NVLink boundary owner {device} has no bound specification")
        })?;
        let index = boundary_terminals
            .entry(std::sync::Arc::as_ptr(bound))
            .or_insert_with(|| {
                let mut index = HashMap::<String, Vec<_>>::new();
                for terminal in &bound.specification.terminals {
                    index
                        .entry(escape(&terminal.id))
                        .or_default()
                        .push(terminal);
                }
                index
            });
        let mut matches = port
            .strip_prefix(device)
            .and_then(|suffix| suffix.strip_prefix('/'))
            .and_then(|local| index.get(local))
            .into_iter()
            .flatten();
        let terminal = matches
            .next()
            .with_context(|| format!("NVLink boundary port {port} has no exact device terminal"))?;
        ensure!(
            matches.next().is_none(),
            "NVLink boundary port {port} matches more than one device terminal"
        );
        let mut at = (device.to_string(), terminal.id.clone());
        let mut seen = BTreeSet::new();
        let mut is_required = false;
        loop {
            ensure!(seen.insert(at.clone()), "cyclic physical export at {port}");
            let specification = &components
                .get(&at.0)
                .with_context(|| format!("NVLink export chain lacks component {}", at.0))?
                .specification;
            for (name, interface) in &specification.interfaces {
                match &interface.binding {
                    TerminalBinding::Fixed { terminals } => {
                        if terminals.contains(&at.1) {
                            is_required |= interface.required;
                        }
                    }
                    TerminalBinding::Pool { allowed, .. } => ensure!(
                        !allowed.contains(&at.1),
                        "pooled interface {}/{name} cannot persist exact NVLink coverage obligations",
                        at.0
                    ),
                    TerminalBinding::Template { .. } => {
                        anyhow::bail!("an unexpanded terminal template reached the engine")
                    }
                }
            }
            let Some(export) = specification
                .terminals
                .iter()
                .find(|t| t.id == at.1)
                .with_context(|| format!("NVLink export chain lacks terminal {}/{}", at.0, at.1))?
                .export
                .as_ref()
            else {
                break;
            };
            ensure!(
                !export.instance.is_empty()
                    && export
                        .instance
                        .iter()
                        .all(|p| !p.is_empty() && !p.contains('/')),
                "invalid NVLink export selector at {}/{}",
                at.0,
                at.1
            );
            let child = format!("{}/{}", at.0, export.instance.join("/"));
            let child_spec = &components
                .get(&child)
                .with_context(|| format!("NVLink export references missing component {child}"))?
                .specification;
            let terminals = match &child_spec
                .interfaces
                .get(&export.interface)
                .with_context(|| format!("NVLink export references missing interface {child}"))?
                .binding
            {
                TerminalBinding::Fixed { terminals } => terminals,
                TerminalBinding::Template { .. } => {
                    anyhow::bail!("an unexpanded terminal template reached the engine")
                }
                TerminalBinding::Pool { .. } => anyhow::bail!(
                    "pooled NVLink export at {child} cannot persist exact coverage obligations"
                ),
            };
            let next = terminals
                .get(export.bit)
                .context("NVLink export bit is outside declared interface")?
                .clone();
            at = (child, next);
        }
        if is_required {
            required.insert(port.to_string());
        }
        Ok(())
    };

    // Forwarding candidates precede instance bindings, in the same order as
    // the topology view. This keeps the first error attached to its owner.
    for forwarding in &view.device_forwarding {
        for port in forwarding.port_modes.keys() {
            check(&forwarding.owner_path, port)?;
        }
    }

    // The interned template supplies the same terminal geometry to each of
    // its placements. Classify its NVLink endpoints once, then visit the
    // bindings of each instance in order.
    let mut templates: HashMap<*const native::TopologyTemplate, HashSet<(&str, &str)>> =
        HashMap::new();
    for instance in &view.instances {
        let topology = &*instance.topology;
        let ports = templates.entry(topology).or_insert_with(|| {
            topology
                .components
                .iter()
                .flat_map(|component| {
                    component
                        .port_modes
                        .iter()
                        .filter_map(move |(port, modes)| {
                            (!modes.is_empty()
                                && modes.iter().all(|mode| mode.protocol == "nvlink"))
                            .then_some((component.id.as_str(), port.as_str()))
                        })
                })
                .collect()
        });
        for binding in &instance.bindings {
            if binding
                .endpoint
                .port
                .as_deref()
                .is_some_and(|port| ports.contains(&(binding.endpoint.component.as_str(), port)))
            {
                check(&instance.owner_path, &binding.fabric_port_path)?;
            }
        }
    }
    Ok(required)
}

#[cfg(test)]
mod parent_lookup_tests {
    use super::*;
    use fabric_verilog::identity::PathSegment;
    use std::cell::Cell;

    #[test]
    fn typed_parent_lookup_matches_scan_with_depth_bounded_work() {
        let mut all = BTreeMap::new();
        for sibling in 0..64 {
            let mut path = HierarchyPath::default();
            for name in [
                format!("rack/{sibling}"),
                "literal[2]".into(),
                "%name".into(),
                "chip".into(),
            ] {
                path.0.push(PathSegment::Instance { name });
                all.insert(path.canonical(), path.clone());
            }
        }
        let generated = HierarchyPath(vec![
            PathSegment::Instance {
                name: "rack/0".into(),
            },
            PathSegment::Generate {
                name: "literal".into(),
                index: Some(2),
            },
        ]);
        all.insert(generated.canonical(), generated.clone());
        // Generate scopes need not have an instance record of their own.
        let missing_scope = HierarchyPath(vec![
            PathSegment::Instance {
                name: "rack/0".into(),
            },
            PathSegment::Generate {
                name: "unbound".into(),
                index: Some(-1),
            },
            PathSegment::Instance {
                name: "device".into(),
            },
        ]);
        all.insert(missing_scope.canonical(), missing_scope);
        for path in all.values() {
            for filter in 0..4 {
                let eligible = |name: &str| match filter {
                    0 => true,
                    1 => name.ends_with("%25name"),
                    2 => !name.contains("literal%5B2%5D"),
                    _ => false,
                };
                let expected = all
                    .iter()
                    .filter(|(name, candidate)| {
                        eligible(name)
                            && path.0.starts_with(&candidate.0)
                            && candidate.0.len() < path.0.len()
                    })
                    .max_by_key(|(_, candidate)| candidate.0.len())
                    .map(|(name, _)| name.as_str());
                let calls = Cell::new(0usize);
                let observed = parent(path.clone(), &all, |name| {
                    calls.set(calls.get() + 1);
                    eligible(name)
                });
                assert_eq!(observed, expected, "{} filter{filter}", path.canonical());
                assert!(
                    calls.get() <= path.0.len(),
                    "ancestor lookup inspected {} candidates at depth {}",
                    calls.get(),
                    path.0.len()
                );
            }
        }
        assert!(parent(HierarchyPath::default(), &all, |_| true).is_none());
    }

    #[test]
    fn typed_parent_lookup_rejects_canonical_key_with_different_typed_scope() {
        let scope = HierarchyPath(vec![PathSegment::Instance {
            name: "scope".into(),
        }]);
        let child = scope.joined(&[PathSegment::Instance {
            name: "child".into(),
        }]);
        let impostor = HierarchyPath(vec![PathSegment::Generate {
            name: "scope".into(),
            index: None,
        }]);
        assert_eq!(scope.canonical(), impostor.canonical());
        let all = BTreeMap::from([(impostor.canonical(), impostor)]);
        assert!(parent(child, &all, |_| true).is_none());
    }
}

#[cfg(test)]
mod alias_visit_observation {
    use super::*;
    use std::cell::RefCell;
    pub(super) type BindingRow = (String, Option<String>, String);
    #[derive(Default, Debug)]
    pub(super) struct Observation {
        pub owners: usize,
        pub aliases: usize,
        pub source_visits: usize,
        pub candidate_visits: usize,
        pub expected: BTreeMap<String, Vec<BindingRow>>,
    }
    thread_local! {
        static ACTIVE: RefCell<Option<Vec<Observation>>> = const { RefCell::new(None) };
    }
    pub(super) struct Scope;
    impl Scope {
        pub fn start() -> Self {
            ACTIVE.with(|active| {
                assert!(active.borrow().is_none());
                *active.borrow_mut() = Some(Vec::new());
            });
            Self
        }
        pub fn observations(&self) -> Vec<Observation> {
            ACTIVE.with(|active| std::mem::take(active.borrow_mut().as_mut().unwrap()))
        }
    }
    impl Drop for Scope {
        fn drop(&mut self) {
            ACTIVE.with(|active| *active.borrow_mut() = None);
        }
    }
    pub(super) fn begin<'a>(
        templates: impl Iterator<Item = &'a String>,
        external: &Aliases,
        owners: &BTreeMap<String, String>,
        all: &dyn HierarchyLookup,
    ) {
        ACTIVE.with(|active| {
            let mut active = active.borrow_mut();
            let Some(observations) = active.as_mut() else {
                return;
            };
            // Independent original scan oracle, only for the small native fixture.
            let expected: BTreeMap<String, Vec<BindingRow>> = templates
                .map(|owner| {
                    let rows = external
                        .iter()
                        .filter(|(leaf, outer)| {
                            outer.0 == *owner && owners.get(&leaf.0) == Some(owner)
                        })
                        .map(|(leaf, outer)| {
                            (
                                relative(&all.path(owner), &all.path(&leaf.0)).unwrap(),
                                Some(leaf.1.clone()),
                                format!("{}/{}", outer.0, escape(&outer.1)),
                            )
                        })
                        .collect();
                    (owner.clone(), rows)
                })
                .collect();
            observations.push(Observation {
                owners: expected.len(),
                aliases: external.len(),
                expected,
                ..Default::default()
            });
        });
    }
    pub(super) fn source() {
        ACTIVE.with(|active| {
            if let Some(observation) = active
                .borrow_mut()
                .as_mut()
                .and_then(|rows| rows.last_mut())
            {
                observation.source_visits += 1;
            }
        });
    }
    pub(super) fn candidate() {
        ACTIVE.with(|active| {
            if let Some(observation) = active
                .borrow_mut()
                .as_mut()
                .and_then(|rows| rows.last_mut())
            {
                observation.candidate_visits += 1;
            }
        });
    }
}

#[cfg(test)]
mod external_alias_tests {
    use super::*;

    #[test]
    fn actual_native_lowering_visits_external_aliases_linearly() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/designs/rack-to-chip/design.v");
        let archive = tempfile::tempdir().unwrap();
        crate::model_store::physical::build_archive(
            &path,
            archive.path(),
            Default::default(),
            false,
        )
        .unwrap();
        let (_, db) = crate::model_store::physical::open_archive(archive.path()).unwrap();
        let fabric = crate::model_store::physical::load_primary(&db)
            .unwrap()
            .fabric()
            .unwrap();
        let internal = fabric.internal_topology.as_ref().unwrap();
        assert_eq!(internal.instances.len(), 12);

        let mut external = Aliases::new();
        let mut owners = BTreeMap::new();
        let mut owner_names = Vec::new();
        for instance in &internal.instances {
            owner_names.push(instance.owner_path.clone());
            for binding in &instance.bindings {
                let leaf = format!("{}/{}", instance.owner_path, binding.endpoint.component);
                let leaf_port = binding.endpoint.port.clone().unwrap_or_default();
                let outer_port = binding
                    .fabric_port_path
                    .strip_prefix(&format!("{}/", instance.owner_path))
                    .unwrap()
                    .to_owned();
                external.insert(
                    (leaf.clone(), leaf_port),
                    (instance.owner_path.clone(), outer_port),
                );
                owners.insert(leaf, instance.owner_path.clone());
            }
        }
        assert!(!external.is_empty());

        let indexed = external_aliases_by_owner(&external);
        let mut actual = BTreeMap::new();
        for owner in &owner_names {
            let candidates = indexed.get(owner.as_str()).into_iter().flatten().copied();
            let bindings = external_bindings(owner, candidates, &owners, |leaf, owner| {
                Ok(native::TopologyEndpoint {
                    component: leaf
                        .0
                        .strip_prefix(&format!("{owner}/"))
                        .unwrap()
                        .to_owned(),
                    port: Some(leaf.1.clone()),
                })
            })
            .unwrap();
            actual.insert(
                owner.clone(),
                bindings
                    .into_iter()
                    .map(|b| (b.endpoint.component, b.endpoint.port, b.fabric_port_path))
                    .collect::<Vec<_>>(),
            );
        }
        let expected: BTreeMap<_, Vec<_>> = internal
            .instances
            .iter()
            .map(|instance| {
                (
                    instance.owner_path.clone(),
                    instance
                        .bindings
                        .iter()
                        .map(|binding| {
                            (
                                binding.endpoint.component.clone(),
                                binding.endpoint.port.clone(),
                                binding.fabric_port_path.clone(),
                            )
                        })
                        .collect(),
                )
            })
            .collect();
        assert!(actual.values().any(|rows| !rows.is_empty()));
        assert_eq!(actual, expected);

        let parse_path = |key: &str| {
            HierarchyPath(
                key.split('/')
                    .map(|s| {
                        if let Some((block, rest)) = s.split_once('[') {
                            if let Some(idx) =
                                rest.strip_suffix(']').and_then(|n| n.parse::<i64>().ok())
                            {
                                return fabric_verilog::identity::PathSegment::Generate {
                                    name: block.to_owned(),
                                    index: Some(idx),
                                };
                            }
                        }
                        fabric_verilog::identity::PathSegment::Instance { name: s.to_owned() }
                    })
                    .collect(),
            )
        };
        let mut lookup = BTreeMap::new();
        for owner in &owner_names {
            lookup.insert(owner.clone(), parse_path(owner));
        }
        for (leaf, _) in external.keys() {
            lookup.insert(leaf.clone(), parse_path(leaf));
        }
        let scope = alias_visit_observation::Scope::start();
        alias_visit_observation::begin(owner_names.iter(), &external, &owners, &lookup);
        let indexed = external_aliases_by_owner(&external);
        for owner in &owner_names {
            let candidates = indexed.get(owner.as_str()).into_iter().flatten().copied();
            external_bindings(owner, candidates, &owners, |leaf, owner| {
                Ok(native::TopologyEndpoint {
                    component: leaf
                        .0
                        .strip_prefix(&format!("{owner}/"))
                        .unwrap()
                        .to_owned(),
                    port: Some(leaf.1.clone()),
                })
            })
            .unwrap();
        }
        let observations = scope.observations();
        assert_eq!(observations.len(), 1);
        let observation = &observations[0];
        assert_eq!(observation.owners, 12);
        assert_eq!(observation.aliases, external.len());
        assert_eq!(actual, observation.expected);
        let visits = observation.source_visits + observation.candidate_visits;
        assert!(
            visits <= 2 * observation.aliases,
            "{} owners, {} aliases caused {} visits (source {}, candidates {})",
            observation.owners,
            observation.aliases,
            visits,
            observation.source_visits,
            observation.candidate_visits
        );
        assert_eq!(observation.source_visits, observation.aliases);
        assert!(observation.candidate_visits > 0);
    }

    fn cases() -> (Aliases, BTreeMap<String, String>) {
        let external = BTreeMap::from([
            (
                ("leaf/a".into(), "port".into()),
                ("owner".into(), "z".into()),
            ),
            (
                ("leaf/b".into(), "port".into()),
                ("owner".into(), "a".into()),
            ),
            (
                ("leaf/foreign".into(), "port".into()),
                ("owner".into(), "foreign".into()),
            ),
            (
                ("leaf/ignored".into(), "port".into()),
                ("not-a-topology".into(), "port".into()),
            ),
            (
                ("leaf/missing".into(), "port".into()),
                ("owner".into(), "missing".into()),
            ),
        ]);
        let owners = BTreeMap::from([
            ("leaf/a".into(), "owner".into()),
            ("leaf/b".into(), "owner".into()),
            ("leaf/foreign".into(), "other".into()),
            ("leaf/ignored".into(), "owner".into()),
        ]);
        (external, owners)
    }

    #[test]
    fn external_alias_projection_preserves_leaf_order_and_filtered_entries() {
        let (external, owners) = cases();
        let indexed = external_aliases_by_owner(&external);
        let mut converted = Vec::new();
        let bindings = external_bindings(
            "owner",
            indexed.get("owner").into_iter().flatten().copied(),
            &owners,
            |leaf, owner| {
                converted.push((leaf.0.clone(), owner.to_owned()));
                Ok(native::TopologyEndpoint {
                    component: leaf.0.clone(),
                    port: Some(leaf.1.clone()),
                })
            },
        )
        .unwrap();
        assert_eq!(
            converted,
            vec![
                ("leaf/a".into(), "owner".into()),
                ("leaf/b".into(), "owner".into())
            ]
        );
        let actual: Vec<_> = bindings
            .iter()
            .map(|b| (b.endpoint.component.as_str(), b.fabric_port_path.as_str()))
            .collect();
        assert_eq!(actual, vec![("leaf/a", "owner/z"), ("leaf/b", "owner/a")]);
        let empty = external_bindings(
            "empty-owner",
            indexed.get("empty-owner").into_iter().flatten().copied(),
            &owners,
            |_, _| panic!("empty owner converted an alias"),
        )
        .unwrap();
        assert!(empty.is_empty());
    }

    #[test]
    fn external_alias_projection_preserves_first_conversion_error() {
        let (external, owners) = cases();
        let indexed = external_aliases_by_owner(&external);
        let mut converted = Vec::new();
        let error = external_bindings(
            "owner",
            indexed.get("owner").into_iter().flatten().copied(),
            &owners,
            |leaf, _| {
                converted.push(leaf.0.clone());
                anyhow::bail!("conversion failed for {}", leaf.0)
            },
        )
        .unwrap_err();
        assert_eq!(error.to_string(), "conversion failed for leaf/a");
        assert_eq!(converted, vec!["leaf/a"]);
    }
}
