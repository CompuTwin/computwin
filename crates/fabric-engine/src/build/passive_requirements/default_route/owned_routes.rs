//! Reciprocal scalar passive routes that close on wires owned by this term.
use super::{grouped::Covered, grouped_lanes, verified_path, LocalDefaults};
use crate::build::{
    internal::{End, LocalNet, LocalPin},
    passive_requirements::{cable_domain_for_mates, direct_cable_shape, Mates},
    wiring::{self, WireSource},
    LocalCell,
};
use crate::verilog_constraints::{uninvoked, CableModeConstraints};
use anyhow::{Context, Result};
use fabric_model::normalized::TermKey;
use fabric_verilog::specification::{BoundSpecification, ComponentKind};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

pub(super) fn add(
    source: &impl WireSource,
    scope: TermKey,
    covered: &mut Covered,
    bound_of: &mut impl FnMut(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
    mut grouped: Option<&mut grouped_lanes::Failures<'_>>,
    bundled_contacts: bool,
) -> Result<LocalDefaults> {
    let mut local_defaults = LocalDefaults::default();
    visit_contacts(source, scope, bundled_contacts, |seed, peer| {
        at_contact(
            source,
            scope,
            seed,
            peer,
            covered,
            bound_of,
            &mut local_defaults,
            grouped.as_deref_mut(),
        )
    })?;
    Ok(local_defaults)
}

/// Read the scope's own scalar net contacts once. The cable and its peer
/// must occupy different child branches of this term.
pub(in crate::build::passive_requirements) fn visit_cross_owner_contacts(
    source: &impl WireSource,
    scope: TermKey,
    visit: impl FnMut(&[LocalCell], ComponentKind) -> Result<()>,
) -> Result<()> {
    visit_contacts(source, scope, false, visit)
}

fn visit_contacts(
    source: &impl WireSource,
    scope: TermKey,
    bundled: bool,
    mut visit: impl FnMut(&[LocalCell], ComponentKind) -> Result<()>,
) -> Result<()> {
    let pins = source.pins(scope)?;
    for (index, local) in pins.nets.iter().enumerate() {
        // A bundle may have several scalar stubs. Probe the indexed offsets
        // reached by those stubs instead of walking the width of the bundle.
        let mut offsets: BTreeSet<_> = local
            .ends
            .iter()
            .filter(|end| end.len == 1 && matches!(end.end, End::Stub { .. }))
            .map(|end| end.offset)
            .collect();
        if bundled {
            // Only a bound device span provides new typed contact seeds. Join
            // overlapping intervals and ignore every unused part of the bundle.
            let mut devices = Vec::new();
            let mut stubs = Vec::new();
            for end in &local.ends {
                let range = (
                    end.offset,
                    end.offset
                        .checked_add(end.len)
                        .context("net contact interval overflow")?,
                );
                match end.end {
                    End::Part { cell, .. }
                        if source
                            .kind(source.child(scope, cell))?
                            .is_some_and(ComponentKind::is_device) =>
                    {
                        devices.push(range)
                    }
                    End::Stub { .. } if end.len > 1 => stubs.push(range),
                    _ => {}
                }
            }
            devices.sort_unstable();
            stubs.sort_unstable();
            let (mut i, mut j) = (0, 0);
            while let (Some(&(a, b)), Some(&(x, y))) = (devices.get(i), stubs.get(j)) {
                offsets.extend(a.max(x)..b.min(y));
                if b <= y {
                    i += 1;
                }
                if y <= b {
                    j += 1;
                }
            }
        }
        let net = LocalNet(index as u32);
        for offset in offsets {
            if !wiring::named_net_closes_in(source, scope, &[], net, offset)? {
                continue;
            }
            let ends = wiring::climb_and_resolve(source, scope, &[], 0, net, offset)?;
            // Collapse specified part/stub aliases before proving a two-cell contact.
            let mut ends = ends.iter().filter(|end| wiring::is_end(end.kind));
            let (Some(a), Some(b), None) = (ends.next(), ends.next(), ends.next()) else {
                continue;
            };
            if a.leaf.chain.first() == b.leaf.chain.first() {
                continue;
            }
            match (a.kind, b.kind) {
                (ComponentKind::Cable, peer) if peer != ComponentKind::Cable => {
                    visit(&a.leaf.chain, peer)?;
                }
                (peer, ComponentKind::Cable) if peer != ComponentKind::Cable => {
                    visit(&b.leaf.chain, peer)?;
                }
                _ => {}
            }
        }
    }
    Ok(())
}

fn at_contact(
    source: &impl WireSource,
    scope: TermKey,
    seed: &[LocalCell],
    peer: ComponentKind,
    covered: &mut Covered,
    bound_of: &mut impl FnMut(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
    defaults: &mut LocalDefaults,
    grouped: Option<&mut grouped_lanes::Failures<'_>>,
) -> Result<()> {
    if covered.contains(seed) {
        return Ok(());
    }
    // The closing term must also own the cable. Its device mates can be
    // exposed through children; a cable placed below it needs its own proof.
    if seed.len() == 1
        && peer.is_device()
        && add_binary(source, scope, seed, covered, bound_of, defaults)?
    {
        return Ok(());
    }
    let Some((path, needs_mode)) = verified_path(
        source,
        scope,
        "",
        seed,
        |cables| cables.len() > 1 && cables.iter().all(|chain| !covered.contains(chain)),
        bound_of,
    )?
    else {
        if let Some(failures) = grouped {
            if let Some(component) =
                grouped_lanes::prove(source, scope, seed, covered, bound_of, failures, None)?
            {
                for cable in component.cables {
                    covered.add(&cable);
                }
                defaults.closed_cables.extend(component.modes);
            }
        }
        return Ok(());
    };
    // In a term recipe no segment may still need the wiring of a parent.
    if !closes(source, scope, &path)? {
        return Ok(());
    }
    for chain in path.cables() {
        covered.add(chain);
    }
    if needs_mode {
        defaults.paths.push(path);
    }
    Ok(())
}

/// Admit a binary segment only after checking both reciprocal terminals,
/// their exact local device mates and the modes allowed by every export.
fn add_binary(
    source: &impl WireSource,
    scope: TermKey,
    chain: &[LocalCell],
    covered: &mut Covered,
    bound_of: &mut impl FnMut(TermKey) -> Result<Option<Arc<BoundSpecification>>>,
    defaults: &mut LocalDefaults,
) -> Result<bool> {
    let term = *wiring::terms_along(source, scope, chain)
        .last()
        .context("a direct cable has no term")?;
    let Some(bound) = bound_of(term)? else {
        return Ok(false);
    };
    if crate::verilog_harness::is_harness(&bound) || !direct_cable_shape(source, term, &bound)? {
        return Ok(false);
    }
    let name = wiring::render_chain(source, scope, chain);
    let Some(domain) = cable_domain_for_mates(
        source,
        scope,
        chain,
        &name,
        Mates::ClosedDeviceMates,
        bound_of,
    )?
    else {
        return Ok(false);
    };
    if domain.candidates.is_empty() {
        defaults.incompatible.push(chain.to_vec());
    } else if domain.bound.modes.len() > 1 {
        let mode = CableModeConstraints::new(&uninvoked(), &[]).select_with(
            &name,
            &domain.candidates,
            &BTreeMap::new(),
            None,
        )?;
        defaults.closed_cables.push((chain.to_vec(), mode));
    }
    covered.add(chain);
    Ok(true)
}

fn closes(source: &impl WireSource, scope: TermKey, path: &wiring::LanePath) -> Result<bool> {
    for chain in path.cables() {
        for pin in [LocalPin(0), LocalPin(1)] {
            if !wiring::terminal_net_closes_in(source, scope, chain, pin)? {
                return Ok(false);
            }
        }
    }
    Ok(true)
}
