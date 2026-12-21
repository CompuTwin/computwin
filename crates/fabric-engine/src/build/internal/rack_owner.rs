//! A rack reads checked child bodies and resolves its own links on the parent nets.

use super::{
    bound_of, child_universe, disjoint_child_paths, has_plain_terminal_contexts, physical_kind,
    place_facets, Bound, BuildCx, DeviceForwarding, Fact, HasRackLinks, HasUniverseServices,
    InternalClass, InternalTopology, LocalCell, LocalPin, PartTable, Pins, TermKey, TopologyOf,
    UNIVERSE,
};
use crate::{
    build::{
        terminal_ends::{terminal_end_contexts, Ends},
        unit_graph::{universe_islands, UniverseIslands},
        wiring::{net_ends, render_chain, terminal_id, Pinned, Structure},
    },
    verilog_internal::{logical_rack_link, mode_key},
};
use anyhow::{Context, Result};
use fabric_model::{
    internal_topology::{InternalTopologyInstance, InternalTopologyView, LogicalInternalLink},
    normalized::{absolutize, absolutize_str, relativize},
    FabricDef,
};
use fabric_verilog::specification::{BoundSpecification, ComponentKind, InternalLinkScope};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

struct ChildBody {
    held: Arc<TopologyOf>,
    native: InternalTopologyInstance,
}

impl ChildBody {
    fn load(cx: &BuildCx<'_>, child: TermKey) -> Result<Option<Self>> {
        if *cx.get::<HasRackLinks>(child)? || has_nested_hierarchy(cx, child)? {
            return Ok(None);
        }
        let class = cx.internal_class(child);
        if cx.class_terms(class) != [child] || !cx.get::<DeviceForwarding>(class)?.is_empty() {
            return Ok(None);
        }
        let held = cx.get::<InternalTopology>(class)?;
        let [owner] = held.owned.as_slice() else {
            return Ok(None);
        };
        if owner.part.is_some() || held.boundary.is_none() || !held.logical_links.is_empty() {
            return Ok(None);
        }
        let native = owner.located(UNIVERSE)?;
        if native.owner_path != UNIVERSE || !native.fabric_terminals.is_empty() {
            return Ok(None);
        }
        Ok(Some(Self { held, native }))
    }

    fn placed(&self, path: &str) -> Result<InternalTopologyInstance> {
        let mut instance = self.native.clone();
        instance.owner_path = path.to_owned();
        for binding in &mut instance.bindings {
            binding.fabric_port_path = at(&binding.fabric_port_path, path)?;
        }
        Ok(instance)
    }
}

fn has_nested_hierarchy(cx: &BuildCx<'_>, term: TermKey) -> Result<bool> {
    let ids = cx.ids();
    let mut pending = ids.distinct_children(term).to_vec();
    let mut seen = BTreeSet::new();
    while let Some(child) = pending.pop() {
        if !seen.insert(child) {
            continue;
        }
        if bound_of(&cx.get::<Bound>(child)?)
            .and_then(|part| physical_kind(part.specification.kind))
            .is_some()
        {
            return Ok(true);
        }
        pending.extend_from_slice(ids.distinct_children(child));
    }
    Ok(false)
}

fn at(relative: &str, owner: &str) -> Result<String> {
    let suffix = relative
        .strip_prefix(UNIVERSE)
        .and_then(|tail| tail.strip_prefix('/'))
        .context("a child boundary port is relative to its owner")?;
    Ok(format!("{owner}/{suffix}"))
}

struct CheckedRack {
    owner: Arc<TopologyOf>,
    bodies: BTreeMap<TermKey, ChildBody>,
}

struct RackProjection;

impl Fact for RackProjection {
    type Key = InternalClass;
    type Value = Option<CheckedRack>;
    const NAME: &'static str = "RackProjection";

    fn compute(cx: &BuildCx<'_>, class: InternalClass) -> Result<Self::Value> {
        let ends = terminal_end_contexts(cx)?;
        check_rack(cx, class, ends.as_deref())
    }
}

pub(super) fn owner_projection(
    cx: &BuildCx<'_>,
    class: InternalClass,
) -> Result<Option<Arc<TopologyOf>>> {
    Ok(cx
        .get::<RackProjection>(class)?
        .as_ref()
        .as_ref()
        .map(|rack| Arc::clone(&rack.owner)))
}

pub(super) struct RackIslands;

impl Fact for RackIslands {
    type Key = InternalClass;
    type Value = Option<UniverseIslands>;
    const NAME: &'static str = "RackIslands";

    fn compute(cx: &BuildCx<'_>, class: InternalClass) -> Result<Self::Value> {
        let rack_opt = cx.get::<RackProjection>(class)?;
        let Some(rack) = rack_opt.as_ref().as_ref() else {
            return Ok(None);
        };
        let term = cx.class_terms(class)[0];
        // If this projection cannot reproduce the complete island graph, its
        // original owner remains the authority for both the value and error.
        Ok(islands_from_checked_rack(cx, term, rack).ok().flatten())
    }
}

fn check_rack(
    cx: &BuildCx<'_>,
    class: InternalClass,
    ends: Option<&Ends>,
) -> Result<Option<CheckedRack>> {
    let ids = cx.ids();
    let &[term] = cx.class_terms(class) else {
        return Ok(None);
    };
    let root_bound = cx.get::<Bound>(term)?;
    let Some(rack) = bound_of(&root_bound) else {
        return Ok(None);
    };
    if rack.specification.kind != ComponentKind::Rack
        || rack.specification.inventory_complete
        || !rack.specification.terminals.is_empty()
        || !ids.block(term).ports.is_empty()
        || ends.is_some_and(|ends| !has_plain_terminal_contexts(cx, term, ends))
        || !matches!(
            crate::build::board_check::no_owner_checks(cx, term),
            Ok(true)
        )
        || *cx.get::<HasUniverseServices>(term)?
    {
        return Ok(None);
    }

    let mut bodies = BTreeMap::new();
    let mut bound_links = BTreeMap::new();
    for &child in ids.distinct_children(term) {
        let binding = cx.get::<Bound>(child)?;
        let Some(bound) = bound_of(&binding) else {
            return Ok(None);
        };
        if bound.specification.kind.is_device() {
            let Some(body) = ChildBody::load(cx, child)? else {
                return Ok(None);
            };
            bodies.insert(child, body);
        } else if bound
            .specification
            .internal_link
            .as_ref()
            .is_some_and(|link| link.scope == InternalLinkScope::Rack)
            && ids.block(child).cells.is_empty()
        {
            bound_links.insert(child, binding);
        } else {
            return Ok(None);
        }
    }
    if bodies.is_empty() || bound_links.is_empty() || !disjoint_child_paths(ids, term) {
        return Ok(None);
    }
    let pins = cx.get::<Pins>(term)?;
    if !child_universe::preserves_child_partition(&pins.up_runs)
        || child_universe::observes_parent_net(
            cx,
            term,
            pins.up_runs
                .iter()
                .copied()
                .filter(|run| bodies.contains_key(&ids.child(term, run.cell))),
        )?
    {
        return Ok(None);
    }

    let mut links = Vec::new();
    for index in 0..ids.block(term).cells.len() {
        let slot = LocalCell(index as u32);
        let child = ids.child(term, slot);
        if bound_links.contains_key(&child) {
            let name = format!("{UNIVERSE}/{}", ids.paths(term).render(slot));
            links.push((name, slot, child));
        }
    }
    links.sort_unstable();
    let mut fabric = place_checked_children(cx, term, rack, &bodies)?;
    // The native topology validates names and capabilities of the actual placed
    // owners. Resolve each rack edge through the authoritative parent net first.
    let mut resolved = Vec::with_capacity(links.len());
    for (path, slot, term_of_link) in links {
        let bound = bound_of(&bound_links[&term_of_link]).expect("a checked link type");
        let Some(link) = resolve_link(cx, term, &path, slot, bound, &bodies)? else {
            return Ok(None);
        };
        resolved.push(link);
    }
    fabric
        .internal_topology
        .as_mut()
        .expect("the placed child view")
        .logical_links = resolved.into();
    {
        let _checked = fabric.topology_scope();
        let view = fabric.internal_topology.as_ref().expect("set above");
        view.validate_fabric(&fabric).map_err(anyhow::Error::msg)?;
        fabric.nvlink_projection().map_err(anyhow::Error::msg)?;
    }
    let mut out = TopologyOf {
        parts: PartTable::for_term(cx, term, true)?,
        view: true,
        ..TopologyOf::default()
    };
    for link in &fabric
        .internal_topology
        .expect("the checked view")
        .logical_links
    {
        out.logical_links
            .push(relativize(serde_json::to_value(link)?, UNIVERSE).map_err(anyhow::Error::msg)?);
    }
    Ok(Some(CheckedRack {
        owner: Arc::new(out),
        bodies,
    }))
}

/// Place the same checked child definitions in the native device and hierarchy
/// order. The rack guard excludes nested physical hierarchy, external device
/// forwarding and every nonlogical connection inside this owner.
fn place_checked_children(
    cx: &BuildCx<'_>,
    term: TermKey,
    rack: &BoundSpecification,
    bodies: &BTreeMap<TermKey, ChildBody>,
) -> Result<FabricDef> {
    let ids = cx.ids();
    let mut fabric = FabricDef::new("universe");
    let mut siblings = BTreeMap::new();
    let mut root = None;
    place_facets(
        &mut fabric,
        &mut siblings,
        UNIVERSE,
        UNIVERSE,
        rack,
        &mut root,
    )?;
    let mut view = InternalTopologyView::default();
    for (index, cell) in ids.block(term).cells.iter().enumerate() {
        let slot = LocalCell(index as u32);
        let child = ids.child(term, slot);
        let Some(body) = bodies.get(&child) else {
            continue;
        };
        let owner = format!("{UNIVERSE}/{}", ids.paths(term).render(slot));
        let placed = cx.get::<Bound>(child)?;
        let placed = bound_of(&placed).expect("a checked child device");
        let mut parent = root.clone();
        place_facets(
            &mut fabric,
            &mut siblings,
            &owner,
            &cell.local_name,
            placed,
            &mut parent,
        )?;
        view.instances.push(body.placed(&owner)?);
        view.required_nvlink_ports.extend(
            body.held
                .required
                .iter()
                .map(|port| absolutize_str(port, &owner)),
        );
    }
    view.hierarchy = fabric.graph_hierarchy.clone();
    fabric.internal_topology = Some(view);
    Ok(fabric)
}

fn islands_from_checked_rack(
    cx: &BuildCx<'_>,
    term: TermKey,
    rack: &CheckedRack,
) -> Result<Option<UniverseIslands>> {
    let bound = cx.get::<Bound>(term)?;
    let bound = bound_of(&bound).expect("a checked rack");
    let mut fabric = place_checked_children(cx, term, bound, &rack.bodies)?;
    let links = rack
        .owner
        .logical_links
        .iter()
        .map(|row| serde_json::from_value::<LogicalInternalLink>(absolutize(row.clone(), UNIVERSE)))
        .collect::<Result<Vec<_>, _>>()?;
    fabric
        .internal_topology
        .as_mut()
        .expect("the placed child view")
        .logical_links = links.into();
    let projection = fabric.nvlink_projection().map_err(anyhow::Error::msg)?;
    crate::verilog_nvlink::project_hierarchy(&mut fabric, &projection)?;
    Ok(universe_islands(&fabric, UNIVERSE, cx.ids().name(term))?.ok())
}

fn resolve_link(
    cx: &BuildCx<'_>,
    rack: TermKey,
    path: &str,
    slot: LocalCell,
    bound: &BoundSpecification,
    carried: &BTreeMap<TermKey, ChildBody>,
) -> Result<Option<LogicalInternalLink>> {
    let authored = bound
        .specification
        .internal_link
        .as_ref()
        .expect("a checked link type");
    let selected = &bound.modes[&authored.mode];
    let mode = mode_key(selected);
    let [a, b] = bound.specification.terminals.as_slice() else {
        return Ok(None);
    };
    let mut boundaries = Vec::new();
    for (pin, terminal) in [a, b].into_iter().enumerate() {
        if !terminal.modes.contains(&authored.mode) {
            return Ok(None);
        }
        let origin = Pinned {
            chain: vec![slot],
            pin: LocalPin(pin as u32),
        };
        let Some(ends) = net_ends(cx, rack, &origin)? else {
            return Ok(None);
        };
        let mut peers = ends.iter().filter(|end| {
            !matches!(
                end.kind,
                ComponentKind::Cable | ComponentKind::InternalLink | ComponentKind::ServiceLink
            )
        });
        let (Some(peer), None) = (peers.next(), peers.next()) else {
            return Ok(None);
        };
        let Some(outer) = &peer.outer else {
            return Ok(None);
        };
        let [device] = outer.chain.as_slice() else {
            return Ok(None);
        };
        let [first, rest @ ..] = peer.leaf.chain.as_slice() else {
            return Ok(None);
        };
        if first != device {
            return Ok(None);
        }
        let child = cx.ids().child(rack, *device);
        let Some(body) = carried.get(&child) else {
            return Ok(None);
        };
        let terminal_term = cx.term_at(child, rest);
        let leaf_bound = cx.get::<Bound>(terminal_term)?;
        let leaf_bound = bound_of(&leaf_bound).context("the leaf has a specification")?;
        let leaf_terminal = &leaf_bound.specification.terminals[peer.leaf.pin.0 as usize];
        if !leaf_terminal
            .modes
            .iter()
            .any(|id| mode_key(&leaf_bound.modes[id]) == mode)
        {
            return Ok(None);
        }
        let leaf_path = if rest.is_empty() {
            UNIVERSE.to_owned()
        } else {
            format!("{UNIVERSE}/{}", render_chain(cx, child, rest))
        };
        let leaf_key = (leaf_path, leaf_terminal.id.clone());
        let boundary = body
            .held
            .boundary
            .as_ref()
            .expect("a checked child boundary");
        let outer_id = terminal_id(cx, child, outer.pin)?;
        if boundary.external.get(&leaf_key) != Some(&(UNIVERSE.to_owned(), outer_id.clone()))
            || boundary
                .mode_limits
                .get(&leaf_key)
                .is_some_and(|limits| limits.iter().any(|(_, allowed)| !allowed.contains(&mode)))
        {
            return Ok(None);
        }
        boundaries.push(format!(
            "{UNIVERSE}/{}/{}",
            cx.ids().paths(rack).render(*device),
            fabric_verilog::identity::escape(&outer_id)
        ));
    }
    Ok(Some(logical_rack_link(
        path,
        UNIVERSE,
        bound,
        selected,
        &boundaries[0],
        &boundaries[1],
    )?))
}
