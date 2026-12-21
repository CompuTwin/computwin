//! What a check over the built model reads of the bound specifications: the power network and
//! the conductor ends that meet a connector spelled differently (RT-ARCH-387, RT-ARCH-799).
//!
//! Containment is the module hierarchy, a connection is a two-port module between terminals, a
//! terminal has modes, and a mode has a protocol. A power connection, a board trace and a fiber
//! are all that one construct, so what a rule needs of them is stated once, at every scale:
//!
//! - [`PowerNetwork`]: every part with a power terminal (a feed, a UPS, a PDU, a PSU, a regulator,
//!   a die), every power conductor (a cord, a bus bar, a rail), and per terminal its direction (the
//!   Verilog port direction of the interface that carries it), its power modes, the terminal it
//!   exports and, for the terminal of a conductor, the terminal it is wired to. The facts are those
//!   of the bound specification; none is derived here.
//! - [`EndFace`]: a conductor end whose own connector spelling differs from the spelling of the
//!   face it meets. An end that meets its own spelling mates by definition and is not recorded.
//!
//! A built model carries them so a check over the model alone (`validate`) can decide the rules
//! that were lowering rejections: the downstream power budget, power link compatibility, a power
//! load with no source, and connector mating.
use crate::identifier_escape::escape;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The direction of a terminal: the Verilog port direction of the interface that carries it. A
/// terminal in no interface has no direction and is `inout`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalDirection {
    /// A load: power flows in.
    Input,
    /// A source: power flows out.
    Output,
    /// Either, or neither.
    Inout,
}

impl TerminalDirection {
    /// The Verilog keyword, for messages.
    pub fn word(self) -> &'static str {
        match self {
            Self::Input => "input",
            Self::Output => "output",
            Self::Inout => "inout",
        }
    }
}

/// A power mode: the voltage range in millivolts, and the current the terminal may carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PowerMode {
    pub voltage_min_mv: u64,
    pub voltage_max_mv: u64,
    /// The limit of the mode, when it states one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_limit_ma: Option<u64>,
}

/// What a part draws at its input: its `power` fact. The value is `None` when the fact is stated
/// and not known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartPower {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub milliwatts: Option<u64>,
}

/// A terminal named by its part and its id.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalRef {
    pub part: String,
    pub terminal: String,
}

impl TerminalRef {
    pub fn new(part: impl Into<String>, terminal: impl Into<String>) -> Self {
        Self {
            part: part.into(),
            terminal: terminal.into(),
        }
    }

    /// The terminal as the graph names its vertex: `<part>/<escaped terminal>`.
    pub fn path(&self) -> String {
        format!("{}/{}", self.part, escape(&self.terminal))
    }
}

/// A power terminal of a part.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PowerTerminal {
    pub direction: TerminalDirection,
    /// The power modes of the terminal, with their limits.
    pub modes: Vec<PowerMode>,
    /// The interface that carries the terminal is `required`: something must be wired to it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub required: bool,
    /// The terminal faces the edge of the design (a bare board or package is the root of its own
    /// hierarchy, so nothing outside it can be wired to it).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub boundary: bool,
    /// The terminal this one exports, when it is the terminal of a part that wraps another part.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exports: Option<TerminalRef>,
    /// For the terminal of a conductor: the terminal of the part it is wired to, at the leaf (the
    /// terminal itself, not a wrapper that exports it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meets: Option<TerminalRef>,
}

/// A part that has a power terminal, or a power conductor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PowerPart {
    /// A cable or an internal link (a cord, a bus bar, a rail): it carries power between the
    /// terminals it is wired to and draws none of its own.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub conductor: bool,
    /// The `power` fact of the part: what it draws at its input. A part that states none passes
    /// on what its own output terminals supply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power: Option<PartPower>,
    /// The `current_rating` fact of a conductor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_rating_ma: Option<u64>,
    /// The power modes a conductor is configured for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modes: Vec<PowerMode>,
    /// The power terminals of the part, by id.
    pub terminals: BTreeMap<String, PowerTerminal>,
}

/// The power network of a built model, by part instance path.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PowerNetwork {
    pub parts: BTreeMap<String, PowerPart>,
}

impl PowerNetwork {
    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    /// The terminal `reference` names.
    pub fn terminal(&self, reference: &TerminalRef) -> Option<&PowerTerminal> {
        self.parts
            .get(&reference.part)?
            .terminals
            .get(&reference.terminal)
    }

    /// Every terminal in path order.
    pub fn terminals(&self) -> impl Iterator<Item = (TerminalRef, &PowerTerminal)> + '_ {
        self.parts.iter().flat_map(|(part, facts)| {
            facts
                .terminals
                .iter()
                .map(move |(id, terminal)| (TerminalRef::new(part.clone(), id.clone()), terminal))
        })
    }

    /// Read-time consistency: every terminal a record names is in the network, a conductor's
    /// terminals meet a part that is not a conductor, and no part states what it cannot carry.
    pub fn validate(&self) -> Result<(), String> {
        for (part, facts) in &self.parts {
            facts.validate_at(part, |target| {
                self.terminal(target)
                    .map(|_| self.parts[&target.part].conductor)
            })?;
        }
        Ok(())
    }
}

impl PowerPart {
    /// Check a part at its physical path. The resolver returns the conductor flag of a
    /// referenced terminal's owner, or None if that terminal is absent.
    pub fn validate_at(
        &self,
        part: &str,
        target_is_conductor: impl Fn(&TerminalRef) -> Option<bool>,
    ) -> Result<(), String> {
        if self.terminals.is_empty() {
            return Err(format!("power network part {part} has no terminal"));
        }
        if !self.conductor && (self.current_rating_ma.is_some() || !self.modes.is_empty()) {
            return Err(format!(
                "power network part {part} states a conductor rating or modes but is no conductor"
            ));
        }
        for (id, terminal) in &self.terminals {
            let here = TerminalRef::new(part.to_owned(), id.clone());
            if terminal.modes.is_empty() {
                return Err(format!(
                    "power terminal {} states no power mode",
                    here.path()
                ));
            }
            for mode in &terminal.modes {
                if mode.voltage_min_mv > mode.voltage_max_mv {
                    return Err(format!(
                        "power terminal {} has a voltage range whose minimum is above its maximum",
                        here.path()
                    ));
                }
            }
            for (what, target) in [("exports", &terminal.exports), ("meets", &terminal.meets)] {
                let Some(target) = target else { continue };
                if target_is_conductor(target).is_none() {
                    return Err(format!(
                        "power terminal {} {what} {}, which is no power terminal of the model",
                        here.path(),
                        target.path()
                    ));
                }
            }
            if terminal.meets.is_some() && !self.conductor {
                return Err(format!(
                    "power terminal {} meets a terminal but its part is no conductor",
                    here.path()
                ));
            }
            if let Some(meets) = &terminal.meets {
                if target_is_conductor(meets) == Some(true) {
                    return Err(format!(
                        "power terminal {} meets {}, the terminal of another conductor",
                        here.path(),
                        meets.path()
                    ));
                }
            }
        }
        Ok(())
    }
}

/// A conductor end that meets a face spelled differently from its own connector: the end of a
/// cable on a device, a panel or a part, or of an internal link (a board trace) on a terminal.
/// The mating test reads the design's connector catalog; an end that meets its own spelling
/// mates and is not recorded.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EndFace {
    /// The conductor: the instance path of the cable or the internal link.
    pub conductor: String,
    /// The conductor's terminal that ends here.
    pub end: String,
    /// Where it meets, as a message names it: `<part>/<terminal>` of the face.
    pub at: String,
    /// The conductor end's own connector spelling.
    pub own: String,
    /// The face's connector spelling; `None` when the face declares none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub face: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(min: u64, max: u64) -> PowerMode {
        PowerMode {
            voltage_min_mv: min,
            voltage_max_mv: max,
            current_limit_ma: None,
        }
    }

    fn terminal(direction: TerminalDirection) -> PowerTerminal {
        PowerTerminal {
            direction,
            modes: vec![mode(1, 2)],
            required: false,
            boundary: false,
            exports: None,
            meets: None,
        }
    }

    fn part(conductor: bool, terminals: &[(&str, PowerTerminal)]) -> PowerPart {
        PowerPart {
            conductor,
            power: None,
            current_rating_ma: None,
            modes: Vec::new(),
            terminals: terminals
                .iter()
                .map(|(id, terminal)| (id.to_string(), terminal.clone()))
                .collect(),
        }
    }

    #[test]
    fn a_reference_to_a_terminal_outside_the_network_is_refused() {
        let mut wired = terminal(TerminalDirection::Inout);
        wired.meets = Some(TerminalRef::new("b", "p"));
        let network = PowerNetwork {
            parts: BTreeMap::from([("rail".into(), part(true, &[("a", wired)]))]),
        };
        let error = network.validate().unwrap_err();
        assert!(error.contains("rail/a meets b/p"), "{error}");
    }

    #[test]
    fn a_conductor_meets_a_part_and_a_part_meets_nothing() {
        let mut wired = terminal(TerminalDirection::Inout);
        wired.meets = Some(TerminalRef::new("src", "out"));
        let ok = PowerNetwork {
            parts: BTreeMap::from([
                (
                    "src".into(),
                    part(false, &[("out", terminal(TerminalDirection::Output))]),
                ),
                ("rail".into(), part(true, &[("a", wired.clone())])),
            ]),
        };
        ok.validate().unwrap();
        let mut bad = ok.clone();
        bad.parts
            .get_mut("src")
            .unwrap()
            .terminals
            .get_mut("out")
            .unwrap()
            .meets = Some(TerminalRef::new("rail", "a"));
        let error = bad.validate().unwrap_err();
        assert!(error.contains("its part is no conductor"), "{error}");
        let mut chained = ok;
        chained.parts.get_mut("src").unwrap().conductor = true;
        let error = chained.validate().unwrap_err();
        assert!(
            error.contains("the terminal of another conductor"),
            "{error}"
        );
    }

    #[test]
    fn a_terminal_path_escapes_its_id() {
        assert_eq!(TerminalRef::new("a/b", "x").path(), "a/b/x");
        assert_eq!(
            TerminalRef::new("a", "p[0]").path(),
            format!("a/{}", escape("p[0]"))
        );
    }
}
