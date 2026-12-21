//! Exact named port assignments on physically placed parts.

pub(crate) mod mating;

use super::{
    constraints::{resolve, term_of},
    ids::{Chain, LocalCell},
    internal::{End, LocalNet, LocalPin, Pins, PinsOf},
    parts::Bound,
    wiring::{self, CableMap, ExportMap, WireSource},
    BuildCx,
};
use crate::verilog_constraints::{self, PinTarget, PortObservation};
use anyhow::{ensure, Context, Result};
use fabric_model::normalized::{Model, TermKey};
use fabric_verilog::{
    constraints::{
        BlockBus, BlockInventory, ClauseTarget, ConstraintObligation, ConstraintProperty as P,
        ConstraintSet, Evaluated, ObjectKind, ScopedClause, SetRef,
    },
    constraints_paths::{Kind, PathSets},
    identity::escape,
    specification::{BoundSpecification, ComponentKind, Granularity, TerminalBinding},
};
use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

/// The source HDL coordinates of each named pool, whose bits attach to the
/// listed net positions in their placing term. The saved net ends determine
/// the realized terminals, and an enclosing wrapper also holds their exports.
pub(crate) const FACT: &str = "named_port_pool_wiring";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PortSlots {
    pub(crate) offset: i64,
    pub(crate) upto: u8,
    pub(crate) nets: Vec<(u32, u64)>,
}

pub(crate) type PoolWiring = BTreeMap<String, BTreeMap<String, PortSlots>>;

pub(crate) type Interfaces = BTreeMap<String, Vec<String>>;
pub(crate) type SelectedPools = BTreeMap<TermKey, Interfaces>;
pub(crate) type PlacedPools = BTreeMap<Vec<usize>, Interfaces>;

pub(crate) enum Selection {
    Terms(SelectedPools),
    Placed(PlacedPools),
}

pub(crate) fn named_pin(property: P, kind: ObjectKind) -> bool {
    (kind == ObjectKind::Pin && matches!(property, P::PhysicalPort | P::PreferredPort))
        || (kind == ObjectKind::Port && property == P::PhysicalPort)
}

pub(crate) fn port_rack_objectives(objectives: &[String]) -> bool {
    let rack = "RT_PREFERRED_RACK_U";
    let port = "RT_PREFERRED_PORT";
    matches!(objectives, [a, b] if (a == rack && b == port) || (a == port && b == rack))
}

/// Both axes use named root constraints and the same exact placement
/// and connector frames in the producer and the saved physical replay.
pub(crate) fn port_rack_constraints(root: &ConstraintSet, has_scoped: bool) -> bool {
    !has_scoped
        && root
            .obligations
            .iter()
            .any(|c| c.property == P::PreferredPort)
        && root
            .obligations
            .iter()
            .any(|c| c.property == P::PreferredRackU)
        && root.obligations.iter().all(|c| {
            named_pin(c.property, c.kind)
                || (c.kind == ObjectKind::Pin && c.property == P::ConnectorPositionMm)
                || (c.kind == ObjectKind::Cell
                    && (crate::verilog_placement_choice::rack_unit_input(c.property)
                        || crate::verilog_placement::is_frame_property(c.property)
                        || c.property == P::Row))
        })
}

pub(crate) fn port_mode_objectives(objectives: &[impl AsRef<str>]) -> bool {
    matches!(objectives, [a, b] if matches!((a.as_ref(), b.as_ref()),
        ("RT_PREFERRED_PORT", "RT_PREFERRED_MODE") | ("RT_PREFERRED_MODE", "RT_PREFERRED_PORT")
    ))
}

pub(crate) fn port_mode_constraints(root: &ConstraintSet, scoped: bool) -> bool {
    !scoped
        && root
            .obligations
            .iter()
            .any(|o| o.property == P::PreferredPort)
        && root
            .obligations
            .iter()
            .any(|o| o.property == P::PreferredMode)
        && root
            .obligations
            .iter()
            .all(|c| port_mode_clause(c.property, c.kind))
}

pub(crate) fn port_mode_clause(property: P, kind: ObjectKind) -> bool {
    matches!(
        (property, kind),
        (P::PhysicalPort | P::PreferredPort, ObjectKind::Pin) | (P::PreferredMode, ObjectKind::Net)
    )
}

/// A root selector is returned as a set only for two or more matches. The
/// Tcl front end counts its opaque handle as one target during assignment.
pub(crate) fn reject_multi_target_hard_pin(evaluated: &Evaluated) -> Result<()> {
    if let Some(entry) = evaluated.scoped.iter().find(|entry| {
        entry.obligation.property == P::PhysicalPort
            && entry.obligation.kind == ObjectKind::Pin
            && matches!(entry.obligation.target, ClauseTarget::Set(_))
    }) {
        let origin = entry
            .obligation
            .origins
            .first()
            .context("hard pin selector lacks its source")?;
        anyhow::bail!("{origin}: property RT_PHYSICAL_PORT requires exactly one target");
    }
    Ok(())
}

pub(crate) fn root_preferred_pin_set(
    root: u32,
    owner: u32,
    property: P,
    kind: ObjectKind,
    selector: &SetRef,
) -> bool {
    owner == root
        && selector.scope == root
        && property == P::PreferredPort
        && kind == ObjectKind::Pin
        && selector.kind == ObjectKind::Pin
}

/// Select with the original evaluator's pin spelling and full membership
/// digest. The caller already needs one named port outcome for each pool bit.
pub(crate) fn preferred_pin_members(
    inventory: &BlockInventory,
    selector: &SetRef,
) -> Result<Vec<String>> {
    let mut paths = PathSets::of_kind_at(
        inventory,
        selector.scope,
        selector.compile()?,
        Kind::Pin,
        u64::from(u32::MAX),
    )?;
    ensure!(
        paths.digest() == selector.digest && paths.len() > 1,
        "port selector differs from its captured membership"
    );
    let mut members = paths.iter().context("port selector has no members")?;
    Ok(std::iter::from_fn(|| members.next(&paths).map(|(path, _, _)| path)).collect())
}

/// Pool rows bind every declared bit to the normalized wiring. Share those
/// HDL ranges by physical type and apply them to the saved cell hierarchy.
pub(crate) fn saved_pool_pin_inventory(
    model: &Model,
    wiring: &PoolWiring,
) -> Result<BlockInventory> {
    let mut by_type = BTreeMap::new();
    for (owner, ports) in wiring {
        let resolved = model
            .chain_of_path(owner)
            .with_context(|| format!("saved pool pin owner is absent: {owner}"))?;
        let term = resolved.into_iter().fold(model.root, |parent, cell| {
            model.cells_of(parent)[cell as usize].child
        });
        let base = model.terms[&term].variant_of.unwrap_or(term);
        let ranges: BTreeMap<_, _> = ports
            .iter()
            .map(|(name, slots)| {
                let width = u32::try_from(slots.nets.len())?;
                ensure!(
                    width > 0 && slots.offset.checked_add(i64::from(width - 1)).is_some(),
                    "invalid saved pool HDL range for {owner}/{name}"
                );
                Ok((name, (width, slots.offset, slots.upto != 0)))
            })
            .collect::<Result<_>>()?;
        match by_type.entry(base) {
            std::collections::btree_map::Entry::Occupied(entry) => ensure!(
                entry.get() == &ranges,
                "saved placements of a pool type have different HDL ranges"
            ),
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(ranges);
            }
        }
    }
    let (mut inventory, _) = super::set_nodes::saved_cell_inventory(model)?;
    for term in &mut inventory.terms {
        for (cell, child) in &term.cells {
            let child = TermKey(child.context("saved pin inventory has no child term")?);
            let base = model.terms[&child].variant_of.unwrap_or(child);
            for (interface, &(width, offset, upto)) in by_type.get(&base).into_iter().flatten() {
                term.pins.push(BlockBus {
                    path: format!("{cell}/{}", escape(interface)),
                    width,
                    offset,
                    upto,
                });
            }
        }
    }
    Ok(inventory)
}

/// The Tcl registry accepts several targets but only one preferred list per
/// target. A root selector and a literal can name the same pin.
pub(crate) fn merge_root_pin_preferences(
    root: &ConstraintSet,
    selectors: Vec<ConstraintObligation>,
) -> Result<Cow<'_, ConstraintSet>> {
    if selectors.is_empty() {
        return Ok(Cow::Borrowed(root));
    }
    let mut effective = root.clone();
    let (mut preferred, other): (Vec<_>, Vec<_>) = std::mem::take(&mut effective.obligations)
        .into_iter()
        .partition(|c| c.property == P::PreferredPort);
    preferred.extend(selectors);
    preferred.sort_by_key(|clause| clause.origins.iter().min().cloned());
    let mut merged = BTreeMap::<String, ConstraintObligation>::new();
    for clause in preferred {
        match merged.entry(clause.target.clone()) {
            std::collections::btree_map::Entry::Occupied(mut entry) => {
                let prior = entry.get_mut();
                if prior.value != clause.value {
                    return Err(verilog_constraints::as_rejection(
                        crate::constraint_blocks::conflict(root, prior, &clause),
                    ));
                }
                prior.origins.extend(clause.origins);
                prior.origins.sort();
                prior.origins.dedup();
            }
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(clause);
            }
        }
    }
    effective.obligations = other.into_iter().chain(merged.into_values()).collect();
    Ok(Cow::Owned(effective))
}

/// Resolve named pool clauses in the coordinates of their actual declaring placement.
pub(crate) fn place_scoped_ports(
    cx: &BuildCx<'_>,
    evaluated: &Evaluated,
    ranks_modes: bool,
) -> Result<Option<Evaluated>> {
    let is_binding = |property| matches!(property, P::PhysicalPort | P::PreferredPort);
    let supported_clause = if ranks_modes {
        port_mode_clause
    } else {
        named_pin
    };
    let (port_entries, other_entries): (Vec<_>, Vec<_>) =
        evaluated.scoped.iter().cloned().partition(|entry| {
            is_binding(entry.obligation.property)
                || (ranks_modes
                    && entry.obligation.property == P::PreferredMode
                    && entry.obligation.kind == ObjectKind::Net)
        });
    if !port_entries
        .iter()
        .any(|entry| is_binding(entry.obligation.property))
    {
        return Ok(None);
    }
    if !port_entries.iter().all(|entry| {
        let clause = &entry.obligation;
        supported_clause(clause.property, clause.kind)
            && entry.value_sets.is_empty()
            && match &clause.target {
                ClauseTarget::Name(_) => true,
                ClauseTarget::Set(set) => root_preferred_pin_set(
                    cx.ids().root().0,
                    entry.term,
                    clause.property,
                    clause.kind,
                    set,
                ),
            }
    }) {
        return Ok(None);
    }
    let inventory = port_entries
        .iter()
        .any(|entry| entry.has_set())
        .then(|| super::scoped::block_inventory(cx.design()))
        .transpose()?;
    let mut prefixes = BTreeMap::new();
    let mut clauses = Vec::new();
    let mut selectors = Vec::new();
    for entry in &port_entries {
        if let ClauseTarget::Set(selector) = &entry.obligation.target {
            let inventory = inventory
                .as_ref()
                .context("port selector has no source inventory")?;
            for target in preferred_pin_members(inventory, selector)? {
                selectors.push(
                    ScopedClause {
                        target: ClauseTarget::Name(target),
                        ..entry.obligation.clone()
                    }
                    .as_obligation()?,
                );
            }
            continue;
        }
        let term = TermKey(entry.term);
        let copies = cx.ids().block(term).placements;
        let paths = match prefixes.entry(term) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                let paths = if copies == 1 {
                    vec![super::least::natural_prefix(cx, term)
                        .context("named port block has no placement")?]
                } else {
                    use super::placement_runs as runs;
                    runs::contexts_of(cx, term)
                        .iter()
                        .flat_map(|context| {
                            (0..runs::count(context)).map(move |ordinal| {
                                super::constraints::render_chain(
                                    cx.ids(),
                                    &runs::chain_at(context, ordinal),
                                )
                            })
                        })
                        .collect()
                };
                ensure!(
                    paths.len() as u128 == copies && copies != 0,
                    "named port block has a different placement count"
                );
                entry.insert(paths)
            }
        };
        let clause = entry.obligation.as_obligation()?;
        clauses.extend(paths.iter().map(|path| (path.clone(), clause.clone())));
    }
    let root = merge_root_pin_preferences(&evaluated.root, selectors)?;
    Ok(
        merge_placed_port_constraints_inner(&root, clauses, ranks_modes)?.map(|root| Evaluated {
            root,
            scoped: other_entries,
            ..evaluated.clone()
        }),
    )
}

pub(crate) fn merge_placed_port_constraints_for(
    root: &ConstraintSet,
    clauses: Vec<(String, ConstraintObligation)>,
    ranks_modes: bool,
) -> Result<Option<ConstraintSet>> {
    merge_placed_port_constraints_inner(root, clauses, ranks_modes)
}

fn merge_placed_port_constraints_inner(
    root: &ConstraintSet,
    clauses: Vec<(String, ConstraintObligation)>,
    ranks_modes: bool,
) -> Result<Option<ConstraintSet>> {
    let is_port = |c: &ConstraintObligation| {
        named_pin(c.property, c.kind)
            || (ranks_modes && c.property == P::PreferredMode && c.kind == ObjectKind::Net)
    };
    if !clauses.iter().all(|(_, c)| is_port(c)) {
        return Ok(None);
    }
    let mut result = root.clone();
    let (port_root, other_root): (Vec<_>, Vec<_>) = std::mem::take(&mut result.obligations)
        .into_iter()
        .partition(is_port);
    let placed = clauses.into_iter().map(|(prefix, mut clause)| {
        clause.target = super::least::join(&prefix, &clause.target);
        clause.scope = Some(prefix);
        clause
    });
    let mut merged = crate::constraint_blocks::merge_placed_obligations(root, port_root, placed)
        .map_err(verilog_constraints::as_rejection)?;
    merged.extend(other_root);
    result.obligations = merged;
    Ok(result
        .obligations
        .iter()
        .any(|c| named_pin(c.property, c.kind))
        .then_some(result))
}

pub(crate) fn has_pin_bindings(evaluated: &Evaluated) -> bool {
    evaluated
        .root
        .obligations
        .iter()
        .any(|o| named_pin(o.property, o.kind))
        || evaluated
            .scoped
            .iter()
            .any(|e| named_pin(e.obligation.property, e.obligation.kind))
}

pub(crate) fn has_only_hard_pin_bindings(evaluated: &Evaluated) -> bool {
    let mut saw = false;
    for o in &evaluated.root.obligations {
        if matches!(o.property, P::PhysicalPort | P::PreferredPort) {
            if !hard_pin_clause(o) {
                return false;
            }
            saw = true;
        }
    }
    saw && !evaluated
        .scoped
        .iter()
        .any(|e| matches!(e.obligation.property, P::PhysicalPort | P::PreferredPort))
}

pub(crate) fn has_preferred_pin_bindings(evaluated: &Evaluated) -> bool {
    let is_preferred = |property, kind| property == P::PreferredPort && kind == ObjectKind::Pin;
    evaluated
        .root
        .obligations
        .iter()
        .any(|o| is_preferred(o.property, o.kind))
        || evaluated
            .scoped
            .iter()
            .any(|e| is_preferred(e.obligation.property, e.obligation.kind))
}

pub(crate) fn hard_pin_clause(clause: &ConstraintObligation) -> bool {
    clause.property == P::PhysicalPort && matches!(clause.kind, ObjectKind::Pin | ObjectKind::Port)
}

pub(crate) fn any_pool_has_multiple_matchings(cx: &BuildCx<'_>) -> Result<bool> {
    for term in cx.ids().keys() {
        if cx.ids().block(term).placements == 0 {
            continue;
        }
        let binding = cx.get::<Bound>(term)?;
        let Some(bound) = super::parts::bound_of(&binding) else {
            continue;
        };
        if verilog_constraints::pool_has_multiple_matchings(&bound.specification) {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn spec_unpinned_pools_physically_symmetric(
    specification: &fabric_verilog::specification::ComponentSpecification,
) -> Result<bool> {
    let Ok(faces) = specification.port_faces_nm() else {
        return Ok(false);
    };
    let faces: BTreeMap<String, fabric_model::face_geometry::PortFace> =
        faces.into_iter().collect();
    for interface in specification.interfaces.values() {
        let TerminalBinding::Pool { allowed, .. } = &interface.binding else {
            continue;
        };
        if interface.granularity != Granularity::Link {
            return Ok(false);
        }
        let mut signature = None;
        for name in allowed {
            let Some(terminal) = specification.terminals.iter().find(|t| t.id == *name) else {
                return Ok(false);
            };
            if terminal.lane_group.is_some() || terminal.export.is_some() {
                return Ok(false);
            }
            let current = (
                &terminal.modes,
                &terminal.connector,
                &terminal.topology_direction,
                faces.get(&terminal.id),
            );
            if signature.is_some_and(|first| first != current) {
                return Ok(false);
            }
            signature = Some(current);
        }
    }
    Ok(true)
}

pub(crate) fn unpinned_pools_physically_symmetric(cx: &BuildCx<'_>) -> Result<bool> {
    for term in cx.ids().keys() {
        if cx.ids().block(term).placements == 0 {
            continue;
        }
        let binding = cx.get::<Bound>(term)?;
        let Some(bound) = super::parts::bound_of(&binding) else {
            continue;
        };
        if verilog_constraints::pool_has_multiple_matchings(&bound.specification)
            && !spec_unpinned_pools_physically_symmetric(&bound.specification)?
        {
            return Ok(false);
        }
    }
    Ok(true)
}

fn pin_matches_pool_interface(cx: &BuildCx<'_>, term: TermKey, tail: &str) -> Result<bool> {
    let bound = cx.get::<Bound>(term)?;
    let Some(bound) = super::parts::bound_of(&bound) else {
        return Ok(false);
    };
    let module = &cx.design().modules[cx.ids().name(term)];
    for (name, interface) in &bound.specification.interfaces {
        if !matches!(interface.binding, TerminalBinding::Pool { .. }) {
            continue;
        }
        let Some(suffix) = tail.strip_prefix(&escape(name)) else {
            continue;
        };
        if suffix.is_empty() {
            return Ok(true);
        }
        let Some(port) = module.ports.get(name) else {
            continue;
        };
        let width = port.bits.len();
        for nth in 0..width {
            let index = verilog_constraints::index(port.offset, port.upto, width, nth)?;
            if suffix == format!("[{index}]") {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

pub(crate) fn has_connector_position_on_pool(cx: &BuildCx<'_>) -> Result<bool> {
    let Some(scoped) = cx.scoped() else {
        return Ok(false);
    };
    for clause in &scoped.root.obligations {
        if clause.property != P::ConnectorPositionMm || clause.kind != ObjectKind::Pin {
            continue;
        }
        if let Some(resolved) = resolve(cx, &clause.target)? {
            if !resolved.chain.is_empty()
                && pin_matches_pool_interface(
                    cx,
                    term_of(cx.ids(), &resolved.chain),
                    &resolved.tail,
                )?
            {
                return Ok(true);
            }
        }
    }
    for entry in &scoped.scoped {
        if entry.obligation.property != P::ConnectorPositionMm
            || entry.obligation.kind != ObjectKind::Pin
        {
            continue;
        }
        if let ClauseTarget::Name(rel) = &entry.obligation.target {
            if let Some(resolved) = super::constraints::resolve_from(cx, TermKey(entry.term), rel)?
            {
                let leaf = if resolved.chain.is_empty() {
                    TermKey(entry.term)
                } else {
                    term_of(cx.ids(), &resolved.chain)
                };
                if pin_matches_pool_interface(cx, leaf, &resolved.tail)? {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// The candidate log includes every participating pool. Prune the placed
/// walk by type so it only visits branches with an unmentioned pool.
fn include_unpinned_peers(
    cx: &BuildCx<'_>,
    terms: &mut BTreeMap<String, (TermKey, Chain)>,
    components: &mut crate::verilog::BoundComponents,
) -> Result<()> {
    let ids = cx.ids();
    let mut named = BTreeMap::<TermKey, u128>::new();
    for (term, _) in terms.values() {
        *named.entry(*term).or_default() += 1;
    }
    let mut missing = BTreeMap::new();
    for term in ids.keys() {
        let copies = ids.block(term).placements;
        if named.get(&term).copied().unwrap_or(0) == copies {
            continue;
        }
        let bound = cx.get::<Bound>(term)?;
        if let Some(part) = bound.as_ref().as_ref().filter(|part| {
            part.specification
                .interfaces
                .values()
                .any(|interface| matches!(interface.binding, TerminalBinding::Pool { .. }))
        }) {
            missing.insert(term, part.clone());
        }
    }
    if missing.is_empty() {
        return Ok(());
    }
    let mut active = BTreeSet::new();
    for &term in ids.levels().iter().flatten() {
        if missing.contains_key(&term)
            || ids
                .distinct_children(term)
                .iter()
                .any(|child| active.contains(child))
        {
            active.insert(term);
        }
    }
    collect_pool_peers(
        cx,
        ids.root(),
        &mut Vec::new(),
        &missing,
        &active,
        terms,
        components,
    );
    Ok(())
}

fn collect_pool_peers(
    cx: &BuildCx<'_>,
    term: TermKey,
    chain: &mut Chain,
    missing: &BTreeMap<TermKey, Arc<BoundSpecification>>,
    active: &BTreeSet<TermKey>,
    terms: &mut BTreeMap<String, (TermKey, Chain)>,
    components: &mut crate::verilog::BoundComponents,
) {
    let ids = cx.ids();
    if !chain.is_empty() {
        if let Some(part) = missing.get(&term) {
            let owner = super::constraints::render_chain(ids, chain);
            if !terms.contains_key(&owner) {
                terms.insert(owner.clone(), (term, chain.clone()));
                components.insert(owner, part.clone());
            }
        }
    }
    for slot in 0..ids.block(term).cells.len() {
        let cell = LocalCell(slot as u32);
        let child = ids.child(term, cell);
        if active.contains(&child) {
            chain.push((term, cell));
            collect_pool_peers(cx, child, chain, missing, active, terms, components);
            chain.pop();
        }
    }
}

/// A pool is exposed directly by a device or by its immediate fixed computer
/// wrapper. Other device boundaries cannot serve as structural placement.
pub(crate) fn pool_scope(
    chain: &[(TermKey, LocalCell)],
    kind: ComponentKind,
    search: bool,
    mut kind_of: impl FnMut(TermKey) -> Result<Option<ComponentKind>>,
) -> Result<bool> {
    if chain.is_empty() {
        return Ok(false);
    }
    let outer = match kind {
        ComponentKind::Computer | ComponentKind::Switch => chain,
        ComponentKind::NicController if search && chain.len() >= 2 => {
            let mut computer = None;
            for depth in (1..chain.len()).rev() {
                match kind_of(chain[depth].0)? {
                    None => continue,
                    Some(ComponentKind::Computer) => {
                        computer = Some(depth);
                        break;
                    }
                    Some(_) => return Ok(false),
                }
            }
            let Some(depth) = computer else {
                return Ok(false);
            };
            &chain[..depth]
        }
        _ => return Ok(false),
    };
    for &(ancestor, _) in &outer[1..] {
        if kind_of(ancestor)?.is_some_and(|kind| kind.is_device()) {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(crate) fn select(
    cx: &BuildCx<'_>,
    ranked: bool,
) -> Result<Option<(Selection, PortObservation)>> {
    let Some(scoped) = cx.scoped() else {
        return Ok(None);
    };
    let is_binding = |property| matches!(property, P::PhysicalPort | P::PreferredPort);
    let clauses: Vec<_> = scoped
        .root
        .obligations
        .iter()
        .filter(|o| is_binding(o.property))
        .collect();
    if (clauses.is_empty() && !ranked)
        || clauses.iter().any(|o| {
            (!ranked && o.property != P::PhysicalPort)
                || !matches!(o.kind, ObjectKind::Pin | ObjectKind::Port)
                || (o.kind == ObjectKind::Port && o.property != P::PhysicalPort)
        })
        || scoped
            .scoped
            .iter()
            .any(|o| is_binding(o.obligation.property))
    {
        return Ok(None);
    }
    let ids = cx.ids();
    let mut terms = BTreeMap::new();
    let mut components = BTreeMap::new();
    let mut pins = BTreeMap::new();
    let mut owns_pool = false;
    for clause in &clauses {
        let resolved = if clause.kind == ObjectKind::Port {
            let root_term = ids.root();
            let root_mod = &cx.design().modules[ids.name(root_term)];
            let mut port_bit = None;
            for (pname, port) in &root_mod.ports {
                let Some(suffix) = clause.target.strip_prefix(&escape(pname)) else {
                    continue;
                };
                if suffix.is_empty() && port.bits.len() == 1 {
                    port_bit = port.bits.iter().next();
                    break;
                }
                for (nth, bit) in port.bits.iter().enumerate() {
                    let idx =
                        verilog_constraints::index(port.offset, port.upto, port.bits.len(), nth)?;
                    if suffix == format!("[{idx}]") {
                        port_bit = Some(bit);
                        break;
                    }
                }
                if port_bit.is_some() {
                    break;
                }
            }
            let Some(target_bit) = port_bit else {
                return Ok(None);
            };
            let mut hits = Vec::new();
            for (cell_idx, cell_decl) in ids.block(root_term).cells.iter().enumerate() {
                let child_term = ids.child(root_term, super::LocalCell(u32::try_from(cell_idx)?));
                let cbound = cx.get::<Bound>(child_term)?;
                let Some(cbound) = cbound.as_ref().as_ref() else {
                    continue;
                };
                if matches!(
                    cbound.specification.kind,
                    ComponentKind::Cable | ComponentKind::InternalLink | ComponentKind::Assembly
                ) {
                    continue;
                }
                let elab_cell = &root_mod.cells[&cell_decl.local_name];
                let child_mod = &cx.design().modules[ids.name(child_term)];
                for (iname, _) in &cbound.specification.interfaces {
                    let Some(conn_bits) = elab_cell.connections.get(iname) else {
                        continue;
                    };
                    let cport = &child_mod.ports[iname];
                    for (nth, cbit) in conn_bits.iter().enumerate() {
                        if cbit == target_bit {
                            let tail = if cport.bits.len() == 1 {
                                escape(iname)
                            } else {
                                let idx = verilog_constraints::index(
                                    cport.offset,
                                    cport.upto,
                                    cport.bits.len(),
                                    nth,
                                )?;
                                format!("{}[{idx}]", escape(iname))
                            };
                            hits.push(super::constraints::Resolved {
                                chain: vec![(
                                    root_term,
                                    super::LocalCell(u32::try_from(cell_idx)?),
                                )],
                                tail,
                            });
                        }
                    }
                }
            }
            if hits.len() != 1 {
                return Ok(None);
            }
            hits.pop().unwrap()
        } else {
            let Some(resolved) = resolve(cx, &clause.target)? else {
                return Ok(None);
            };
            resolved
        };
        let term = term_of(ids, &resolved.chain);
        let bound = cx.get::<Bound>(term)?;
        let Some(bound) = bound.as_ref().as_ref() else {
            return Ok(None);
        };
        if resolved.chain.is_empty() || (!ranked && resolved.chain.len() != 1) {
            return Ok(None);
        }
        let owner = super::constraints::render_chain(ids, &resolved.chain);
        let module = &cx.design().modules[ids.name(term)];
        let mut target = None;
        for (name, interface) in &bound.specification.interfaces {
            let Some(suffix) = resolved.tail.strip_prefix(&escape(name)) else {
                continue;
            };
            let port = &module.ports[name];
            let width = port.bits.len();
            let position = if suffix.is_empty() && width == 1 {
                Some(0)
            } else if suffix.is_empty() && clause.property == P::PreferredPort {
                anyhow::bail!(
                    "port preference requires one indexed attachment, not an entire vector"
                );
            } else {
                let mut position = None;
                for nth in 0..width {
                    let index = verilog_constraints::index(port.offset, port.upto, width, nth)?;
                    if suffix == format!("[{index}]") {
                        position = Some(nth);
                        break;
                    }
                }
                position
            };
            if let Some(position) = position {
                let is_pool = matches!(interface.binding, TerminalBinding::Pool { .. });
                if !is_pool && clause.property == P::PreferredPort {
                    anyhow::bail!(
                        "port preference requires a selectable port pool, not an immutable pin map"
                    );
                }
                owns_pool |= is_pool;
                target = Some(PinTarget {
                    owner: owner.clone(),
                    interface: name.clone(),
                    position: Some(position),
                });
                break;
            }
        }
        let Some(pin) = target else {
            return Ok(None);
        };
        terms.insert(owner.clone(), (term, resolved.chain));
        components.insert(owner, bound.clone());
        pins.insert(clause.target.clone(), pin);
    }
    if !owns_pool && !(ranked && clauses.is_empty()) {
        return Ok(None);
    }
    if has_connector_position_on_pool(cx)? {
        return Ok(None);
    }

    let pool_budget = crate::build::bandwidth::candidate_budget().saturating_add(2);
    if clauses.is_empty() {
        let mut repeated_pool = false;
        let mut has_multi = false;
        for term in ids.keys() {
            let placements = ids.block(term).placements;
            if placements == 0 {
                continue;
            }
            let binding = cx.get::<Bound>(term)?;
            let Some(bound) = super::parts::bound_of(&binding) else {
                continue;
            };
            if bound
                .specification
                .interfaces
                .values()
                .any(|i| matches!(i.binding, TerminalBinding::Pool { .. }))
            {
                repeated_pool |= placements > 1;
                has_multi |= verilog_constraints::pool_has_multiple_matchings(&bound.specification);
                if has_multi && placements > pool_budget as u128 {
                    return Ok(None);
                }
            }
        }
        if !has_multi && repeated_pool {
            return Ok(None);
        }
    }

    if ranked {
        // Avoid enumerating unpinned repeated symmetric/singleton terms or unpinned
        // multi-choice terms whose placements alone exceed the candidate budget.
        let mut has_unpinned_block = false;
        let mut named = BTreeMap::<TermKey, u128>::new();
        for (term, _) in terms.values() {
            *named.entry(*term).or_default() += 1;
        }
        for term in ids.keys() {
            let copies = ids.block(term).placements;
            if copies == 0 || named.get(&term).copied().unwrap_or(0) == copies {
                continue;
            }
            let binding = cx.get::<Bound>(term)?;
            let Some(bound) = super::parts::bound_of(&binding) else {
                continue;
            };
            if !bound
                .specification
                .interfaces
                .values()
                .any(|i| matches!(i.binding, TerminalBinding::Pool { .. }))
            {
                continue;
            }
            let multi = verilog_constraints::pool_has_multiple_matchings(&bound.specification);
            let unpinned = named.get(&term).copied().unwrap_or(0) == 0;
            if unpinned
                && copies > 1
                && multi
                && spec_unpinned_pools_physically_symmetric(&bound.specification)?
                && !clauses.is_empty()
            {
                has_unpinned_block = true;
                break;
            }
            if copies > pool_budget as u128 && (multi || !clauses.is_empty()) {
                has_unpinned_block = true;
                break;
            }
        }
        if has_unpinned_block {
            return Ok(None);
        }
        include_unpinned_peers(cx, &mut terms, &mut components)?;
    }
    if terms.is_empty() {
        return Ok(None);
    }

    // The allocator checks each pinned owner's terminals independently. An
    // impossible placement is already a design error even when another
    // placement shares its definition and may need different bindings.
    let ordinal = if ranked {
        verilog_constraints::port_candidate_ordinal().unwrap_or_default()
    } else {
        0
    };
    let (_, observation) =
        verilog_constraints::select_named_pool_bindings(&components, &scoped.root, &pins, ordinal)?;
    if !ranked && observation.has_more {
        return Ok(None);
    }

    // Check completeness against the structural multiplicities before publishing a candidate.
    let mut named = BTreeMap::<TermKey, u128>::new();
    for (owner, (term, chain)) in &terms {
        let bound = &components[owner].specification;
        if !bound
            .interfaces
            .values()
            .any(|i| matches!(i.binding, TerminalBinding::Pool { .. }))
        {
            continue;
        }
        *named.entry(*term).or_default() += 1;
        if !ids.block(*term).cells.is_empty() {
            return Ok(None);
        }
        if !pool_scope(chain, bound.kind, ranked, |term| cx.kind(term))? {
            return Ok(None);
        }
    }
    for term in ids.keys().filter(|term| ids.block(*term).placements != 0) {
        let bound = cx.get::<Bound>(term)?;
        let Some(bound) = bound.as_ref().as_ref() else {
            continue;
        };
        let specification = &bound.specification;
        let pools: Vec<_> = specification
            .interfaces
            .values()
            .filter_map(|interface| match &interface.binding {
                TerminalBinding::Pool { allowed, .. } => Some((interface, allowed)),
                _ => None,
            })
            .collect();
        if pools.is_empty() {
            continue;
        }
        if named.get(&term) != Some(&ids.block(term).placements)
            || (!ranked && !specification.transceivers.is_empty())
        {
            return Ok(None);
        }
        for (interface, allowed) in pools {
            if interface.granularity != Granularity::Link {
                return Ok(None);
            }
            let mut signature = None;
            for name in allowed {
                let terminal = specification
                    .terminals
                    .iter()
                    .find(|terminal| terminal.id == *name)
                    .context("port pool names an undeclared terminal")?;
                if ranked && terminal.connector.is_none() {
                    return Ok(None);
                }
                let current = (
                    (!ranked).then_some(&terminal.modes),
                    (!ranked).then_some(&terminal.connector),
                    &terminal.topology_direction,
                );
                if terminal.lane_group.is_some()
                    || terminal.export.is_some()
                    || signature.is_some_and(|first| first != current)
                {
                    return Ok(None);
                }
                signature = Some(current);
            }
        }
    }

    let mut order = BTreeMap::<String, Interfaces>::new();
    for choice in &observation.choices {
        order
            .entry(choice.owner.clone())
            .or_default()
            .entry(choice.interface.clone())
            .or_default()
            .push(choice.terminal.clone());
    }
    let mut term_interfaces = BTreeMap::<TermKey, Interfaces>::new();
    let mut uniform_per_term = true;
    for (owner, interfaces) in &order {
        let term = terms[owner].0;
        if let Some(existing) = term_interfaces.get(&term) {
            if existing != interfaces {
                uniform_per_term = false;
                break;
            }
        } else {
            term_interfaces.insert(term, interfaces.clone());
        }
    }
    let specialized = !uniform_per_term
        || (!clauses.is_empty()
            && terms
                .values()
                .any(|(term, path)| path.len() != 1 || ids.block(*term).placements != 1));
    if specialized && !ranked {
        return Ok(None);
    }
    let selection = if specialized {
        Selection::Placed(
            order
                .into_iter()
                .map(|(owner, interfaces)| {
                    let path = terms[&owner]
                        .1
                        .iter()
                        .map(|(_, cell)| cell.index())
                        .collect();
                    (path, interfaces)
                })
                .collect(),
        )
    } else {
        Selection::Terms(term_interfaces)
    };
    Ok(Some((selection, observation)))
}

/// Choices are keyed by physical cable path, the same key used by network preferences.
#[derive(Default)]
pub(crate) struct CableChoices {
    pub(crate) modes: BTreeMap<String, verilog_constraints::ConfiguredCable>,
    pub(crate) assessments: Vec<verilog_constraints::PreferenceAssessment>,
    pub(crate) defaults: Vec<super::passive_requirements::DefaultModes>,
    pub(crate) grouped_paths_checked_in_order: bool,
}

fn strip_stock_preferences(constraints: &ConstraintSet) -> std::borrow::Cow<'_, ConstraintSet> {
    if constraints
        .obligations
        .iter()
        .any(|o| o.property == P::PreferredCableStock)
    {
        let mut filtered = constraints.clone();
        filtered
            .obligations
            .retain(|o| o.property != P::PreferredCableStock);
        std::borrow::Cow::Owned(filtered)
    } else {
        std::borrow::Cow::Borrowed(constraints)
    }
}

fn mates_cover_mode_targets(
    mate_cables: &std::collections::BTreeSet<String>,
    targets: &BTreeMap<String, std::collections::BTreeSet<String>>,
    constraints: &ConstraintSet,
    only_preferred: bool,
) -> bool {
    constraints.obligations.iter().all(|clause| {
        let relevant = clause.property == P::PreferredMode
            || (!only_preferred
                && clause.kind == ObjectKind::Net
                && super::passive_requirements::hard_requirement(clause.property));
        !relevant
            || targets.get(&clause.target).is_some_and(|cables| {
                !cables.is_empty() && cables.iter().all(|cable| mate_cables.contains(cable))
            })
    })
}

impl CableChoices {
    pub(super) fn check_realized(&self, cx: &BuildCx<'_>, constraints: &Evaluated) -> Result<()> {
        if !self.assessments.is_empty() {
            ensure!(
                !constraints.scoped.iter().any(|c| {
                    c.obligation.property == P::PreferredMode
                        || (c.obligation.kind == ObjectKind::Net
                            && super::passive_requirements::hard_requirement(c.obligation.property))
                }) && constraints
                    .root
                    .obligations
                    .iter()
                    .any(|o| o.property == P::PreferredMode)
                    && constraints
                        .root
                        .obligations
                        .iter()
                        .any(|o| matches!(o.property, P::PreferredPort | P::PhysicalPort)),
                "a cable mode assessment cannot decide unrelated requirements"
            );
        }
        self.check_modes(cx)?;
        let mode_root = strip_stock_preferences(&constraints.root);
        verilog_constraints::validate_persisted_preferences(
            &self.assessments,
            &mode_root,
            &Default::default(),
            &mode_targets(cx, &mode_root)?,
            &self.modes,
        )
    }

    pub(super) fn check_modes(&self, cx: &BuildCx<'_>) -> Result<()> {
        self.check_modes_in(cx, cx.ids().root())
    }

    pub(super) fn check_modes_in(&self, cx: &BuildCx<'_>, scope: TermKey) -> Result<()> {
        let modes = super::bandwidth::LinkModes::new(cx)?;
        let check = |term, chosen: &super::passive_requirements::CableModes| -> Result<()> {
            for (path, expected) in chosen {
                let at = super::constraints::resolve_from(cx, term, path)?
                    .context("assessed cable is absent")?;
                let (mode, rate) = modes
                    .single_mode(term_of(cx.ids(), &at.chain))
                    .context("assessed cable has no realized operating mode")?;
                ensure!(
                    mode == expected.mode && rate == expected.rate_bps,
                    "realized cable mode or rate differs from the selected configuration of {path}"
                );
            }
            Ok(())
        };
        check(scope, &self.modes)?;
        for default in &self.defaults {
            let term = cx
                .ids()
                .keys()
                .find(|&term| cx.ids().name(term) == default.definition)
                .context("unselected passive term has no realized definition")?;
            check(term, &default.modes)?;
        }
        Ok(())
    }
}

fn mode_targets(
    cx: &BuildCx<'_>,
    constraints: &ConstraintSet,
) -> Result<BTreeMap<String, std::collections::BTreeSet<String>>> {
    use super::constraints::selected_wire;
    use super::wiring::{climb_and_resolve, render_chain};
    let root = cx.ids().root();
    let mut targets = BTreeMap::new();
    for clause in constraints.obligations.iter().filter(|o| {
        o.property == P::PreferredMode
            || (o.kind == ObjectKind::Net
                && super::passive_requirements::hard_requirement(o.property))
    }) {
        if targets.contains_key(&clause.target) {
            continue;
        }
        let at = resolve(cx, &clause.target)?;
        let (term, chain, name) =
            at.as_ref()
                .map_or((root, &[][..], clause.target.as_str()), |at| {
                    (
                        term_of(cx.ids(), &at.chain),
                        at.chain.as_slice(),
                        at.tail.as_str(),
                    )
                });
        let wire = selected_wire(cx, term, name)
            .context("mode preference requires a named scalar wire")?;
        let (class, offset) = cx.design().nets.types[cx.ids().name(term)]
            .class_of_wire(wire)
            .context("mode target has no wire class")?;
        let cells: Vec<_> = chain.iter().map(|&(_, cell)| cell).collect();
        let ends = climb_and_resolve(cx, root, &cells, cells.len(), LocalNet(class), offset)?;
        let paths = ends
            .into_iter()
            .filter(|e| e.kind == ComponentKind::Cable)
            .map(|e| render_chain(cx, root, &e.leaf.chain))
            .collect();
        targets.insert(clause.target.clone(), paths);
    }
    Ok(targets)
}

pub(crate) enum PortRackRejection {
    Rack(anyhow::Error),
    Reach(anyhow::Error),
}

fn check_modes(
    mates: &[mating::Mating],
    choices: &[verilog_constraints::PortChoice],
    components: &crate::verilog::BoundComponents,
    catalog: &crate::verilog_harness::Catalog,
    constraints: &ConstraintSet,
    objectives: &[String],
    net_cables: BTreeMap<String, std::collections::BTreeSet<String>>,
) -> Result<Result<CableChoices, anyhow::Error>> {
    let selection = verilog_constraints::CableModeConstraints::new(constraints, objectives);
    let mut network = verilog_constraints::NetworkContext {
        net_cables,
        ..Default::default()
    };
    let mut mode_failure = None;
    if let Err(error) = mating::check(
        mates,
        choices,
        components,
        catalog,
        |path, bound, compatible| {
            let (length, unknown) = crate::verilog_cable_rows::cable_length(path, bound)?;
            let candidates = crate::verilog::cable_candidates_of(bound, compatible, length);
            let configured = match selection.select_with(
                path,
                &candidates,
                &network.net_cables,
                unknown.as_deref(),
            ) {
                Ok(configured) => configured,
                Err(error) => {
                    mode_failure = Some(error);
                    return Err(anyhow::anyhow!("mode check rejected"));
                }
            };
            network.cables.insert(path.to_owned(), configured);
            Ok(())
        },
    ) {
        return match mode_failure {
            Some(mode_err) => Ok(Err(mode_err)),
            None => Err(error),
        };
    }
    let mode_constraints = strip_stock_preferences(constraints);
    match verilog_constraints::assess_preferences(&mode_constraints, &network, components) {
        Ok(assessments) => Ok(Ok(CableChoices {
            assessments,
            modes: network.cables,
            defaults: Vec::new(),
            grouped_paths_checked_in_order: false,
        })),
        Err(error) => Ok(Err(error)),
    }
}

/// Prove that each selected slot of the ranked candidate is on one direct
/// scalar cable and check the connectors in the same order as flat lowering.
pub(crate) fn ranked_wiring(
    cx: &BuildCx<'_>,
    choices: &[crate::verilog_constraints::PortChoice],
    objectives: &[String],
    skip_modes: bool,
    defer_mode_rejection: bool,
) -> Result<(PoolWiring, CableChoices, Option<anyhow::Error>)> {
    let ids = cx.ids();
    let root = ids.root();
    let mut wiring = PoolWiring::new();
    let mut peers = BTreeMap::new();
    let mut components = crate::verilog::BoundComponents::new();
    for (slot, choice) in choices.iter().enumerate() {
        let at = resolve(cx, &choice.owner)?.context("ranked pool owner is missing")?;
        ensure!(at.tail.is_empty(), "ranked pool owner is missing");
        let &(parent, cell) = at
            .chain
            .last()
            .context("ranked pool owner is outside the supported export scope")?;
        let term = ids.child(parent, cell);
        let bound = cx.get::<Bound>(term)?;
        let bound = bound
            .as_ref()
            .as_ref()
            .context("ranked pool has no specification")?;
        components
            .entry(choice.owner.clone())
            .or_insert_with(|| bound.clone());
        let spec = &bound.specification;
        let pin = spec
            .terminals
            .iter()
            .position(|pin| pin.id == choice.terminal)
            .context("ranked pool selected an undeclared terminal")?;
        let pin = LocalPin(u32::try_from(pin)?);
        let (net, offset) = cx
            .get::<Pins>(parent)?
            .net_of_pin(cell, pin)
            .context("ranked pool slot has no exact declaring net")?;
        let cells: Vec<_> = at.chain.iter().map(|&(_, cell)| cell).collect();
        let (exposed, exposed_pin) = if spec.kind == ComponentKind::NicController {
            let mut depth = at.chain.len();
            loop {
                depth = depth
                    .checked_sub(1)
                    .context("ranked pool slot has no computer export")?;
                let (step_parent, _) = at.chain[depth];
                match cx.kind(step_parent)? {
                    None => continue,
                    Some(ComponentKind::Computer) => break,
                    Some(_) => anyhow::bail!("ranked pool export crosses a non-computer boundary"),
                }
            }
            let (computer_term, _) = at.chain[depth];
            let exports = cx.exports(computer_term)?;
            let boundary_pin = export_pin(&exports, &cells[depth..], pin)?;
            (&cells[..depth], boundary_pin)
        } else {
            (cells.as_slice(), pin)
        };
        let attached = pin_attachments(
            cx,
            exposed,
            exposed_pin,
            "ranked pool slot has no exact root net",
        )?;
        ensure!(
            attached
                .iter()
                .any(|(path, terminal)| path.as_slice() == exposed && *terminal == exposed_pin)
                && attached
                    .iter()
                    .any(|(path, terminal)| path == &cells && *terminal == pin),
            "ranked pool slot wiring differs"
        );
        let cable = mating::cable_on_net(&attached, |path| {
            let term = path.iter().fold(root, |term, &cell| ids.child(term, cell));
            Ok(cx.kind(term)? == Some(ComponentKind::Cable))
        })?;
        ensure!(
            peers.insert(cable, slot).is_none(),
            "a ranked pool repeats the same terminal"
        );
        let port = &cx.design().modules[ids.name(term)].ports[&choice.interface];
        let slots = wiring
            .entry(choice.owner.clone())
            .or_default()
            .entry(choice.interface.clone())
            .or_insert_with(|| PortSlots {
                offset: port.offset,
                upto: port.upto,
                nets: Vec::new(),
            });
        ensure!(
            slots.nets.len() == choice.position,
            "ranked pool slots are out of HDL order"
        );
        slots.nets.push((net.0, offset));
    }
    let bound = |term| {
        cx.get::<Bound>(term)?
            .as_ref()
            .clone()
            .context("ranked pool peer has no specification")
    };
    let mates = mating::physical_cables(
        &peers,
        |chain| {
            let term = chain.iter().fold(root, |term, &cell| ids.child(term, cell));
            let map = cx.get::<CableMap>(term)?;
            let map = map
                .as_ref()
                .as_ref()
                .context("ranked pool has no direct cable peers")?;
            ensure!(
                !map.harness && map.ends.len() == 2 && map.ends.iter().all(|end| end.len() == 1),
                "ranked pool requires a direct two-ended scalar cable"
            );
            Ok(mating::Cable {
                path: wiring::render_chain(cx, root, chain),
                bound: bound(term)?,
                pins: [map.ends[0][0], map.ends[1][0]],
            })
        },
        |chain, pin| {
            let attached = pin_attachments(
                cx,
                chain,
                pin,
                "ranked pool cable face has no exact root net",
            )?;
            mating::physical_peer(
                root,
                chain,
                pin,
                attached,
                |t, c| Ok(ids.child(t, c)),
                bound,
                |t, pin| {
                    let mut cur_term = t;
                    let mut cur_pin = pin;
                    let mut full_below = Vec::new();
                    loop {
                        let (below, inner) = cx
                            .exports(cur_term)?
                            .get(&cur_pin.0)
                            .cloned()
                            .context("ranked pool peer has no declared export")?;
                        anyhow::ensure!(!below.is_empty(), "ranked port export has an empty path");
                        for &step in &below {
                            cur_term = ids.child(cur_term, step);
                        }
                        full_below.extend(below);
                        cur_pin = inner;
                        if cx.get::<Bound>(cur_term)?.is_some() {
                            return Ok((full_below, cur_pin));
                        }
                    }
                },
                |path| Ok(wiring::render_chain(cx, root, path)),
            )
        },
    )?;
    let catalog = cx.catalog()?;
    let ranks_mode = objectives.iter().any(|o| o == "RT_PREFERRED_MODE");
    let has_hard_net_modes = cx.scoped().is_some_and(|s| {
        s.root.obligations.iter().any(|o| {
            o.kind == ObjectKind::Net && super::passive_requirements::hard_requirement(o.property)
        })
    });
    let mate_cables: std::collections::BTreeSet<String> = peers
        .keys()
        .map(|(chain, _)| wiring::render_chain(cx, root, chain))
        .collect();
    let mut cached_targets = None;
    let check_pool_modes = if skip_modes {
        false
    } else if port_mode_objectives(objectives) {
        let constraints = &cx
            .scoped()
            .context("missing authored cable preferences")?
            .root;
        let targets = mode_targets(cx, constraints)?;
        let covered = mates_cover_mode_targets(&mate_cables, &targets, constraints, true);
        if covered {
            cached_targets = Some((constraints, targets));
        }
        covered
    } else {
        !ranks_mode && has_hard_net_modes
    };
    let (modes, deferred_mode) = if check_pool_modes {
        let (constraints, targets) = match cached_targets {
            Some(ready) => ready,
            None => {
                let constraints = &cx
                    .scoped()
                    .context("missing authored cable preferences")?
                    .root;
                (constraints, mode_targets(cx, constraints)?)
            }
        };
        match check_modes(
            &mates,
            choices,
            &components,
            &catalog,
            constraints,
            objectives,
            targets,
        )? {
            Ok(modes) => (modes, None),
            Err(error)
                if defer_mode_rejection
                    && error.is::<crate::verilog_constraints::ConstraintRejection>() =>
            {
                (CableChoices::default(), Some(error))
            }
            Err(error) => return Err(error),
        }
    } else {
        mating::check(&mates, choices, &components, &catalog, |_, _, _| Ok(()))?;
        (CableChoices::default(), None)
    };
    Ok((wiring, modes, deferred_mode))
}

fn pin_attachments(
    cx: &BuildCx<'_>,
    chain: &[LocalCell],
    pin: LocalPin,
    missing_net: &'static str,
) -> Result<Vec<(Vec<LocalCell>, LocalPin)>> {
    let (&cell, ancestors) = chain
        .split_last()
        .context("ranked pool terminal has no placed owner")?;
    let ids = cx.ids();
    let root = ids.root();
    let owner = ancestors
        .iter()
        .fold(root, |term, &cell| ids.child(term, cell));
    let (net, offset) = cx
        .get::<Pins>(owner)?
        .net_of_pin(cell, pin)
        .context(missing_net)?;
    wiring::climb_and_resolve_pins(cx, root, ancestors, net, offset)
}

fn export_pin(exports: &ExportMap, chain: &[LocalCell], terminal: LocalPin) -> Result<LocalPin> {
    let mut matching = exports.iter().filter_map(|(port, (cells, pin))| {
        (cells.as_slice() == chain && *pin == terminal).then_some(LocalPin(*port))
    });
    let first = matching
        .next()
        .context("ranked pool slot has no fixed wrapper export")?;
    ensure!(
        matching.next().is_none(),
        "ranked pool slot has multiple fixed wrapper exports"
    );
    Ok(first)
}

fn net_pins(
    pins: &PinsOf,
    net: LocalNet,
    offset: u64,
    count: usize,
) -> Result<BTreeMap<LocalCell, LocalPin>> {
    ensure!(
        (net.0 as usize) < pins.nets.len(),
        "ranked port wiring names a missing net"
    );
    let mut attached = BTreeMap::new();
    for end in pins.ends_covering(net, offset) {
        let End::Part { cell, pin } = end.end else {
            continue;
        };
        let pin = pin
            .0
            .checked_add(u32::try_from(offset - end.offset)?)
            .context("ranked port slot pin overflow")?;
        ensure!(
            attached.insert(cell, LocalPin(pin)).is_none(),
            "ranked port slot repeats a physical cell"
        );
    }
    ensure!(
        attached.len() == count,
        "ranked port slot has no exact physical peers"
    );
    Ok(attached)
}

pub(crate) struct SavedPoolOwner {
    pub scope: Chain,
    pub declaring: TermKey,
    pub cell: LocalCell,
    pub wrapper: Option<(LocalCell, Vec<LocalCell>, PinsOf, ExportMap)>,
}

/// Recheck the pool domains, authored pin/bit coordinates and actual terminal
/// on each selected slot's saved root net before accepting the candidate log.
#[allow(clippy::too_many_arguments)]
pub(crate) fn verify_saved(
    wiring: PoolWiring,
    saved_resolution: &crate::model_store::resolution_ranks::SavedResolution,
    constraints: &fabric_verilog::constraints::ConstraintSet,
    scope_pins: &BTreeMap<TermKey, PinsOf>,
    owners: &BTreeMap<String, SavedPoolOwner>,
    components: &crate::verilog::BoundComponents,
    warnings: usize,
    accepts_warnings: bool,
    accepts_isolation: bool,
    selected_isolation: usize,
    with_racks: bool,
    catalog: &crate::verilog_harness::Catalog,
    mode_targets: Option<BTreeMap<String, std::collections::BTreeSet<String>>>,
    proofs: &mut crate::model_store::RejectionProofs,
    mut rack_rejection: impl FnMut(
        &[verilog_constraints::PortChoice],
        &[crate::verilog_placement_choice::PlacementChoice],
    ) -> Result<Option<PortRackRejection>>,
    check_selected_modes: impl FnOnce(&CableChoices) -> Result<()>,
    cable_on_net: impl Fn(
        &SavedPoolOwner,
        LocalNet,
        u64,
        &[(Vec<LocalCell>, LocalPin)],
    ) -> Result<(Vec<LocalCell>, LocalPin)>,
    cable_at: impl Fn(&[LocalCell]) -> Result<mating::Cable>,
    peer_at: impl Fn(&[LocalCell], LocalPin) -> Result<Vec<mating::PeerPin>>,
) -> Result<bool> {
    use crate::verilog_constraints::{index, select_named_pool_bindings};

    let resolution = saved_resolution.evidence();
    let first_clean = resolution.objectives.is_empty();
    let has_port_objective = resolution
        .objectives
        .iter()
        .any(|objective| objective == "RT_PREFERRED_PORT");
    let has_preferred_clause = constraints
        .obligations
        .iter()
        .any(|clause| clause.property == P::PreferredPort && clause.kind == ObjectKind::Pin);
    ensure!(
        !wiring.is_empty() && (!has_preferred_clause || has_port_objective),
        "ranked port search lacks its authored objective or wiring"
    );
    let mut targets = BTreeMap::new();
    let mut realized = Vec::new();
    let mut peers = BTreeMap::new();
    for (owner, bound) in components {
        let by_port = &wiring[owner];
        let spec = &bound.specification;
        let scope = &owners[owner];
        let pools: Vec<_> = spec
            .interfaces
            .iter()
            .filter_map(|(name, interface)| {
                if let TerminalBinding::Pool { width, .. } = &interface.binding {
                    Some((name, *width))
                } else {
                    None
                }
            })
            .collect();
        ensure!(
            pools.len() == by_port.len(),
            "ranked port wiring does not cover all declared pools"
        );
        for (interface, width) in pools {
            let slots = by_port
                .get(interface)
                .context("ranked port wiring omits a declared interface")?;
            ensure!(
                slots.nets.len() == width,
                "ranked port wiring omits a declared bit"
            );
            let path = format!("{owner}/{}", escape(interface));
            for (position, &(net, offset)) in slots.nets.iter().enumerate() {
                let bit = index(slots.offset, slots.upto, width, position)?;
                let target = PinTarget {
                    owner: owner.clone(),
                    interface: interface.clone(),
                    position: Some(position),
                };
                if width == 1 {
                    targets.insert(path.clone(), target.clone());
                }
                targets.insert(format!("{path}[{bit}]"), target);
                let declaring = scope_pins
                    .get(&scope.declaring)
                    .context("ranked pool lacks its declaring nets")?;
                let mut required = Vec::new();
                let mut path: Vec<_> = scope.scope.iter().map(|&(_, cell)| cell).collect();
                let (pin, cable_net, cable_offset) =
                    if let Some((outer, wrapper_chain, local_pins, exports)) = &scope.wrapper {
                        let pin = net_pins(local_pins, LocalNet(net), offset, 1)?
                            .remove(&scope.cell)
                            .context("ranked port slot has no realized terminal")?;
                        let boundary = export_pin(exports, wrapper_chain, pin)?;
                        let (net, offset) = declaring
                            .net_of_pin(*outer, boundary)
                            .context("ranked pool export has no exact declaring net")?;
                        path.push(*outer);
                        required.push((path.clone(), boundary));
                        path.extend_from_slice(wrapper_chain);
                        (pin, net, offset)
                    } else {
                        ensure!(
                            (net as usize) < declaring.nets.len(),
                            "ranked port wiring names a missing net"
                        );
                        let pins = declaring.ends_covering(LocalNet(net), offset);
                        let mut matches = pins.iter().filter_map(|entry| match entry.end {
                            End::Part { cell, pin } if cell == scope.cell => {
                                Some((pin, entry.offset))
                            }
                            _ => None,
                        });
                        let (start, first) = matches
                            .next()
                            .context("ranked port slot has no realized terminal")?;
                        ensure!(
                            matches.next().is_none(),
                            "ranked port slot repeats a physical cell"
                        );
                        let pin = LocalPin(
                            start
                                .0
                                .checked_add(u32::try_from(offset - first)?)
                                .context("ranked port slot pin overflow")?,
                        );
                        path.push(scope.cell);
                        (pin, LocalNet(net), offset)
                    };
                required.push((path, pin));
                let cable = cable_on_net(scope, cable_net, cable_offset, &required)?;
                ensure!(
                    peers.insert(cable, realized.len()).is_none(),
                    "ranked port wiring repeats a cable terminal"
                );
                let terminal = &spec
                    .terminals
                    .get(pin.0 as usize)
                    .context("ranked port slot names an undeclared terminal")?
                    .id;
                realized.push((
                    owner.as_str(),
                    interface.as_str(),
                    position,
                    terminal.as_str(),
                ));
            }
        }
    }
    ensure!(
        resolution
            .selected_ports
            .iter()
            .map(|choice| (
                choice.owner.as_str(),
                choice.interface.as_str(),
                choice.position,
                choice.terminal.as_str()
            ))
            .eq(realized),
        "persisted port selection differs from realized net wiring"
    );
    let mates = mating::physical_cables(&peers, &cable_at, peer_at)?;
    let mate_cables: std::collections::BTreeSet<String> = peers
        .keys()
        .map(|(chain, _)| Ok(cable_at(chain)?.path))
        .collect::<Result<_>>()?;
    let pool_checks_modes = mode_targets
        .as_ref()
        .is_some_and(|targets| mates_cover_mode_targets(&mate_cables, targets, constraints, true));
    let hard_mate_modes = (!pool_checks_modes)
        .then(|| {
            let targets = mode_targets.as_ref()?;
            let obligations: Vec<_> = constraints
                .obligations
                .iter()
                .filter(|clause| {
                    clause.kind == ObjectKind::Net
                        && super::passive_requirements::hard_requirement(clause.property)
                        && targets.get(&clause.target).is_some_and(|cables| {
                            !cables.is_empty() && cables.iter().all(|c| mate_cables.contains(c))
                        })
                })
                .cloned()
                .collect();
            if obligations.is_empty() {
                return None;
            }
            let hard_targets = obligations
                .iter()
                .filter_map(|o| {
                    targets
                        .get(&o.target)
                        .map(|cables| (o.target.clone(), cables.clone()))
                })
                .collect::<BTreeMap<_, _>>();
            let mut hard_constraints = constraints.clone();
            hard_constraints.obligations = obligations;
            Some((hard_constraints, hard_targets))
        })
        .flatten();
    let has_non_mate_mode_targets = mode_targets.as_ref().is_some_and(|targets| {
        !mates_cover_mode_targets(&mate_cables, targets, constraints, false)
    });
    let mut more = true;
    let mut selected_assessments = None;
    let mut selected_modes = None;
    let mut finished = false;
    let optimum = saved_resolution
        .canonical_optimum()
        .context("ranked port search has no feasible candidate")?;
    let rack_count = if with_racks {
        crate::verilog_placement_choice::saved_candidate(constraints, 0)?.1
    } else {
        1
    };
    let port_axis = resolution
        .objectives
        .iter()
        .position(|objective| objective == "RT_PREFERRED_PORT");
    let mode_axis = resolution
        .objectives
        .iter()
        .position(|objective| objective == "RT_PREFERRED_MODE");
    let rack_axis = resolution
        .objectives
        .iter()
        .position(|objective| objective == "RT_PREFERRED_RACK_U");
    let selected_candidates: Vec<_> = resolution
        .candidates
        .iter()
        .enumerate()
        .filter(|(_, outcome)| outcome.parameters == resolution.selected)
        .collect();
    ensure!(
        !selected_candidates.is_empty(),
        "ranked port resolution omits the selected parameter group"
    );
    ensure!(
        !with_racks || selected_candidates.len() % rack_count == 0,
        "ranked port resolution omits an authored rack placement"
    );
    for outcome in &resolution.candidates {
        if outcome.parameters == resolution.selected {
            continue;
        }
        if outcome.feasible {
            ensure!(
                !(first_clean
                    && outcome.isolation_findings == 0
                    && outcome.constraint_warnings == 0),
                "unranked port resolution contains a clean candidate before the selected parameter"
            );
            ensure!(
                outcome.rejection.is_none()
                    && outcome.constraint_failure.is_none()
                    && outcome
                        .objective_ranks
                        .as_ref()
                        .is_some_and(|ranks| ranks.len() == resolution.objectives.len())
                    && (outcome.isolation_findings == 0 || accepts_isolation)
                    && (outcome.constraint_warnings == 0 || accepts_warnings),
                "persisted port candidate has inconsistent feasible ranks"
            );
        } else {
            ensure!(
                outcome.rejection.is_some()
                    && outcome.objective_ranks.is_none()
                    && outcome.isolation_findings == 0
                    && outcome.constraint_warnings == 0,
                "persisted rejected port has inconsistent evidence"
            );
            if let Some(failure) = &outcome.constraint_failure {
                failure.validate()?;
            } else {
                ensure!(
                    outcome
                        .rejection
                        .as_deref()
                        .is_some_and(|r| r.starts_with("library precondition ")),
                    "rejected port lacks typed evidence"
                );
            }
        }
    }
    let mut isolation_by_ports: BTreeMap<&[verilog_constraints::PortChoice], usize> =
        BTreeMap::new();
    let mut warnings_by_ports: BTreeMap<&[verilog_constraints::PortChoice], usize> =
        BTreeMap::new();
    let mut port_ordinal = 0usize;
    let mut rack_ordinal = 0usize;
    let mut current_port: Option<verilog_constraints::PortObservation> = None;
    let has_required_route = constraints.obligations.iter().any(|c| {
        c.property == P::RequiredRoute
            && matches!(
                &c.value,
                fabric_verilog::constraints::ConstraintValue::Alternatives(v) if !v.is_empty()
            )
    }) || selected_candidates
        .iter()
        .any(|(_, c)| !c.routes.is_empty());
    let has_mode_constraints = mode_targets.is_some()
        || constraints.obligations.iter().any(|c| {
            c.kind == ObjectKind::Net
                && (c.property == P::PreferredMode
                    || super::passive_requirements::hard_requirement(c.property))
        });
    let may_reject_outside_ports = resolution.objectives.iter().any(|objective| {
        !matches!(
            objective.as_str(),
            "RT_PREFERRED_PORT" | "RT_PREFERRED_MODE" | "RT_PREFERRED_RACK_U"
        )
    }) || resolution.candidates.iter().any(|candidate| {
        !candidate.routes.is_empty() || (!with_racks && !candidate.placements.is_empty())
    }) || constraints.obligations.iter().any(|c| {
        c.property == P::AllowedCableStock
            && matches!(
                &c.value,
                fabric_verilog::constraints::ConstraintValue::Alternatives(v) if v.len() > 1
            )
    }) || (has_mode_constraints && !pool_checks_modes)
        || has_non_mate_mode_targets
        || has_required_route;
    for &(cand_index, outcome) in &selected_candidates {
        ensure!(
            !finished,
            "unranked port resolution contains a candidate after the first clean matching"
        );
        let expected = match &current_port {
            Some(obs) if outcome.ports == obs.choices => {
                if with_racks {
                    rack_ordinal = (rack_ordinal + 1) % rack_count;
                }
                obs.clone()
            }
            _ => {
                ensure!(more, "ranked port resolution contains surplus candidates");
                let next_ordinal = if current_port.is_none() {
                    0
                } else {
                    port_ordinal + 1
                };
                let (_, obs) =
                    select_named_pool_bindings(components, constraints, &targets, next_ordinal)?;
                port_ordinal = next_ordinal;
                rack_ordinal = 0;
                more = obs.has_more;
                ensure!(
                    outcome.ports == obs.choices,
                    "persisted port candidate differs from authored matching order"
                );
                current_port = Some(obs.clone());
                obs
            }
        };
        let rack = if with_racks {
            crate::verilog_placement_choice::saved_candidate(constraints, rack_ordinal)?.0
        } else {
            Default::default()
        };
        if with_racks {
            ensure!(
                outcome.placements == rack.choices,
                "persisted port candidate differs from authored matching order"
            );
        }
        ensure!(
            outcome.isolation_findings == 0 || (outcome.feasible && accepts_isolation),
            "persisted port candidate carries invalid isolation findings"
        );
        enum VerifyOutcome {
            Ok(CableChoices),
            Port(anyhow::Error),
            Mode(anyhow::Error),
            Rack(anyhow::Error),
            Reach(anyhow::Error),
        }
        let outcome_step = if pool_checks_modes {
            let targets = mode_targets
                .as_ref()
                .expect("pool_checks_modes requires mode_targets");
            match check_modes(
                &mates,
                &expected.choices,
                components,
                catalog,
                constraints,
                &resolution.objectives,
                targets.clone(),
            ) {
                Ok(Ok(choices)) => VerifyOutcome::Ok(choices),
                Ok(Err(error)) => VerifyOutcome::Mode(error),
                Err(error) => VerifyOutcome::Port(error),
            }
        } else {
            match mating::check(&mates, &expected.choices, components, catalog, |_, _, _| {
                Ok(())
            }) {
                Err(error) => VerifyOutcome::Port(error),
                Ok(()) => {
                    if let Some((hard_constraints, hard_targets)) = &hard_mate_modes {
                        match check_modes(
                            &mates,
                            &expected.choices,
                            components,
                            catalog,
                            hard_constraints,
                            &[],
                            hard_targets.clone(),
                        ) {
                            Ok(Ok(_)) => VerifyOutcome::Ok(CableChoices::default()),
                            Ok(Err(error)) => VerifyOutcome::Mode(error),
                            Err(error) => VerifyOutcome::Port(error),
                        }
                    } else {
                        VerifyOutcome::Ok(CableChoices::default())
                    }
                }
            }
        };
        let outcome_step = match outcome_step {
            VerifyOutcome::Ok(choices) if with_racks => {
                match rack_rejection(&expected.choices, &rack.choices)? {
                    Some(PortRackRejection::Rack(error)) => VerifyOutcome::Rack(error),
                    Some(PortRackRejection::Reach(error)) => VerifyOutcome::Reach(error),
                    None => VerifyOutcome::Ok(choices),
                }
            }
            other => other,
        };
        let choices = match outcome_step {
            VerifyOutcome::Ok(choices) => Some(choices),
            VerifyOutcome::Port(error) => {
                let failure = error
                    .downcast_ref::<crate::verilog_constraints::ConstraintRejection>()
                    .context("ranked candidate physical wiring is incomplete")?;
                ensure!(
                    !outcome.feasible
                        && outcome.constraint_failure.as_ref() == Some(&failure.0)
                        && outcome.rejection.as_deref() == Some(&format!("{error:#}")),
                    "persisted port candidate differs from its physical feasibility: {error:#}"
                );
                proofs
                    .port
                    .insert(cand_index, (format!("{error:#}"), failure.0.clone()));
                None
            }
            VerifyOutcome::Mode(error) => {
                let failure = error
                    .downcast_ref::<crate::verilog_constraints::ConstraintRejection>()
                    .context("ranked candidate physical wiring is incomplete")?;
                ensure!(
                    !outcome.feasible
                        && outcome.constraint_failure.as_ref() == Some(&failure.0)
                        && outcome.rejection.as_deref() == Some(&format!("{error:#}")),
                    "persisted port candidate differs from its physical feasibility: {error:#}"
                );
                proofs
                    .mode
                    .insert(cand_index, (format!("{error:#}"), failure.0.clone()));
                None
            }
            VerifyOutcome::Rack(error) => {
                let failure = error
                    .downcast_ref::<crate::verilog_constraints::ConstraintRejection>()
                    .context("ranked candidate physical wiring is incomplete")?;
                ensure!(
                    !outcome.feasible
                        && outcome.constraint_failure.as_ref() == Some(&failure.0)
                        && outcome.rejection.as_deref() == Some(&format!("{error:#}")),
                    "persisted port candidate differs from its physical feasibility: {error:#}"
                );
                proofs
                    .rack
                    .insert(cand_index, (format!("{error:#}"), failure.0.clone()));
                None
            }
            VerifyOutcome::Reach(error) => {
                let failure = error
                    .downcast_ref::<crate::verilog_constraints::ConstraintRejection>()
                    .context("ranked candidate physical wiring is incomplete")?;
                if outcome.routes.is_empty() && !has_required_route {
                    ensure!(
                        !outcome.feasible
                            && outcome.constraint_failure.as_ref() == Some(&failure.0)
                            && outcome.rejection.as_deref() == Some(&format!("{error:#}")),
                        "persisted port candidate differs from its physical feasibility: {error:#}"
                    );
                }
                proofs
                    .reach
                    .insert(cand_index, (format!("{error:#}"), failure.0.clone()));
                None
            }
        };
        if let Some(choices) = choices {
            if outcome.feasible {
                let outcome_ranks = outcome
                    .objective_ranks
                    .as_ref()
                    .context("feasible port candidate lacks objective ranks")?;
                ensure!(
                    outcome_ranks.len() == resolution.objectives.len()
                        && outcome.rejection.is_none()
                        && outcome.constraint_failure.is_none()
                        && (outcome.constraint_warnings == 0 || accepts_warnings),
                    "persisted port rank differs from its authored preference"
                );
                if outcome.ports == optimum.ports {
                    ensure!(
                        outcome.isolation_findings == selected_isolation,
                        "persisted port candidate carries invalid isolation findings"
                    );
                }
                if let Some(&prev) = isolation_by_ports.get(outcome.ports.as_slice()) {
                    ensure!(
                        outcome.isolation_findings == prev,
                        "persisted port candidate carries inconsistent isolation findings"
                    );
                } else {
                    isolation_by_ports.insert(outcome.ports.as_slice(), outcome.isolation_findings);
                }
                if !may_reject_outside_ports {
                    if outcome.ports == optimum.ports {
                        ensure!(
                            outcome.constraint_warnings == warnings,
                            "persisted port candidate carries invalid constraint warnings"
                        );
                    }
                    if let Some(&prev) = warnings_by_ports.get(outcome.ports.as_slice()) {
                        ensure!(
                            outcome.constraint_warnings == prev,
                            "persisted port candidate carries inconsistent constraint warnings"
                        );
                    } else {
                        warnings_by_ports
                            .insert(outcome.ports.as_slice(), outcome.constraint_warnings);
                    }
                }
                if let Some(axis) = port_axis {
                    let port_ranks: Vec<u64> =
                        expected.assessments.iter().map(|a| a.rank).collect();
                    ensure!(
                        outcome_ranks.get(axis) == Some(&port_ranks),
                        "persisted port rank differs from its authored preference"
                    );
                }
                if pool_checks_modes {
                    if let Some(axis) = mode_axis {
                        let mode_ranks: Vec<u64> =
                            choices.assessments.iter().map(|a| a.rank).collect();
                        ensure!(
                            outcome_ranks.get(axis) == Some(&mode_ranks),
                            "persisted port rank differs from its authored preference"
                        );
                    }
                    if std::ptr::eq(optimum, outcome) {
                        selected_modes = Some(choices);
                    }
                }
                if with_racks {
                    if let Some(axis) = rack_axis {
                        let rack_ranks: Vec<u64> =
                            rack.assessments.iter().map(|a| a.rank).collect();
                        ensure!(
                            outcome_ranks.get(axis) == Some(&rack_ranks),
                            "persisted port rank differs from its authored preference"
                        );
                    }
                }
                finished = first_clean
                    && outcome.isolation_findings == 0
                    && outcome.constraint_warnings == 0;
            } else {
                ensure!(
                    may_reject_outside_ports
                        && outcome.rejection.is_some()
                        && outcome.objective_ranks.is_none()
                        && outcome.constraint_warnings == 0,
                    "persisted port candidate differs from its physical feasibility"
                );
                ensure!(
                    !(outcome.placements.is_empty()
                        && outcome.routes.is_empty()
                        && has_required_route
                        && !has_mode_constraints),
                    "persisted port candidate differs from its physical feasibility"
                );
                outcome
                    .constraint_failure
                    .as_ref()
                    .context("rejected port lacks typed evidence")?
                    .validate()?;
            }
        } else {
            ensure!(
                !outcome.feasible
                    && outcome.rejection.is_some()
                    && outcome.objective_ranks.is_none()
                    && outcome.constraint_warnings == 0,
                "persisted rejected port has inconsistent evidence"
            );
            outcome
                .constraint_failure
                .as_ref()
                .context("rejected port lacks typed evidence")?
                .validate()?;
        }
        if std::ptr::eq(optimum, outcome) {
            selected_assessments = Some(expected.assessments);
        }
    }
    ensure!(
        finished || !more,
        "ranked port resolution omits an authored matching"
    );
    if let Some(modes) = selected_modes {
        check_selected_modes(&modes)?;
    }
    ensure!(
        optimum.ports == resolution.selected_ports
            && optimum.isolation_findings == selected_isolation
            && optimum.constraint_warnings == warnings
            && selected_assessments.as_ref() == Some(&resolution.port_preference_assessments),
        "persisted port selection differs from the recorded canonical optimum"
    );
    Ok(pool_checks_modes)
}

#[cfg(test)]
mod tests {
    use super::{spec_unpinned_pools_physically_symmetric, verilog_constraints};
    use fabric_verilog::specification::SpecificationRegistry;
    use serde_json::json;

    #[test]
    fn symmetric_transceiver_pool_vs_asymmetric_pitch_pool_pa0_200_pa1_0() {
        let source = json!({"title":"Fixture","reference":"fixture","revision":"1"});
        let mode100 = json!({
            "id": "eth100", "generation": 1, "protocol": "ethernet",
            "rate_bps": {"literal": 100_000_000_000u64}, "lanes": {"literal": 1}
        });
        let mode200 = json!({
            "id": "eth200", "generation": 1, "protocol": "ethernet",
            "rate_bps": {"literal": 200_000_000_000u64}, "lanes": {"literal": 1}
        });
        let specs = json!({
            "format": "computwin.specifications.v1",
            "components": [
                {"id":"fx.sym_xcvr.v1","revision":"1","kind":"switch","switch_tier":"leaf","source":source,"modes":[mode100.clone()],
                 "interfaces":{"p_a":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["pa0","pa1"]}}},
                 "terminals":[
                     {"id":"pa0","logical_index":0,"connector":"LcDuplex","modes":["eth100"]},
                     {"id":"pa1","logical_index":1,"connector":"LcDuplex","modes":["eth100"]}
                 ],
                 "port_geometry":[
                     {"face":"front","terminals":["pa0"],"x_mm":"0","y_mm":"10","x_pitch_mm":"0"},
                     {"face":"front","terminals":["pa1"],"x_mm":"0","y_mm":"10","x_pitch_mm":"0"}
                 ],
                 "port_capacity_partitions":[{
                     "id":"cage0","form_factor":"QSFP28","capacity_bps":100_000_000_000u64,
                     "slices":[{"terminal":"pa0","capacity_bps":100_000_000_000u64}],
                     "lane_mapping_unknown":"fixture"
                 }],
                 "transceivers":[{"id":"xcvr0","partition":"cage0","port_index":0,"catalog_ref":"fx-100g"}],
                 "facts":{"rack_units":{"value":{"literal":1},"unit":"rack_units"}}},
                {"id":"fx.asym_pitch.v1","revision":"1","kind":"switch","switch_tier":"leaf","source":source,"modes":[mode100.clone()],
                 "interfaces":{"p_a":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["pa0","pa1"]}}},
                 "terminals":[
                     {"id":"pa0","logical_index":0,"connector":"LcDuplex","modes":["eth100"]},
                     {"id":"pa1","logical_index":1,"connector":"LcDuplex","modes":["eth100"]}
                 ],
                 "port_geometry":[
                     {"face":"front","terminals":["pa0"],"x_mm":"200","y_mm":"10","x_pitch_mm":"0"},
                     {"face":"front","terminals":["pa1"],"x_mm":"0","y_mm":"10","x_pitch_mm":"0"}
                 ],
                 "facts":{"rack_units":{"value":{"literal":1},"unit":"rack_units"}}},
                {"id":"fx.asym_mode.v1","revision":"1","kind":"switch","switch_tier":"leaf","source":source,"modes":[mode100.clone(), mode200],
                 "interfaces":{"p_a":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["pa0","pa1"]}}},
                 "terminals":[
                     {"id":"pa0","logical_index":0,"connector":"LcDuplex","modes":["eth100"]},
                     {"id":"pa1","logical_index":1,"connector":"LcDuplex","modes":["eth200"]}
                 ]},
                {"id":"fx.single.v1","revision":"1","kind":"switch","switch_tier":"leaf","source":source,"modes":[mode100.clone()],
                 "interfaces":{"p_a":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["pa0"]}}},
                 "terminals":[{"id":"pa0","logical_index":0,"connector":"LcDuplex","modes":["eth100"]}]},
                {"id":"fx.overlap_unique.v1","revision":"1","kind":"switch","switch_tier":"leaf","source":source,"modes":[mode100],
                 "interfaces":{
                     "p0":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["pa0","pa1"]}},
                     "p1":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["pa1"]}}
                 },
                 "terminals":[
                     {"id":"pa0","logical_index":0,"connector":"LcDuplex","modes":["eth100"]},
                     {"id":"pa1","logical_index":1,"connector":"LcDuplex","modes":["eth100"]}
                 ]}
            ]
        });
        let reg = SpecificationRegistry::from_json(&specs.to_string()).unwrap();

        let sym = &reg.components["fx.sym_xcvr.v1"];
        assert!(verilog_constraints::pool_has_multiple_matchings(sym));
        assert!(spec_unpinned_pools_physically_symmetric(sym).unwrap());

        let asym_pitch = &reg.components["fx.asym_pitch.v1"];
        assert!(verilog_constraints::pool_has_multiple_matchings(asym_pitch));
        assert!(!spec_unpinned_pools_physically_symmetric(asym_pitch).unwrap());

        let asym_mode = &reg.components["fx.asym_mode.v1"];
        assert!(verilog_constraints::pool_has_multiple_matchings(asym_mode));
        assert!(!spec_unpinned_pools_physically_symmetric(asym_mode).unwrap());

        let single = &reg.components["fx.single.v1"];
        assert!(!verilog_constraints::pool_has_multiple_matchings(single));

        let overlap_unique = &reg.components["fx.overlap_unique.v1"];
        assert!(!verilog_constraints::pool_has_multiple_matchings(
            overlap_unique
        ));
    }

    #[test]
    fn width_two_permutation_pool_has_multiple_matchings() {
        let source = json!({"title":"Fixture","reference":"fixture","revision":"1"});
        let mode100 = json!({
            "id": "eth100", "generation": 1, "protocol": "ethernet",
            "rate_bps": {"literal": 100_000_000_000u64}, "lanes": {"literal": 1}
        });
        let specs = json!({
            "format": "computwin.specifications.v1",
            "components": [{
                "id":"fx.perm2.v1","revision":"1","kind":"switch","switch_tier":"leaf","source":source,"modes":[mode100],
                "interfaces":{"uplink":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":2,"allowed":["p0","p1"]}}},
                "terminals":[
                    {"id":"p0","logical_index":0,"connector":"LcDuplex","modes":["eth100"]},
                    {"id":"p1","logical_index":1,"connector":"LcDuplex","modes":["eth100"]}
                ],
                "port_geometry":[
                    {"face":"front","terminals":["p0"],"x_mm":"0","y_mm":"10","x_pitch_mm":"0"},
                    {"face":"front","terminals":["p1"],"x_mm":"50","y_mm":"10","x_pitch_mm":"0"}
                ]
            }]
        });
        let reg = SpecificationRegistry::from_json(&specs.to_string()).unwrap();
        let perm2 = &reg.components["fx.perm2.v1"];
        assert!(verilog_constraints::pool_has_multiple_matchings(perm2));
        assert!(!spec_unpinned_pools_physically_symmetric(perm2).unwrap());
    }
}
