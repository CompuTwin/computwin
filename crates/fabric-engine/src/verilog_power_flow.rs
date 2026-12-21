//! The power network of a built model (RT-ARCH-387, RT-ARCH-799).
//!
//! Power is terminals and links, like data, so the rules over it (the downstream power budget,
//! power link compatibility and a required power terminal that has a conductor on it) are checks
//! over the built model, one code path at every scale (`fabric-verify`, `conductor_checks`).
//! They need what the bound specifications state of power, which the model carries here:
//!
//! - every part with a power terminal: a feed, a UPS, a PDU, a PSU, a regulator, a die, and a cord,
//!   a bus bar or a rail (a cable or an internal link, the conductors);
//! - per terminal, its direction (the Verilog port direction of the interface that carries it),
//!   its power modes, the terminal it exports and, for the terminal of a conductor, the terminal
//!   of the part it is wired to (the leaf: attachments are canonical);
//! - per part, its `power` fact (what it draws at its input) and, per conductor, its
//!   `current_rating` fact and the power modes it is configured for.
//!
//! Nothing here is derived or checked beyond what the specification itself requires: a `power`
//! fact must use integer milliwatts, and a load (a part with a power input) that draws 0 mW is
//! refused, since it would pass every budget in silence.
use crate::verilog_internal::EndRole;
use anyhow::{ensure, Result};
use fabric_model::conductors::{PartPower, PowerMode, PowerPart, PowerTerminal, TerminalDirection};
use fabric_verilog::specification::{BoundSpecification, ComponentKind, Protocol, Unit};
use std::collections::BTreeMap;

fn is_conductor(kind: ComponentKind) -> bool {
    matches!(kind, ComponentKind::Cable | ComponentKind::InternalLink)
}

/// The power modes of a terminal, in mode order.
fn power_modes(bound: &BoundSpecification, modes: &[String]) -> Vec<PowerMode> {
    modes
        .iter()
        .filter_map(|id| {
            let mode = &bound.modes[id];
            (mode.protocol == Protocol::Power).then_some(())?;
            Some(PowerMode {
                voltage_min_mv: mode.voltage_min_mv?,
                voltage_max_mv: mode.voltage_max_mv?,
                current_limit_ma: mode.current_limit_ma,
            })
        })
        .collect()
}

/// The `power` fact of a part that has a power terminal, when it states one.
fn part_power(path: &str, bound: &BoundSpecification, load: bool) -> Result<Option<PartPower>> {
    let Some(fact) = bound.facts.get("power") else {
        return Ok(None);
    };
    ensure!(
        fact.unit == Unit::Milliwatts,
        "power fact at {path} must use integer milliwatts"
    );
    // A load that draws nothing would pass every budget in silence, so a zero is a rejection: a
    // part states what it draws, or no fact when it passes on what its own outputs supply.
    ensure!(
        !(load && fact.value == Some(0)),
        "power fact at {path} is 0 mW, but the part is a load (it has a power input): state what \
         it draws, or state no power fact when it passes on what its outputs supply"
    );
    Ok(Some(PartPower {
        milliwatts: fact.value,
    }))
}

/// The `current_rating` fact of a conductor, when it states a known one.
fn current_rating(path: &str, bound: &BoundSpecification) -> Result<Option<u64>> {
    let Some(rating) = bound.facts.get("current_rating") else {
        return Ok(None);
    };
    ensure!(
        rating.unit == Unit::Milliamps,
        "current_rating at {path} must use integer milliamps"
    );
    Ok(rating.value)
}

/// The power modes a conductor is configured for: the mode of an internal link, and the power
/// modes every end of a cable supports.
fn conductor_modes(bound: &BoundSpecification) -> Vec<PowerMode> {
    if let Some(link) = &bound.specification.internal_link {
        let selected = bound.modes.get(&link.mode);
        return selected
            .filter(|mode| mode.protocol == Protocol::Power)
            .and_then(|mode| {
                Some(PowerMode {
                    voltage_min_mv: mode.voltage_min_mv?,
                    voltage_max_mv: mode.voltage_max_mv?,
                    current_limit_ma: mode.current_limit_ma,
                })
            })
            .into_iter()
            .collect();
    }
    bound
        .modes
        .iter()
        .filter(|(id, mode)| {
            mode.protocol == Protocol::Power
                && bound
                    .specification
                    .terminals
                    .iter()
                    .all(|terminal| terminal.modes.contains(id))
        })
        .filter_map(|(_, mode)| {
            Some(PowerMode {
                voltage_min_mv: mode.voltage_min_mv?,
                voltage_max_mv: mode.voltage_max_mv?,
                current_limit_ma: mode.current_limit_ma,
            })
        })
        .collect()
}

/// What one bound specification states of power, without any wiring: the part when it has a power
/// terminal (or is a conductor that carries power), its terminals' directions and modes, and its
/// `power` and `current_rating` facts. The exports, wiring and boundary of each terminal are left
/// unset. `path` appears only in error words. Both tracks call this (RT-ARCH-814 4b.5d).
pub(crate) fn power_part(path: &str, bound: &BoundSpecification) -> Result<Option<PowerPart>> {
    let specification = &bound.specification;
    let conductor = is_conductor(specification.kind);
    let modes = if conductor {
        conductor_modes(bound)
    } else {
        Vec::new()
    };
    // A conductor is part of the network when it carries power.
    if conductor && modes.is_empty() {
        return Ok(None);
    }
    let mut terminals = BTreeMap::new();
    for terminal in &specification.terminals {
        let terminal_modes = power_modes(bound, &terminal.modes);
        if terminal_modes.is_empty() {
            continue;
        }
        let required = specification.interfaces.values().any(|interface| {
            interface.required && interface.binding.terminals().contains(&terminal.id)
        });
        terminals.insert(
            terminal.id.clone(),
            PowerTerminal {
                direction: EndRole::of(specification, &terminal.id).direction(),
                modes: terminal_modes,
                required,
                boundary: false,
                exports: None,
                meets: None,
            },
        );
    }
    if terminals.is_empty() {
        return Ok(None);
    }
    let load = terminals
        .values()
        .any(|terminal| terminal.direction == TerminalDirection::Input);
    Ok(Some(PowerPart {
        conductor,
        power: if conductor {
            None
        } else {
            part_power(path, bound, load)?
        },
        current_rating_ma: if conductor {
            current_rating(path, bound)?
        } else {
            None
        },
        modes,
        terminals,
    }))
}
