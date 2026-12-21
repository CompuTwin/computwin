//! Breakout occupancy over the term model (RT-ARCH-1013).
//!
//! The flat build (`verilog_breakouts::validate_occupancy`) judges each computer or switch with
//! port breakouts by the connections that end on its terminals: a breakout's upstream terminal and
//! its branches are exclusive, each branch's cable protocol is one the upstream carries, and the
//! branch rates fit the upstream's maximum. Whether a placement uses its upstream or its branches
//! depends on how the nets above it are wired, so one row per part type cannot say it.
//!
//! The uses come from the nets that close in each term ([`super::reach::closed_breakout_uses`],
//! once per closing type, nothing listed). A use closing in a term A at the cells `c1..cn` lies in
//! every placement of A. The set of uses a placement of a term inherits from the terms above it is
//! passed down the type DAG: the **context** of a placement of `X` is the set of uses, relative to
//! `X`, that its enclosing terms give it. A cell of `X` takes, as its context, the entries of the
//! context of `X` and of `X`'s own closing uses that name that cell, with the cell stripped.
//! Distinct contexts of a term are kept once, with the least rendered path of a placement that has
//! one (the placement the flat build names first, as [`super::least`] does for a term). The work is
//! the number of distinct (term, context) pairs times the cells of the term, never the number of
//! placements, and no count of instances decides anything.
//!
//! A breakout part is judged once per context with the flat rules and the flat words. The first
//! failure in the flat order (the least path) is the error.
use super::constraints::Whole;
use super::parts::{bound_of, Bound};
use super::reach::{BreakoutUse, Runs};
use super::{BuildCx, LocalCell};
use crate::verilog_breakouts::{max_rate, protocols};
use anyhow::{ensure, Result};
use fabric_model::normalized::TermKey;
use fabric_verilog::specification::{BoundSpecification, ComponentKind};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The uses a placement inherits, relative to its term.
type Context = BTreeSet<BreakoutUse>;

/// Resolve both ends inside the closing scope before using their mode
/// intersection. An exported net can acquire a different peer in each placement.
pub(super) fn peer_mode(
    cx: &BuildCx<'_>,
    root: TermKey,
    device: &super::reach::Item,
    cable: &super::reach::Part,
    modes: &mut Option<super::bandwidth::LinkModes>,
) -> Result<Option<String>> {
    use super::internal::LocalPin;
    use super::paths::{FlatLink, StepSig};
    use super::wiring::{net_ends, terminal_net_closes_in, CableMap, Pinned, Structure};

    if let Some(mode) = cx.required_cable_mode(cable.ty) {
        return Ok(Some(mode.to_owned()));
    }
    let bound = cx.get::<Bound>(cable.ty)?;
    let Some(bound) = bound_of(&bound) else {
        return Ok(None);
    };
    if crate::verilog::cable_terminal_modes(bound).take(2).count() != 2
        || device.outer.as_ref() != Some(&device.leaf)
    {
        return Ok(None);
    }
    let map = cx.get::<CableMap>(cable.ty)?;
    let Some(map) = map.as_ref().as_ref().filter(|map| map.pairs.len() == 1) else {
        return Ok(None);
    };
    let near = LocalPin(cable.pin);
    let Some(far) = map.partner(near) else {
        return Ok(None);
    };
    if !terminal_net_closes_in(cx, root, &cable.chain, near)?
        || !terminal_net_closes_in(cx, root, &cable.chain, far)?
    {
        return Ok(None);
    }
    let end = Pinned {
        chain: cable.chain.clone(),
        pin: far,
    };
    let ends = net_ends(cx, root, &end)?.unwrap_or_default();
    let mut peers = ends.iter().filter(|part| part.leaf != end);
    let (Some(peer), None) = (peers.next(), peers.next()) else {
        return Ok(None);
    };
    if peer.outer.as_ref() != Some(&peer.leaf)
        || !matches!(peer.kind, ComponentKind::Computer | ComponentKind::Switch)
    {
        return Ok(None);
    }
    let peer_type = cx.term_at(root, &peer.leaf.chain);
    let link = FlatLink {
        a: (device.leaf.ty, device.leaf.pin),
        steps: vec![StepSig {
            cable: true,
            ty: cable.ty,
            pin_in: near.0,
            pin_out: far.0,
        }],
        b: (peer_type, peer.leaf.pin.0),
    };
    if modes.is_none() {
        *modes = Some(super::bandwidth::LinkModes::new(cx)?);
    }
    Ok(modes
        .as_ref()
        .expect("mode table initialized")
        .unique_direct_mode(&link))
}

/// The configuration of the cable of a use: its mode's protocol and rate. A cable that several
/// modes fit takes its mode from the constraints, which the term track does not decide here.
fn configuration(
    cx: &BuildCx<'_>,
    cable: TermKey,
    selected: Option<&str>,
) -> Result<(fabric_verilog::specification::Protocol, Option<u64>)> {
    let bound = cx.get::<Bound>(cable)?;
    let Some(bound) = bound_of(&bound) else {
        return Err(super::uncomposed::Uncomposed::new(
            "a breakout branch whose cable has no specification",
        )
        .into());
    };
    let mut fits = crate::verilog::cable_terminal_modes(bound)
        .filter(|(name, _)| selected.is_none_or(|id| id == name.as_str()));
    match (fits.next(), fits.next()) {
        (Some((_, mode)), None) => Ok((mode.protocol, mode.rate_bps)),
        _ => Err(super::uncomposed::Uncomposed::new(
            "the configured mode of a cable that several modes fit, on a breakout branch (the \
             constraints choose it)",
        )
        .into()),
    }
}

/// The flat rules for one placement of a part with breakouts at `path`, given the terminals used.
fn judge(
    cx: &BuildCx<'_>,
    bound: &BoundSpecification,
    path: &str,
    used: &BTreeMap<&str, &BreakoutUse>,
) -> Result<()> {
    for breakout in &bound.specification.breakouts {
        let branches: Vec<&String> = breakout
            .downstream
            .iter()
            .filter(|b| used.contains_key(b.as_str()))
            .collect();
        if let Some(branch) = branches.first() {
            ensure!(
                !used.contains_key(breakout.upstream.as_str()),
                "breakout {} at {path} uses upstream {} and branch {branch} simultaneously",
                breakout.id,
                breakout.upstream
            );
        }
        let allowed = protocols(bound, &breakout.upstream);
        let maximum = max_rate(bound, &breakout.upstream);
        let mut total = Some(0_u64);
        for branch in branches {
            let (protocol, rate) = configuration(
                cx,
                used[branch.as_str()].cable,
                used[branch.as_str()].mode.as_deref(),
            )?;
            ensure!(
                allowed.contains(&protocol),
                "breakout {} at {path} branch {branch} is configured for protocol {protocol:?} \
                 which upstream {} does not support",
                breakout.id,
                breakout.upstream
            );
            total = total.zip(rate).map(|(a, b)| a.saturating_add(b));
        }
        if let (Some(total), Some(maximum)) = (total, maximum) {
            ensure!(
                total <= maximum,
                "breakout {} at {path} over-subscribes upstream {}: configured branch rates \
                 total {total} bit/s exceed {maximum}",
                breakout.id,
                breakout.upstream
            );
        }
    }
    Ok(())
}

/// The occupancy check of the design: `Ok` when every placement of every part with breakouts
/// passes, else the error of the least path.
pub fn check(cx: &BuildCx<'_>) -> Result<()> {
    let ids = cx.ids();
    for term in ids.keys() {
        cx.get::<super::reach::Reach>(term)?;
    }
    let runs = cx.get::<Runs>(Whole)?;
    let closed = super::reach::closed_breakout_uses(cx, &runs)?;
    let mut own: HashMap<TermKey, Vec<BreakoutUse>> = HashMap::new();
    for (term, uses) in closed {
        own.insert(term, uses);
    }
    // The contexts of each term with the least placement path of each, top down.
    let mut contexts: Vec<HashMap<Context, String>> = vec![HashMap::new(); ids.len()];
    contexts[ids.root().0 as usize].insert(Context::new(), String::new());
    let mut failures: Vec<(String, anyhow::Error)> = Vec::new();
    for level in ids.levels().iter().rev() {
        for &term in level {
            let here = std::mem::take(&mut contexts[term.0 as usize]);
            if here.is_empty() {
                continue;
            }
            let bound = cx.get::<Bound>(term)?;
            let breakouts = bound_of(&bound).filter(|b| {
                !b.specification.breakouts.is_empty()
                    && matches!(
                        b.specification.kind,
                        ComponentKind::Computer | ComponentKind::Switch
                    )
            });
            let own_uses = own.get(&term).map(Vec::as_slice).unwrap_or(&[]);
            let paths = ids.paths(term);
            let cells = ids.block(term).cells.len();
            for (inherited, witness) in here {
                if let Some(bound) = breakouts {
                    let used: BTreeMap<&str, &BreakoutUse> = inherited
                        .iter()
                        .chain(own_uses.iter())
                        .filter(|u| u.cells.is_empty())
                        .map(|u| (u.terminal.as_str(), u))
                        .collect();
                    if let Err(error) = judge(cx, bound, &witness, &used) {
                        failures.push((witness.clone(), error));
                    }
                }
                // What each cell of the term inherits.
                let mut by_cell: HashMap<LocalCell, Context> = HashMap::new();
                for u in inherited.iter().chain(own_uses.iter()) {
                    if let Some((first, rest)) = u.cells.split_first() {
                        by_cell.entry(*first).or_default().insert(BreakoutUse {
                            cells: rest.to_vec(),
                            terminal: u.terminal.clone(),
                            cable: u.cable,
                            mode: u.mode.clone(),
                        });
                    }
                }
                for index in 0..cells {
                    let cell = LocalCell(index as u32);
                    let context = by_cell.get(&cell).cloned().unwrap_or_default();
                    let child = ids.child(term, cell);
                    let own_path = paths.render(cell);
                    let path = super::least::join(&witness, &own_path);
                    let slot = &mut contexts[child.0 as usize];
                    match slot.get_mut(&context) {
                        Some(least) if *least <= path => {}
                        Some(least) => *least = path,
                        None => {
                            slot.insert(context, path);
                        }
                    }
                }
            }
        }
    }
    match failures.into_iter().min_by(|a, b| a.0.cmp(&b.0)) {
        Some((_, error)) => Err(error),
        None => Ok(()),
    }
}
