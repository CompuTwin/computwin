//! Recheck each candidate on its actual root nets. A cable has one compatible
//! mode across both faces, all export boundaries and both selected terminals.

use super::{LocalCell, LocalPin};
use crate::{
    verilog::{self, BoundComponents},
    verilog_constraints::PortChoice,
    verilog_harness::Catalog,
    verilog_internal::{mode_is_admitted, mode_key, transparent_panel, ModeKey},
};
use anyhow::{ensure, Context, Result};
use fabric_model::normalized::TermKey;
use fabric_verilog::specification::{BoundSpecification, ComponentKind, Terminal};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

#[derive(Debug, Clone)]
pub(crate) struct ExportAgreementError(pub(crate) String);

impl std::fmt::Display for ExportAgreementError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ExportAgreementError {}

#[derive(Clone)]
pub(crate) struct PeerPin {
    pub(crate) owner: String,
    pub(crate) bound: Arc<BoundSpecification>,
    pub(crate) pin: LocalPin,
}

pub(crate) struct Cable {
    pub path: String,
    pub bound: Arc<BoundSpecification>,
    pub pins: [LocalPin; 2],
}

/// Join all terminal views of the selected net on their canonical physical pin.
/// A structural wrapper can expose the same pin on the net as its leaf.
#[allow(clippy::too_many_arguments)]
pub(crate) fn physical_peer(
    root: TermKey,
    cable: &[LocalCell],
    cable_pin: LocalPin,
    attachments: Vec<(Vec<LocalCell>, LocalPin)>,
    child: impl Fn(TermKey, LocalCell) -> Result<TermKey>,
    bound: impl Fn(TermKey) -> Result<Arc<BoundSpecification>>,
    exported: impl Fn(TermKey, LocalPin) -> Result<(Vec<LocalCell>, LocalPin)>,
    render: impl Fn(&[LocalCell]) -> Result<String>,
) -> Result<Vec<PeerPin>> {
    let mut canonical = None;
    let mut boundary = BTreeMap::new();
    let mut leaf = None;
    let mut own = false;
    for (mut path, mut pin) in attachments {
        if path.as_slice() == cable && pin == cable_pin {
            own = true;
            continue;
        }
        let mut term = path.iter().try_fold(root, |t, c| child(t, *c))?;
        let mut part = bound(term)?;
        if !super::super::wiring::is_end(part.specification.kind) {
            continue;
        }
        let mut seen = BTreeSet::new();
        loop {
            ensure!(seen.insert((term, pin)), "cyclic physical export");
            let terminal = part
                .specification
                .terminals
                .get(pin.0 as usize)
                .context("ranked port peer names an undeclared terminal")?;
            let owner = render(&path)?;
            if terminal.export.is_none() {
                ensure!(
                    canonical.get_or_insert_with(|| (path.clone(), pin)) == &(path, pin),
                    "ranked port cable face has multiple physical peers"
                );
                leaf = Some(PeerPin {
                    owner,
                    bound: part,
                    pin,
                });
                break;
            }
            boundary.insert(
                (path.clone(), pin),
                PeerPin {
                    owner,
                    bound: part,
                    pin,
                },
            );
            let (below, inner) = exported(term, pin)?;
            ensure!(!below.is_empty(), "ranked port export has an empty path");
            term = below.iter().try_fold(term, |t, c| child(t, *c))?;
            path.extend(below);
            pin = inner;
            part = bound(term)?;
        }
    }
    ensure!(own, "ranked port cable face wiring differs");
    let mut result: Vec<_> = boundary.into_values().collect();
    result.push(leaf.context("ranked pool cable face has no physical peer")?);
    Ok(result)
}

fn narrow(
    modes: &mut BTreeSet<ModeKey>,
    part: &BoundSpecification,
    pin: &Terminal,
    transparent: bool,
) -> Result<()> {
    let allowed = pin
        .modes
        .iter()
        .map(|id| {
            part.modes
                .get(id)
                .map(mode_key)
                .context("ranked port terminal names an undeclared mode")
        })
        .collect::<Result<BTreeSet<_>>>()?;
    modes.retain(|candidate| mode_is_admitted(candidate, &allowed, transparent));
    Ok(())
}

struct SelectedFace {
    slot: usize,
    cable_connector: String,
    outer_connector: Option<String>,
    exporters: Vec<PeerPin>,
}

pub(crate) struct Mating {
    path: String,
    bound: Arc<BoundSpecification>,
    modes: BTreeSet<ModeKey>,
    selected: Vec<SelectedFace>,
}

/// A selected port net must contain exactly one physical cable terminal.
pub(crate) fn cable_on_net(
    attachments: &[(Vec<LocalCell>, LocalPin)],
    is_cable: impl Fn(&[LocalCell]) -> Result<bool>,
) -> Result<(Vec<LocalCell>, LocalPin)> {
    let mut cable = None;
    for (path, pin) in attachments {
        if is_cable(path)? {
            ensure!(cable.is_none(), "ranked pool slot has multiple cable mates");
            cable = Some((path.clone(), *pin));
        }
    }
    cable.context("ranked port slot has no cable mate")
}

/// Slot coordinates always identify the cable side of the net, even for a pool
/// hidden behind a fixed export. Other ends stay at their physical bindings.
pub(crate) fn physical_cables(
    slots: &BTreeMap<(Vec<LocalCell>, LocalPin), usize>,
    cable_at: impl Fn(&[LocalCell]) -> Result<Cable>,
    peer_at: impl Fn(&[LocalCell], LocalPin) -> Result<Vec<PeerPin>>,
) -> Result<Vec<Mating>> {
    let mut cells = BTreeMap::<&[LocalCell], BTreeMap<LocalPin, usize>>::new();
    for ((path, pin), &slot) in slots {
        cells.entry(path).or_default().insert(*pin, slot);
    }
    let mut result = Vec::with_capacity(cells.len());
    let mut covered = 0;
    for (cell, selected_pins) in cells {
        let cable = cable_at(cell)?;
        ensure!(
            cable.bound.specification.kind == ComponentKind::Cable
                && cable.pins[0] != cable.pins[1],
            "ranked pool mate is not a direct scalar cable"
        );
        let mut modes = verilog::all_cable_modes(&cable.bound);
        let mut selected = Vec::new();
        for pin in cable.pins {
            let terminal = cable
                .bound
                .specification
                .terminals
                .get(pin.0 as usize)
                .context("ranked pool mate is not an exact cable end")?;
            narrow(&mut modes, &cable.bound, terminal, false)?;
            let chain = peer_at(cell, pin)?;
            let leaf = &chain
                .last()
                .context("ranked pool cable face has no physical peer")?
                .bound;
            let slot = selected_pins.get(&pin);
            let fixed = chain.len() - usize::from(slot.is_some());
            // The independent cable validator applies each exporting boundary's
            // restrictions with the transparency of the canonical leaf.
            for peer in &chain[..fixed] {
                narrow(
                    &mut modes,
                    &peer.bound,
                    &peer.bound.specification.terminals[peer.pin.0 as usize],
                    transparent_panel(leaf),
                )?;
            }
            if let Some(&slot) = slot {
                let outer_connector = chain[..fixed]
                    .iter()
                    .find(|peer| {
                        matches!(
                            peer.bound.specification.kind,
                            ComponentKind::Computer | ComponentKind::Switch
                        )
                    })
                    .and_then(|peer| {
                        peer.bound.specification.terminals[peer.pin.0 as usize]
                            .connector
                            .clone()
                    });
                selected.push(SelectedFace {
                    slot,
                    outer_connector,
                    cable_connector: terminal
                        .connector
                        .clone()
                        .context("ranked pool cable has no connector")?,
                    exporters: chain[..fixed].to_vec(),
                });
                covered += 1;
            }
        }
        result.push(Mating {
            path: cable.path,
            bound: cable.bound,
            modes,
            selected,
        });
    }
    ensure!(
        covered == slots.len(),
        "ranked pool mate is not an exact cable end"
    );
    result.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(result)
}

pub(crate) fn check(
    mates: &[Mating],
    choices: &[PortChoice],
    components: &BoundComponents,
    catalog: &Catalog,
    mut select: impl FnMut(&str, &BoundSpecification, &BTreeSet<ModeKey>) -> Result<()>,
) -> Result<()> {
    for cable in mates {
        let mut compatible = cable.modes.clone();
        for face in &cable.selected {
            let choice = &choices[face.slot];
            let part = &components[&choice.owner];
            let terminal = part
                .specification
                .terminals
                .iter()
                .find(|pin| pin.id == choice.terminal)
                .context("ranked candidate names an undeclared terminal")?;
            for exporter in &face.exporters {
                let outer_terminal =
                    &exporter.bound.specification.terminals[exporter.pin.0 as usize];
                if let (Some(outer), Some(inner)) = (&outer_terminal.connector, &terminal.connector)
                {
                    ensure!(
                        outer == inner,
                        ExportAgreementError(format!(
                            "export {}/{} connector {outer} disagrees with {}/{} connector {inner}",
                            exporter.owner,
                            fabric_model::identifier_escape::escape(&outer_terminal.id),
                            choice.owner,
                            fabric_model::identifier_escape::escape(&terminal.id),
                        ))
                    );
                }
                ensure!(
                    crate::verilog_internal::export_modes_agree(
                        (&exporter.bound, outer_terminal),
                        (part, terminal),
                        transparent_panel(part),
                    ),
                    ExportAgreementError(format!(
                        "export {}/{} has incompatible protocol mode",
                        exporter.owner, outer_terminal.id,
                    ))
                );
            }
            verilog::check_pool_mating(
                catalog,
                face.outer_connector
                    .as_deref()
                    .or(terminal.connector.as_deref()),
                &face.cable_connector,
                &choice.owner,
                &choice.terminal,
                &cable.path,
            )?;
            narrow(&mut compatible, part, terminal, transparent_panel(part))?;
        }
        verilog::check_compatible(&cable.path, &compatible, true)?;
        select(&cable.path, &cable.bound, &compatible)?;
    }
    Ok(())
}
