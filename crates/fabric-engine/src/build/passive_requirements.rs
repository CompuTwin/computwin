//! Select modes on passive routes reached by authored net selectors.

use super::{
    constraints::{resolve_from, selected_wire, term_of},
    internal::{LocalNet, LocalPin},
    parts::Bound,
    port_pools::CableChoices,
    wiring::{self, Attached, Pinned, WireSource},
    BuildCx, LocalCell,
};
use crate::{
    verilog,
    verilog_constraints::{self, ConfiguredCable},
    verilog_internal::{mode_key, ExportedModeLimits},
};
use anyhow::{Context, Result};
use fabric_model::{
    normalized::{Model, TermKey},
    path_order::compare_paths,
};
use fabric_verilog::{
    constraints::{
        ConstraintObligation, ConstraintProperty as P, ConstraintSet, ConstraintValue, Evaluated,
        ObjectKind,
    },
    specification::{BoundSpecification, ComponentKind},
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub(crate) fn mated_end(ends: &[Attached]) -> Option<&Attached> {
    let mut peers = ends
        .iter()
        .filter(|end| end.kind != ComponentKind::Cable && wiring::is_end(end.kind));
    let peer = peers.next()?;
    (peers.next().is_none() && peer.outer.is_some()).then_some(peer)
}

fn direct_end(ends: &[Attached]) -> Option<&Pinned> {
    let peer = mated_end(ends)?;
    (peer.outer.as_ref() == Some(&peer.leaf)).then_some(&peer.leaf)
}

#[derive(PartialEq, Eq)]
enum Mates {
    PassiveRoute,
    GroupedPassiveRoute,
    ClosedDeviceMates,
}

struct CableDomain {
    bound: Arc<BoundSpecification>,
    candidates: Vec<ConfiguredCable>,
}

fn direct_cable_shape(
    source: &impl WireSource,
    term: TermKey,
    bound: &BoundSpecification,
) -> Result<bool> {
    Ok(crate::verilog_harness::is_harness(bound)
        || (bound.specification.terminals.len() == 2
            && source.cable_partner(term, LocalPin(0))? == Some(LocalPin(1))
            && source.cable_partner(term, LocalPin(1))? == Some(LocalPin(0))))
}

/// Each bound export pointing to this leaf lies on its ancestor chain.
/// Collect its allowed tuples only after confirming the declared alias is wired.
pub(crate) fn export_mode_limits(
    source: &impl WireSource,
    root: TermKey,
    leaf: &Pinned,
    leaf_name: &str,
    leaf_id: &str,
    bound_of: &mut impl FnMut(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
    limits: &mut ExportedModeLimits,
) -> Result<bool> {
    let terms = wiring::terms_along(source, root, &leaf.chain);
    for (depth, &term) in terms[..leaf.chain.len()].iter().enumerate() {
        for (&pin, (below, target_pin)) in source.exports(term)?.iter() {
            if !leaf.chain[depth..].starts_with(below) {
                continue;
            }
            let target = Pinned {
                chain: leaf.chain[..depth + below.len()].to_vec(),
                pin: *target_pin,
            };
            if wiring::canonical(source, root, &target)? != *leaf {
                continue;
            }
            let alias = Pinned {
                chain: leaf.chain[..depth].to_vec(),
                pin: LocalPin(pin),
            };
            if depth == 0 || !wiring::terminals_share_net(source, root, leaf, &alias)? {
                return Ok(false);
            }
            let part = bound_of(term)?.context("a physical export has no specification")?;
            let terminal = &part.specification.terminals[pin as usize];
            let modes = terminal
                .modes
                .iter()
                .map(|id| mode_key(&part.modes[id]))
                .collect();
            let owner = wiring::render_chain(source, root, &alias.chain);
            limits
                .entry((leaf_name.to_owned(), leaf_id.to_owned()))
                .or_default()
                .push(((owner, terminal.id.clone()), modes));
        }
    }
    Ok(true)
}

/// Intersect the cable's candidates with the permissions of every mated
/// terminal and its wired exports. For a harness the intersection covers
/// the whole assembly, with one operating mode shared by all its legs.
fn cable_domain(
    source: &impl WireSource,
    root: TermKey,
    chain: &[LocalCell],
    name: &String,
    mates: Mates,
    bound_of: &mut impl FnMut(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
) -> Result<Option<CableDomain>> {
    Ok(
        cable_domain_for_mates(source, root, chain, name, mates, bound_of)?
            .filter(|domain| !domain.candidates.is_empty()),
    )
}

/// The domain may be empty after every physical mate and its exports have
/// been proved. Missing mating evidence still leaves the domain unknown.
fn cable_domain_for_mates(
    source: &impl WireSource,
    root: TermKey,
    chain: &[LocalCell],
    name: &String,
    mates: Mates,
    bound_of: &mut impl FnMut(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
) -> Result<Option<CableDomain>> {
    let needs_choice = mates == Mates::ClosedDeviceMates;
    cable_domain_for_placements(source, root, chain, name, mates, &mut |term, placed| {
        Ok(bound_of(term)?.filter(|bound| {
            !needs_choice
                || placed != chain
                || verilog::cable_terminal_modes(bound).take(2).count() == 2
        }))
    })
}

fn cable_domain_for_placements(
    source: &impl WireSource,
    root: TermKey,
    chain: &[LocalCell],
    name: &String,
    mates: Mates,
    bound_of: &mut impl FnMut(TermKey, &[LocalCell]) -> Result<Option<Arc<BoundSpecification>>>,
) -> Result<Option<CableDomain>> {
    let term = *wiring::terms_along(source, root, chain)
        .last()
        .expect("cable term");
    let Some(bound) = bound_of(term, chain)? else {
        return Ok(None);
    };
    let harness = crate::verilog_harness::is_harness(&bound);
    let terminals = bound.specification.terminals.len();
    if harness && mates != Mates::ClosedDeviceMates {
        return Ok(None);
    }
    if !harness && terminals != 2 && mates != Mates::GroupedPassiveRoute {
        return Ok(None);
    }
    if mates == Mates::PassiveRoute
        && (source.cable_partner(term, LocalPin(0))? != Some(LocalPin(1))
            || source.cable_partner(term, LocalPin(1))? != Some(LocalPin(0)))
    {
        return Ok(None);
    }
    if mates == Mates::GroupedPassiveRoute {
        for pin in (0..terminals).map(|pin| LocalPin(pin as u32)) {
            let Some(peer) = source.cable_partner(term, pin)? else {
                return Ok(None);
            };
            if peer == pin
                || peer.0 as usize >= terminals
                || source.cable_partner(term, peer)? != Some(pin)
            {
                return Ok(None);
            }
        }
    }
    let mut dark = Vec::new();
    if harness {
        let specification = &bound.specification;
        let common = crate::verilog_harness::common_face(name, specification)?;
        for branch in crate::verilog_harness::branch_faces(name, specification, common)? {
            let pins = branch
                .lanes
                .iter()
                .map(|lane| {
                    specification
                        .terminals
                        .iter()
                        .position(|terminal| terminal.id == lane.id)
                        .map(|index| LocalPin(index as u32))
                        .context("unknown harness branch terminal")
                })
                .collect::<Result<Vec<_>>>()?;
            if wiring::harness_branch_is_dark(source, root, chain, &pins)? {
                dark.extend(pins);
            }
        }
    }
    let mut compatible = verilog::all_cable_modes(&bound);
    for (index, terminal) in bound.specification.terminals.iter().enumerate() {
        let local = LocalPin(index as u32);
        if dark.contains(&local) {
            continue;
        }
        let pin = Pinned {
            chain: chain.to_vec(),
            pin: local,
        };
        if root != source.root() && !wiring::terminal_net_closes_in(source, root, chain, pin.pin)? {
            return Ok(None);
        }
        let Some(ends) = wiring::net_ends(source, root, &pin)? else {
            return Ok(None);
        };
        let Some(peer) = mated_end(&ends) else {
            return Ok(None);
        };
        let outer = peer.outer.as_ref().expect("a mate with an outer terminal");
        let mut export_limits = ExportedModeLimits::new();
        if mates == Mates::ClosedDeviceMates {
            let outer_term = *wiring::terms_along(source, root, &outer.chain)
                .last()
                .expect("outer terminal term");
            if ends.len() != 2
                || !source
                    .kind(outer_term)?
                    .is_some_and(ComponentKind::is_device)
                || !wiring::terminal_net_closes_in(source, root, chain, pin.pin)?
            {
                return Ok(None);
            }
        } else if outer != &peer.leaf {
            return Ok(None);
        }
        let peer = &peer.leaf;
        let peer_term = *wiring::terms_along(source, root, &peer.chain)
            .last()
            .expect("peer term");
        let peer_bound = bound_of(peer_term, &peer.chain)?.context("missing mated part")?;
        let peer_name = wiring::render_chain(source, root, &peer.chain);
        let peer_terminal = &peer_bound.specification.terminals[peer.pin.0 as usize];
        if mates == Mates::ClosedDeviceMates
            && (!export_mode_limits(
                source,
                root,
                &pin,
                name,
                &terminal.id,
                &mut |term| bound_of(term, &[]),
                &mut export_limits,
            )? || !export_mode_limits(
                source,
                root,
                peer,
                &peer_name,
                &peer_terminal.id,
                &mut |term| bound_of(term, &[]),
                &mut export_limits,
            )?)
        {
            return Ok(None);
        }
        verilog::narrow_compatible(
            &mut compatible,
            [
                (name, &bound, terminal),
                (&peer_name, &peer_bound, peer_terminal),
            ],
            &Default::default(),
            &export_limits,
        )?;
    }
    let candidates = if compatible.is_empty() {
        Vec::new()
    } else {
        let (length, _) = crate::verilog_cable_rows::cable_length(name, &bound)?;
        verilog::cable_candidates_of(&bound, &compatible, length)
    };
    Ok(Some(CableDomain { candidates, bound }))
}

fn named_net_ends(cx: &BuildCx<'_>, scope: TermKey, net: &str) -> Result<Option<Vec<Attached>>> {
    owned_net_ends(cx, cx, scope, net)
}

fn owned_net_ends(
    cx: &BuildCx<'_>,
    source: &impl ModeSource,
    scope: TermKey,
    net: &str,
) -> Result<Option<Vec<Attached>>> {
    let Some((chain, class, offset)) = named_net_coordinates(cx, source, scope, net)? else {
        return Ok(None);
    };
    scoped_wire_ends(source, scope, &chain, class, offset)
}

pub(crate) fn selected_named_net_ends(
    cx: &BuildCx<'_>,
    root: TermKey,
    name: &str,
) -> Result<Option<Vec<Attached>>> {
    let Some((chain, net, offset)) = named_net_coordinates(cx, cx, root, name)? else {
        return Ok(None);
    };
    selected_wire_ends(cx, root, &chain, net, offset).map(Some)
}

pub(crate) fn selected_wire_ends(
    source: &impl WireSource,
    root: TermKey,
    chain: &[LocalCell],
    net: LocalNet,
    offset: u64,
) -> Result<Vec<Attached>> {
    wiring::climb_and_resolve_named_net(source, root, chain, net, offset)
}

fn named_net_coordinates(
    cx: &BuildCx<'_>,
    source: &impl ModeSource,
    scope: TermKey,
    net: &str,
) -> Result<Option<(Vec<LocalCell>, LocalNet, u64)>> {
    let resolved = resolve_from(cx, scope, net)?;
    if resolved
        .as_ref()
        .is_some_and(|at| !source.holds_chain(&at.chain))
    {
        return Ok(None);
    }
    let (chain, term, tail) = match &resolved {
        Some(at) => (
            at.chain.iter().map(|(_, cell)| *cell).collect::<Vec<_>>(),
            term_of(cx.ids(), &at.chain),
            at.tail.as_str(),
        ),
        None => (Vec::new(), scope, net),
    };
    let Some(wire) = selected_wire(cx, term, tail) else {
        return Ok(None);
    };
    let Some((class, offset)) = cx.design().nets.types[cx.ids().name(term)].class_of_wire(wire)
    else {
        return Ok(None);
    };
    Ok(Some((chain, LocalNet(class), offset)))
}

pub(crate) fn named_wire_ends(
    source: &impl WireSource,
    scope: TermKey,
    chain: &[LocalCell],
    net: LocalNet,
    offset: u64,
) -> Result<Vec<Attached>> {
    wiring::climb_and_resolve(source, scope, chain, chain.len(), net, offset)
}

pub(crate) fn scoped_wire_ends(
    source: &impl WireSource,
    scope: TermKey,
    chain: &[LocalCell],
    net: LocalNet,
    offset: u64,
) -> Result<Option<Vec<Attached>>> {
    if scope != source.root() && !wiring::named_net_closes_in(source, scope, chain, net, offset)? {
        return Ok(None);
    }
    named_wire_ends(source, scope, chain, net, offset).map(Some)
}

pub(super) fn closed_cable_modes(
    cx: &BuildCx<'_>,
    scope: TermKey,
    path: &[LocalCell],
    name: &String,
) -> Result<Option<Vec<ConfiguredCable>>> {
    Ok(cable_domain(
        cx,
        scope,
        path,
        name,
        Mates::ClosedDeviceMates,
        &mut |term| Ok(cx.get::<Bound>(term)?.as_ref().clone()),
    )?
    .map(|domain| domain.candidates))
}

/// All closed device-mated cable configurations, including single-mode cables
/// and empty domains so hard net requirements on fixed-mode stock fail at
/// mode-check priority before rack overlap.
pub(super) fn closed_hard_cable_domain(
    cx: &BuildCx<'_>,
    scope: TermKey,
    path: &[LocalCell],
    name: &String,
) -> Result<Option<Vec<ConfiguredCable>>> {
    Ok(cable_domain_for_placements(
        cx,
        scope,
        path,
        name,
        Mates::ClosedDeviceMates,
        &mut |term, _| Ok(cx.get::<Bound>(term)?.as_ref().clone()),
    )?
    .map(|domain| domain.candidates))
}

/// The physical cables on an entire named bus, when no bit escapes the declaring frame.
pub(crate) fn closed_bus_cables(
    cx: &BuildCx<'_>,
    start: TermKey,
    selector: &str,
) -> Result<Option<BTreeSet<Vec<LocalCell>>>> {
    let at = resolve_from(cx, start, selector)?;
    let (chain, term, net) = match &at {
        Some(at) => (
            at.chain.iter().map(|&(_, cell)| cell).collect::<Vec<_>>(),
            term_of(cx.ids(), &at.chain),
            at.tail.as_str(),
        ),
        None => (Vec::new(), start, selector),
    };
    let module = cx.ids().name(term);
    use fabric_verilog::elaborate::Bit;
    // An unindexed bus denotes the union of the cables on its bits.
    // A net exported beyond this frame can acquire other cables there.
    let Some((_, bus)) = cx.design().modules[module]
        .netnames
        .iter()
        .find(|(id, n)| fabric_model::identifier_escape::escape(id) == net && n.bits.len() > 1)
    else {
        return Ok(None);
    };
    let mut leaves = BTreeSet::new();
    for bit in bus.bits.iter() {
        let Bit::Wire(wire) = bit else {
            continue;
        };
        let Some((class, offset)) = cx.design().nets.types[module].class_of_wire(wire) else {
            continue;
        };
        let local = LocalNet(class);
        if start != cx.ids().root()
            && !wiring::named_net_closes_in(cx, start, &chain, local, offset)?
        {
            return Ok(None);
        }
        leaves.extend(
            wiring::climb_and_resolve_named_net(cx, start, &chain, local, offset)?
                .into_iter()
                .filter(|e| e.kind == ComponentKind::Cable)
                .map(|e| e.leaf.chain),
        );
    }

    Ok((!leaves.is_empty()).then_some(leaves))
}

/// Require one physically compatible configuration of each cable selected by
/// a named net. The same authored clause can specialize several bus leads.
pub(super) fn required_configurations(
    cx: &BuildCx<'_>,
    scope: TermKey,
    clause: &ConstraintObligation,
) -> Result<Option<Vec<(Vec<usize>, String)>>> {
    if clause.kind != ObjectKind::Net {
        return Ok(None);
    }
    let paths = if let Some(ends) = named_net_ends(cx, scope, &clause.target)? {
        let mut cables = ends
            .into_iter()
            .filter(|end| end.kind == ComponentKind::Cable);
        let (Some(cable), None) = (cables.next(), cables.next()) else {
            return Ok(None);
        };
        BTreeSet::from([cable.leaf.chain])
    } else {
        let Some(cables) = closed_bus_cables(cx, scope, &clause.target)? else {
            return Ok(None);
        };
        cables
    };
    let mut choices = Vec::with_capacity(paths.len());
    for path in paths {
        let name = wiring::render_chain(cx, scope, &path);
        let Some(candidates) = closed_cable_modes(cx, scope, &path, &name)? else {
            return Ok(None);
        };
        let mut allowed =
            candidates
                .into_iter()
                .filter(|candidate| match (&clause.property, &clause.value) {
                    (P::RequireMode, ConstraintValue::Text(mode)) => candidate.mode == *mode,
                    (P::RequireRateBps, ConstraintValue::Unsigned(rate)) => {
                        candidate.rate_bps == Some(*rate)
                    }
                    _ => false,
                });
        let Some(selected) = allowed.next().filter(|_| allowed.next().is_none()) else {
            return Ok(None);
        };
        choices.push((
            path.iter().map(|cell| cell.index()).collect(),
            selected.mode,
        ));
    }
    Ok(Some(choices))
}

pub(crate) fn hard_requirement(property: P) -> bool {
    matches!(
        property,
        P::RequireMode | P::RequireRateBps | P::MinRateBps | P::MaxLengthMm
    )
}

/// Jointly solve the physical paths reached by named net clauses. The chains
/// address particular cable cells, so equal parts on other paths keep their own choices.
pub(super) fn named_path_modes(
    cx: &BuildCx<'_>,
    constraints: &Evaluated,
    objectives: &[String],
) -> Result<Option<(CableChoices, BTreeMap<Vec<LocalCell>, String>)>> {
    if constraints.scoped.iter().any(|o| {
        o.obligation.kind == ObjectKind::Net
            && (hard_requirement(o.obligation.property)
                || o.obligation.property == P::PreferredMode)
    }) {
        return Ok(None);
    }
    if objectives.is_empty()
        && constraints
            .root
            .obligations
            .iter()
            .any(|o| o.kind == ObjectKind::Net && o.property == P::PreferredMode)
    {
        return Ok(None);
    }
    let Some(selection) = choose_paths(
        cx,
        cx.ids().root(),
        "",
        &constraints.root,
        objectives,
        |target| named_net_ends(cx, cx.ids().root(), target),
        |term| Ok(cx.get::<Bound>(term)?.as_ref().clone()),
        None,
        None,
        None,
    )?
    else {
        return Ok(None);
    };
    let chains: BTreeMap<Vec<LocalCell>, String> = selection
        .modes
        .values()
        .map(|(chain, mode)| (chain.clone(), mode.mode.clone()))
        .collect();
    let choices = path_assessments(cx, "", &constraints.root, selection)?;
    Ok(Some((choices, chains)))
}

pub(super) fn choose_placed_path_modes(
    cx: &BuildCx<'_>,
    root: TermKey,
    constraints: &ConstraintSet,
    objectives: &[String],
) -> Result<Option<CableChoices>> {
    let Some(selection) = choose_paths(
        cx,
        root,
        "",
        constraints,
        objectives,
        |target| named_net_ends(cx, root, target),
        |term| Ok(cx.get::<Bound>(term)?.as_ref().clone()),
        None,
        None,
        None,
    )?
    else {
        return Ok(None);
    };
    path_assessments(cx, "", constraints, selection).map(Some)
}

/// The composed bounds check owns membership, hop counts and timing caps.
/// These clauses consume the selected modes of their physical paths.
pub(crate) fn independent_domain_clause(
    root: &ConstraintSet,
    kind: ObjectKind,
    property: P,
    name: Option<&str>,
) -> bool {
    kind == ObjectKind::Domain
        && matches!(
            property,
            P::ReachabilityTerminals
                | P::ProveCableFailures
                | P::MaxHopCount
                | P::MaxLatencyPs
                | P::MaxLatencyPathSpreadPs
                | P::MaxLatencyPairSpreadPs
        )
        && name.is_some_and(|name| root.domains.contains_key(name))
}

pub(crate) fn independent_ranked_mode_clause(
    root: &ConstraintSet,
    root_scope: bool,
    kind: ObjectKind,
    property: P,
    name: Option<&str>,
) -> bool {
    if root_scope {
        independent_domain_clause(root, kind, property, name)
    } else {
        rooted_hard_independent(kind, property)
    }
}

pub(crate) fn ranked_constraints(constraints: &ConstraintSet, scoped: bool) -> bool {
    !scoped
        && constraints
            .obligations
            .iter()
            .any(|o| o.property == P::PreferredMode)
        && ranked_root_clauses(constraints)
}

fn ranked_root_clauses(constraints: &ConstraintSet) -> bool {
    constraints.obligations.iter().all(|o| match o.kind {
        ObjectKind::Net => o.property == P::PreferredMode || hard_requirement(o.property),
        ObjectKind::Cell => matches!(o.property, P::RackU | P::PositionMm),
        ObjectKind::Domain => {
            independent_domain_clause(constraints, o.kind, o.property, Some(&o.target))
        }
        ObjectKind::Plane | ObjectKind::Contract | ObjectKind::WiringRule => {
            is_orthogonal_non_mode_clause(o.property)
        }
        _ => false,
    })
}

pub(crate) struct RankedRootModes {
    pub(crate) constraints: ConstraintSet,
    pub(crate) wires: stock_modes::selectors::SelectedWires,
}

impl RankedRootModes {
    pub(crate) fn choices(
        &self,
        source: &impl ModeSource,
        objectives: &[String],
        mut ends: impl FnMut(&str, bool) -> Result<Option<Vec<Attached>>>,
        bound_of: impl FnMut(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
    ) -> Result<Option<CableChoices>> {
        let Some(selection) = choose_paths(
            source,
            source.root(),
            "",
            &self.constraints,
            objectives,
            |name| ends(name, self.wires.contains_key(name)),
            bound_of,
            None,
            Some(&self.wires),
            None,
        )?
        else {
            return Ok(None);
        };
        path_assessments(source, "", &self.constraints, selection).map(Some)
    }
}

pub(crate) fn ranked_source_choices(
    cx: &BuildCx<'_>,
    constraints: &Evaluated,
    objectives: &[String],
) -> Result<Option<(CableChoices, Option<RankedRootModes>)>> {
    if objectives != ["RT_PREFERRED_MODE"] {
        return Ok(None);
    }
    let root = cx.ids().root();
    if constraints.scoped.iter().any(|binding| {
        matches!(
            &binding.obligation.target,
            fabric_verilog::constraints::ClauseTarget::Set(selector)
                if selector.kind == ObjectKind::Net
        )
    }) && constraints.scoped_domains.is_empty()
        && ranked_root_clauses(&constraints.root)
    {
        let mut modes = constraints.root.clone();
        let Some(wires) = stock_modes::selectors::source_root_sets(
            cx,
            constraints,
            &BTreeSet::new(),
            &mut modes,
        )?
        else {
            return Ok(None);
        };
        if !ranked_constraints(&modes, false) {
            return Ok(None);
        }
        let resolved = RankedRootModes {
            constraints: modes,
            wires,
        };
        return Ok(resolved
            .choices(
                cx,
                objectives,
                |target, selected| {
                    if selected {
                        selected_named_net_ends(cx, root, target)
                    } else {
                        named_net_ends(cx, root, target)
                    }
                },
                |term| Ok(cx.get::<Bound>(term)?.as_ref().clone()),
            )?
            .map(|choices| (choices, Some(resolved))));
    }
    let scoped = constraints.scoped.iter().any(|binding| {
        let clause = &binding.obligation;
        !independent_ranked_mode_clause(
            &constraints.root,
            binding.term == root.0,
            clause.kind,
            clause.property,
            clause.path().ok(),
        )
    });
    if !ranked_constraints(&constraints.root, scoped) {
        return Ok(None);
    }
    Ok(ranked_choices(
        cx,
        &constraints.root,
        objectives,
        |target| named_net_ends(cx, root, target),
        |term| Ok(cx.get::<Bound>(term)?.as_ref().clone()),
    )?
    .map(|choices| (choices, None)))
}

/// Latency and fixed positions can inspect a configured route without
/// adding candidates or altering its reciprocal contacts.
pub(crate) fn scoped_unranked_scope(
    root: &ConstraintSet,
    scoped: impl Iterator<Item = (ObjectKind, P)>,
) -> bool {
    if !root.planes.is_empty()
        || !root.contracts.is_empty()
        || !root.wiring_rules.is_empty()
        || !root.obligations.iter().any(|clause| {
            clause.kind == ObjectKind::Net
                && matches!(clause.property, P::RequireMode | P::RequireRateBps)
        })
        || !root.obligations.iter().all(|clause| match clause.kind {
            ObjectKind::Domain => {
                independent_domain_clause(root, clause.kind, clause.property, Some(&clause.target))
            }
            ObjectKind::Net => hard_requirement(clause.property),
            ObjectKind::Cell => matches!(clause.property, P::RackU | P::PositionMm),
            _ => false,
        })
    {
        return false;
    }
    let mut has_latency = root.obligations.iter().any(|clause| {
        matches!(
            clause.property,
            P::MaxLatencyPs | P::MaxLatencyPathSpreadPs | P::MaxLatencyPairSpreadPs
        )
    });
    for (kind, property) in scoped {
        match (kind, property) {
            (ObjectKind::Cell, P::RackU | P::PositionMm)
            | (
                ObjectKind::Domain,
                P::ReachabilityTerminals | P::MaxHopCount | P::ProveCableFailures,
            ) => {}
            (
                ObjectKind::Domain,
                P::MaxLatencyPs | P::MaxLatencyPathSpreadPs | P::MaxLatencyPairSpreadPs,
            ) => has_latency = true,
            _ => return false,
        }
    }
    has_latency
}

pub(crate) fn scoped_unranked_source_choices(
    cx: &BuildCx<'_>,
    constraints: &ConstraintSet,
) -> Result<Option<CableChoices>> {
    if super::model_checks::has_pools(cx)? {
        return Ok(None);
    }
    let root = cx.ids().root();
    Ok(scoped_unranked_choices(
        cx,
        constraints,
        |target| named_net_ends(cx, root, target),
        |term| Ok(cx.get::<Bound>(term)?.as_ref().clone()),
        true,
    )?
    .map(|(proof, _)| proof))
}

pub(crate) fn scoped_unranked_choices(
    source: &impl ModeSource,
    constraints: &ConstraintSet,
    named_ends: impl FnMut(&str) -> Result<Option<Vec<Attached>>>,
    bound_of: impl FnMut(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
    include_defaults: bool,
) -> Result<Option<(CableChoices, BTreeSet<String>)>> {
    let mut addressed = BTreeSet::new();
    let Some(selection) = choose_paths(
        source,
        source.root(),
        "",
        constraints,
        &[],
        named_ends,
        bound_of,
        None,
        None,
        include_defaults.then_some(&mut addressed),
    )?
    else {
        return Ok(None);
    };
    Ok(Some((
        path_assessments(source, "", constraints, selection)?,
        addressed,
    )))
}

pub(crate) fn rooted_hard_rules(root: &ConstraintSet) -> bool {
    root.domains.is_empty()
        && root.planes.is_empty()
        && root.contracts.is_empty()
        && root.wiring_rules.is_empty()
        && root.obligations.iter().all(|clause| {
            (clause.kind == ObjectKind::Net && hard_requirement(clause.property))
                || (clause.kind == ObjectKind::Cell
                    && matches!(clause.property, P::RackU | P::PositionMm))
        })
}

pub(crate) fn rooted_hard_net(kind: ObjectKind, property: P) -> bool {
    kind == ObjectKind::Net && hard_requirement(property)
}

pub(crate) fn rooted_hard_independent(kind: ObjectKind, property: P) -> bool {
    matches!(
        (kind, property),
        (ObjectKind::Cell, P::RackU | P::PositionMm)
            | (
                ObjectKind::Domain,
                P::ReachabilityTerminals
                    | P::ProveCableFailures
                    | P::MaxHopCount
                    | P::MaxLatencyPs
                    | P::MaxLatencyPathSpreadPs
                    | P::MaxLatencyPairSpreadPs
            )
            | (ObjectKind::Plane, P::PlaneElements | P::PlaneFromDomain)
            | (
                ObjectKind::Contract,
                P::ContractPlanes
                    | P::ContractDisjoint
                    | P::ContractAllowShared
                    | P::ContractSeverity
                    | P::ContractJudgeEndpointLocal
                    | P::ContractMinPlanes
                    | P::ContractMaxPlanesLost
                    | P::ContractEndpoints
                    | P::ContractFailureKinds
            )
            | (
                ObjectKind::WiringRule,
                P::WiringFrom
                    | P::WiringTo
                    | P::WiringPattern
                    | P::WiringMap
                    | P::WiringPairs
                    | P::WiringSeverity
            )
    )
}

/// Compare the rooted lane, including its far device and passive crossings,
/// to the actual declaring block of each named net.
pub(crate) fn rooted_hard_choices(
    source: &impl ModeSource,
    root: &ConstraintSet,
    scopes: &[(String, Vec<LocalCell>, &ConstraintSet)],
    mut named_ends: impl FnMut(&str) -> Result<Option<Vec<Attached>>>,
    bound_of: impl FnMut(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
) -> Result<Option<CableChoices>> {
    if !scopes.iter().any(|(_, _, rules)| {
        rules
            .obligations
            .iter()
            .any(|clause| matches!(clause.property, P::RequireMode | P::RequireRateBps))
    }) {
        return Ok(None);
    }
    let mut crosses_export = false;
    'scope: for (prefix, owner, rules) in scopes {
        for clause in &rules.obligations {
            let net = super::least::join(prefix, &clause.target);
            let Some(ends) = named_ends(&net)? else {
                return Ok(None);
            };
            let Some(peer) = direct_end(&ends) else {
                return Ok(None);
            };
            let Some(path) = wiring::lane_path(source, peer)? else {
                return Ok(None);
            };
            let outside = |cells: &[LocalCell]| !cells.starts_with(owner);
            if outside(&path.start.chain)
                || outside(&path.end.chain)
                || path.steps.iter().any(|step| match step {
                    wiring::Step::Segment { cable, .. } => outside(cable),
                    wiring::Step::Crossing { panel, .. } => outside(panel),
                })
            {
                crosses_export = true;
                break 'scope;
            }
        }
    }
    if !crosses_export {
        return Ok(None);
    }
    let scoped: Vec<_> = scopes
        .iter()
        .map(|(prefix, _, rules)| (prefix.clone(), *rules))
        .collect();
    let rooted = merge_shared_path_constraints(root, &scoped)?;
    let mut failure = None;
    let Some(selection) = choose_paths(
        source,
        source.root(),
        "",
        &rooted,
        &[],
        named_ends,
        bound_of,
        Some(&mut failure),
        None,
        None,
    )?
    else {
        return Ok(None);
    };
    // The compound selector does not establish an independently installed
    // direct cable. Every addressed net must appear in the selected routes.
    if selection.net_cables.values().any(|cables| {
        cables.is_empty()
            || cables
                .iter()
                .any(|name| !selection.modes.contains_key(name))
    }) {
        return Ok(None);
    }
    path_assessments(source, "", &rooted, selection).map(Some)
}

/// Bind a module-local net to the installed route at each addressed placement.
pub(crate) fn scoped_rooted_hard_choices(
    cx: &BuildCx<'_>,
    constraints: &Evaluated,
) -> Result<Option<BlockChoices>> {
    let root = cx.ids().root();
    let root_rules = &constraints.root;
    if !rooted_hard_rules(root_rules) || super::model_checks::has_pools(cx)? {
        return Ok(None);
    }
    let mut blocks = BTreeMap::<_, ConstraintSet>::new();
    for entry in &constraints.scoped {
        let clause = &entry.obligation;
        if rooted_hard_net(clause.kind, clause.property) && !entry.has_set() && entry.term != root.0
        {
            let block = blocks
                .entry(TermKey(entry.term))
                .or_insert_with(|| ConstraintSet {
                    obligations: Vec::new(),
                    ..root_rules.clone()
                });
            block.obligations.push(clause.as_obligation()?);
        } else if !rooted_hard_independent(clause.kind, clause.property) {
            return Ok(None);
        }
    }
    if !constraints
        .scoped
        .iter()
        .all(|entry| blocks.contains_key(&TermKey(entry.term)))
        || !constraints
            .scoped_domains
            .iter()
            .all(|entry| blocks.contains_key(&TermKey(entry.term)))
    {
        return Ok(None);
    }
    // Avoid rendering the placed owners when all declared routes close on
    // their own. A local dangling lane can still close through an export.
    let needs_root = blocks.iter().any(|(&term, rules)| {
        rules.obligations.iter().any(|clause| {
            named_net_ends(cx, term, &clause.target)
                .ok()
                .flatten()
                .as_deref()
                .and_then(direct_end)
                .and_then(|end| wiring::lane_path_from(cx, term, end).ok().flatten())
                .is_none()
        })
    });
    if !needs_root {
        return Ok(None);
    }
    let mut placed = Vec::new();
    for (&term, block) in &blocks {
        for context in super::placement_runs::contexts_of(cx, term) {
            for rank in 0..super::placement_runs::count(&context) {
                let chain = super::placement_runs::chain_at(&context, rank);
                let prefix = super::constraints::render_chain(cx.ids(), &chain);
                let cells = chain.iter().map(|&(_, cell)| cell).collect();
                placed.push((prefix, cells, block));
            }
        }
    }
    let Some(modes) = rooted_hard_choices(
        cx,
        root_rules,
        &placed,
        |target| named_net_ends(cx, root, target),
        |term| Ok(cx.get::<Bound>(term)?.as_ref().clone()),
    )?
    else {
        return Ok(None);
    };
    Ok(Some(BlockChoices::Shared {
        authors: blocks
            .keys()
            .map(|&term| (term, cx.ids().name(term).to_owned()))
            .collect(),
        modes,
        scope: SharedModeScope::Placed,
    }))
}

pub(crate) fn plain_unranked_scope(root: &ConstraintSet, scoped: bool) -> bool {
    !scoped
        && root.domains.is_empty()
        && root.planes.is_empty()
        && root.contracts.is_empty()
        && root.wiring_rules.is_empty()
        && root.obligations.iter().all(|clause| {
            clause.kind == ObjectKind::Cell && matches!(clause.property, P::PositionMm | P::RackU)
        })
}

pub(crate) fn unranked_source_choices(
    cx: &BuildCx<'_>,
    constraints: &Evaluated,
) -> Result<Option<Result<CableChoices>>> {
    use super::bandwidth::{PassiveModes, PassiveSpecs};

    let scoped = !constraints.scoped.is_empty() || !constraints.scoped_domains.is_empty();
    if !plain_unranked_scope(&constraints.root, scoped) {
        return Ok(None);
    }
    // Most projects do not expose an unranked cable tuple choice. Avoid
    // inspecting their wiring just to establish that there is no such choice.
    let mut alternatives = false;
    for term in cx.ids().keys() {
        let bound = cx.get::<Bound>(term)?;
        if super::parts::bound_of(&bound).is_some_and(|bound| {
            bound.specification.kind == ComponentKind::Cable && bound.modes.len() > 1
        }) {
            alternatives = true;
            break;
        }
    }
    if !alternatives {
        return Ok(None);
    }
    let closed = super::paths::shared_closed_flat(cx)?;
    let classifier = super::path_classes::Classifier::new(cx)?;
    let mut unresolved = closed.keys().filter(|link| {
        link.steps.iter().filter(|step| step.cable).take(2).count() == 2
            && !matches!(
                classifier.rate_key(link),
                super::path_classes::RateKey::Mode { .. }
            )
    });
    let Some(first) = unresolved.next() else {
        return Ok(None);
    };
    let specs = PassiveSpecs::new(cx)?;
    if std::iter::once(first)
        .chain(unresolved)
        .any(|link| specs.decide(link) != PassiveModes::Decided)
    {
        unranked_choices(
            cx,
            |term| Ok(cx.get::<Bound>(term)?.as_ref().clone()),
            |term| super::least::natural_prefix(cx, term),
        )
    } else {
        Ok(None)
    }
}

pub(crate) fn unranked_choices(
    source: &impl ModeSource,
    mut bound_of: impl FnMut(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
    first_placement: impl Fn(TermKey) -> Option<String>,
) -> Result<Option<Result<CableChoices>>> {
    Ok(
        default_route::unranked(source, &mut bound_of, &first_placement)?.map(|decision| {
            decision.map(|terms| CableChoices {
                defaults: terms
                    .into_iter()
                    .map(|(term, modes)| DefaultModes {
                        term,
                        definition: source.definition(term).to_owned(),
                        modes,
                    })
                    .collect(),
                grouped_paths_checked_in_order: true,
                ..Default::default()
            })
        }),
    )
}

pub(crate) enum BlockChoices {
    Independent(Vec<OwnerChoice>),
    Joint {
        authors: BTreeMap<TermKey, String>,
        owner: TermKey,
        definition: String,
        modes: CableChoices,
    },
    Shared {
        authors: BTreeMap<TermKey, String>,
        modes: CableChoices,
        scope: SharedModeScope,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SharedModeScope {
    Unique,
    Placed,
    ClosedNest,
}

pub(crate) struct OwnerChoice {
    pub(crate) author: TermKey,
    pub(crate) definition: String,
    pub(crate) selection: BlockSelection,
}

mod default_route;
pub(crate) mod joint;
pub(crate) mod path_modes;
pub(crate) mod repeated;
pub(crate) mod stock_modes;

pub(crate) enum BlockSelection {
    Uniform(CableChoices),
    Repeated(repeated::Repeated),
}

pub(crate) fn is_orthogonal_non_mode_clause(property: P) -> bool {
    matches!(
        property,
        P::RackU
            | P::PositionMm
            | P::AllowedRackU
            | P::PreferredRackU
            | P::AllowedDevices
            | P::PreferredDevice
            | P::PhysicalPort
            | P::PreferredPort
            | P::RequiredRoute
            | P::PreferredRoute
            | P::RouteSegments
            | P::RoutePolicy
            | P::ConnectorPositionMm
            | P::AllowedCableStock
            | P::PreferredCableStock
            | P::PlaneElements
            | P::PlaneFromDomain
            | P::ContractPlanes
            | P::ContractDisjoint
            | P::ContractAllowShared
            | P::ContractSeverity
            | P::ContractJudgeEndpointLocal
            | P::ContractMinPlanes
            | P::ContractMaxPlanesLost
            | P::ContractEndpoints
            | P::ContractFailureKinds
            | P::WiringFrom
            | P::WiringTo
            | P::WiringPattern
            | P::WiringMap
            | P::WiringPairs
            | P::WiringSeverity
            | P::Placement
            | P::NoConnect
            | P::ReferenceDesignator
            | P::SwitchTier
            | P::RotationDeg
            | P::OrientationAxes
            | P::Row
            | P::BandwidthDownlinks
            | P::BandwidthUplinks
            | P::BandwidthDownlinkCells
            | P::BandwidthUplinkCells
            | P::MaxOversubscription
    )
}

pub(crate) fn block_constraint_sets(
    root: &ConstraintSet,
    owners: BTreeMap<TermKey, Vec<ConstraintObligation>>,
) -> Option<BTreeMap<TermKey, ConstraintSet>> {
    let scoped = || owners.values().flatten();
    let cable = |clause: &ConstraintObligation| {
        clause.kind == ObjectKind::Net
            && (clause.property == P::PreferredMode || hard_requirement(clause.property))
    };
    if root.obligations.iter().any(|clause| {
        !is_orthogonal_non_mode_clause(clause.property)
            && !cable(clause)
            && !(clause.kind == ObjectKind::Cell
                && matches!(clause.property, P::RackU | P::PositionMm))
            && !independent_domain_clause(root, clause.kind, clause.property, Some(&clause.target))
    }) || !root
        .obligations
        .iter()
        .chain(scoped())
        .any(|clause| clause.property == P::PreferredMode)
        || scoped().any(|clause| !cable(clause))
    {
        return None;
    }
    Some(
        owners
            .into_iter()
            .map(|(term, obligations)| {
                let set = ConstraintSet {
                    profile: root.profile.clone(),
                    tcl_version: root.tcl_version.clone(),
                    source_documents: root.source_documents.clone(),
                    domains: Default::default(),
                    planes: Default::default(),
                    contracts: Default::default(),
                    wiring_rules: Default::default(),
                    obligations,
                };
                (term, set)
            })
            .collect(),
    )
}

/// Merge actual root net selections with the authored block declarations.
/// A root-specific selection can affect this template only where it has one
/// placement. A selected net outside that placement needs a separate proof.
pub(crate) fn placed_block_constraints(
    root: &ConstraintSet,
    block: &ConstraintSet,
    prefix: &str,
    placements: u128,
) -> Result<Option<ConstraintSet>> {
    let root_nets: Vec<_> = root
        .obligations
        .iter()
        .filter(|clause| clause.kind == ObjectKind::Net)
        .cloned()
        .collect();
    if !root_nets.is_empty()
        && (placements != 1
            || root_nets
                .iter()
                .any(|clause| relative(prefix, &clause.target).is_err()))
    {
        return Ok(None);
    }
    let placed = block.obligations.iter().cloned().map(|mut clause| {
        clause.target = super::least::join(prefix, &clause.target);
        clause.scope = Some(prefix.to_owned());
        clause
    });
    let mut result = block.clone();
    result.obligations =
        crate::constraint_blocks::merge_placed_obligations(&result, root_nets, placed)
            .map_err(verilog_constraints::as_rejection)?;
    Ok(Some(result))
}

fn named_block_constraints(
    constraints: &Evaluated,
) -> Result<Option<BTreeMap<TermKey, ConstraintSet>>> {
    named_preference_blocks(constraints, &constraints.root)
}

fn named_preference_blocks(
    constraints: &Evaluated,
    root: &ConstraintSet,
) -> Result<Option<BTreeMap<TermKey, ConstraintSet>>> {
    let mut owners = BTreeMap::<_, Vec<_>>::new();
    for clause in &constraints.scoped {
        if is_orthogonal_non_mode_clause(clause.obligation.property) {
            continue;
        }
        if clause.has_set() {
            return Ok(None);
        }
        owners
            .entry(TermKey(clause.term))
            .or_default()
            .push(clause.obligation.as_obligation()?);
    }
    if owners.is_empty() || !constraints.scoped_domains.is_empty() {
        return Ok(None);
    }
    Ok(block_constraint_sets(root, owners))
}

pub(crate) fn ranked_block_choices(
    cx: &BuildCx<'_>,
    constraints: &Evaluated,
    objectives: &[String],
) -> Result<Option<BlockChoices>> {
    if objectives != ["RT_PREFERRED_MODE"] {
        return Ok(None);
    }
    let Some(mut blocks) = named_block_constraints(constraints)? else {
        return Ok(None);
    };
    if blocks.contains_key(&cx.ids().root()) {
        return Ok(None);
    }
    let (&term, _) = blocks.first_key_value().expect("one authored block");
    let placements = cx.ids().block(term).placements;
    if blocks.len() > 1
        || (placements > 1
            && constraints
                .root
                .obligations
                .iter()
                .any(|clause| clause.kind == ObjectKind::Net))
    {
        if let Some(choices) = ranked_owner_choices(cx, &constraints.root, &blocks, objectives)? {
            return Ok(Some(choices));
        }
        if let Some(choices) = joint::select(cx, &constraints.root, &blocks, objectives)? {
            return Ok(Some(choices));
        }
        if let Some(choices) = ranked_shared_choices(cx, &constraints.root, &blocks, objectives)? {
            return Ok(Some(choices));
        }
        return ranked_nested_choices(cx, constraints, &blocks, objectives);
    }
    let block = blocks.remove(&term).expect("one authored block");
    let prefix = super::least::natural_prefix(cx, term)
        .context("ranked passive path block has no placement")?;
    let solve = |prefix: &str, failure: &mut Option<ModeFailureSite>| {
        let Some(placed) = placed_block_constraints(&constraints.root, &block, prefix, placements)?
        else {
            return Ok(None);
        };
        ranked_choices_in_with_failure(
            cx,
            term,
            prefix,
            &placed,
            objectives,
            |target| named_net_ends(cx, term, target),
            |term| Ok(cx.get::<Bound>(term)?.as_ref().clone()),
            Some(failure),
        )
    };
    let mut failure = None;
    let modes = match solve(&prefix, &mut failure) {
        Err(error) if placements > 1 && matches!(failure, Some(ModeFailureSite::Cable(_))) => {
            let lexical = repeated::first_lexical_placement(
                cx,
                &super::placement_runs::contexts_of(cx, term),
            )?;
            if lexical == prefix {
                return Err(error);
            }
            solve(&lexical, &mut failure)?
        }
        result => result?,
    };
    Ok(modes.map(|modes| {
        BlockChoices::Independent(vec![OwnerChoice {
            author: term,
            definition: cx.ids().name(term).to_owned(),
            selection: BlockSelection::Uniform(modes),
        }])
    }))
}

fn placed_shared_path_constraints(
    cx: &BuildCx<'_>,
    root: &ConstraintSet,
    blocks: &BTreeMap<TermKey, ConstraintSet>,
) -> Result<Option<ConstraintSet>> {
    if blocks.len() < 2
        || blocks
            .keys()
            .any(|&term| term == cx.ids().root() || cx.ids().block(term).placements != 1)
    {
        return Ok(None);
    }
    let mut scopes = Vec::with_capacity(blocks.len());
    for (&term, block) in blocks {
        let prefix = super::least::natural_prefix(cx, term)
            .context("ranked passive path block has no placement")?;
        for clause in &block.obligations {
            if named_net_ends(cx, term, &clause.target)?.is_none() {
                return Ok(None);
            }
        }
        scopes.push((prefix, block));
    }
    merge_shared_path_constraints(root, &scopes).map(Some)
}

pub(crate) fn merge_shared_path_constraints(
    root: &ConstraintSet,
    scopes: &[(String, &ConstraintSet)],
) -> Result<ConstraintSet> {
    let placed = scopes.iter().flat_map(|(prefix, block)| {
        block.obligations.iter().cloned().map(move |mut clause| {
            clause.target = super::least::join(prefix, &clause.target);
            clause.scope = Some(prefix.clone());
            clause
        })
    });
    let mut result = root.clone();
    result.obligations = crate::constraint_blocks::merge_placed_obligations(
        root,
        std::mem::take(&mut result.obligations),
        placed,
    )
    .map_err(verilog_constraints::as_rejection)?;
    Ok(result)
}

fn ranked_shared_choices(
    cx: &BuildCx<'_>,
    root: &ConstraintSet,
    blocks: &BTreeMap<TermKey, ConstraintSet>,
    objectives: &[String],
) -> Result<Option<BlockChoices>> {
    let Some(constraints) = placed_shared_path_constraints(cx, root, blocks)? else {
        return Ok(None);
    };
    let Some(modes) = ranked_choices(
        cx,
        &constraints,
        objectives,
        |target| named_net_ends(cx, cx.ids().root(), target),
        |term| Ok(cx.get::<Bound>(term)?.as_ref().clone()),
    )?
    else {
        return Ok(None);
    };
    // Apply each explicit choice to its uniquely placed parent. Editing a
    // shared parent in place would change cables on other placements.
    for name in modes.modes.keys() {
        let at = resolve_from(cx, cx.ids().root(), name)?.context("selected cable is absent")?;
        let &(owner, _) = at.chain.last().context("selected cable has no parent")?;
        if !at.tail.is_empty() || cx.ids().block(owner).placements != 1 {
            return Ok(None);
        }
    }
    Ok(Some(BlockChoices::Shared {
        authors: blocks
            .keys()
            .map(|&term| (term, cx.ids().name(term).to_owned()))
            .collect(),
        modes,
        scope: SharedModeScope::Unique,
    }))
}

/// A hard net selector may enter another declaring owner when their actual
/// passive route is closed. Physical attachment lookup is supplied by the
/// source or by the verified net rows. No family membership is inferred from
/// spelling or from a recorded mode.
pub(crate) fn nested_mode_scopes(
    source: &impl ModeSource,
    root: &ConstraintSet,
    blocks: &BTreeMap<TermKey, &ConstraintSet>,
    cuts: &BTreeSet<TermKey>,
    mut coordinates: impl FnMut(TermKey, &str) -> Result<Option<(Vec<LocalCell>, LocalNet, u64)>>,
) -> Result<Option<BTreeMap<TermKey, Vec<String>>>> {
    if cuts.is_empty()
        || !repeated::independent_nested_constraints(root, cuts)
        || !blocks.values().any(|block| {
            block
                .obligations
                .iter()
                .any(|clause| hard_requirement(clause.property) && clause.target.contains('/'))
        })
        || blocks.contains_key(&source.root())
    {
        return Ok(None);
    }
    let mut shared_hard = false;
    for (&term, block) in blocks {
        for clause in &block.obligations {
            let Some((chain, net, offset)) = coordinates(term, &clause.target)? else {
                return Ok(None);
            };
            if wiring::terms_along(source, term, &chain)
                .into_iter()
                .skip(1)
                .any(|child| cuts.contains(&child))
            {
                if !hard_requirement(clause.property) {
                    return Ok(None);
                }
                shared_hard = true;
            }
            let Some(ends) = scoped_wire_ends(source, term, &chain, net, offset)? else {
                return Ok(None);
            };
            let Some(end) = direct_end(&ends) else {
                return Ok(None);
            };
            if wiring::lane_path_from(source, term, end)?.is_none() {
                return Ok(None);
            }
        }
    }
    if !shared_hard {
        return Ok(None);
    }

    use super::placement_runs::{chain_at, contexts_of, count};
    let mut scopes = BTreeMap::new();
    for &term in blocks.keys() {
        let mut prefixes = Vec::new();
        for context in contexts_of(source, term) {
            for rank in 0..count(&context) {
                let cells: Vec<_> = chain_at(&context, rank)
                    .into_iter()
                    .map(|(_, cell)| cell)
                    .collect();
                prefixes.push(wiring::render_chain(source, source.root(), &cells));
            }
        }
        prefixes.sort_unstable_by(|a, b| compare_paths(a, b));
        if prefixes.is_empty() {
            return Ok(None);
        }
        scopes.insert(term, prefixes);
    }
    Ok(Some(scopes))
}

pub(crate) fn merge_nested_mode_clauses(
    root: &ConstraintSet,
    scopes: &BTreeMap<TermKey, Vec<String>>,
    clauses: impl IntoIterator<Item = (TermKey, ConstraintObligation)>,
) -> Result<ConstraintSet> {
    let placed = clauses.into_iter().flat_map(|(term, clause)| {
        scopes[&term]
            .iter()
            .map(move |prefix| ConstraintObligation {
                target: super::least::join(prefix, &clause.target),
                scope: Some(prefix.clone()),
                ..clause.clone()
            })
    });
    let mut result = root.clone();
    result.obligations = crate::constraint_blocks::merge_placed_obligations(
        root,
        std::mem::take(&mut result.obligations),
        placed,
    )
    .map_err(verilog_constraints::as_rejection)?;
    Ok(result)
}

fn placed_nested_mode_constraints(
    cx: &BuildCx<'_>,
    constraints: &Evaluated,
    blocks: &BTreeMap<TermKey, ConstraintSet>,
) -> Result<Option<ConstraintSet>> {
    let owners = blocks.keys().map(|&term| (term, term)).collect();
    let Some(cuts) = repeated::closed_nested_owners(cx, &owners)? else {
        return Ok(None);
    };
    let borrowed = blocks.iter().map(|(&term, block)| (term, block)).collect();
    let Some(scopes) =
        nested_mode_scopes(cx, &constraints.root, &borrowed, &cuts, |term, name| {
            named_net_coordinates(cx, cx, term, name)
        })?
    else {
        return Ok(None);
    };
    // Keep the authored clause order for singleton conflicts across declaring blocks.
    let clauses = constraints
        .scoped
        .iter()
        .map(|clause| Ok((TermKey(clause.term), clause.obligation.as_obligation()?)))
        .collect::<Result<Vec<_>>>()?;
    merge_nested_mode_clauses(&constraints.root, &scopes, clauses).map(Some)
}

fn ranked_nested_choices(
    cx: &BuildCx<'_>,
    evaluated: &Evaluated,
    blocks: &BTreeMap<TermKey, ConstraintSet>,
    objectives: &[String],
) -> Result<Option<BlockChoices>> {
    let Some(constraints) = placed_nested_mode_constraints(cx, evaluated, blocks)? else {
        return Ok(None);
    };
    let root = cx.ids().root();
    let Some(modes) = ranked_choices_in_with_failure(
        cx,
        root,
        "",
        &constraints,
        objectives,
        |target| named_net_ends(cx, root, target),
        |term| Ok(cx.get::<Bound>(term)?.as_ref().clone()),
        Some(&mut None),
    )?
    else {
        return Ok(None);
    };
    Ok(Some(BlockChoices::Shared {
        authors: blocks
            .keys()
            .map(|&term| (term, cx.ids().name(term).to_owned()))
            .collect(),
        modes,
        scope: SharedModeScope::ClosedNest,
    }))
}

fn ranked_owner_choices(
    cx: &BuildCx<'_>,
    root: &ConstraintSet,
    blocks: &BTreeMap<TermKey, ConstraintSet>,
    objectives: &[String],
) -> Result<Option<BlockChoices>> {
    use repeated::{Decision, Failure, Repeated};
    let own = blocks.keys().map(|&term| (term, term)).collect();
    let Some(cuts) = repeated::closed_nested_owners(cx, &own)? else {
        return Ok(None);
    };
    if !repeated::independent_nested_constraints(root, &cuts) {
        return Ok(None);
    }
    let Some(mut addressed) = repeated::partition_root(cx, root, &own, |name| {
        Ok(resolve_from(cx, cx.ids().root(), name)?.map(|at| at.chain))
    })?
    else {
        return Ok(None);
    };
    let mut owners = Vec::with_capacity(blocks.len());
    let mut failure: Option<Failure> = None;
    for (&term, block) in blocks {
        let Some(decision) = Repeated::select(
            cx,
            term,
            &cuts,
            root,
            block,
            objectives,
            addressed.remove(&term).unwrap_or_default(),
        )?
        else {
            return Ok(None);
        };
        match decision {
            Decision::Selected(selection) => owners.push(OwnerChoice {
                author: term,
                definition: cx.ids().name(term).to_owned(),
                selection: BlockSelection::Repeated(selection),
            }),
            Decision::Rejected(rejection) => {
                failure = if let Some(previous) = failure {
                    let Some(first) = previous.first(rejection) else {
                        return Ok(None);
                    };
                    Some(first)
                } else {
                    Some(rejection)
                };
            }
        }
    }
    if let Some(failure) = failure {
        return Err(failure.error);
    }
    Ok(Some(BlockChoices::Independent(owners)))
}

impl BlockChoices {
    pub(crate) fn assessments(
        &self,
        model: &Model,
    ) -> Result<Vec<verilog_constraints::PreferenceAssessment>> {
        let owners = match self {
            Self::Independent(owners) => owners,
            Self::Shared { modes, .. } => return Ok(modes.assessments.clone()),
            Self::Joint {
                definition, modes, ..
            } => return scoped_assessments(model, declaring_term(model, definition)?, modes),
        };
        let mut rows = Vec::new();
        for owner in owners {
            rows.extend(owner.assessments(model)?);
        }
        sort_assessments(&mut rows);
        Ok(rows)
    }

    /// Only use a grouped vote for a path whose every closing placement is
    /// inside a certified declaring scope. A shared child type can also occur
    /// outside that scope, even when its resulting physical signature matches.
    pub(super) fn ordered_grouped_paths(
        &self,
        cx: &BuildCx<'_>,
    ) -> Result<BTreeSet<super::paths::FlatLink>> {
        let mut proved = BTreeSet::new();
        match self {
            Self::Shared { modes, .. } if modes.grouped_paths_checked_in_order => {
                proved.insert(cx.ids().root());
            }
            Self::Shared { .. } => {}
            Self::Joint {
                definition, modes, ..
            } => {
                if modes.grouped_paths_checked_in_order {
                    let term = cx
                        .ids()
                        .keys()
                        .find(|&term| cx.ids().name(term) == definition)
                        .context("joint grouped owner is missing")?;
                    proved.insert(term);
                }
            }
            Self::Independent(owners) => {
                for owner in owners {
                    match &owner.selection {
                        BlockSelection::Uniform(modes) if modes.grouped_paths_checked_in_order => {
                            let term = cx
                                .ids()
                                .keys()
                                .find(|&term| cx.ids().name(term) == owner.definition)
                                .context("ranked grouped owner is missing")?;
                            proved.insert(term);
                        }
                        BlockSelection::Uniform(_) => {}
                        BlockSelection::Repeated(cases) => {
                            cases.ordered_grouped_owners(cx, &owner.definition, &mut proved)?;
                        }
                    }
                }
            }
        }
        if proved.is_empty() {
            return Ok(BTreeSet::new());
        }
        let mut outside = BTreeSet::new();
        let mut pending = vec![cx.ids().root()];
        while let Some(term) = pending.pop() {
            if !proved.contains(&term) && outside.insert(term) {
                pending.extend(cx.ids().distinct_children(term));
            }
        }
        Ok(super::paths::closing_terms(cx)?
            .into_iter()
            .filter_map(|(path, owners)| {
                owners
                    .iter()
                    .all(|term| !outside.contains(term))
                    .then_some(path)
            })
            .collect())
    }

    pub(super) fn check_realized(&self, cx: &BuildCx<'_>, constraints: &Evaluated) -> Result<()> {
        let owners = match self {
            Self::Independent(owners) => owners,
            Self::Joint {
                definition, modes, ..
            } => {
                let blocks = named_block_constraints(constraints)?
                    .context("joint passive modes have no authored block clauses")?;
                let blocks: BTreeMap<_, _> =
                    blocks.iter().map(|(&term, block)| (term, block)).collect();
                let closing = joint::ClosingTerm::find(
                    cx,
                    cx.ids().keys(),
                    |term| cx.ids().block(term).placements,
                    &constraints.root,
                    &blocks,
                )
                .filter(|closing| cx.ids().name(closing.term) == definition)
                .context("joint passive paths changed their closing term")?;
                let attached = |name: &str| named_net_ends(cx, closing.term, name);
                anyhow::ensure!(
                    closing.shares_hard_cable(cx, &blocks, attached)?,
                    "joint passive paths changed their common cable"
                );
                let clauses = closing.constraints(cx, &constraints.root, &blocks, "")?;
                return check_realized_in(cx, closing.term, &clauses, modes);
            }

            Self::Shared { modes, scope, .. } => {
                let blocks = named_block_constraints(constraints)?
                    .context("selected passive paths have no exact authored constraints")?;
                let placed = if *scope == SharedModeScope::ClosedNest {
                    placed_nested_mode_constraints(cx, constraints, &blocks)?
                } else {
                    placed_shared_path_constraints(cx, &constraints.root, &blocks)?
                }
                .context("selected shared passive paths changed their declaring scopes")?;
                return check_realized_in(cx, cx.ids().root(), &placed, modes);
            }
        };
        for owner in owners {
            owner.check_realized(cx, constraints)?;
        }
        Ok(())
    }
}

impl OwnerChoice {
    fn assessments(&self, model: &Model) -> Result<Vec<verilog_constraints::PreferenceAssessment>> {
        match &self.selection {
            BlockSelection::Uniform(modes) => {
                scoped_assessments(model, declaring_term(model, &self.definition)?, modes)
            }
            BlockSelection::Repeated(selection) => selection.assessments(model, &self.definition),
        }
    }

    fn check_realized(&self, cx: &BuildCx<'_>, constraints: &Evaluated) -> Result<()> {
        let modes = match &self.selection {
            BlockSelection::Uniform(modes) => modes,
            BlockSelection::Repeated(selection) => {
                return selection.check_realized(cx, &self.definition)
            }
        };
        let blocks = named_block_constraints(constraints)?
            .context("selected passive path block has no exact authored constraints")?;
        let (&term, block) = blocks
            .first_key_value()
            .context("missing declaring block")?;
        anyhow::ensure!(
            blocks.len() == 1 && cx.ids().name(term) == self.definition,
            "selected passive path modes have a different declaring block"
        );
        let prefix = super::least::natural_prefix(cx, term)
            .context("ranked passive path block has no realized placement")?;
        let mut placed = placed_block_constraints(
            &constraints.root,
            block,
            &prefix,
            cx.ids().block(term).placements,
        )?
        .context("selected passive path scope no longer covers its authored constraints")?;
        for clause in &mut placed.obligations {
            clause.target = relative(&prefix, &clause.target)?.to_owned();
        }
        check_realized_in(cx, term, &placed, modes)
    }
}

fn declaring_term(model: &Model, definition: &str) -> Result<TermKey> {
    model
        .terms
        .iter()
        .find_map(|(&term, entry)| {
            (entry.variant_of.is_none() && entry.label == definition).then_some(term)
        })
        .context("selected passive path block is missing")
}

/// Emit the existing public per-cable assessment rows from the declaring
/// term's one solved configuration. No route is walked for these placements.
pub(crate) fn scoped_assessments(
    model: &Model,
    term: TermKey,
    choices: &CableChoices,
) -> Result<Vec<verilog_constraints::PreferenceAssessment>> {
    let contexts = model
        .contexts
        .terms
        .get(term.0 as usize)
        .context("selected passive block has no saved contexts")?;
    let mut rows = Vec::new();
    for context in 0..u32::try_from(contexts.len())? {
        for ordinal in 0..model.contexts.count(term.0, context)? {
            let chain = model.contexts.placement(term.0, context, ordinal)?;
            let prefix = model.chain_path(&chain)?;
            repeated::append_assessments(&mut rows, &prefix, choices);
        }
    }
    sort_assessments(&mut rows);
    Ok(rows)
}

pub(crate) fn sort_assessments(rows: &mut [verilog_constraints::PreferenceAssessment]) {
    rows.sort_by(|left, right| {
        (left.property, &left.target, &left.cable).cmp(&(
            right.property,
            &right.target,
            &right.cable,
        ))
    });
}

pub(crate) trait ModeSource: WireSource {
    fn definition(&self, term: TermKey) -> &str;

    fn first_placement(&self, _: TermKey) -> Option<String> {
        None
    }

    fn holds_chain(&self, _: &[(TermKey, LocalCell)]) -> bool {
        true
    }
}

impl ModeSource for BuildCx<'_> {
    fn definition(&self, term: TermKey) -> &str {
        self.ids().name(term)
    }

    fn first_placement(&self, term: TermKey) -> Option<String> {
        super::least::natural_prefix(self, term)
    }
}

impl ModeSource for super::routes::ModelSource<'_> {
    fn definition(&self, term: TermKey) -> &str {
        self.term_label(term)
    }

    fn first_placement(&self, term: TermKey) -> Option<String> {
        self.first_term_placement(term)
    }
}

pub(crate) struct DefaultModes {
    pub(crate) term: TermKey,
    pub(crate) definition: String,
    pub(crate) modes: CableModes,
}

/// Select whole physical paths and assess every authored preference together.
/// Source and saved wiring supply the same terminal and candidate information.
pub(crate) fn ranked_choices(
    source: &impl ModeSource,
    constraints: &ConstraintSet,
    objectives: &[String],
    named_ends: impl FnMut(&str) -> Result<Option<Vec<Attached>>>,
    bound_of: impl FnMut(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
) -> Result<Option<CableChoices>> {
    ranked_choices_in(
        source,
        source.root(),
        "",
        constraints,
        objectives,
        named_ends,
        bound_of,
    )
}

/// The placed clauses supply the diagnostic names. The cable choices
/// remain relative to the declaring term when returned.
pub(crate) fn ranked_choices_in(
    source: &impl ModeSource,
    scope: TermKey,
    prefix: &str,
    constraints: &ConstraintSet,
    objectives: &[String],
    named_ends: impl FnMut(&str) -> Result<Option<Vec<Attached>>>,
    bound_of: impl FnMut(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
) -> Result<Option<CableChoices>> {
    ranked_choices_in_with_failure(
        source,
        scope,
        prefix,
        constraints,
        objectives,
        named_ends,
        bound_of,
        None,
    )
}

fn ranked_choices_in_with_failure(
    source: &impl ModeSource,
    scope: TermKey,
    prefix: &str,
    constraints: &ConstraintSet,
    objectives: &[String],
    named_ends: impl FnMut(&str) -> Result<Option<Vec<Attached>>>,
    bound_of: impl FnMut(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
    failure: Option<&mut Option<ModeFailureSite>>,
) -> Result<Option<CableChoices>> {
    let Some(selection) = choose_paths(
        source,
        scope,
        prefix,
        constraints,
        objectives,
        named_ends,
        bound_of,
        failure,
        None,
        None,
    )?
    else {
        return Ok(None);
    };
    path_assessments(source, prefix, constraints, selection).map(Some)
}

fn path_assessments(
    source: &impl ModeSource,
    prefix: &str,
    constraints: &ConstraintSet,
    selection: PathChoices,
) -> Result<CableChoices> {
    let network = verilog_constraints::NetworkContext {
        net_cables: selection.net_cables,
        cables: selection
            .modes
            .into_iter()
            .map(|(name, (_, mode))| (name, mode))
            .collect(),
        ..Default::default()
    };
    let mut assessments =
        verilog_constraints::assess_preferences(constraints, &network, &Default::default())?;
    let modes = network
        .cables
        .into_iter()
        .map(|(name, mode)| Ok((relative(prefix, &name)?.to_owned(), mode)))
        .collect::<Result<_>>()?;
    for row in &mut assessments {
        row.target = relative(prefix, &row.target)?.to_owned();
        row.cable = relative(prefix, &row.cable)?.to_owned();
    }
    let defaults = selection
        .templates
        .into_iter()
        .map(|(term, modes)| DefaultModes {
            term,
            definition: source.definition(term).to_owned(),
            modes,
        })
        .collect();
    Ok(CableChoices {
        modes,
        assessments,
        defaults,
        grouped_paths_checked_in_order: selection.grouped_paths_checked_in_order,
    })
}

fn relative<'a>(prefix: &str, path: &'a str) -> Result<&'a str> {
    if prefix.is_empty() {
        return Ok(path);
    }
    path.strip_prefix(prefix)
        .and_then(|rest| rest.strip_prefix('/'))
        .context("selected passive path lies outside the declaring placement")
}

pub(super) fn check_realized(
    cx: &BuildCx<'_>,
    constraints: &Evaluated,
    choices: &CableChoices,
) -> Result<()> {
    check_realized_in(cx, cx.ids().root(), &constraints.root, choices)
}

pub(super) fn check_realized_in(
    cx: &BuildCx<'_>,
    root: TermKey,
    constraints: &ConstraintSet,
    choices: &CableChoices,
) -> Result<()> {
    check_realized_with(cx, root, constraints, choices, |target| {
        realized_net_cables(cx, root, target)
    })
}

pub(in crate::build) fn check_ranked_root_wires(
    cx: &BuildCx<'_>,
    modes: &ConstraintSet,
    wires: &stock_modes::selectors::SelectedWires,
    choices: &CableChoices,
) -> Result<()> {
    let root = cx.ids().root();
    let mut checked = BTreeSet::new();
    check_realized_with(cx, root, modes, choices, |target| {
        let Some(wire) = wires.get(target) else {
            return realized_net_cables(cx, root, target);
        };
        if checked.insert(wire.witness.as_str()) {
            anyhow::ensure!(
                selected_named_net_ends(cx, root, &wire.witness)?.is_some_and(|ends| {
                    attached_cables(cx, root, &ends) == BTreeSet::from([wire.cable.clone()])
                }),
                "selected wire changed its realized cable"
            );
        }
        Ok(BTreeSet::from([wire.cable.clone()]))
    })
}

fn realized_net_cables(cx: &BuildCx<'_>, root: TermKey, target: &str) -> Result<BTreeSet<String>> {
    let ends = named_net_ends(cx, root, target)?.context("selected net has no realized wiring")?;
    Ok(attached_cables(cx, root, &ends))
}

fn check_realized_with(
    cx: &BuildCx<'_>,
    root: TermKey,
    constraints: &ConstraintSet,
    choices: &CableChoices,
    mut cables_for: impl FnMut(&str) -> Result<BTreeSet<String>>,
) -> Result<()> {
    choices.check_modes_in(cx, root)?;
    let mut net_cables = BTreeMap::new();
    for clause in constraints
        .obligations
        .iter()
        .filter(|clause| clause.kind == ObjectKind::Net)
    {
        if net_cables.contains_key(&clause.target) {
            continue;
        }
        let cables = cables_for(&clause.target)?;
        anyhow::ensure!(
            !cables.is_empty() && cables.iter().all(|path| choices.modes.contains_key(path)),
            "selected net has a cable outside its ranked path proof"
        );
        net_cables.insert(clause.target.clone(), cables);
    }
    let mode_constraints;
    let mode_set = if constraints
        .obligations
        .iter()
        .any(|clause| is_orthogonal_non_mode_clause(clause.property))
    {
        let mut filtered = constraints.clone();
        filtered
            .obligations
            .retain(|clause| !is_orthogonal_non_mode_clause(clause.property));
        mode_constraints = filtered;
        &mode_constraints
    } else {
        constraints
    };
    verilog_constraints::validate_persisted_preferences(
        &choices.assessments,
        mode_set,
        &Default::default(),
        &net_cables,
        &choices.modes,
    )
}

fn attached_cables(source: &impl WireSource, root: TermKey, ends: &[Attached]) -> BTreeSet<String> {
    ends.iter()
        .filter(|end| end.kind == ComponentKind::Cable)
        .map(|end| wiring::render_chain(source, root, &end.leaf.chain))
        .collect()
}

type NamedModes = BTreeMap<String, (Vec<LocalCell>, verilog_constraints::ConfiguredCable)>;
pub(crate) type CableModes = BTreeMap<String, verilog_constraints::ConfiguredCable>;
type NetCables = BTreeMap<String, BTreeSet<String>>;
type RouteSet = BTreeMap<(String, String), Vec<Vec<LocalCell>>>;
type TemplateModes = BTreeMap<TermKey, CableModes>;

struct PathChoices {
    modes: NamedModes,
    net_cables: NetCables,
    templates: TemplateModes,
    grouped_paths_checked_in_order: bool,
}

fn insert_route(
    source: &impl WireSource,
    root: TermKey,
    routes: &mut RouteSet,
    path: wiring::LanePath,
) -> Result<()> {
    let mut cables: Vec<_> = path.cables().cloned().collect();
    if cables.len() < 2 {
        return Ok(());
    }
    let from = wiring::render_terminal(source, root, &path.start)?;
    let to = wiring::render_terminal(source, root, &path.end)?;
    let pair = if compare_paths(&from, &to).is_gt() {
        cables.reverse();
        (to, from)
    } else {
        (from, to)
    };
    routes.insert(pair, cables);
    Ok(())
}

/// The two ordered passes of the independent compiler. The keys name the
/// objects the selectors actually visited, in full placed coordinates.
enum ModeFailureSite {
    Cable(String),
    PassivePath(String),
}

impl ModeFailureSite {
    fn compare(&self, other: &Self) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        match (self, other) {
            (Self::Cable(left), Self::Cable(right)) => left.cmp(right),
            (Self::Cable(_), Self::PassivePath(_)) => Ordering::Less,
            (Self::PassivePath(_), Self::Cable(_)) => Ordering::Greater,
            (Self::PassivePath(left), Self::PassivePath(right)) => compare_paths(left, right),
        }
    }

    fn record<T>(
        result: Result<T>,
        failure: &mut Option<&mut Option<Self>>,
        site: impl FnOnce() -> Self,
    ) -> Result<T> {
        result.inspect_err(|_| {
            if let Some(slot) = failure.as_deref_mut() {
                *slot = Some(site());
            }
        })
    }
}

fn choose_paths(
    source: &impl ModeSource,
    root: TermKey,
    prefix: &str,
    constraints: &ConstraintSet,
    objectives: &[String],
    mut named_ends: impl FnMut(&str) -> Result<Option<Vec<Attached>>>,
    mut bound_of: impl FnMut(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
    mut failure: Option<&mut Option<ModeFailureSite>>,
    wires: Option<&stock_modes::selectors::SelectedWires>,
    addressed: Option<&mut BTreeSet<String>>,
) -> Result<Option<PathChoices>> {
    let require_defaults = addressed.is_some();
    let ranked = !objectives.is_empty();
    let mut net_cables = BTreeMap::new();
    let mut proved = BTreeMap::<&str, BTreeSet<String>>::new();
    let mut starts = BTreeSet::new();
    let mut direct_cables = BTreeMap::new();
    for clause in constraints
        .obligations
        .iter()
        .filter(|o| hard_requirement(o.property) || (ranked && o.property == P::PreferredMode))
    {
        if clause.kind != ObjectKind::Net {
            return Ok(None);
        }
        if net_cables.contains_key(&clause.target) {
            continue;
        }
        let wire = wires.and_then(|wires| wires.get(&clause.target));
        if let Some(cables) = wire.and_then(|wire| proved.get(wire.witness.as_str())) {
            net_cables.insert(clause.target.clone(), cables.clone());
            continue;
        }
        let target = wire.map_or(clause.target.as_str(), |wire| wire.witness.as_str());
        let Some(ends) = named_ends(relative(prefix, target)?)? else {
            return Ok(None);
        };
        let Some(peer) = direct_end(&ends) else {
            return Ok(None);
        };
        let Some(path) = wiring::lane_path_from(source, root, peer)? else {
            return Ok(None);
        };
        let cables: BTreeSet<_> = attached_cables(source, root, &ends)
            .into_iter()
            .map(|name| super::least::join(prefix, &name))
            .collect();
        if let Some(wire) = wire {
            if cables != BTreeSet::from([wire.cable.clone()]) {
                return Ok(None);
            }
            proved.insert(wire.witness.as_str(), cables.clone());
        }
        net_cables.insert(clause.target.clone(), cables);
        if ranked {
            if let [wiring::Step::Segment { cable, .. }] = path.steps.as_slice() {
                let term = *wiring::terms_along(source, root, cable)
                    .last()
                    .expect("a cable term");
                let Some(bound) = bound_of(term)? else {
                    return Ok(None);
                };
                if !direct_cable_shape(source, term, &bound)? {
                    return Ok(None);
                }
                // Several named nets can address one physical cable.
                // Select from all its clauses, including both terminal nets of a binary.
                let name = super::least::join(prefix, &wiring::render_chain(source, root, cable));
                direct_cables.insert(name, cable.clone());
                continue;
            }
        }
        starts.insert(path.end);
    }
    let mut routes = BTreeMap::new();
    for start in starts {
        let Some(path) = wiring::lane_path_from(source, root, &start)? else {
            return Ok(None);
        };
        insert_route(source, root, &mut routes, path)?;
    }
    if objectives == ["RT_PREFERRED_MODE"]
        && constraints.obligations.iter().all(|clause| {
            clause.kind != ObjectKind::Net
                || clause.property == P::PreferredMode
                || hard_requirement(clause.property)
        })
    {
        if let Some(decision) = default_route::ranked_groups(
            source,
            (root, prefix),
            &routes,
            &direct_cables,
            constraints,
            &net_cables,
            objectives,
            &mut bound_of,
        )? {
            match decision {
                default_route::RankedGroups::Selected(modes, templates) => {
                    return Ok(Some(PathChoices {
                        modes,
                        net_cables,
                        templates,
                        grouped_paths_checked_in_order: true,
                    }));
                }
                default_route::RankedGroups::Rejected(site, error) => {
                    return ModeFailureSite::record(Err(error), &mut failure, || site);
                }
            }
        }
    }
    let defaults = if !direct_cables.is_empty() {
        let named = routes
            .values()
            .flatten()
            .chain(direct_cables.values())
            .map(Vec::as_slice)
            .collect();
        let Some(defaults) =
            default_route::of_closed_cables(source, root, &named, constraints, &mut bound_of)?
        else {
            return Ok(None);
        };
        Some(defaults)
    } else if (ranked || require_defaults) && !routes.is_empty() {
        default_route::of(
            source,
            root,
            prefix,
            &routes,
            constraints,
            &mut bound_of,
            require_defaults,
        )?
    } else {
        None
    };
    let has_default = defaults.is_some();
    if let Some(addressed) = addressed {
        if !has_default {
            return Ok(None);
        }
        // The source-selected path includes every segment, including those
        // beyond the authored net. Its complement has different provenance
        // even when it happens to choose the same mode ID.
        addressed.extend(
            routes.values().flatten().map(|chain| {
                super::least::join(prefix, &wiring::render_chain(source, root, chain))
            }),
        );
    }
    let mut templates = TemplateModes::new();
    let mut selected = BTreeMap::new();
    if let Some(default) = defaults {
        match default {
            default_route::Defaults::Single(path) => insert_route(source, root, &mut routes, path)?,
            default_route::Defaults::Rejected(_, error) => return Err(error),
            default_route::Defaults::Composed { terms, local } => {
                if let Some(name) = local
                    .incompatible
                    .iter()
                    .map(|chain| wiring::render_chain(source, root, chain))
                    .min()
                {
                    let name = super::least::join(prefix, &name);
                    let error = anyhow::anyhow!(
                        "{}",
                        crate::verilog_cable_rows::no_compatible_mode_message(&name, false)
                    );
                    return ModeFailureSite::record(Err(error), &mut failure, || {
                        ModeFailureSite::Cable(name)
                    });
                }
                templates = terms;
                for path in local.paths {
                    insert_route(source, root, &mut routes, path)?;
                }
                for (chain, mode) in local.closed_cables {
                    let name =
                        super::least::join(prefix, &wiring::render_chain(source, root, &chain));
                    if selected.insert(name, (chain, mode)).is_some() {
                        return Ok(None);
                    }
                }
            }
        }
    }
    let selection = select_closed_paths(
        source,
        (root, prefix),
        constraints,
        objectives,
        routes,
        direct_cables,
        PathChoices {
            modes: selected,
            net_cables,
            templates,
            grouped_paths_checked_in_order: false,
        },
        has_default,
        failure,
        |chain, name, mates| cable_domain(source, root, chain, name, mates, &mut bound_of),
    )?;
    Ok(selection.filter(|choice| {
        !require_defaults
            || choice.net_cables.values().all(|cables| {
                !cables.is_empty() && cables.iter().all(|name| choice.modes.contains_key(name))
            })
    }))
}

/// Both rooted mode ranking and stock candidates use the same cable pass,
/// then the same ordered route tuple pass. The caller proves the geometry.
fn select_closed_paths(
    source: &impl WireSource,
    (root, prefix): (TermKey, &str),
    constraints: &ConstraintSet,
    objectives: &[String],
    routes: RouteSet,
    direct_cables: BTreeMap<String, Vec<LocalCell>>,
    mut selection: PathChoices,
    has_default: bool,
    mut failure: Option<&mut Option<ModeFailureSite>>,
    mut domain_of: impl FnMut(&[LocalCell], &String, Mates) -> Result<Option<CableDomain>>,
) -> Result<Option<PathChoices>> {
    let ranked = !objectives.is_empty();
    let grouped = selection.grouped_paths_checked_in_order;
    let passive_mates = || {
        if grouped {
            Mates::GroupedPassiveRoute
        } else {
            Mates::PassiveRoute
        }
    };
    let selected = &mut selection.modes;
    let net_cables = &selection.net_cables;
    let mut components = verilog::BoundComponents::new();
    let mut candidates = BTreeMap::new();
    let mut routes: Vec<_> = routes.into_iter().collect();
    // The independent passive compositor visits first endpoints in natural
    // path order. Keep that order when comparing failures in multiple paths.
    if ranked || failure.is_some() {
        routes.sort_unstable_by(|((first, _), _), ((second, _), _)| compare_paths(first, second));
    }
    // The independent builder checks each cable's own requirements in
    // component order before intersecting passive path tuples. In a joint
    // scope distinct root and block clauses can conflict on the same cable.
    if has_default
        || failure.is_some()
        || (!prefix.is_empty()
            && constraints
                .obligations
                .iter()
                .any(|clause| clause.scope.is_none()))
    {
        let select = verilog_constraints::CableModeConstraints::new(constraints, objectives);
        let indexed_select = select.index_net_cables(net_cables);
        let ordered: BTreeMap<_, _> = routes
            .iter()
            .flat_map(|(_, route)| route)
            .map(|chain| {
                (
                    super::least::join(prefix, &wiring::render_chain(source, root, chain)),
                    (chain, passive_mates()),
                )
            })
            .chain(
                direct_cables
                    .iter()
                    .map(|(name, chain)| (name.clone(), (chain, Mates::ClosedDeviceMates))),
            )
            .collect();
        for (name, (chain, mates)) in ordered {
            let is_direct = mates == Mates::ClosedDeviceMates;
            let Some(domain) = domain_of(chain, &name, mates)? else {
                return Ok(None);
            };
            let (_, unknown) = crate::verilog_cable_rows::cable_length(&name, &domain.bound)?;
            let mode = ModeFailureSite::record(
                indexed_select.select(&name, &domain.candidates, unknown.as_deref()),
                &mut failure,
                || ModeFailureSite::Cable(name.clone()),
            )?;
            if is_direct {
                if selected.insert(name, (chain.clone(), mode)).is_some() {
                    return Ok(None);
                }
            } else {
                components.insert(name.clone(), domain.bound);
                candidates.insert(name, domain.candidates);
            }
        }
    }
    for ((start, _), route) in &routes {
        let mut names = Vec::with_capacity(route.len());
        for chain in route {
            let name = super::least::join(prefix, &wiring::render_chain(source, root, chain));
            if ranked && !grouped && selected.contains_key(&name) {
                return Ok(None);
            }
            if !candidates.contains_key(&name) {
                let Some(domain) = domain_of(chain, &name, passive_mates())? else {
                    return Ok(None);
                };
                components.insert(name.clone(), domain.bound);
                candidates.insert(name.clone(), domain.candidates);
            }
            names.push(name);
        }
        let Some(mut choices) = ModeFailureSite::record(
            verilog_constraints::passive_path_choices(
                &names,
                &candidates,
                constraints,
                net_cables,
                None,
                &components,
                objectives,
            ),
            &mut failure,
            || ModeFailureSite::PassivePath(super::least::join(prefix, start)),
        )?
        else {
            return Ok(None);
        };
        for (chain, name) in route.iter().zip(names) {
            let mode = choices
                .remove(&name)
                .context("missing selected passive segment")?;
            selected.insert(name, (chain.clone(), mode));
        }
    }
    if ranked
        && net_cables.values().any(|cables| {
            cables.is_empty() || cables.iter().any(|path| !selected.contains_key(path))
        })
    {
        return Ok(None);
    }
    Ok(Some(selection))
}
