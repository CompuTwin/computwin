//! A named rack choice next to a fixed physical route search.
use super::{slots, PlacementChoice};
use crate::build::{wiring::Structure, Chain, LocalCell};
use crate::verilog_placement::{is_rack_equipment, rack_placement_of, rack_units_of};
use anyhow::{Context, Result};
use fabric_model::{face_geometry::PortFace, normalized::TermKey};
use fabric_verilog::{
    constraint_diagnostics::{
        ConstraintSourceReference, RackDeviceDiagnosticReference, RackDiagnosticReference,
        RackPlacementContext,
    },
    constraints::{ConstraintProperty, ConstraintSet, ConstraintValue, ObjectKind},
    specification::{BoundSpecification, ComponentKind, TerminalBinding},
};
use std::{
    collections::{btree_map::Entry, BTreeMap, BTreeSet},
    sync::Arc,
};

pub(crate) struct RouteRackGeometry {
    racks: Vec<NamedRack>,
    capacity_checks: Vec<(usize, usize)>,
    moving_faces: Vec<(String, PortFace)>,
}

struct NamedRack {
    reference: RackDiagnosticReference,
    occupants: Vec<Occupant>,
}

struct Occupant {
    reference: RackDeviceDiagnosticReference,
    fixed: Option<(u64, String)>,
    height: u64,
    can_exceed_capacity: bool,
}

fn selected_start(choices: &[PlacementChoice], target: &str) -> Result<u64> {
    let slot = choices
        .binary_search_by(|choice| choice.target.as_str().cmp(target))
        .ok()
        .context("rack candidate is missing an authored occupant")?;
    Ok(choices[slot].start_u)
}

impl RouteRackGeometry {
    pub(crate) fn moving_faces(&self) -> &[(String, PortFace)] {
        &self.moving_faces
    }

    /// The named starts must all fit before any occupied spans are compared.
    pub(crate) fn capacity_rejection(
        &self,
        choices: &[PlacementChoice],
        constraints: &ConstraintSet,
    ) -> Result<Option<anyhow::Error>> {
        // The physical check validates named placements in lexical target order
        // before comparing any occupied spans.
        for &(rack, occupant) in &self.capacity_checks {
            let rack = &self.racks[rack];
            let occupant = &rack.occupants[occupant];
            let target = occupant.reference.path.as_str();
            let start = selected_start(choices, target)?;
            let capacity = rack
                .reference
                .capacity_u
                .context("rack capacity is missing")?;
            if let Err(error) = crate::verilog_constraints::rack_unit_end(
                target,
                start,
                occupant.height,
                &rack.reference.path,
                capacity,
            ) {
                let Some(rejection) = error.downcast_ref() else {
                    return Err(error);
                };
                let rejection = crate::verilog_rack_diagnostics::permitted_rejection(
                    rejection,
                    target,
                    constraints,
                );
                return Ok(Some(
                    anyhow::Error::new(rejection)
                        .context(format!("permitted rack placement on {target}")),
                ));
            }
        }
        Ok(None)
    }

    /// Assess occupancy once for a rack candidate, before any of its routes.
    pub(crate) fn rejection(
        &self,
        choices: &[PlacementChoice],
        constraints: &ConstraintSet,
    ) -> Result<Option<anyhow::Error>> {
        use ConstraintProperty::{AllowedRackU, RackU};

        if let Some(rejection) = self.capacity_rejection(choices, constraints)? {
            return Ok(Some(rejection));
        }
        for rack in &self.racks {
            let mut spans = Vec::with_capacity(rack.occupants.len());
            for occupant in &rack.occupants {
                let (start, origin) = if let Some((start, origin)) = &occupant.fixed {
                    (*start, origin.as_str())
                } else {
                    (
                        selected_start(choices, &occupant.reference.path)?,
                        "persisted placement",
                    )
                };
                let end = start + occupant.height - 1;
                spans.push((start, end, &occupant.reference, origin));
            }
            spans.sort_by(|a, b| (a.0, a.1, &a.2.path).cmp(&(b.0, b.1, &b.2.path)));
            for pair in spans.windows(2) {
                let (left, right) = (&pair[0], &pair[1]);
                if left.1 < right.0 {
                    continue;
                }
                let error = crate::verilog_constraints::rack_overlap(
                    &rack.reference.path,
                    (&left.2.path, left.0, left.1, left.3),
                    (&right.2.path, right.0, right.1, right.3),
                );
                let clauses = constraints.obligations.iter().filter(|clause| {
                    matches!(clause.property, RackU | AllowedRackU)
                        && (clause.target == left.2.path || clause.target == right.2.path)
                });
                let devices = [left, right].map(|span| {
                    let mut device = span.2.clone();
                    device.start_u = Some(span.0);
                    device
                });
                return Ok(Some(crate::verilog_rack_diagnostics::annotate(
                    error.into(),
                    RackPlacementContext {
                        rack: Some(rack.reference.clone()),
                        devices: devices.into(),
                    },
                    clauses,
                    constraints,
                )));
            }
        }
        Ok(None)
    }
}

/// Admit only a device with exact physical terminal bindings. Every end has
/// an authored world point or a face whose position can be reassessed.
fn varying_geometry_faces(
    bound: &BoundSpecification,
    target: &str,
    positioned: &BTreeSet<&str>,
    ports: &[crate::verilog_constraints::PortChoice],
) -> Result<Option<Vec<(String, PortFace)>>> {
    let spec = &bound.specification;
    if spec.physical_context.is_some() {
        return Ok(None);
    }
    if spec.kind == ComponentKind::RackEquipment {
        return Ok((spec.interfaces.is_empty() && spec.terminals.is_empty()).then(Vec::new));
    }
    if !spec.kind.is_device() || spec.terminals.is_empty() {
        return Ok(None);
    }
    let faces = spec
        .port_faces_nm()
        .map_err(|error| anyhow::anyhow!("{target}: {error}"))?;
    let mut active = BTreeSet::new();
    let mut eligible_spares = BTreeSet::new();
    for (name, interface) in &spec.interfaces {
        let pin = format!("{target}/{}", fabric_verilog::identity::escape(name));
        match &interface.binding {
            TerminalBinding::Fixed { terminals } => {
                let [terminal] = terminals.as_slice() else {
                    return Ok(None);
                };
                if (!positioned.contains(pin.as_str())
                    && !faces.iter().any(|(id, _)| id == terminal))
                    || !active.insert(terminal.as_str())
                {
                    return Ok(None);
                }
            }
            TerminalBinding::Pool { width, allowed } => {
                if spec.kind != ComponentKind::Switch
                    || positioned.iter().any(|pin| {
                        pin.rsplit_once('/')
                            .is_some_and(|(owner, _)| owner == target)
                    })
                {
                    return Ok(None);
                }
                let selected = ports
                    .iter()
                    .filter(|choice| choice.owner == target && choice.interface == *name);
                let mut count = 0;
                for (index, choice) in selected.enumerate() {
                    if choice.position != index
                        || !allowed.contains(&choice.terminal)
                        || !faces.iter().any(|(id, _)| id == &choice.terminal)
                        || !active.insert(choice.terminal.as_str())
                    {
                        return Ok(None);
                    }
                    count += 1;
                }
                if count != *width {
                    return Ok(None);
                }
                eligible_spares.extend(allowed.iter().map(String::as_str));
            }
            TerminalBinding::Template { .. } => return Ok(None),
        }
    }
    let complete = spec.terminals.iter().all(|terminal| {
        active.contains(terminal.id.as_str()) || eligible_spares.contains(terminal.id.as_str())
    });
    Ok(complete.then(|| {
        faces
            .into_iter()
            .filter(|(id, _)| active.contains(id.as_str()))
            .map(|(id, face)| {
                (
                    format!("{target}/{}", fabric_verilog::identity::escape(&id)),
                    face,
                )
            })
            .collect()
    }))
}

/// Prove the placed leaf geometry needed for the product of rack starts and
/// fixed routes, without listing unrelated placements.
pub(crate) fn route_rack_geometry(
    constraints: &ConstraintSet,
    structure: &dyn Structure,
    resolve: impl FnMut(&str) -> Result<Chain>,
    binding: impl FnMut(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
    declaration: impl FnMut(&[(TermKey, LocalCell)]) -> Result<Option<ConstraintSourceReference>>,
    ports: &[crate::verilog_constraints::PortChoice],
) -> Result<Option<RouteRackGeometry>> {
    build_rack_geometry(
        constraints,
        structure,
        resolve,
        binding,
        declaration,
        Some(ports),
    )
}

/// Build rack capacity and U-overlap geometry for every rack-choice candidate,
/// including non-leaf targets and devices without port-face geometry.
pub(crate) fn rack_placement_geometry(
    constraints: &ConstraintSet,
    structure: &dyn Structure,
    resolve: impl FnMut(&str) -> Result<Chain>,
    binding: impl FnMut(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
    declaration: impl FnMut(&[(TermKey, LocalCell)]) -> Result<Option<ConstraintSourceReference>>,
) -> Result<Option<RouteRackGeometry>> {
    build_rack_geometry(constraints, structure, resolve, binding, declaration, None)
}

fn build_rack_geometry(
    constraints: &ConstraintSet,
    structure: &dyn Structure,
    mut resolve: impl FnMut(&str) -> Result<Chain>,
    mut binding: impl FnMut(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
    mut declaration: impl FnMut(&[(TermKey, LocalCell)]) -> Result<Option<ConstraintSourceReference>>,
    ports: Option<&[crate::verilog_constraints::PortChoice]>,
) -> Result<Option<RouteRackGeometry>> {
    let slots = slots(constraints)?;
    if slots.is_empty()
        || slots.iter().any(|slot| {
            slot.allowed.is_empty() || slot.pin.is_some_and(|pin| !slot.allowed.contains(&pin))
        })
    {
        return Ok(None);
    }
    let mut starts: BTreeMap<_, _> = slots
        .iter()
        .map(|slot| (slot.target.as_str(), slot.domain()))
        .collect();
    let mut fixed = BTreeMap::new();
    for clause in &constraints.obligations {
        if clause.property != ConstraintProperty::RackU {
            continue;
        }
        let (ObjectKind::Cell, ConstraintValue::Unsigned(start)) = (clause.kind, &clause.value)
        else {
            return Ok(None);
        };
        if starts
            .entry(clause.target.as_str())
            .or_insert_with(|| vec![*start])
            .as_slice()
            != [*start]
        {
            return Ok(None);
        }
        fixed.insert(
            clause.target.as_str(),
            (*start, clause.source_description()),
        );
    }

    let positioned = if ports.is_some() {
        crate::verilog_fixed_routes::required_pins(constraints)
    } else {
        BTreeSet::new()
    };
    let mut moving_faces = Vec::new();
    let mut racks = BTreeMap::<String, NamedRack>::new();
    for (target, starts) in starts {
        let chain = resolve(target)?;
        let Some(&(parent, cell)) = chain.last() else {
            return Ok(None);
        };
        let term = structure.child(parent, cell);
        let Some(bound) = binding(term)? else {
            return Ok(None);
        };
        let spec = &bound.specification;
        if !is_rack_equipment(&bound) {
            return Ok(None);
        }
        if let Some(ports) = ports {
            if starts.len() > 1 {
                if structure.cell_count(term) != 0 {
                    return Ok(None);
                }
                let Some(faces) = varying_geometry_faces(&bound, target, &positioned, ports)?
                else {
                    return Ok(None);
                };
                moving_faces.extend(faces);
            }
        }
        let mut rack = None;
        for (depth, &(ancestor, _)) in chain.iter().enumerate().rev() {
            if let Some(owner) = binding(ancestor)? {
                if owner.specification.kind == ComponentKind::Rack {
                    rack = Some((depth, owner));
                    break;
                }
            }
        }
        let Some((depth, owner)) = rack else {
            return Ok(None);
        };
        if ports.is_none()
            && chain[depth..chain.len().saturating_sub(1)]
                .iter()
                .any(|&(p, c)| {
                    let step = structure.child(p, c);
                    binding(step)
                        .ok()
                        .flatten()
                        .is_some_and(|b| crate::verilog_panels::is_module_tray(&b))
                })
        {
            return Ok(None);
        }
        let rack_chain = &chain[..depth];
        let rack_path = crate::build::constraints::render_chain_in(structure, rack_chain);
        let height = rack_units_of(&bound, target)?;
        let capacity = rack_units_of(&owner, &rack_path)?;
        let fixed = fixed.remove(target);
        let structural_bound = if fixed.is_some() { capacity } else { u64::MAX };
        if starts
            .iter()
            .any(|&start| rack_placement_of(&rack_path, start, height, structural_bound).is_err())
        {
            return Ok(None);
        }
        let rack = match racks.entry(rack_path.clone()) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(NamedRack {
                reference: RackDiagnosticReference {
                    path: rack_path,
                    specification_id: owner.specification.id.clone(),
                    capacity_u: Some(capacity),
                    declaration: declaration(rack_chain)?,
                },
                occupants: Vec::new(),
            }),
        };
        rack.occupants.push(Occupant {
            reference: RackDeviceDiagnosticReference {
                path: target.to_owned(),
                specification_id: Some(spec.id.clone()),
                start_u: None,
                height_u: Some(height),
                declaration: declaration(&chain)?,
            },
            fixed,
            height,
            can_exceed_capacity: starts.iter().any(|start| start + (height - 1) > capacity),
        });
    }
    let mut racks: Vec<_> = racks.into_values().collect();
    racks.sort_by(|a, b| {
        fabric_model::path_order::compare_paths(&a.reference.path, &b.reference.path)
    });
    let mut capacity_checks: Vec<_> = racks
        .iter()
        .enumerate()
        .flat_map(|(rack, data)| {
            data.occupants
                .iter()
                .enumerate()
                .filter(|(_, occupant)| occupant.can_exceed_capacity)
                .map(move |(occupant, _)| (rack, occupant))
        })
        .collect();
    let target = |(rack, occupant): (usize, usize)| &racks[rack].occupants[occupant].reference.path;
    capacity_checks.sort_by(|a, b| target(*a).cmp(target(*b)));
    Ok(RouteRackGeometry {
        racks,
        capacity_checks,
        moving_faces,
    })
    .map(Some)
}

fn is_iface_positioned(positioned_pins: &BTreeSet<&str>, pin: &str) -> bool {
    positioned_pins.iter().any(|p| {
        *p == pin
            || p.strip_prefix(pin)
                .is_some_and(|rest| rest.starts_with('['))
    })
}

fn descendant_has_port_faces(
    structure: &dyn Structure,
    term: TermKey,
    target: &str,
    binding: &mut impl FnMut(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
    visited: &mut BTreeSet<TermKey>,
) -> Result<bool> {
    for index in 0..structure.cell_count(term) {
        let child = structure.child(term, LocalCell(index as u32));
        if !visited.insert(child) {
            continue;
        }
        if let Some(bound) = binding(child)? {
            if !bound
                .specification
                .port_faces_nm()
                .map_err(|error| anyhow::anyhow!("{target}: {error}"))?
                .is_empty()
            {
                return Ok(true);
            }
        }
        if descendant_has_port_faces(structure, child, target, binding, visited)? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn subcells_preserve_rack_geometry(
    structure: &dyn Structure,
    term: TermKey,
    target: &str,
    positioned_pins: &BTreeSet<&str>,
    binding: &mut impl FnMut(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
    visited: &mut BTreeSet<TermKey>,
) -> Result<bool> {
    let child_prefix = format!("{target}/");
    if positioned_pins.iter().any(|pin| {
        pin.strip_prefix(&child_prefix)
            .is_some_and(|rest| rest.contains('/'))
    }) {
        return Ok(false);
    }
    for index in 0..structure.cell_count(term) {
        let child = structure.child(term, LocalCell(index as u32));
        if !visited.insert(child) {
            continue;
        }
        if let Some(bound) = binding(child)? {
            let spec = &bound.specification;
            if matches!(
                spec.kind,
                ComponentKind::Rack | ComponentKind::Cable | ComponentKind::Panel
            ) || is_rack_equipment(&bound)
                || spec.physical_context.is_some()
                || !spec
                    .port_faces_nm()
                    .map_err(|error| anyhow::anyhow!("{target}: {error}"))?
                    .is_empty()
            {
                return Ok(false);
            }
        }
        if !subcells_preserve_rack_geometry(
            structure,
            child,
            target,
            positioned_pins,
            binding,
            visited,
        )? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn has_rack_ancestor(
    chain: &[(TermKey, LocalCell)],
    binding: &mut impl FnMut(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
) -> Result<bool> {
    for &(ancestor, _) in chain.iter().rev() {
        if let Some(owner) = binding(ancestor)? {
            if owner.specification.kind == ComponentKind::Rack {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

pub(crate) fn has_pin_clause_for_owner(
    obligations: &[fabric_verilog::constraints::ConstraintObligation],
    target: &str,
) -> bool {
    obligations.iter().any(|o| {
        crate::build::port_pools::named_pin(o.property, o.kind)
            && o.target
                .rsplit_once('/')
                .is_some_and(|(owner, _)| owner == target)
    })
}

/// Collect every unpositioned `port_geometry` face on moving (`RT_ALLOWED_RACK_U`)
/// occupants (both `Fixed` and `Pool` interfaces on `Computer`/`Switch`/`Panel`,
/// including `non_leaf` occupants whose descendants preserve root rack geometry)
/// for `Step::RackReach` gathering across all objective combinations.
#[allow(clippy::too_many_arguments)]
pub(crate) fn moving_reach_faces(
    rack_constraints: &ConstraintSet,
    positioned_pins: &BTreeSet<&str>,
    structure: &dyn Structure,
    resolve: impl FnMut(&str) -> Result<Chain>,
    binding: impl FnMut(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
    ports: &[crate::verilog_constraints::PortChoice],
    has_pin_clause: impl FnMut(&str) -> Result<bool>,
    unresolved_pool: impl FnMut() -> anyhow::Error,
    unsupported_non_leaf: impl FnMut() -> anyhow::Error,
) -> Result<Vec<(String, PortFace)>> {
    moving_reach_faces_inner(
        rack_constraints,
        positioned_pins,
        structure,
        resolve,
        binding,
        ports,
        has_pin_clause,
        unresolved_pool,
        unsupported_non_leaf,
        false,
    )
}

/// Like [`moving_reach_faces`], but skips fixed/single-choice (`slot.domain().len() <= 1`) slots
/// for folded rack searches.
#[allow(clippy::too_many_arguments)]
pub(crate) fn moving_reach_faces_for_moving(
    rack_constraints: &ConstraintSet,
    positioned_pins: &BTreeSet<&str>,
    structure: &dyn Structure,
    resolve: impl FnMut(&str) -> Result<Chain>,
    binding: impl FnMut(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
    ports: &[crate::verilog_constraints::PortChoice],
    has_pin_clause: impl FnMut(&str) -> Result<bool>,
    unresolved_pool: impl FnMut() -> anyhow::Error,
    unsupported_non_leaf: impl FnMut() -> anyhow::Error,
) -> Result<Vec<(String, PortFace)>> {
    moving_reach_faces_inner(
        rack_constraints,
        positioned_pins,
        structure,
        resolve,
        binding,
        ports,
        has_pin_clause,
        unresolved_pool,
        unsupported_non_leaf,
        true,
    )
}

#[allow(clippy::too_many_arguments)]
fn moving_reach_faces_inner(
    rack_constraints: &ConstraintSet,
    positioned_pins: &BTreeSet<&str>,
    structure: &dyn Structure,
    mut resolve: impl FnMut(&str) -> Result<Chain>,
    mut binding: impl FnMut(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
    ports: &[crate::verilog_constraints::PortChoice],
    mut has_pin_clause: impl FnMut(&str) -> Result<bool>,
    mut unresolved_pool: impl FnMut() -> anyhow::Error,
    mut unsupported_non_leaf: impl FnMut() -> anyhow::Error,
    moving_only: bool,
) -> Result<Vec<(String, PortFace)>> {
    let mut out = BTreeMap::<String, PortFace>::new();
    for slot in slots(rack_constraints)? {
        if moving_only && slot.domain().len() <= 1 {
            continue;
        }
        let target = slot.target.as_str();
        let chain = resolve(target)?;
        let Some(&(parent, cell)) = chain.last() else {
            continue;
        };
        let term = structure.child(parent, cell);
        let Some(bound) = binding(term)? else {
            continue;
        };
        let spec = &bound.specification;
        if !is_rack_equipment(&bound)
            || spec.physical_context.is_some()
            || !has_rack_ancestor(&chain, &mut binding)?
        {
            continue;
        }
        if !(spec.kind.is_device() || spec.kind == ComponentKind::Panel) {
            if structure.cell_count(term) > 0
                && descendant_has_port_faces(
                    structure,
                    term,
                    target,
                    &mut binding,
                    &mut BTreeSet::new(),
                )?
            {
                return Err(unsupported_non_leaf());
            }
            continue;
        }
        let faces = spec
            .port_faces_nm()
            .map_err(|error| anyhow::anyhow!("{target}: {error}"))?;
        if faces.is_empty() {
            if structure.cell_count(term) > 0
                && descendant_has_port_faces(
                    structure,
                    term,
                    target,
                    &mut binding,
                    &mut BTreeSet::new(),
                )?
            {
                return Err(unsupported_non_leaf());
            }
            continue;
        }
        if structure.cell_count(term) > 0
            && !subcells_preserve_rack_geometry(
                structure,
                term,
                target,
                positioned_pins,
                &mut binding,
                &mut BTreeSet::new(),
            )?
        {
            return Err(unsupported_non_leaf());
        }
        let face_by_id: BTreeMap<&str, PortFace> = faces
            .iter()
            .map(|(id, face)| (id.as_str(), *face))
            .collect();
        let mut default_pools: Option<BTreeMap<String, Vec<String>>> = None;
        for (iface_name, interface) in &spec.interfaces {
            let pin = format!("{target}/{}", fabric_verilog::identity::escape(iface_name));
            match &interface.binding {
                TerminalBinding::Fixed { terminals } => {
                    if (terminals.len() == 1 && is_iface_positioned(positioned_pins, &pin))
                        || (terminals.len() > 1 && positioned_pins.contains(pin.as_str()))
                    {
                        continue;
                    }
                    for terminal in terminals {
                        let escaped =
                            format!("{target}/{}", fabric_verilog::identity::escape(terminal));
                        if terminals.len() > 1 && positioned_pins.contains(escaped.as_str()) {
                            continue;
                        }
                        if let Some(&face) = face_by_id.get(terminal.as_str()) {
                            out.insert(escaped, face);
                        }
                    }
                }
                TerminalBinding::Pool { width, allowed } => {
                    if is_iface_positioned(positioned_pins, &pin) {
                        continue;
                    }
                    let matching: Vec<_> = ports
                        .iter()
                        .filter(|choice| choice.owner == target && choice.interface == *iface_name)
                        .collect();
                    if matching.len() == *width {
                        for choice in matching {
                            if choice.position < *width && allowed.contains(&choice.terminal) {
                                if let Some(&face) = face_by_id.get(choice.terminal.as_str()) {
                                    out.insert(
                                        format!(
                                            "{target}/{}",
                                            fabric_verilog::identity::escape(&choice.terminal)
                                        ),
                                        face,
                                    );
                                }
                            }
                        }
                    } else if matching.is_empty() && !has_pin_clause(target)? {
                        let defaults = match &default_pools {
                            Some(defaults) => defaults,
                            None => {
                                let computed =
                                    crate::verilog_constraints::default_pool_selection(spec)
                                        .map_err(|_| unresolved_pool())?;
                                default_pools.insert(computed)
                            }
                        };
                        let Some(terminals) = defaults
                            .get(iface_name)
                            .filter(|terminals| terminals.len() == *width)
                        else {
                            return Err(unresolved_pool());
                        };
                        for terminal in terminals {
                            if allowed.contains(terminal) {
                                if let Some(&face) = face_by_id.get(terminal.as_str()) {
                                    out.insert(
                                        format!(
                                            "{target}/{}",
                                            fabric_verilog::identity::escape(terminal)
                                        ),
                                        face,
                                    );
                                }
                            }
                        }
                    } else {
                        return Err(unresolved_pool());
                    }
                }
                TerminalBinding::Template { .. } => {
                    if !is_iface_positioned(positioned_pins, &pin) {
                        return Err(unresolved_pool());
                    }
                }
            }
        }
    }
    Ok(out.into_iter().collect())
}

/// Whether any moving (`slot.domain().len() > 1`) `RT_ALLOWED_RACK_U` occupant carries
/// `port_faces_nm()`.
#[allow(dead_code)]
pub(crate) fn has_moving_port_faces(
    rack_constraints: &ConstraintSet,
    structure: &dyn Structure,
    mut resolve: impl FnMut(&str) -> Result<Chain>,
    mut binding: impl FnMut(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
) -> Result<bool> {
    for slot in slots(rack_constraints)? {
        if slot.domain().len() <= 1 {
            continue;
        }
        let chain = resolve(&slot.target)?;
        let Some(&(parent, cell)) = chain.last() else {
            continue;
        };
        let term = structure.child(parent, cell);
        let Some(bound) = binding(term)? else {
            continue;
        };
        let spec = &bound.specification;
        if !is_rack_equipment(&bound)
            || spec.physical_context.is_some()
            || !has_rack_ancestor(&chain, &mut binding)?
        {
            continue;
        }
        if !spec
            .port_faces_nm()
            .map_err(|error| anyhow::anyhow!("{}: {error}", slot.target))?
            .is_empty()
        {
            return Ok(true);
        }
        if structure.cell_count(term) > 0
            && descendant_has_port_faces(
                structure,
                term,
                &slot.target,
                &mut binding,
                &mut BTreeSet::new(),
            )?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Collect representative moving `port_faces_nm()` faces for a folded rack search when every
/// moving slot's attached cables and peers stay strictly intra-class (preserving Euclidean reach
/// across every placement in the class). Refuses with `unsupported_non_leaf` if any moving face's
/// cable crosses out of a repeated level, hits a world-pinned peer (`weight > 1`), or lands in a
/// non-representative instance of another moving class (`weight == 1`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn folded_moving_reach_faces<S>(
    slots: &[super::PlacementSlot],
    representative: &ConstraintSet,
    positioned_pins: &BTreeSet<&str>,
    source: &S,
    mut resolve: impl FnMut(&str) -> Result<Chain>,
    mut binding: impl FnMut(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
    ports: &[crate::verilog_constraints::PortChoice],
    has_pin_clause: impl FnMut(&str) -> Result<bool>,
    unresolved_pool: impl FnMut() -> anyhow::Error,
    mut unsupported_non_leaf: impl FnMut() -> anyhow::Error,
) -> Result<Vec<(String, PortFace)>>
where
    S: crate::build::wiring::WireSource + crate::build::power::PartSource + Structure,
{
    let faces = moving_reach_faces_inner(
        representative,
        positioned_pins,
        source,
        &mut resolve,
        &mut binding,
        ports,
        has_pin_clause,
        unresolved_pool,
        &mut unsupported_non_leaf,
        true,
    )?;
    if faces.is_empty() {
        return Ok(faces);
    }

    let slot_by_target: BTreeMap<&str, &super::PlacementSlot> =
        slots.iter().map(|s| (s.target.as_str(), s)).collect();
    let moving_multi: Vec<&super::PlacementSlot> = slots
        .iter()
        .filter(|s| s.weight > 1 && s.pin.is_none() && s.allowed.len() > 1)
        .collect();

    for (face, _) in &faces {
        let (owner, escaped_terminal) = face
            .rsplit_once('/')
            .context("moving rack face has no owner")?;
        let Some(&slot) = slot_by_target.get(owner) else {
            return Err(unsupported_non_leaf());
        };
        let chain = resolve(owner)?;
        let Some(&(parent, cell)) = chain.last() else {
            continue;
        };
        let term = source.child(parent, cell);
        let terminal = fabric_verilog::identity::unescape(escaped_terminal)?;
        let Some(pin) = crate::build::fixed_routes_terms::pin_of(source, term, &terminal)? else {
            return Err(unsupported_non_leaf());
        };
        let local_chain: Vec<LocalCell> = chain.iter().map(|&(_, c)| c).collect();
        let endpoint = crate::build::wiring::Pinned {
            chain: local_chain,
            pin,
        };
        match crate::build::wiring::lane_path(source, &endpoint)? {
            None => {
                if slot.weight > 1
                    && (crate::build::wiring::terminal_has_attached_cable(source, &endpoint)?
                        || has_exported_repeated_pin(source, slot, &endpoint.chain, pin)?)
                {
                    return Err(unsupported_non_leaf());
                }
            }
            Some(path) => {
                if slot.weight > 1
                    && !matches!(
                        path.steps.first(),
                        Some(crate::build::wiring::Step::Segment { .. })
                    )
                {
                    return Err(unsupported_non_leaf());
                }
                for (level, range) in slot.root_ranges.iter().enumerate() {
                    if !range.is_some_and(|(s, e)| e - s > 1) {
                        continue;
                    }
                    let expected = slot.root_chain[level].1;
                    for step in &path.steps {
                        let step_chain = match step {
                            crate::build::wiring::Step::Segment { cable, .. } => cable,
                            crate::build::wiring::Step::Crossing { panel, .. } => panel,
                        };
                        if step_chain.get(level) != Some(&expected) {
                            return Err(unsupported_non_leaf());
                        }
                    }
                    if path.end.chain.get(level) != Some(&expected) {
                        return Err(unsupported_non_leaf());
                    }
                }
                if slot.weight > 1 {
                    let mut peer_term = source.root();
                    for &c in &path.end.chain {
                        peer_term = source.child(peer_term, c);
                    }
                    let peer_tid = source.terminal_id(peer_term, path.end.pin)?;
                    let peer_owner =
                        crate::build::wiring::render_chain(source, source.root(), &path.end.chain);
                    let peer_pin = format!(
                        "{peer_owner}/{}",
                        fabric_verilog::identity::escape(&peer_tid)
                    );
                    if positioned_pins.contains(peer_pin.as_str()) {
                        return Err(unsupported_non_leaf());
                    }
                    if let Some(peer_bound) = binding(peer_term)? {
                        for (iface_name, iface) in &peer_bound.specification.interfaces {
                            let contains = match &iface.binding {
                                TerminalBinding::Fixed { terminals } => {
                                    terminals.iter().any(|t| t == &peer_tid)
                                }
                                TerminalBinding::Pool { allowed, .. } => {
                                    allowed.contains(&peer_tid)
                                }
                                TerminalBinding::Template { .. } => false,
                            };
                            if contains {
                                let iface_pin = format!(
                                    "{peer_owner}/{}",
                                    fabric_verilog::identity::escape(iface_name)
                                );
                                if is_iface_positioned(positioned_pins, &iface_pin) {
                                    return Err(unsupported_non_leaf());
                                }
                            }
                        }
                    }
                } else {
                    for other in &moving_multi {
                        if other.target == slot.target
                            || path.end.chain.len() < other.root_chain.len()
                        {
                            continue;
                        }
                        let mut matches_class = true;
                        let mut differs_at_repeated = false;
                        for (lvl, (_, rep_cell)) in other.root_chain.iter().enumerate() {
                            let actual = path.end.chain[lvl];
                            match other.root_ranges.get(lvl).copied().flatten() {
                                Some((s, e)) => {
                                    if !(s <= actual.0 && actual.0 < e) {
                                        matches_class = false;
                                        break;
                                    }
                                    if e - s > 1 && actual != *rep_cell {
                                        differs_at_repeated = true;
                                    }
                                }
                                None => {
                                    if actual != *rep_cell {
                                        matches_class = false;
                                        break;
                                    }
                                }
                            }
                        }
                        if matches_class && differs_at_repeated {
                            return Err(unsupported_non_leaf());
                        }
                    }
                }
            }
        }
    }
    Ok(faces)
}

fn terminal_net_exports_from<S: crate::build::wiring::WireSource + Structure + ?Sized>(
    source: &S,
    scope: TermKey,
    chain: &[LocalCell],
    pin: crate::build::internal::LocalPin,
) -> Result<bool> {
    let Some((&cell, owner)) = chain.split_last() else {
        return Ok(true);
    };
    let terms = crate::build::wiring::terms_along(source, scope, chain);
    let Some((mut net, mut offset)) = source.pins(terms[owner.len()])?.net_of_pin(cell, pin) else {
        return Ok(false);
    };
    let mut depth = owner.len();
    while depth > 0 {
        match source
            .pins(terms[depth - 1])?
            .net_above(owner[depth - 1], net, offset)
        {
            Some((above_net, above_offset)) => {
                depth -= 1;
                net = above_net;
                offset = above_offset;
            }
            None => break,
        }
    }
    Ok(depth == 0 && crate::build::wiring::net_has_stub(&*source.pins(scope)?, net, offset))
}

fn has_exported_repeated_pin<S: crate::build::wiring::WireSource + Structure + ?Sized>(
    source: &S,
    slot: &super::PlacementSlot,
    local_chain: &[LocalCell],
    pin: crate::build::internal::LocalPin,
) -> Result<bool> {
    for (level, range) in slot.root_ranges.iter().enumerate() {
        if !range.is_some_and(|(s, e)| e - s > 1) {
            continue;
        }
        if level + 1 >= local_chain.len() {
            return Ok(true);
        }
        let Some(&(parent, cell)) = slot.root_chain.get(level) else {
            return Ok(true);
        };
        let repeated_term = source.child(parent, cell);
        if terminal_net_exports_from(source, repeated_term, &local_chain[level + 1..], pin)? {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build::internal::{End, LocalNet, LocalNetEnds, LocalPin, NetEnd, PinsOf};
    use crate::build::power::PartSource;
    use crate::build::wiring::{ExportMap, Held, WireSource};
    use crate::build::DenseKey;
    use crate::verilog_constraints::PortChoice;
    use crate::verilog_placement_choice::PlacementSlot;
    use fabric_model::conductors::PowerPart as PowerPartRow;
    use fabric_verilog::constraints::{ConstraintObligation, ConstraintValue, ObjectKind};
    use fabric_verilog::specification::{HdlPort, PortDirection, SpecificationRegistry};
    use serde_json::json;

    #[derive(Default)]
    struct TestTerm {
        children: Vec<(String, TermKey)>,
        pins: PinsOf,
        exports: ExportMap,
        kind: Option<ComponentKind>,
        terminals: Vec<String>,
        cable_partner: Option<(LocalPin, LocalPin)>,
        bound: Option<Arc<BoundSpecification>>,
    }

    struct TestSource {
        root: TermKey,
        terms: Vec<TestTerm>,
    }

    impl TestSource {
        fn new() -> Self {
            Self {
                root: TermKey(0),
                terms: vec![TestTerm::default()],
            }
        }

        fn push_term(&mut self, term: TestTerm) -> TermKey {
            let key = TermKey(self.terms.len() as u32);
            self.terms.push(term);
            key
        }

        fn resolve_chain(&self, target: &str) -> Result<Chain> {
            let mut cur = self.root;
            let mut chain = Vec::new();
            for seg in target.split('/') {
                let (idx, child) = self.terms[cur.index()]
                    .children
                    .iter()
                    .enumerate()
                    .find(|(_, (name, _))| name == seg)
                    .map(|(i, (_, child))| (LocalCell(i as u32), *child))
                    .with_context(|| format!("missing cell {seg} in {target}"))?;
                chain.push((cur, idx));
                cur = child;
            }
            Ok(chain)
        }

        fn bound_of(&self, term: TermKey) -> Result<Option<Arc<BoundSpecification>>> {
            Ok(self.terms[term.index()].bound.clone())
        }
    }

    impl Structure for TestSource {
        fn root(&self) -> TermKey {
            self.root
        }

        fn child(&self, term: TermKey, cell: LocalCell) -> TermKey {
            self.terms[term.index()].children[cell.index()].1
        }

        fn render_cell(&self, term: TermKey, cell: LocalCell) -> String {
            self.terms[term.index()].children[cell.index()].0.clone()
        }

        fn cell_count(&self, term: TermKey) -> usize {
            self.terms[term.index()].children.len()
        }
    }

    impl WireSource for TestSource {
        fn pins(&self, term: TermKey) -> Result<Held<'_, PinsOf>> {
            Ok(Held::Borrowed(&self.terms[term.index()].pins))
        }

        fn exports(&self, term: TermKey) -> Result<Held<'_, ExportMap>> {
            Ok(Held::Borrowed(&self.terms[term.index()].exports))
        }

        fn kind(&self, term: TermKey) -> Result<Option<ComponentKind>> {
            Ok(self.terms[term.index()].kind)
        }

        fn terminal_id(&self, term: TermKey, pin: LocalPin) -> Result<String> {
            Ok(self.terms[term.index()].terminals[pin.0 as usize].clone())
        }

        fn cable_partner(&self, term: TermKey, pin: LocalPin) -> Result<Option<LocalPin>> {
            Ok(match self.terms[term.index()].cable_partner {
                Some((a, b)) if a == pin => Some(b),
                Some((a, b)) if b == pin => Some(a),
                _ => None,
            })
        }

        fn panel_across(&self, _term: TermKey, _pin: LocalPin) -> Result<Option<LocalPin>> {
            Ok(None)
        }
    }

    impl PartSource for TestSource {
        fn terminal_count(&self, term: TermKey) -> Result<usize> {
            Ok(self.terms[term.index()].terminals.len())
        }

        fn power_part(&self, _term: TermKey) -> Result<Option<Arc<PowerPartRow>>> {
            Ok(None)
        }
    }

    fn bind_spec(
        json_value: serde_json::Value,
        ports: &[(&str, usize)],
    ) -> Arc<BoundSpecification> {
        let reg = SpecificationRegistry::from_json(&json_value.to_string()).unwrap();
        let id = json_value["components"][0]["id"].as_str().unwrap();
        let port_map: BTreeMap<String, HdlPort> = ports
            .iter()
            .map(|&(name, width)| {
                (
                    name.to_owned(),
                    HdlPort {
                        direction: PortDirection::Inout,
                        width,
                    },
                )
            })
            .collect();
        Arc::new(reg.bind(id, &port_map, &BTreeMap::new()).unwrap())
    }

    fn rack_spec() -> Arc<BoundSpecification> {
        bind_spec(
            json!({
                "format": "computwin.specifications.v1",
                "components": [{
                    "id": "t.rack.v1",
                    "revision": "1",
                    "kind": "rack",
                    "source": {"title": "t", "reference": "t", "revision": "1"},
                    "modes": [],
                    "facts": {"rack_units": {"value": {"literal": 10}, "unit": "rack_units"}}
                }]
            }),
            &[],
        )
    }

    fn fixed_device_spec() -> Arc<BoundSpecification> {
        bind_spec(
            json!({
                "format": "computwin.specifications.v1",
                "components": [{
                    "id": "t.dev.v1",
                    "revision": "1",
                    "kind": "switch",
                    "source": {"title": "t", "reference": "t", "revision": "1"},
                    "modes": [],
                    "facts": {"rack_units": {"value": {"literal": 2}, "unit": "rack_units"}},
                    "terminals": [
                        {"id": "nic0", "logical_index": 0, "connector": "LcDuplex", "modes": []},
                        {"id": "nic1", "logical_index": 1, "connector": "LcDuplex", "modes": []}
                    ],
                    "interfaces": {
                        "p0": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["nic0"]}},
                        "p1": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["nic1"]}}
                    },
                    "port_geometry": [
                        {"face": "front", "terminals": ["nic0", "nic1"], "x_mm": "0", "y_mm": "10", "x_pitch_mm": "20"}
                    ]
                }]
            }),
            &[("p0", 1), ("p1", 1)],
        )
    }

    fn cable_spec() -> Arc<BoundSpecification> {
        bind_spec(
            json!({
                "format": "computwin.specifications.v1",
                "components": [{
                    "id": "t.cable.v1",
                    "revision": "1",
                    "kind": "cable",
                    "source": {"title": "t", "reference": "t", "revision": "1"},
                    "modes": [],
                    "terminals": [
                        {"id": "a", "logical_index": 0, "connector": "LcDuplex", "modes": []},
                        {"id": "b", "logical_index": 1, "connector": "LcDuplex", "modes": []}
                    ],
                    "interfaces": {
                        "a": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["a"]}},
                        "b": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["b"]}}
                    },
                    "cable": {"medium": "copper", "positions": {"literal": 2}}
                }]
            }),
            &[("a", 1), ("b", 1)],
        )
    }

    fn clause(
        target: &str,
        property: ConstraintProperty,
        value: ConstraintValue,
    ) -> ConstraintObligation {
        ConstraintObligation {
            target: target.to_owned(),
            kind: ObjectKind::Cell,
            property,
            value,
            origins: Vec::new(),
            is_default: false,
            scope: None,
        }
    }

    #[test]
    fn has_moving_port_faces_skips_pinned_and_single_choice_slots() {
        let mut src = TestSource::new();
        let dev = src.push_term(TestTerm {
            kind: Some(ComponentKind::Switch),
            terminals: vec!["nic0".into(), "nic1".into()],
            bound: Some(fixed_device_spec()),
            ..Default::default()
        });
        let rack = src.push_term(TestTerm {
            children: vec![("sw".into(), dev)],
            kind: Some(ComponentKind::Rack),
            bound: Some(rack_spec()),
            ..Default::default()
        });
        let no_rack_dev = src.push_term(TestTerm {
            kind: Some(ComponentKind::Switch),
            terminals: vec!["nic0".into(), "nic1".into()],
            bound: Some(fixed_device_spec()),
            ..Default::default()
        });
        src.terms[0].children = vec![("r0".into(), rack), ("loose".into(), no_rack_dev)];

        // Case 1: pinned slot (RT_ALLOWED_RACK_U {1 2} + RT_RACK_U 1 -> domain len 1) -> false
        let mut cs = crate::verilog_constraints::uninvoked();
        cs.obligations = vec![
            clause(
                "r0/sw",
                ConstraintProperty::AllowedRackU,
                ConstraintValue::Alternatives(vec!["1".into(), "2".into()]),
            ),
            clause(
                "r0/sw",
                ConstraintProperty::RackU,
                ConstraintValue::Unsigned(1),
            ),
        ];
        assert!(
            !has_moving_port_faces(&cs, &src, |t| src.resolve_chain(t), |k| src.bound_of(k))
                .unwrap()
        );

        // Case 2: single-choice slot (RT_ALLOWED_RACK_U {1} -> domain len 1) -> false
        cs.obligations = vec![clause(
            "r0/sw",
            ConstraintProperty::AllowedRackU,
            ConstraintValue::Alternatives(vec!["1".into()]),
        )];
        assert!(
            !has_moving_port_faces(&cs, &src, |t| src.resolve_chain(t), |k| src.bound_of(k))
                .unwrap()
        );

        // Case 3: non-rack-ancestor multi-choice -> false
        cs.obligations = vec![clause(
            "loose",
            ConstraintProperty::AllowedRackU,
            ConstraintValue::Alternatives(vec!["1".into(), "2".into()]),
        )];
        assert!(
            !has_moving_port_faces(&cs, &src, |t| src.resolve_chain(t), |k| src.bound_of(k))
                .unwrap()
        );

        // Case 4: genuine moving rack occupant with port_geometry -> true
        cs.obligations = vec![clause(
            "r0/sw",
            ConstraintProperty::AllowedRackU,
            ConstraintValue::Alternatives(vec!["1".into(), "2".into()]),
        )];
        assert!(
            has_moving_port_faces(&cs, &src, |t| src.resolve_chain(t), |k| src.bound_of(k))
                .unwrap()
        );
    }

    #[test]
    fn moving_reach_faces_default_pool_fallback() {
        let pool_1_spec = bind_spec(
            json!({
                "format": "computwin.specifications.v1",
                "components": [{
                    "id": "t.pool1.v1",
                    "revision": "1",
                    "kind": "switch",
                    "source": {"title": "t", "reference": "t", "revision": "1"},
                    "modes": [],
                    "facts": {"rack_units": {"value": {"literal": 2}, "unit": "rack_units"}},
                    "terminals": [
                        {"id": "p0", "logical_index": 0, "connector": "LcDuplex", "modes": []},
                        {"id": "p1", "logical_index": 1, "connector": "LcDuplex", "modes": []}
                    ],
                    "interfaces": {
                        "uplink": {"direction": "inout", "granularity": "link", "binding": {"kind": "pool", "width": 1, "allowed": ["p1", "p0"]}}
                    },
                    "port_geometry": [
                        {"face": "front", "terminals": ["p0", "p1"], "x_mm": "0", "y_mm": "10", "x_pitch_mm": "20"}
                    ]
                }]
            }),
            &[("uplink", 1)],
        );
        let pool_2_spec = bind_spec(
            json!({
                "format": "computwin.specifications.v1",
                "components": [{
                    "id": "t.pool2.v1",
                    "revision": "1",
                    "kind": "switch",
                    "source": {"title": "t", "reference": "t", "revision": "1"},
                    "modes": [],
                    "facts": {"rack_units": {"value": {"literal": 2}, "unit": "rack_units"}},
                    "terminals": [
                        {"id": "p0", "logical_index": 0, "connector": "LcDuplex", "modes": []},
                        {"id": "p1", "logical_index": 1, "connector": "LcDuplex", "modes": []},
                        {"id": "p2", "logical_index": 2, "connector": "LcDuplex", "modes": []}
                    ],
                    "interfaces": {
                        "uplink": {"direction": "inout", "granularity": "link", "binding": {"kind": "pool", "width": 2, "allowed": ["p2", "p0", "p1"]}}
                    },
                    "port_geometry": [
                        {"face": "front", "terminals": ["p0", "p1", "p2"], "x_mm": "0", "y_mm": "10", "x_pitch_mm": "10"}
                    ]
                }]
            }),
            &[("uplink", 2)],
        );
        let multi_iface_spec = bind_spec(
            json!({
                "format": "computwin.specifications.v1",
                "components": [{
                    "id": "t.multi_pool.v1",
                    "revision": "1",
                    "kind": "switch",
                    "source": {"title": "t", "reference": "t", "revision": "1"},
                    "modes": [],
                    "facts": {"rack_units": {"value": {"literal": 2}, "unit": "rack_units"}},
                    "terminals": [
                        {"id": "p0", "logical_index": 0, "connector": "LcDuplex", "modes": []},
                        {"id": "p1", "logical_index": 1, "connector": "LcDuplex", "modes": []}
                    ],
                    "interfaces": {
                        "a": {"direction": "inout", "granularity": "link", "binding": {"kind": "pool", "width": 1, "allowed": ["p0", "p1"]}},
                        "b": {"direction": "inout", "granularity": "link", "binding": {"kind": "pool", "width": 1, "allowed": ["p0", "p1"]}}
                    },
                    "port_geometry": [
                        {"face": "front", "terminals": ["p0", "p1"], "x_mm": "0", "y_mm": "10", "x_pitch_mm": "20"}
                    ]
                }]
            }),
            &[("a", 1), ("b", 1)],
        );

        let mut src = TestSource::new();
        let d1 = src.push_term(TestTerm {
            kind: Some(ComponentKind::Switch),
            terminals: vec!["p0".into(), "p1".into()],
            bound: Some(pool_1_spec),
            ..Default::default()
        });
        let d2 = src.push_term(TestTerm {
            kind: Some(ComponentKind::Switch),
            terminals: vec!["p0".into(), "p1".into(), "p2".into()],
            bound: Some(pool_2_spec),
            ..Default::default()
        });
        let dm = src.push_term(TestTerm {
            kind: Some(ComponentKind::Switch),
            terminals: vec!["p0".into(), "p1".into()],
            bound: Some(multi_iface_spec),
            ..Default::default()
        });
        let rack = src.push_term(TestTerm {
            children: vec![("d1".into(), d1), ("d2".into(), d2), ("dm".into(), dm)],
            kind: Some(ComponentKind::Rack),
            bound: Some(rack_spec()),
            ..Default::default()
        });
        src.terms[0].children = vec![("r0".into(), rack)];

        // 1. Single-lane default pool (width=1) -> r0/d1/p0
        let mut cs = crate::verilog_constraints::uninvoked();
        cs.obligations = vec![clause(
            "r0/d1",
            ConstraintProperty::AllowedRackU,
            ConstraintValue::Alternatives(vec!["1".into(), "2".into()]),
        )];
        let faces = moving_reach_faces(
            &cs,
            &BTreeSet::new(),
            &src,
            |t| src.resolve_chain(t),
            |k| src.bound_of(k),
            &[],
            |_| Ok(false),
            || anyhow::anyhow!("unresolved_pool"),
            || anyhow::anyhow!("unsupported_non_leaf"),
        )
        .unwrap();
        assert_eq!(faces.len(), 1);
        assert_eq!(faces[0].0, "r0/d1/p0");

        // 2. Positioned pin skips Pool cleanly
        let faces_pos = moving_reach_faces(
            &cs,
            &BTreeSet::from(["r0/d1/uplink"]),
            &src,
            |t| src.resolve_chain(t),
            |k| src.bound_of(k),
            &[],
            |_| Ok(false),
            || anyhow::anyhow!("unresolved_pool"),
            || anyhow::anyhow!("unsupported_non_leaf"),
        )
        .unwrap();
        assert!(faces_pos.is_empty());

        // 3. Pin clause targeting r0/d1 -> Err(unresolved_pool)
        let err = moving_reach_faces(
            &cs,
            &BTreeSet::new(),
            &src,
            |t| src.resolve_chain(t),
            |k| src.bound_of(k),
            &[],
            |t| Ok(t == "r0/d1"),
            || anyhow::anyhow!("unresolved_pool"),
            || anyhow::anyhow!("unsupported_non_leaf"),
        )
        .unwrap_err();
        assert!(format!("{err:#}").contains("unresolved_pool"));

        // 4. Sibling has_pin_clause (r0/d2) does NOT affect r0/d1
        let faces_sib = moving_reach_faces(
            &cs,
            &BTreeSet::new(),
            &src,
            |t| src.resolve_chain(t),
            |k| src.bound_of(k),
            &[],
            |t| Ok(t == "r0/d2"),
            || anyhow::anyhow!("unresolved_pool"),
            || anyhow::anyhow!("unsupported_non_leaf"),
        )
        .unwrap();
        assert_eq!(faces_sib.len(), 1);
        assert_eq!(faces_sib[0].0, "r0/d1/p0");

        // 5. Multi-lane default pool (width=2) -> r0/d2/p0 and r0/d2/p1
        cs.obligations = vec![clause(
            "r0/d2",
            ConstraintProperty::AllowedRackU,
            ConstraintValue::Alternatives(vec!["1".into(), "2".into()]),
        )];
        let faces_w2 = moving_reach_faces(
            &cs,
            &BTreeSet::new(),
            &src,
            |t| src.resolve_chain(t),
            |k| src.bound_of(k),
            &[],
            |_| Ok(false),
            || anyhow::anyhow!("unresolved_pool"),
            || anyhow::anyhow!("unsupported_non_leaf"),
        )
        .unwrap();
        let names_w2: Vec<_> = faces_w2.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names_w2, vec!["r0/d2/p0", "r0/d2/p1"]);

        // 6. Partial ports (matching.len() == 1 != width 2) -> Err(unresolved_pool)
        let partial = [PortChoice {
            owner: "r0/d2".into(),
            interface: "uplink".into(),
            position: 0,
            terminal: "p0".into(),
            pinned: false,
            specification: "t.pool2.v1".into(),
            sources: Vec::new(),
        }];
        let err_partial = moving_reach_faces(
            &cs,
            &BTreeSet::new(),
            &src,
            |t| src.resolve_chain(t),
            |k| src.bound_of(k),
            &partial,
            |_| Ok(false),
            || anyhow::anyhow!("unresolved_pool"),
            || anyhow::anyhow!("unsupported_non_leaf"),
        )
        .unwrap_err();
        assert!(format!("{err_partial:#}").contains("unresolved_pool"));

        // 7. Multi-interface disjoint default pool -> r0/dm/p0 and r0/dm/p1
        cs.obligations = vec![clause(
            "r0/dm",
            ConstraintProperty::AllowedRackU,
            ConstraintValue::Alternatives(vec!["1".into(), "2".into()]),
        )];
        let faces_multi = moving_reach_faces(
            &cs,
            &BTreeSet::new(),
            &src,
            |t| src.resolve_chain(t),
            |k| src.bound_of(k),
            &[],
            |_| Ok(false),
            || anyhow::anyhow!("unresolved_pool"),
            || anyhow::anyhow!("unsupported_non_leaf"),
        )
        .unwrap();
        let names_multi: Vec<_> = faces_multi.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names_multi, vec!["r0/dm/p0", "r0/dm/p1"]);
    }

    #[test]
    fn folded_moving_reach_faces_admits_intra_class_and_refuses_cross_class() {
        let mut src = TestSource::new();
        let right_term = src.push_term(TestTerm {
            kind: Some(ComponentKind::Switch),
            terminals: vec!["nic0".into(), "nic1".into()],
            bound: Some(fixed_device_spec()),
            ..Default::default()
        });
        let sw_term = src.push_term(TestTerm {
            kind: Some(ComponentKind::Switch),
            terminals: vec!["nic0".into(), "nic1".into()],
            bound: Some(fixed_device_spec()),
            ..Default::default()
        });
        let core_term = src.push_term(TestTerm {
            kind: Some(ComponentKind::Switch),
            terminals: vec!["nic0".into(), "nic1".into()],
            bound: Some(fixed_device_spec()),
            ..Default::default()
        });
        let cable_term = src.push_term(TestTerm {
            kind: Some(ComponentKind::Cable),
            terminals: vec!["a".into(), "b".into()],
            cable_partner: Some((LocalPin(0), LocalPin(1))),
            bound: Some(cable_spec()),
            ..Default::default()
        });
        // rack_mod children: 0=right_a, 1=sw_a, 2=c_ra (cabling right_a/nic0 -> sw_a/nic0)
        // Note nic1 on right_a is unconnected!
        let mut rack_pins = PinsOf {
            nets: vec![
                LocalNetEnds {
                    ends: vec![
                        NetEnd {
                            offset: 0,
                            len: 1,
                            end: End::Part {
                                cell: LocalCell(0),
                                pin: LocalPin(0),
                            },
                        },
                        NetEnd {
                            offset: 0,
                            len: 1,
                            end: End::Part {
                                cell: LocalCell(2),
                                pin: LocalPin(0),
                            },
                        },
                    ],
                },
                LocalNetEnds {
                    ends: vec![
                        NetEnd {
                            offset: 0,
                            len: 1,
                            end: End::Part {
                                cell: LocalCell(2),
                                pin: LocalPin(1),
                            },
                        },
                        NetEnd {
                            offset: 0,
                            len: 1,
                            end: End::Part {
                                cell: LocalCell(1),
                                pin: LocalPin(0),
                            },
                        },
                    ],
                },
            ],
            ..Default::default()
        };
        rack_pins.index();
        let rack_term = src.push_term(TestTerm {
            children: vec![
                ("right_a".into(), right_term),
                ("sw_a".into(), sw_term),
                ("c_ra".into(), cable_term),
            ],
            pins: rack_pins,
            kind: Some(ComponentKind::Rack),
            bound: Some(rack_spec()),
            ..Default::default()
        });
        // Root has r[0], r[1] (both rack_term), core_sw, c_cross
        src.terms[0].children = vec![
            ("r[0]".into(), rack_term),
            ("r[1]".into(), rack_term),
            ("core_sw".into(), core_term),
            ("c_cross".into(), cable_term),
        ];

        let rep_chain = vec![(TermKey(0), LocalCell(0)), (rack_term, LocalCell(0))];
        let slots = vec![PlacementSlot {
            term: TermKey(0),
            rel_chain: rep_chain.clone(),
            target: "r[0]/right_a".into(),
            root_chain: rep_chain,
            root_ranges: vec![Some((0, 1024)), None],
            full_term: false,
            weight: 1024,
            allowed: vec![1, 5],
            pin: None,
            preferred: Vec::new(),
        }];
        let mut rep = crate::verilog_constraints::uninvoked();
        rep.obligations = vec![clause(
            "r[0]/right_a",
            ConstraintProperty::AllowedRackU,
            ConstraintValue::Alternatives(vec!["1".into(), "5".into()]),
        )];

        // 1. Intra-class r[0]/right_a/nic0 -> r[0]/sw_a/nic0 (with nic1 unconnected) -> Ok
        let faces = folded_moving_reach_faces(
            &slots,
            &rep,
            &BTreeSet::new(),
            &src,
            |t| src.resolve_chain(t),
            |k| src.bound_of(k),
            &[],
            |_| Ok(false),
            || anyhow::anyhow!("unresolved_pool"),
            || anyhow::anyhow!("unsupported_non_leaf"),
        )
        .unwrap();
        assert_eq!(faces.len(), 2);

        // 2. World-pinned peer on weight > 1 (r[0]/sw_a/nic0 in positioned_pins) -> Refused
        let err_pinned_peer = folded_moving_reach_faces(
            &slots,
            &rep,
            &BTreeSet::from(["r[0]/sw_a/nic0"]),
            &src,
            |t| src.resolve_chain(t),
            |k| src.bound_of(k),
            &[],
            |_| Ok(false),
            || anyhow::anyhow!("unresolved_pool"),
            || anyhow::anyhow!("unsupported_non_leaf"),
        )
        .unwrap_err();
        assert!(format!("{err_pinned_peer:#}").contains("unsupported_non_leaf"));

        // 3. Cross-rack cable from r[0]/right_a/nic1 -> core_sw/nic0 via root c_cross -> Refused
        // Connect rack_term port nic1 via a stub on rack_term to root c_cross -> core_sw!
        src.terms[rack_term.index()].pins.nets.push(LocalNetEnds {
            ends: vec![NetEnd {
                offset: 0,
                len: 1,
                end: End::Part {
                    cell: LocalCell(0),
                    pin: LocalPin(1),
                },
            }],
        });
        src.terms[rack_term.index()]
            .pins
            .stubs
            .push(crate::build::internal::Stub {
                port: "ext".into(),
                offset: 0,
                len: 1,
                net: LocalNet(2),
                net_offset: 0,
            });
        src.terms[rack_term.index()].pins.index();
        src.terms[0].pins = PinsOf {
            nets: vec![
                LocalNetEnds {
                    ends: vec![
                        NetEnd {
                            offset: 0,
                            len: 1,
                            end: End::Stub {
                                cell: LocalCell(0),
                                class: LocalNet(2),
                                offset: 0,
                            },
                        },
                        NetEnd {
                            offset: 0,
                            len: 1,
                            end: End::Part {
                                cell: LocalCell(3),
                                pin: LocalPin(0),
                            },
                        },
                    ],
                },
                LocalNetEnds {
                    ends: vec![
                        NetEnd {
                            offset: 0,
                            len: 1,
                            end: End::Part {
                                cell: LocalCell(3),
                                pin: LocalPin(1),
                            },
                        },
                        NetEnd {
                            offset: 0,
                            len: 1,
                            end: End::Part {
                                cell: LocalCell(2),
                                pin: LocalPin(0),
                            },
                        },
                    ],
                },
            ],
            ..Default::default()
        };
        src.terms[0].pins.index();

        let err_cross = folded_moving_reach_faces(
            &slots,
            &rep,
            &BTreeSet::new(),
            &src,
            |t| src.resolve_chain(t),
            |k| src.bound_of(k),
            &[],
            |_| Ok(false),
            || anyhow::anyhow!("unresolved_pool"),
            || anyhow::anyhow!("unsupported_non_leaf"),
        )
        .unwrap_err();
        assert!(format!("{err_cross:#}").contains("unsupported_non_leaf"));

        // 4. Representative r[0] has exported pin `ext` (nic1) unconnected at root while
        //    non-representative r[1] attaches c_cross at root -> MUST refuse, never drop reach.
        src.terms[0].pins = PinsOf {
            nets: vec![
                LocalNetEnds {
                    ends: vec![
                        NetEnd {
                            offset: 0,
                            len: 1,
                            end: End::Stub {
                                cell: LocalCell(1),
                                class: LocalNet(2),
                                offset: 0,
                            },
                        },
                        NetEnd {
                            offset: 0,
                            len: 1,
                            end: End::Part {
                                cell: LocalCell(3),
                                pin: LocalPin(0),
                            },
                        },
                    ],
                },
                LocalNetEnds {
                    ends: vec![
                        NetEnd {
                            offset: 0,
                            len: 1,
                            end: End::Part {
                                cell: LocalCell(3),
                                pin: LocalPin(1),
                            },
                        },
                        NetEnd {
                            offset: 0,
                            len: 1,
                            end: End::Part {
                                cell: LocalCell(2),
                                pin: LocalPin(0),
                            },
                        },
                    ],
                },
            ],
            ..Default::default()
        };
        src.terms[0].pins.index();

        let err_r1_cabled = folded_moving_reach_faces(
            &slots,
            &rep,
            &BTreeSet::new(),
            &src,
            |t| src.resolve_chain(t),
            |k| src.bound_of(k),
            &[],
            |_| Ok(false),
            || anyhow::anyhow!("unresolved_pool"),
            || anyhow::anyhow!("unsupported_non_leaf"),
        )
        .unwrap_err();
        assert!(format!("{err_r1_cabled:#}").contains("unsupported_non_leaf"));
    }
}
