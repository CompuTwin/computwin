//! Exact NVLink chip ownership derived from native exported-terminal bindings.
//!
//! In a model with internal topology, NVLink envelopes are the compute owners
//! with NVLink ports and the switches whose typed auxiliary kind is NvSwitch,
//! whatever their tier name. The reserved `nvlink` tier is rejected on any
//! switch without that kind, and on one with it marks an envelope even in a
//! model without internal topology, which then fails for missing bindings.
use crate::{
    internal_topology::{ComponentKind, PortForwarding, TopologyComponent},
    schema::NodeKind,
    FabricDef, PortDef,
};
use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

#[derive(Debug, Clone)]
pub struct NvlinkPortOwner {
    pub path: String,
    pub envelope: String,
    pub component: Option<String>,
    pub kind: NodeKind,
}

impl NvlinkPortOwner {
    /// Resolve an exported NVLink terminal against its checked component and port modes.
    pub fn from_binding(
        envelope: &str,
        component: &TopologyComponent,
        terminal: Option<&str>,
    ) -> Result<Self, &'static str> {
        Ok(Self {
            path: crate::internal_graph::component_path(envelope, &component.id),
            envelope: envelope.to_owned(),
            component: Some(component.id.clone()),
            kind: bound_nvlink_chip_kind(component, terminal)?,
        })
    }

    pub fn forwarding_path(&self, component: &TopologyComponent) -> Option<&str> {
        (component.forwarding == Some(PortForwarding::AllPorts)).then_some(self.path.as_str())
    }
}

/// The chip kind of an exported terminal with explicit, exclusively NVLink modes.
pub fn bound_nvlink_chip_kind(
    component: &TopologyComponent,
    terminal: Option<&str>,
) -> Result<NodeKind, &'static str> {
    let modes = terminal
        .and_then(|terminal| component.port_modes.get(terminal))
        .ok_or("NVLink binding lacks explicit terminal modes")?;
    if modes.is_empty() || modes.iter().any(|mode| mode.protocol != "nvlink") {
        return Err("NVLink binding requires exclusively NVLink terminal modes");
    }
    match component.kind {
        ComponentKind::GpuPackage => Ok(NodeKind::Gpu),
        ComponentKind::NetworkAsic => Ok(NodeKind::NvSwitch),
        _ => Err("NVLink binding requires explicit GPU or network ASIC ownership"),
    }
}

/// Derived validation/graph projection; this is not a second persisted fact table.
#[derive(Debug, Default)]
pub struct NvlinkProjection {
    pub ports: BTreeMap<String, NvlinkPortOwner>,
    pub forwarding: BTreeMap<String, Vec<PortDef>>,
    pub envelopes: BTreeSet<String>,
    /// Composite switches (RT-ARCH-1003): switches whose forwarding chips own their ports. They
    /// have no crossbar of their own; the chips and the links between them forward.
    pub composites: BTreeSet<String>,
}

/// Lazily check and share one NVLink projection during an immutable operation.
/// A fresh operation creates a fresh context; other model checks remain required.
///
/// Mutation cannot occur while the context is still used:
/// ```compile_fail,E0506
/// use fabric_model::nvlink_projection::NvlinkProjectionContext;
/// let mut fabric = fabric_model::FabricDef::new("example");
/// let context = NvlinkProjectionContext::new(&fabric);
/// fabric.internal_topology = None;
/// context.nvlink_projection().unwrap();
/// ```
/// The context cannot project a different fabric:
/// ```compile_fail,E0061
/// use fabric_model::nvlink_projection::NvlinkProjectionContext;
/// let fabric = fabric_model::FabricDef::new("example");
/// let other = fabric_model::FabricDef::new("other");
/// let context = NvlinkProjectionContext::new(&fabric);
/// context.nvlink_projection(&other).unwrap();
/// ```
#[derive(Debug)]
pub struct NvlinkProjectionContext<'a> {
    fabric: &'a FabricDef,
    shared: Rc<SharedChecks>,
    topology: OnceCell<ValidatedTopology<'a>>,
}

/// Successful results for one immutable fabric, shared by every context and every
/// `FabricDef::nvlink_projection` call made while a [`TopologyScope`] holds that fabric.
#[derive(Debug, Default)]
struct SharedChecks {
    validated: Cell<bool>,
    projection: OnceCell<Rc<NvlinkProjection>>,
}

struct ScopeEntry {
    fabric: *const FabricDef,
    shared: Rc<SharedChecks>,
}

thread_local! {
    static SCOPES: RefCell<Vec<ScopeEntry>> = const { RefCell::new(Vec::new()) };
}

fn scoped(fabric: &FabricDef) -> Option<Rc<SharedChecks>> {
    SCOPES.with(|scopes| {
        scopes
            .borrow()
            .iter()
            .rev()
            .find(|entry| std::ptr::eq(entry.fabric, fabric))
            .map(|entry| Rc::clone(&entry.shared))
    })
}

/// While this guard lives, the one immutable fabric it borrows has its internal topology
/// prepared at most once on this thread: every `NvlinkProjectionContext::new`, every
/// `FabricDef::nvlink_projection` and every `InternalTopologyView::validate_fabric` on that
/// fabric reuses the first success. The borrow forbids mutation while the guard lives, so a
/// shared result cannot go stale; a mutated fabric needs a new guard after the mutation.
/// A failed check is never kept, and a different fabric (a clone, another address) never
/// shares.
///
/// ```compile_fail,E0506
/// let mut fabric = fabric_model::FabricDef::new("example");
/// let scope = fabric.topology_scope();
/// fabric.internal_topology = None;
/// drop(scope);
/// ```
pub struct TopologyScope<'a> {
    _fabric: &'a FabricDef,
}

impl Drop for TopologyScope<'_> {
    fn drop(&mut self) {
        SCOPES.with(|scopes| {
            scopes.borrow_mut().pop();
        });
    }
}

impl<'a> NvlinkProjectionContext<'a> {
    pub fn new(fabric: &'a FabricDef) -> Self {
        Self {
            fabric,
            shared: scoped(fabric).unwrap_or_default(),
            topology: OnceCell::new(),
        }
    }

    pub fn fabric(&self) -> &'a FabricDef {
        self.fabric
    }

    /// Reuse only successful topology validation of this immutable fabric.
    /// Failed validation is retried; other model invariants remain unchecked.
    pub fn checked_topology(&self) -> Result<&ValidatedTopology<'a>, String> {
        if let Some(topology) = self.topology.get() {
            return Ok(topology);
        }
        let topology = self.fabric.validate_internal_topology()?;
        self.shared.validated.set(true);
        Ok(self.topology.get_or_init(|| topology))
    }

    /// Whether this fabric's topology is valid, without needing the prepared form. Free when
    /// a scope or this context has already seen it succeed.
    pub fn ensure_valid_topology(&self) -> Result<(), String> {
        if self.shared.validated.get() {
            return Ok(());
        }
        self.checked_topology().map(|_| ())
    }

    /// Keep ordinary projection's boundary/topology check order on first use.
    /// Only a complete successful projection is retained.
    pub fn nvlink_projection(&self) -> Result<&NvlinkProjection, String> {
        self.shared_projection().map(|projection| &**projection)
    }

    fn shared_projection(&self) -> Result<&Rc<NvlinkProjection>, String> {
        if let Some(projection) = self.shared.projection.get() {
            return Ok(projection);
        }
        let projection = self.fabric.nvlink_projection_with_validation(|| {
            self.checked_topology()
                .map(|checked| std::borrow::Cow::Borrowed(&checked.prepared))
        })?;
        self.shared.validated.set(true);
        Ok(self.shared.projection.get_or_init(|| Rc::new(projection)))
    }
}

/// Successful topology validation tied to one immutable fabric borrow.
/// It does not certify other model invariants or cache a projection.
///
/// Mutation cannot occur while the context is still used:
/// ```compile_fail,E0506
/// let mut fabric = fabric_model::FabricDef::new("example");
/// let checked = fabric.validate_internal_topology().unwrap();
/// fabric.internal_topology = None;
/// checked.nvlink_projection().unwrap();
/// ```
/// The context cannot project a different fabric:
/// ```compile_fail,E0061
/// let fabric = fabric_model::FabricDef::new("example");
/// let other = fabric_model::FabricDef::new("other");
/// let checked = fabric.validate_internal_topology().unwrap();
/// checked.nvlink_projection(&other).unwrap();
/// ```
#[derive(Debug)]
pub struct ValidatedTopology<'a> {
    fabric: &'a FabricDef,
    prepared: crate::internal_topology::PreparedTopologies<'a>,
}

/// A module may leave required boundary ports for its enclosing module to connect.
pub struct SubtreeTopology {
    pub projection: Result<Rc<NvlinkProjection>, String>,
    pub coverage_error: Option<String>,
}

impl ValidatedTopology<'_> {
    /// Resolve ownership for the exact fabric validated by the constructor.
    pub fn nvlink_projection(&self) -> Result<NvlinkProjection, String> {
        self.fabric
            .nvlink_projection_with_validation(|| Ok(std::borrow::Cow::Borrowed(&self.prepared)))
    }
}

impl FabricDef {
    /// Check the assembled module once, retaining its first outstanding coverage obligation.
    /// All structural checks still run, including those following terminal coverage.
    pub fn project_subtree_topology(&self) -> Result<SubtreeTopology, String> {
        let mut coverage_error = None;
        let prepared = match &self.internal_topology {
            Some(view) => view.prepare_fabric_coverage(self, &BTreeMap::new(), |coverage| {
                coverage_error = coverage.err();
                Ok(())
            })?,
            None => Default::default(),
        };
        let projection = self
            .nvlink_projection_with_validation(|| Ok(std::borrow::Cow::Borrowed(&prepared)))
            .map(Rc::new);
        Ok(SubtreeTopology {
            projection,
            coverage_error,
        })
    }

    /// Validate internal topology before other checks within one immutable operation.
    pub fn validate_internal_topology(&self) -> Result<ValidatedTopology<'_>, String> {
        let prepared = match &self.internal_topology {
            Some(view) => view.prepare_fabric(self)?,
            None => Default::default(),
        };
        Ok(ValidatedTopology {
            fabric: self,
            prepared,
        })
    }

    /// Hold this fabric immutably and prepare its internal topology at most once until the
    /// guard drops. See [`TopologyScope`].
    pub fn topology_scope(&self) -> TopologyScope<'_> {
        let shared = scoped(self).unwrap_or_default();
        SCOPES.with(|scopes| {
            scopes.borrow_mut().push(ScopeEntry {
                fabric: self,
                shared,
            })
        });
        TopologyScope { _fabric: self }
    }

    /// Resolve each typed NVLink export to its exact chip and forwarding capability. Inside a
    /// [`TopologyScope`] of this fabric the result is computed once and shared.
    pub fn nvlink_projection(&self) -> Result<Rc<NvlinkProjection>, String> {
        if scoped(self).is_some() {
            return NvlinkProjectionContext::new(self)
                .shared_projection()
                .map(Rc::clone);
        }
        self.nvlink_projection_with_validation(|| {
            self.validate_internal_topology()
                .map(|validated| std::borrow::Cow::Owned(validated.prepared))
        })
        .map(Rc::new)
    }

    /// [`Self::nvlink_projection`] outside any [`TopologyScope`], as a value that may leave the
    /// thread it was computed on (the shared form is an `Rc`): the same projection and the same
    /// refusals, for a caller that computes it beside other work.
    pub fn nvlink_projection_detached(&self) -> Result<NvlinkProjection, String> {
        self.nvlink_projection_with_ancestor_terminals(&BTreeMap::new())
    }

    /// Resolve forwarding in one placement with the enclosing terminal declarations
    /// its boundary bindings reference.
    pub fn nvlink_projection_with_ancestor_terminals(
        &self,
        ancestor_terminals: &BTreeMap<String, String>,
    ) -> Result<NvlinkProjection, String> {
        self.nvlink_projection_with_validation(|| {
            let prepared = match &self.internal_topology {
                Some(view) => {
                    view.prepare_fabric_with_ancestor_terminals(self, ancestor_terminals)?
                }
                None => Default::default(),
            };
            Ok(std::borrow::Cow::Owned(prepared))
        })
    }

    // Keep validation at its original position, after boundary identity checks.
    // Only the private-field, same-fabric context may supply a completed check.
    fn nvlink_projection_with_validation<'a>(
        &'a self,
        validate: impl FnOnce() -> Result<
            std::borrow::Cow<'a, crate::internal_topology::PreparedTopologies<'a>>,
            String,
        >,
    ) -> Result<NvlinkProjection, String> {
        let mut result = NvlinkProjection {
            composites: self.composite_switches(),
            ..NvlinkProjection::default()
        };
        let mut expected = BTreeMap::new();
        if self.internal_topology.is_some() {
            for compute in self
                .computes
                .iter()
                .chain(self.groups.iter().flat_map(|g| &g.computes))
            {
                for port in &compute.nvlink_ports {
                    if expected
                        .insert(port.path.as_str(), (compute.path.as_str(), port))
                        .is_some()
                    {
                        return Err("duplicate NVLink boundary identity".into());
                    }
                    result.envelopes.insert(compute.path.clone());
                }
            }
        }
        for switch in self
            .switches
            .iter()
            .chain(self.groups.iter().flat_map(|g| &g.switches))
        {
            // The typed auxiliary kind gates the NVLink envelope. The
            // reserved `nvlink` token without that kind is rejected.
            let nvswitch =
                self.auxiliary_switch_kinds.get(&switch.path) == Some(&NodeKind::NvSwitch);
            if switch.tier == "nvlink" && !nvswitch {
                return Err(format!(
                    "switch {} carries the reserved nvlink tier without an auxiliary NvSwitch kind",
                    switch.path
                ));
            }
            // An NvSwitch is an envelope in a model with internal topology,
            // like compute NVLink ports. Without it, the reserved tier string
            // still decides (and the envelope then fails for missing
            // bindings): no typed fact separates such a tray from the frozen
            // goldens' `nvswitch`-tier NvSwitches, which lower as switches
            // with a crossbar (RT-ARCH-763).
            if nvswitch && (self.internal_topology.is_some() || switch.tier == "nvlink") {
                result.envelopes.insert(switch.path.clone());
                for port in &switch.ports {
                    if expected
                        .insert(port.path.as_str(), (switch.path.as_str(), port))
                        .is_some()
                    {
                        return Err("duplicate NVLink boundary identity".into());
                    }
                }
            }
        }
        if expected.is_empty() {
            validate()?;
            return Ok(result);
        }
        let view = self
            .internal_topology
            .as_ref()
            .ok_or("NVLink ownership requires internal topology bindings")?;
        let prepared = validate()?;
        for forwarding in &view.device_forwarding {
            for path in forwarding.port_modes.keys() {
                let (envelope, port) = expected
                    .get(path.as_str())
                    .ok_or("device forwarding port lacks NVLink switch role")?;
                if *envelope != forwarding.owner_path {
                    return Err("device forwarding crosses enclosure ownership".into());
                }
                if result
                    .ports
                    .insert(
                        path.clone(),
                        NvlinkPortOwner {
                            path: forwarding.owner_path.clone(),
                            envelope: forwarding.owner_path.clone(),
                            component: None,
                            kind: NodeKind::NvSwitch,
                        },
                    )
                    .is_some()
                {
                    return Err("ambiguous NVLink device forwarding ownership".into());
                }
                result
                    .forwarding
                    .entry(forwarding.owner_path.clone())
                    .or_default()
                    .push((*port).clone());
            }
        }
        for instance in &view.instances {
            // validate_fabric (above) proved component ids unique per instance.
            let components = prepared
                .get(instance.owner_path.as_str())
                .expect("validated topology prepared every instance");
            for binding in &instance.bindings {
                let Some((envelope, port)) = expected.get(binding.fabric_port_path.as_str()) else {
                    continue;
                };
                if *envelope != instance.owner_path {
                    return Err("NVLink binding crosses enclosure ownership".into());
                }
                let component = *components
                    .get(binding.endpoint.component.as_str())
                    .ok_or("NVLink binding references missing component")?;
                let chip = NvlinkPortOwner::from_binding(
                    &instance.owner_path,
                    component,
                    binding.endpoint.port.as_deref(),
                )?;
                let forwarding = chip.forwarding_path(component).map(str::to_owned);
                if result.ports.insert(port.path.clone(), chip).is_some() {
                    return Err("ambiguous NVLink port ownership".into());
                }
                if let Some(owner) = forwarding {
                    result
                        .forwarding
                        .entry(owner)
                        .or_default()
                        .push((*port).clone());
                }
            }
        }
        if result.ports.len() != expected.len() {
            return Err("NVLink boundary has missing chip ownership bindings".into());
        }
        Ok(result)
    }
}

/// Validate the fabric's own topology view. Inside a [`TopologyScope`] of that fabric this
/// prepares the topology once and, from the same preparation, the NVLink projection when it
/// resolves, so a later projection needs no second preparation; a repeat is free. A view that
/// is not the fabric's own is always prepared and checked on its own.
pub(crate) fn validate_view_once(
    fabric: &FabricDef,
    view: &crate::internal_topology::InternalTopologyView,
) -> Result<(), String> {
    let shared = scoped(fabric).filter(|_| {
        fabric
            .internal_topology
            .as_ref()
            .is_some_and(|own| std::ptr::eq(own, view))
    });
    let Some(shared) = shared else {
        return view.prepare_fabric(fabric).map(|_| ());
    };
    if shared.validated.get() {
        return Ok(());
    }
    let prepared = view.prepare_fabric(fabric)?;
    shared.validated.set(true);
    if let Ok(projection) =
        fabric.nvlink_projection_with_validation(|| Ok(std::borrow::Cow::Borrowed(&prepared)))
    {
        let _ = shared.projection.set(Rc::new(projection));
    }
    Ok(())
}
