//! Services on the term track (RT-ARCH-814 step 4b.5d-1): the service resources of a part type,
//! the PCIe check, the owner check of device relations, and the fabric services of a design.
//!
//! The words are the flat ones: both tracks call the same functions of `verilog_services`
//! (`resolve_resources`, `check_pcie`, `relation_owner`, `fabric_transit`, `annotated_cable`,
//! `fabric_part`). Device relations (the extra links of an owner's topology) are resolved with the
//! owner's universe in `internal.rs`, which already lowers the nets below an owner.
//!
//! Fabric services have absolute paths and live in the datacenter, so they are a function of the
//! design: [`fabric_services`] reads only the placements that carry services (the subtrees
//! [`HasServices`] says hold a resource, a transit or an annotated cable) and the connections of
//! the routes. A design with none of them costs one fact per term and no walk.
use super::internal::chain_segments;
use super::internal::LocalPin;
use super::parts::{bound_of, Bound};
use super::wiring::{net_ends, render_chain, terms_along, Locator, Pinned, Structure, WireSource};
use super::{BuildCx, Fact, LocalCell};
use crate::verilog::BoundComponents;
use crate::verilog_services::{self, RelationBinding, ServiceBindings};
use anyhow::{bail, ensure, Context, Result};
use fabric_model::{
    internal_topology as native,
    normalized::{relativize, RowKey, Table, TermKey},
    ConnectionDef,
};
use fabric_verilog::{
    identity::HierarchyPath,
    specification::{ComponentKind, ServiceScope},
};
use serde_json::Value;
use std::collections::BTreeMap;

/// `ServiceResources`: the resolved service resources a part type declares, in specification order,
/// with the flat checks (positive or unknown capacity, the captured binding). A function of the
/// term: a module and its typed parameters. Empty for a part that declares none; its owner is a
/// device or the datacenter, by the part's kind.
pub struct ServiceResources;

impl Fact for ServiceResources {
    type Key = TermKey;
    type Value = Vec<native::ServiceResource>;
    const NAME: &'static str = "ServiceResources";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<Self::Value> {
        let own = cx.get::<Bound>(term)?;
        let Some(bound) = bound_of(&own).filter(|b| verilog_services::authors(b)) else {
            return Ok(Vec::new());
        };
        bound.specification.validate()?;
        let module = &cx.design().modules[cx.ids().name(term)];
        verilog_services::resolve_resources(bound, &module.typed_parameters)
    }
}

/// The service bindings the flat lowering reads of the parts one internal class holds (RT-ARCH-1046):
/// typed paths, parameters and relation ends relative to the class's term, no placement listed.
/// `None` when no part of the class authors a service. Stored per term by the term graph.
pub fn class_bindings(
    cx: &BuildCx<'_>,
    class: super::internal::InternalClass,
) -> Result<Option<ServiceBindings>> {
    super::internal::service_bindings_for_owners(cx, class)
}

/// The resources a topology owner declares: those of a computer or a switch, nothing else.
pub fn owner_resources(cx: &BuildCx<'_>, term: TermKey) -> Result<Vec<native::ServiceResource>> {
    let own = cx.get::<Bound>(term)?;
    match bound_of(&own) {
        Some(b) if b.specification.kind.is_device() => {
            Ok(cx.get::<ServiceResources>(term)?.as_ref().clone())
        }
        _ => Ok(Vec::new()),
    }
}

/// `PcieCheck`: the PCIe facts of a part type agree with its PCIe terminal modes.
pub struct PcieCheck;

impl Fact for PcieCheck {
    type Key = TermKey;
    type Value = ();
    const NAME: &'static str = "PcieCheck";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<()> {
        let own = cx.get::<Bound>(term)?;
        match bound_of(&own) {
            Some(bound) => verilog_services::check_pcie(bound),
            None => Ok(()),
        }
    }
}

/// `ServiceOwners`: a device relation held directly by this term has an owner: the term is a
/// device, or no placement of it sits outside every device.
pub struct ServiceOwners;

impl Fact for ServiceOwners {
    type Key = TermKey;
    type Value = ();
    const NAME: &'static str = "ServiceOwners";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<()> {
        let ids = cx.ids();
        let own = cx.get::<Bound>(term)?;
        if bound_of(&own).is_some_and(|b| b.specification.kind.is_device()) {
            return Ok(());
        }
        for index in 0..ids.block(term).cells.len() {
            let cell = LocalCell(index as u32);
            let child = cx.get::<Bound>(ids.child(term, cell))?;
            let Some(link) = bound_of(&child).and_then(|b| b.specification.service_link.as_ref())
            else {
                continue;
            };
            if link.scope != ServiceScope::Device {
                continue;
            }
            let outside = cx.get::<super::reach::BelowDevice>(super::constraints::Whole)?;
            if outside[term.0 as usize].1 {
                let at = cx
                    .get::<super::constraints::FirstPlacement>(term)
                    .map(|chain| super::constraints::render_chain(ids, &chain))
                    .unwrap_or_default();
                let local = ids.paths(term).render(cell);
                let path = if at.is_empty() {
                    local
                } else {
                    format!("{at}/{local}")
                };
                bail!("service {path} has no explicit typed resource owner");
            }
        }
        Ok(())
    }
}

/// `HasServices`: whether the term, or a cell below it, is a datacenter that declares service
/// resources, a datacenter-scope service relation, or a cable annotated with fabric resources.
pub struct HasServices;

impl Fact for HasServices {
    type Key = TermKey;
    type Value = bool;
    const NAME: &'static str = "HasServices";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<bool> {
        let own = cx.get::<Bound>(term)?;
        if let Some(bound) = bound_of(&own) {
            let spec = &bound.specification;
            if (spec.kind == ComponentKind::Datacenter && !spec.service_resources.is_empty())
                || spec
                    .service_link
                    .as_ref()
                    .is_some_and(|l| l.scope == ServiceScope::FabricTransit)
                || !spec.fabric_service_resources.is_empty()
            {
                return Ok(true);
            }
        }
        let ids = cx.ids();
        for index in 0..ids.block(term).cells.len() {
            if *cx.get::<HasServices>(ids.child(term, LocalCell(index as u32)))? {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// The fabric services of a design: the flat `internal_topology.fabric`, and the resources each
/// annotated cable's route carries by the canonical identity of the connection.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FabricRows {
    pub services: native::FabricServices,
    pub cables: BTreeMap<String, Vec<String>>,
}

/// The placements that carry services, as the world the flat fabric projection reads.
struct World<'a, 'b> {
    cx: &'a BuildCx<'b>,
    components: BoundComponents,
    paths: BTreeMap<String, HierarchyPath>,
    relations: BTreeMap<String, RelationBinding>,
    datacenters: Vec<(String, Vec<native::ServiceResource>)>,
}

/// Select each authored service endpoint through a checked HDL net. A fabric transit
/// names an exported device port. A device relation names the internal terminal itself.
pub(crate) fn relation_pins<S: WireSource>(
    source: &S,
    chain: &[LocalCell],
    spec: &fabric_verilog::specification::ServiceLinkSpecification,
    specification: &fabric_verilog::specification::ComponentSpecification,
) -> Result<[Pinned; 2]> {
    let resolve = |terminal: &str| -> Result<Pinned> {
        let pin = specification
            .terminals
            .iter()
            .position(|t| t.id == terminal)
            .context("service relation lacks exact HDL terminal")?;
        let attached = net_ends(
            source,
            source.root(),
            &Pinned {
                chain: chain.to_vec(),
                pin: LocalPin(pin as u32),
            },
        )?
        .context("service relation lacks exact HDL terminal")?;
        let mut peers = attached.iter().filter(|a| {
            !matches!(
                a.kind,
                ComponentKind::Cable | ComponentKind::InternalLink | ComponentKind::ServiceLink
            )
        });
        let single = peers
            .next()
            .filter(|_| peers.next().is_none())
            .context("service relation endpoint must select exactly one real terminal")?;
        if spec.scope == ServiceScope::FabricTransit {
            if let Some(external) = &single.outer {
                return Ok(external.clone());
            }
        }
        Ok(single.leaf.clone())
    };
    Ok([resolve(&spec.from_terminal)?, resolve(&spec.to_terminal)?])
}

impl World<'_, '_> {
    fn typed(&self, chain: &[LocalCell]) -> HierarchyPath {
        HierarchyPath(chain_segments(self.cx.ids(), self.cx.ids().root(), chain))
    }

    /// Add the part at `chain` as a component of the world, and return its canonical path.
    fn add(&mut self, chain: &[LocalCell]) -> Result<String> {
        let ids = self.cx.ids();
        let terms = terms_along(self.cx, ids.root(), chain);
        let term = *terms.last().expect("a part");
        let own = self.cx.get::<Bound>(term)?;
        let bound = (*own)
            .clone()
            .context("a service endpoint is a part with a specification")?;
        let typed = self.typed(chain);
        let path = typed.canonical();
        self.paths.insert(path.clone(), typed);
        self.components.insert(path.clone(), bound);
        Ok(path)
    }

    /// The endpoints of a datacenter-scope relation: on each terminal's net the one real terminal
    /// (a device's through the terminal that exports it), as the flat lowering resolves it.
    fn relation(
        &mut self,
        chain: &[LocalCell],
        spec: &fabric_verilog::specification::ServiceLinkSpecification,
        specification: &fabric_verilog::specification::ComponentSpecification,
    ) -> Result<RelationBinding> {
        let [from, to] = relation_pins(self.cx, chain, spec, specification)?;
        let mut named = |pin: Pinned| -> Result<_> {
            let owner = self.add(&pin.chain)?;
            let term = self.cx.term_at(self.cx.ids().root(), &pin.chain);
            Ok((owner, self.cx.terminal_id(term, pin.pin)?))
        };
        Ok(RelationBinding {
            from: named(from)?,
            to: named(to)?,
        })
    }

    fn walk(&mut self, term: TermKey, chain: &mut Vec<LocalCell>) -> Result<()> {
        let ids = self.cx.ids();
        for index in 0..ids.block(term).cells.len() {
            let cell = LocalCell(index as u32);
            let child = ids.child(term, cell);
            chain.push(cell);
            let own = self.cx.get::<Bound>(child)?;
            if let Some(bound) = bound_of(&own) {
                let spec = &bound.specification;
                let transit = spec
                    .service_link
                    .as_ref()
                    .filter(|l| l.scope == ServiceScope::FabricTransit);
                let relevant = !spec.fabric_service_resources.is_empty() || transit.is_some();
                if spec.kind == ComponentKind::Datacenter || relevant {
                    let path = self.add(chain)?;
                    if spec.kind == ComponentKind::Datacenter && !spec.service_resources.is_empty()
                    {
                        let module = &self.cx.design().modules[ids.name(child)];
                        self.datacenters.push((
                            path.clone(),
                            verilog_services::resolve_resources(bound, &module.typed_parameters)?,
                        ));
                    }
                    if let Some(link) = transit {
                        let relation = self.relation(chain, link, spec)?;
                        self.relations.insert(path, relation);
                    }
                }
            }
            if *self.cx.get::<HasServices>(child)? {
                self.walk(child, chain)?;
            }
            chain.pop();
        }
        Ok(())
    }
}

/// The fabric services of the design, from the placements that carry them and the connections of
/// its routes (`Routes::connections`): the flat `internal_topology.fabric` and the resources of
/// each annotated cable's link. The flat checks run with the flat words. Empty, and no walk, when
/// no specification of the design has any.
pub fn fabric_services(cx: &BuildCx<'_>, connections: &[ConnectionDef]) -> Result<FabricRows> {
    if !*cx.get::<HasServices>(cx.ids().root())? {
        return Ok(FabricRows::default());
    }
    let locate = Locator::new(cx);
    let mut world = World {
        cx,
        components: BoundComponents::new(),
        paths: BTreeMap::new(),
        relations: BTreeMap::new(),
        datacenters: Vec::new(),
    };
    world.walk(cx.ids().root(), &mut Vec::new())?;
    // The devices at the two ends of each annotated cable's routes.
    let annotated: Vec<String> = world
        .components
        .iter()
        .filter(|(_, b)| !b.specification.fabric_service_resources.is_empty())
        .map(|(p, _)| p.clone())
        .collect();
    for cable in &annotated {
        for route in connections
            .iter()
            .filter(|c| c.segment_cable_ids.iter().any(|id| id == cable))
        {
            for port in [&route.src_path, &route.dst_path] {
                let Some((owner, _)) = port.rsplit_once('/') else {
                    continue;
                };
                if let Ok(chain) = locate.locate(owner) {
                    if !chain.is_empty() {
                        let _ = world.add(&chain);
                    }
                }
            }
        }
    }
    let context = ServiceBindings::world(world.paths, world.relations);
    let (services, cables) = verilog_services::fabric_part(
        &context,
        &world.components,
        connections,
        &world.datacenters,
    )?;
    Ok(FabricRows { services, cables })
}

/// The rows of the fabric services (RT-ARCH-814 step 4b.5d-2): each flat record belongs to the
/// deepest placement that is a prefix of every path it names (decision 15; the rule of the grouping
/// producer), and its strings are relative to that placement. The rows of a term are those of its
/// placements, which must all own the same records (a term whose placements differ would need
/// variants, which the term track does not make for services).
pub fn fabric_term_rows(
    cx: &BuildCx<'_>,
    fabric: &native::FabricServices,
) -> Result<Vec<(RowKey<TermKey>, Value)>> {
    let ids = cx.ids();
    let root = ids.root();
    let locate = Locator::new(cx);
    let root_names: Vec<String> = (0..ids.block(root).cells.len())
        .map(|i| {
            let name = ids.paths(root).render(LocalCell(i as u32));
            name.split('/').next().unwrap_or_default().to_owned()
        })
        .collect();
    // The deepest placement that is `s` or a `/`-prefix of it: a cell whose term holds cells.
    let deepest = |s: &str| -> Option<Vec<LocalCell>> {
        let mut candidate = s;
        loop {
            if !candidate.is_empty() {
                if let Ok(chain) = locate.locate(candidate) {
                    let term = cx.term_at(root, &chain);
                    if !chain.is_empty() && !ids.block(term).cells.is_empty() {
                        return Some(chain);
                    }
                }
            }
            candidate = &candidate[..candidate.rfind('/')?];
        }
    };
    fn strings<'a>(value: &'a Value, out: &mut Vec<&'a str>) {
        match value {
            Value::String(s) => out.push(s),
            Value::Array(items) => items.iter().for_each(|x| strings(x, out)),
            Value::Object(map) => {
                for (k, x) in map {
                    out.push(k);
                    strings(x, out);
                }
            }
            _ => {}
        }
    }
    let owner_of = |value: &Value| -> Vec<LocalCell> {
        let mut names = Vec::new();
        strings(value, &mut names);
        let mut acc: Option<Vec<LocalCell>> = None;
        for name in names {
            let chain = match deepest(name) {
                Some(chain) => chain,
                None if root_names
                    .iter()
                    .any(|f| Some(f.as_str()) == name.split('/').next()) =>
                {
                    Vec::new()
                }
                None => continue,
            };
            acc = Some(match acc {
                None => chain,
                Some(before) => {
                    let common = before
                        .iter()
                        .zip(&chain)
                        .take_while(|(a, b)| a == b)
                        .count();
                    before[..common].to_vec()
                }
            });
        }
        acc.unwrap_or_default()
    };
    let tables: [(Table, Vec<Value>); 3] = [
        (
            Table::TopoFabricServiceResources,
            fabric
                .resources
                .iter()
                .map(serde_json::to_value)
                .collect::<Result<_, _>>()?,
        ),
        (
            Table::TopoFabricServiceTransits,
            fabric
                .transits
                .iter()
                .map(serde_json::to_value)
                .collect::<Result<_, _>>()?,
        ),
        (
            Table::TopoFabricServiceLinks,
            fabric
                .links
                .iter()
                .map(serde_json::to_value)
                .collect::<Result<_, _>>()?,
        ),
    ];
    // The relative records of each owning placement, by table, in flat order.
    let mut owned: BTreeMap<Vec<u32>, (Vec<LocalCell>, [Vec<Value>; 3])> = BTreeMap::new();
    for (slot, (_, values)) in tables.iter().enumerate() {
        for value in values {
            let chain = owner_of(value);
            let relative = if chain.is_empty() {
                value.clone()
            } else {
                relativize(value.clone(), &render_chain(cx, root, &chain))
                    .map_err(anyhow::Error::msg)?
            };
            let entry = owned
                .entry(chain.iter().map(|c| c.0).collect())
                .or_insert_with(|| (chain.clone(), Default::default()));
            entry.1[slot].push(relative);
        }
    }
    let mut by_term: BTreeMap<TermKey, Vec<&[Vec<Value>; 3]>> = BTreeMap::new();
    for (chain, lists) in owned.values() {
        let term = cx.term_at(root, chain);
        by_term.entry(term).or_default().push(lists);
    }
    let mut rows = Vec::new();
    for (term, placements) in by_term {
        ensure!(
            placements.windows(2).all(|pair| pair[0] == pair[1])
                && placements.len() as u128 == ids.block(term).placements,
            "the placements of {} own different fabric service rows: it needs variants",
            ids.name(term)
        );
        for (slot, (table, _)) in tables.iter().enumerate() {
            for (index, value) in placements[0][slot].iter().enumerate() {
                rows.push((
                    RowKey {
                        term,
                        table: *table,
                        key: crate::normalize::ordinal(index as u64),
                    },
                    value.clone(),
                ));
            }
        }
    }
    Ok(rows)
}
