//! Checks over the conductors of a built model: the power network and the ends that meet a
//! connector spelled differently (RT-ARCH-387, RT-ARCH-799).
//!
//! Containment is the module hierarchy, a connection is a two-port module between terminals, a
//! terminal has modes with protocols. A cord, a bus bar, a board rail, a board trace and a fiber
//! are that one construct, so each rule below reads the terminals and conductors of the model and
//! never a scale or a kind: the same code decides a PDU outlet and a die's supply pin, a cable end
//! on a switch port and a header on a board trace.
//!
//! - `P1:DownstreamPowerBudget`: the load downstream of a power terminal or conductor fits its
//!   current limit.
//! - `P2:PowerLinkCompatibility`: a conductor joins an output to an input, the source's voltage
//!   range lies within the range the load accepts (at the terminal and at every wrapper that
//!   exports it) and within the range the conductor is rated for; a wrapper's mode agrees with the
//!   terminal it exports.
//! - `P3:PowerLoadSourced`: a power terminal whose interface is `required` has a conductor on it.
//! - `MK7:ConnectorMating`: a conductor end mates the face it meets: the same spelling, or
//!   spellings the design's catalog lists as mates whose contacts agree.
//!
//! Each failure is one row with the rule's identifier; a rule that assessed something and found
//! nothing wrong gives one passing row, so its result is visible.
use crate::{CheckDescriptor, CheckResult, CheckSeverity, PipelineStage};
use fabric_model::authored_connectors::{self, Mating};
use fabric_model::conductors::{
    EndFace, PartPower, PowerMode, PowerNetwork, PowerPart, PowerTerminal, TerminalDirection,
    TerminalRef,
};
use fabric_model::FabricDef;
use std::collections::{BTreeMap, BTreeSet};

/// Identity of the downstream power budget rule.
pub const DOWNSTREAM_POWER_BUDGET_CHECK: CheckDescriptor =
    CheckDescriptor::new("P1:DownstreamPowerBudget", PipelineStage::Structure);
/// Identity of the power link compatibility rule.
pub const POWER_LINK_COMPATIBILITY_CHECK: CheckDescriptor =
    CheckDescriptor::new("P2:PowerLinkCompatibility", PipelineStage::Structure);
/// Identity of the rule that a required power terminal has a conductor on it.
pub const POWER_LOAD_SOURCED_CHECK: CheckDescriptor =
    CheckDescriptor::new("P3:PowerLoadSourced", PipelineStage::Structure);
/// Identity of the connector mating rule.
pub const CONNECTOR_MATING_CHECK: CheckDescriptor =
    CheckDescriptor::new("MK7:ConnectorMating", PipelineStage::Structure);

/// Every rule of this module.
pub const CONDUCTOR_CHECK_DESCRIPTORS: [CheckDescriptor; 4] = [
    DOWNSTREAM_POWER_BUDGET_CHECK,
    POWER_LINK_COMPATIBILITY_CHECK,
    POWER_LOAD_SOURCED_CHECK,
    CONNECTOR_MATING_CHECK,
];

/// The rows of every rule over `fabric`: failures, and one passing row per rule that assessed
/// something.
pub fn conductor_checks(fabric: &FabricDef) -> Vec<CheckResult> {
    let mut rows = Vec::new();
    let network = &fabric.power_network;
    let view = View::new(network);
    rows.extend(power_budget_rows(network, &view));
    let mut terminals = PowerTerminalReport::default();
    for (path, part) in &network.parts {
        let assessed = power_terminal_report(&view, path, part)
            .expect("a validated power network names only terminals it holds");
        terminals
            .include(assessed, 1)
            .expect("power terminal report count");
    }
    rows.extend(terminals.into_checks());
    rows.extend(mating_rows(&fabric.end_faces, &fabric.authored_connectors));
    rows
}

// --- The one view of the network every power rule reads -------------------------------------

/// What a rule needs of the network beyond the records themselves.
struct View<'a> {
    network: &'a PowerNetwork,
    /// For each leaf terminal, the conductor terminals wired to it.
    wired: BTreeMap<TerminalRef, Vec<TerminalRef>>,
    /// For each leaf terminal, the terminals that export it, directly or through others.
    exporters: BTreeMap<TerminalRef, Vec<TerminalRef>>,
}

impl<'a> View<'a> {
    fn new(network: &'a PowerNetwork) -> Self {
        let mut wired: BTreeMap<TerminalRef, Vec<TerminalRef>> = BTreeMap::new();
        let mut exporters: BTreeMap<TerminalRef, Vec<TerminalRef>> = BTreeMap::new();
        for (reference, terminal) in network.terminals() {
            if let Some(meets) = &terminal.meets {
                wired
                    .entry(meets.clone())
                    .or_default()
                    .push(reference.clone());
            }
            if terminal.exports.is_some() {
                if let Some(leaf) = leaf_of(network, &reference) {
                    exporters.entry(leaf).or_default().push(reference);
                }
            }
        }
        Self {
            network,
            wired,
            exporters,
        }
    }

    fn part(&self, part: &str) -> &'a PowerPart {
        &self.network.parts[part]
    }

    /// The conductor terminals wired to `leaf`.
    fn conductors_on(&self, leaf: &TerminalRef) -> &[TerminalRef] {
        self.wired.get(leaf).map_or(&[], Vec::as_slice)
    }
}

/// The terminal at the bottom of a chain of exports; `None` for a cycle, which a validated
/// network cannot hold.
fn leaf_of(network: &PowerNetwork, reference: &TerminalRef) -> Option<TerminalRef> {
    let mut at = reference.clone();
    let mut seen = BTreeSet::new();
    while let Some(next) = network.terminal(&at).and_then(|t| t.exports.clone()) {
        if !seen.insert(at.clone()) {
            return None;
        }
        at = next;
    }
    Some(at)
}

fn within(inner: (u64, u64), outer: (u64, u64)) -> bool {
    outer.0 <= inner.0 && inner.1 <= outer.1
}

fn ranges(modes: &[PowerMode]) -> impl Iterator<Item = (u64, u64)> + '_ {
    modes
        .iter()
        .map(|mode| (mode.voltage_min_mv, mode.voltage_max_mv))
}

fn accepts(modes: &[PowerMode], voltage: (u64, u64)) -> bool {
    ranges(modes).any(|mode| within(voltage, mode))
}

/// The voltage ranges of `modes`, formatted for a message.
fn ranges_text(modes: &[PowerMode]) -> String {
    let text: Vec<_> = ranges(modes)
        .map(|(low, high)| format!("{low}-{high} mV"))
        .collect();
    if text.is_empty() {
        "no voltage range".into()
    } else {
        text.join(" or ")
    }
}

// --- P2: power link compatibility ------------------------------------------------------------

/// One end of a power link: the leaf terminal it meets, its role, its modes, and the modes of
/// each wrapper that exports it (limits every use of the terminal must also meet).
struct End<'a> {
    name: String,
    role: TerminalDirection,
    modes: &'a [PowerMode],
    limits: Vec<(TerminalRef, &'a [PowerMode])>,
}

impl End<'_> {
    /// Every level of the end: the terminal itself and each wrapper that exports it.
    fn levels(&self) -> impl Iterator<Item = (Option<&TerminalRef>, &[PowerMode])> {
        std::iter::once((None, self.modes)).chain(
            self.limits
                .iter()
                .map(|(wrapper, modes)| (Some(wrapper), *modes)),
        )
    }

    /// Whether the end accepts a supply of `range`: at every level some power mode contains it.
    fn accepts(&self, range: (u64, u64)) -> bool {
        self.levels()
            .all(|(_, modes)| ranges(modes).any(|accepted| within(range, accepted)))
    }

    /// What refuses a supply of `range`, for the message: of the levels that do, the one that
    /// states the narrowest range, with the wrapper that declares it.
    fn refusal(&self, range: (u64, u64)) -> (Option<&TerminalRef>, &[PowerMode]) {
        let span = |modes: &[PowerMode]| {
            let low = ranges(modes).map(|r| r.0).min().unwrap_or(0);
            let high = ranges(modes).map(|r| r.1).max().unwrap_or(0);
            high - low
        };
        self.levels()
            .filter(|(_, modes)| !ranges(modes).any(|accepted| within(range, accepted)))
            .min_by_key(|(_, modes)| span(modes))
            .unwrap_or((None, self.modes))
    }
}

/// The one message of a power link that does not fit: `source` delivers its range to `load`,
/// which accepts only `accepted`.
fn link_refusal(
    link: &str,
    source: &str,
    delivered: &[PowerMode],
    load: &str,
    exported_as: Option<&TerminalRef>,
    accepted: &[PowerMode],
) -> String {
    let exported = exported_as
        .map(|wrapper| format!(" (exported as {})", wrapper.path()))
        .unwrap_or_default();
    format!(
        "power link {link}: source {source} delivers {} but load {load}{exported} accepts only {}",
        ranges_text(delivered),
        ranges_text(accepted)
    )
}

/// Mode compatibility of a conductor with the ends it joins (RT-ARCH-387). A power mode is
/// compatible by direction and containment:
///
/// - the link joins an output (the source) to an input (the load); two outputs, two inputs and an
///   `inout` end are refused;
/// - the source delivers a range that lies within the range the load accepts, at the terminal and
///   at every wrapper that exports it, and within the range the conductor's own mode is rated for.
///
/// A bus with several ends needs at least one of each and the same holds for every pair. The
/// current limit and the conductor's `current_rating` are not compared here: they are loads
/// against a budget (`P1`), not a property of one link.
fn check_power_link(link: &str, conductor: &[PowerMode], ends: &[End<'_>]) -> Result<(), String> {
    let describe = || {
        ends.iter()
            .map(|end| format!("{} ({})", end.name, end.role.word()))
            .collect::<Vec<_>>()
            .join(" and ")
    };
    if ends.iter().any(|end| end.role == TerminalDirection::Inout) {
        return Err(format!(
            "power link {link} must join an output to an input, but its ends are {}",
            describe()
        ));
    }
    let sources: Vec<_> = ends
        .iter()
        .filter(|e| e.role == TerminalDirection::Output)
        .collect();
    let loads: Vec<_> = ends
        .iter()
        .filter(|e| e.role == TerminalDirection::Input)
        .collect();
    if sources.is_empty() || loads.is_empty() || (ends.len() == 2 && sources.len() != 1) {
        return Err(format!(
            "power link {link} must join an output to an input, but its ends are {}",
            describe()
        ));
    }
    for source in &sources {
        let delivered: Vec<_> = ranges(source.modes).collect();
        for load in &loads {
            let rated = |range: (u64, u64)| ranges(conductor).any(|rated| within(range, rated));
            if !delivered.iter().any(|&range| load.accepts(range)) {
                let first = delivered.first().copied().unwrap_or_default();
                let (wrapper, refusing) = load.refusal(first);
                return Err(link_refusal(
                    link,
                    &source.name,
                    source.modes,
                    &load.name,
                    wrapper,
                    refusing,
                ));
            }
            if !delivered
                .iter()
                .any(|&range| load.accepts(range) && rated(range))
            {
                return Err(format!(
                    "power link {link}: source {} delivers {} to load {}, beyond the {} the conductor is rated for",
                    source.name,
                    ranges_text(source.modes),
                    load.name,
                    ranges_text(conductor)
                ));
            }
        }
    }
    Ok(())
}

/// A wrapper's power mode must agree with the terminal it exports in the direction power
/// flows: an input wrapper accepts no more than the exported input, an output wrapper states a
/// range that contains what the exported output delivers, and an `inout` terminal states one
/// range that both sides share. The export is a link that joins the two terminals, so its failure
/// is the failure of a link: the wrapper is the source of an input and the load of an output.
fn check_export(
    wrapper: &TerminalRef,
    outer: &PowerTerminal,
    inner_ref: &TerminalRef,
    inner: &PowerTerminal,
) -> Result<(), String> {
    let link = wrapper.path();
    for mode in &outer.modes {
        let range = (mode.voltage_min_mv, mode.voltage_max_mv);
        let agrees = ranges(&inner.modes).any(|inner| match outer.direction {
            TerminalDirection::Input => within(range, inner),
            TerminalDirection::Output => within(inner, range),
            TerminalDirection::Inout => inner == range,
        });
        if agrees {
            continue;
        }
        return Err(match outer.direction {
            TerminalDirection::Output => link_refusal(
                &link,
                &inner_ref.path(),
                &inner.modes,
                &wrapper.path(),
                None,
                &outer.modes,
            ),
            _ => link_refusal(
                &link,
                &wrapper.path(),
                &outer.modes,
                &inner_ref.path(),
                None,
                &inner.modes,
            ),
        });
    }
    Ok(())
}

/// Counts and named findings of P2 and P3 over a power context.
#[derive(Default)]
pub struct PowerTerminalReport {
    links: u128,
    exports: u128,
    required: u128,
    link_errors: Vec<CheckResult>,
    export_errors: Vec<CheckResult>,
    source_errors: Vec<CheckResult>,
}

impl PowerTerminalReport {
    pub fn names_subjects(&self) -> bool {
        !(self.link_errors.is_empty()
            && self.export_errors.is_empty()
            && self.source_errors.is_empty())
    }

    pub fn include(&mut self, mut report: Self, occurrences: u128) -> Result<(), String> {
        if occurrences != 1 && report.names_subjects() {
            return Err("a power terminal finding needs the concrete subject paths".to_owned());
        }
        let sum = |existing: u128, added: u128| {
            added
                .checked_mul(occurrences)
                .and_then(|count| existing.checked_add(count))
                .ok_or_else(|| "power terminal assessment count overflow".to_owned())
        };
        self.links = sum(self.links, report.links)?;
        self.exports = sum(self.exports, report.exports)?;
        self.required = sum(self.required, report.required)?;
        self.link_errors.append(&mut report.link_errors);
        self.export_errors.append(&mut report.export_errors);
        self.source_errors.append(&mut report.source_errors);
        Ok(())
    }

    pub fn into_checks(self) -> Vec<CheckResult> {
        let Self {
            links,
            exports,
            required,
            link_errors: mut rows,
            export_errors,
            mut source_errors,
        } = self;
        rows.extend(export_errors);
        if rows.is_empty() && (links > 0 || exports > 0) {
            rows.push(POWER_LINK_COMPATIBILITY_CHECK.pass(format!(
                "{links} power link(s) and {exports} export(s) agree on direction and voltage range"
            )));
        }
        if source_errors.is_empty() && required > 0 {
            source_errors.push(POWER_LOAD_SOURCED_CHECK.pass(format!(
                "{required} required power terminal(s) have a conductor wired to them"
            )));
        }
        rows.extend(source_errors);
        rows
    }
}

/// P2 and P3 for one part: validate its links and exports and check its required leaves.
pub fn power_terminal_report<T: PowerTopology>(
    topology: &T,
    path: &str,
    facts: &PowerPart,
) -> Result<PowerTerminalReport, String> {
    let mut report = PowerTerminalReport::default();
    if facts.conductor {
        report.links += 1;
        let mut facts_at_ends = Vec::new();
        for leaf in facts
            .terminals
            .values()
            .filter_map(|pin| pin.meets.as_ref())
        {
            let terminal = topology.power_terminal(leaf)?;
            let wrappers = topology
                .exporters_of(leaf)?
                .into_iter()
                .map(|wrapper| {
                    let facts = topology.power_terminal(&wrapper)?;
                    Ok((wrapper, facts))
                })
                .collect::<Result<Vec<_>, String>>()?;
            facts_at_ends.push((leaf.path(), terminal, wrappers));
        }
        let ends = facts_at_ends
            .iter()
            .map(|(name, terminal, wrappers)| End {
                name: name.clone(),
                role: terminal.direction,
                modes: &terminal.modes,
                limits: wrappers
                    .iter()
                    .map(|(reference, facts)| (reference.clone(), facts.modes.as_slice()))
                    .collect(),
            })
            .collect::<Vec<_>>();
        if let Err(message) = check_power_link(path, &facts.modes, &ends) {
            report.link_errors.push(
                POWER_LINK_COMPATIBILITY_CHECK
                    .fail(CheckSeverity::Error, message)
                    .with_details(serde_json::json!({
                        "link": path,
                        "ends": ends.iter().map(|end| &end.name).collect::<Vec<_>>(),
                    })),
            );
        }
    }
    for (id, terminal) in &facts.terminals {
        let reference = TerminalRef::new(path, id.clone());
        if let Some(target) = &terminal.exports {
            report.exports += 1;
            if let Err(message) = check_export(
                &reference,
                terminal,
                target,
                &topology.power_terminal(target)?,
            ) {
                report.export_errors.push(
                    POWER_LINK_COMPATIBILITY_CHECK
                        .fail(CheckSeverity::Error, message)
                        .with_details(
                            serde_json::json!({"link": reference.path(), "exports": target.path()}),
                        ),
                );
            }
            continue;
        }
        if facts.conductor {
            continue;
        }
        let mut required = terminal.required;
        if !required {
            for wrapper in topology.exporters_of(&reference)? {
                required |= topology.power_terminal(&wrapper)?.required;
            }
        }
        if !required {
            continue;
        }
        report.required += 1;
        if terminal.boundary || !topology.conductors_on(&reference)?.is_empty() {
            continue;
        }
        let path = reference.path();
        let message = match terminal.direction {
            TerminalDirection::Input => format!(
                "power load {path} has no source: its interface is required and no cord, bus bar \
                 or rail is wired to it"
            ),
            _ => format!(
                "power terminal {path} is required and no cord, bus bar or rail is wired to it"
            ),
        };
        report.source_errors.push(
            POWER_LOAD_SOURCED_CHECK
                .fail(CheckSeverity::Error, message)
                .with_details(serde_json::json!({ "terminal": path })),
        );
    }
    Ok(report)
}

// --- P1: the budget downstream of a terminal -----------------------------------------------

/// The current a power of `milliwatts` draws at `millivolts`, in whole milliamps, rounded up.
fn milliamps(milliwatts: u128, millivolts: u64) -> u128 {
    (milliwatts * 1000).div_ceil(u128::from(millivolts))
}

/// The single message of a downstream budget that does not fit; `subject` is the terminal or
/// conductor, the numbers are exact.
fn over_budget(
    subject: &str,
    milliwatts: u128,
    milliamps: u128,
    millivolts: u64,
    limit: u64,
) -> String {
    format!(
        "downstream power budget at {subject}: the load behind it, {milliwatts} mW, draws \
         {milliamps} mA at {millivolts} mV, over its {limit} mA limit"
    )
}

/// One point of the network whose limit its downstream load exceeds.
struct Overload {
    subject: String,
    /// The parts that draw the power; points that carry the same draw share it.
    loads: BTreeSet<String>,
    milliwatts: u128,
    milliamps: u128,
    millivolts: u64,
    limit: u64,
}

/// One row per overloaded load: the point with the tightest limit (the largest current against
/// its limit) is named, and the other points of the chain that the same load overloads are
/// listed once.
fn overload_row(group: &[Overload]) -> CheckResult {
    let tightest = group
        .iter()
        .reduce(|best, point| {
            // point.milliamps / point.limit > best.milliamps / best.limit
            if point.milliamps * u128::from(best.limit) > best.milliamps * u128::from(point.limit) {
                point
            } else {
                best
            }
        })
        .expect("a group has a point");
    let others: Vec<&str> = group
        .iter()
        .filter(|point| point.subject != tightest.subject)
        .map(|point| point.subject.as_str())
        .collect();
    let mut message = over_budget(
        &tightest.subject,
        tightest.milliwatts,
        tightest.milliamps,
        tightest.millivolts,
        tightest.limit,
    );
    if !others.is_empty() {
        let loads: Vec<&str> = tightest.loads.iter().map(String::as_str).collect();
        message.push_str(&format!(
            "; the same load ({}) also exceeds the limit at {} other point(s) on its chain: {}",
            loads.join(", "),
            others.len(),
            others.join(", ")
        ));
    }
    DOWNSTREAM_POWER_BUDGET_CHECK
        .fail(CheckSeverity::Error, message)
        .with_details(serde_json::json!({
            "subject": tightest.subject,
            "loads": tightest.loads,
            "points": group.iter().map(|point| point.subject.as_str()).collect::<Vec<_>>(),
        }))
}

/// The resolved part and net lookups the P1 rule reads. The flat producer indexes these in its
/// power network. A term reader can resolve the requested part or net in its placement context.
pub trait PowerTopology {
    type Part: std::ops::Deref<Target = PowerPart>;

    fn power_part(&self, path: &str) -> Result<Self::Part, String>;
    fn conductors_on(&self, leaf: &TerminalRef) -> Result<Vec<TerminalRef>, String>;
    fn exporters_of(&self, leaf: &TerminalRef) -> Result<Vec<TerminalRef>, String>;

    fn power_terminal(&self, reference: &TerminalRef) -> Result<PowerTerminal, String> {
        self.power_part(&reference.part)?
            .terminals
            .get(&reference.terminal)
            .cloned()
            .ok_or_else(|| format!("the power network has no terminal {}", reference.path()))
    }
}

impl<'a> PowerTopology for View<'a> {
    type Part = &'a PowerPart;

    fn power_part(&self, path: &str) -> Result<Self::Part, String> {
        Ok(self.part(path))
    }

    fn conductors_on(&self, leaf: &TerminalRef) -> Result<Vec<TerminalRef>, String> {
        Ok(self.conductors_on(leaf).to_vec())
    }

    fn exporters_of(&self, leaf: &TerminalRef) -> Result<Vec<TerminalRef>, String> {
        Ok(self.exporters.get(leaf).cloned().unwrap_or_default())
    }
}

struct Flow<'a, T> {
    topology: &'a T,
    demands: BTreeMap<String, u128>,
    stack: BTreeSet<String>,
}

impl<T: PowerTopology> Flow<'_, T> {
    /// The terminal where the export chain ends.
    fn leaf(&self, reference: &TerminalRef) -> Result<TerminalRef, String> {
        let mut at = reference.clone();
        let mut seen = BTreeSet::new();
        while let Some(next) = self.topology.power_terminal(&at)?.exports {
            if !seen.insert(at.clone()) {
                return Err(format!("cyclic power export at {}", at.path()));
            }
            at = next;
        }
        Ok(at)
    }

    fn accepts_voltage(
        &self,
        at: &TerminalRef,
        terminal: &PowerTerminal,
        voltage: (u64, u64),
    ) -> Result<bool, String> {
        if !accepts(&terminal.modes, voltage) {
            return Ok(false);
        }
        for wrapper in self.topology.exporters_of(at)? {
            if !accepts(&self.topology.power_terminal(&wrapper)?.modes, voltage) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Voltage ranges a real source can put on this terminal. A range must
    /// pass every intermediate conductor, junction and exported boundary.
    fn delivered_ranges(
        &self,
        start: &TerminalRef,
        excluded: Option<&str>,
    ) -> Result<BTreeSet<(u64, u64)>, String> {
        let mut delivered = BTreeSet::new();
        for range in self.source_ranges(start, excluded, None)? {
            if self
                .source_ranges(start, excluded, Some(range))?
                .contains(&range)
            {
                delivered.insert(range);
            }
        }
        Ok(delivered)
    }

    fn source_ranges(
        &self,
        start: &TerminalRef,
        excluded: Option<&str>,
        voltage: Option<(u64, u64)>,
    ) -> Result<BTreeSet<(u64, u64)>, String> {
        let mut sources = BTreeSet::new();
        let mut seen = BTreeSet::new();
        let mut pending = vec![start.clone()];
        while let Some(net) = pending.pop() {
            if !seen.insert(net.clone()) {
                continue;
            }
            let terminal = self.topology.power_terminal(&net)?;
            if let Some(voltage) = voltage {
                if !self.accepts_voltage(&net, &terminal, voltage)? {
                    continue;
                }
            }
            match terminal.direction {
                TerminalDirection::Output => {
                    sources.extend(
                        ranges(&terminal.modes)
                            .filter(|range| range.0 != 0 && voltage.is_none_or(|v| *range == v)),
                    );
                    continue;
                }
                TerminalDirection::Input if net != *start => continue,
                TerminalDirection::Input | TerminalDirection::Inout => {}
            }
            for wired in self.topology.conductors_on(&net)? {
                if excluded == Some(wired.part.as_str()) {
                    continue;
                }
                let part = self.topology.power_part(&wired.part)?;
                if voltage.is_some_and(|v| !accepts(&part.modes, v)) {
                    continue;
                }
                pending.extend(part.terminals.iter().filter_map(|(id, terminal)| {
                    (id != &wired.terminal)
                        .then_some(terminal.meets.as_ref())
                        .flatten()
                        .cloned()
                }));
            }
        }
        Ok(sources)
    }

    /// The load terminals downstream of one source terminal.
    fn loads_behind(&self, source: &TerminalRef) -> Result<BTreeSet<TerminalRef>, String> {
        let mut loads = BTreeSet::new();
        self.loads_on(source, None, None, &mut BTreeSet::new(), &mut loads)?;
        Ok(loads)
    }

    fn loads_at_voltage(
        &self,
        source: &TerminalRef,
        voltage: (u64, u64),
    ) -> Result<BTreeSet<TerminalRef>, String> {
        let mut loads = BTreeSet::new();
        self.loads_on(
            source,
            None,
            Some(voltage),
            &mut BTreeSet::new(),
            &mut loads,
        )?;
        Ok(loads)
    }

    /// The load terminals that power reaches from the leaf terminal `net`, across any conductors
    /// wired to it, except through the conductor terminal `entered`.
    fn loads_on(
        &self,
        net: &TerminalRef,
        entered: Option<&TerminalRef>,
        voltage: Option<(u64, u64)>,
        seen: &mut BTreeSet<TerminalRef>,
        loads: &mut BTreeSet<TerminalRef>,
    ) -> Result<(), String> {
        if !seen.insert(net.clone()) {
            return Ok(());
        }
        let terminal = self.topology.power_terminal(net)?;
        if let Some(voltage) = voltage {
            if !self.accepts_voltage(net, &terminal, voltage)? {
                return Ok(());
            }
        }
        if terminal.direction == TerminalDirection::Input {
            loads.insert(net.clone());
        }
        for wired in self.topology.conductors_on(net)? {
            if Some(&wired) == entered {
                continue;
            }
            let part = self.topology.power_part(&wired.part)?;
            if voltage.is_some_and(|v| !accepts(&part.modes, v)) {
                continue;
            }
            for (id, other) in &part.terminals {
                if *id == wired.terminal {
                    continue;
                }
                if let Some(next) = &other.meets {
                    let far = TerminalRef::new(wired.part.clone(), id.clone());
                    self.loads_on(next, Some(&far), voltage, seen, loads)?;
                }
            }
        }
        Ok(())
    }

    /// What the parts behind `loads` draw, each part once.
    fn draw_of(&mut self, loads: &BTreeSet<TerminalRef>) -> Result<u128, String> {
        let parts: BTreeSet<&String> = loads.iter().map(|load| &load.part).collect();
        let mut total = 0_u128;
        for part in parts {
            total = total
                .checked_add(self.demand(part)?)
                .ok_or("power budget arithmetic overflow")?;
        }
        Ok(total)
    }

    /// The parts that draw the power `part` takes in: the part itself when it states its own
    /// `power`, else the drawing parts behind its output terminals.
    fn load_parts(
        &self,
        part: &str,
        parts: &mut BTreeSet<String>,
        seen: &mut BTreeSet<String>,
    ) -> Result<(), String> {
        if !seen.insert(part.to_owned()) {
            return Ok(());
        }
        let facts = self.topology.power_part(part)?;
        if facts.power.is_some() {
            parts.insert(part.to_owned());
            return Ok(());
        }
        for (id, terminal) in &facts.terminals {
            if terminal.direction == TerminalDirection::Output {
                for load in self.loads_behind(&TerminalRef::new(part, id.clone()))? {
                    self.load_parts(&load.part, parts, seen)?;
                }
            }
        }
        Ok(())
    }

    /// The drawing parts behind `loads`.
    fn load_parts_of(&self, loads: &BTreeSet<TerminalRef>) -> Result<BTreeSet<String>, String> {
        let mut parts = BTreeSet::new();
        let mut seen = BTreeSet::new();
        for load in loads {
            self.load_parts(&load.part, &mut parts, &mut seen)?;
        }
        Ok(parts)
    }

    /// What `part` draws: its `power` fact, or what its output terminals supply.
    fn demand(&mut self, part: &str) -> Result<u128, String> {
        if let Some(known) = self.demands.get(part) {
            return Ok(*known);
        }
        if !self.stack.insert(part.to_owned()) {
            return Err(format!(
                "power loops back to {part}: a part cannot be downstream of itself"
            ));
        }
        let demand = self.compute_demand(part);
        self.stack.remove(part);
        let demand = demand?;
        self.demands.insert(part.to_owned(), demand);
        Ok(demand)
    }

    fn compute_demand(&mut self, part: &str) -> Result<u128, String> {
        let facts = self.topology.power_part(part)?;
        if let Some(PartPower { milliwatts }) = facts.power {
            return milliwatts
                .map(u128::from)
                .ok_or_else(|| format!("unknown power fact at {part}; fix its specification"));
        }
        let mut total = 0_u128;
        for (id, terminal) in &facts.terminals {
            if terminal.direction == TerminalDirection::Output {
                let loads = self.loads_behind(&TerminalRef::new(part, id.clone()))?;
                total = total
                    .checked_add(self.draw_of(&loads)?)
                    .ok_or("power budget arithmetic overflow")?;
            }
        }
        Ok(total)
    }
}

/// An assessed group of P1 subjects. The term producer composes identical passing scopes by
/// count and supplies concrete paths only for findings that name a subject.
#[derive(Default)]
pub struct PowerBudgetReport {
    errors: Vec<CheckResult>,
    overloads: Vec<Overload>,
    assessed: u128,
    unassessed: Vec<String>,
}

impl PowerBudgetReport {
    pub fn names_subjects(&self) -> bool {
        !self.errors.is_empty() || !self.overloads.is_empty() || !self.unassessed.is_empty()
    }

    pub fn include(&mut self, mut report: Self, occurrences: u128) -> Result<(), String> {
        if occurrences != 1 && report.names_subjects() {
            return Err("a power budget finding needs the concrete subject paths".to_owned());
        }
        self.assessed = report
            .assessed
            .checked_mul(occurrences)
            .and_then(|count| self.assessed.checked_add(count))
            .ok_or_else(|| "power budget assessment count overflow".to_owned())?;
        self.errors.append(&mut report.errors);
        self.overloads.append(&mut report.overloads);
        self.unassessed.append(&mut report.unassessed);
        Ok(())
    }

    pub fn into_checks(self) -> Vec<CheckResult> {
        let Self {
            errors: mut rows,
            overloads,
            assessed,
            unassessed,
        } = self;
        let mut groups: Vec<Vec<Overload>> = Vec::new();
        for overload in overloads {
            match groups.iter_mut().find(|group| {
                group[0].loads == overload.loads && group[0].milliwatts == overload.milliwatts
            }) {
                Some(group) => group.push(overload),
                None => groups.push(vec![overload]),
            }
        }
        rows.extend(groups.iter().map(|group| overload_row(group)));
        if rows.is_empty() && (assessed > 0 || !unassessed.is_empty()) {
            let note = if unassessed.is_empty() {
                String::new()
            } else {
                format!(
                    "; not assessed, no source meets {} conductor(s): {}",
                    unassessed.len(),
                    unassessed.join(", ")
                )
            };
            rows.push(DOWNSTREAM_POWER_BUDGET_CHECK.pass(format!(
            "the load downstream of each of {assessed} power terminal(s) and conductor(s) fits its              current limit{note}"
        )));
        }
        rows
    }
}

/// Run P1 over resolved power subjects. The provided topology supplies only nets and parts which
/// the downstream-flow rule actually reaches.
pub fn power_budget_report<'a, T: PowerTopology>(
    topology: &T,
    subjects: impl IntoIterator<Item = (&'a str, &'a PowerPart)>,
) -> Result<PowerBudgetReport, String> {
    let mut flow = Flow {
        topology,
        demands: BTreeMap::new(),
        stack: BTreeSet::new(),
    };
    let mut rows = Vec::new();
    let mut overloads: Vec<Overload> = Vec::new();
    let mut assessed = 0_u128;
    let mut unassessed: Vec<String> = Vec::new();
    let mut fail = |subject: &str, message: String| {
        rows.push(
            DOWNSTREAM_POWER_BUDGET_CHECK
                .fail(CheckSeverity::Error, message)
                .with_details(serde_json::json!({ "subject": subject })),
        );
    };
    for (path, facts) in subjects {
        if facts.conductor {
            let Some(rating) = facts.current_rating_ma else {
                continue;
            };
            let mut supplied = BTreeMap::<_, BTreeSet<_>>::new();
            for (id, terminal) in &facts.terminals {
                let Some(net) = &terminal.meets else { continue };
                for voltage in flow.delivered_ranges(net, Some(path))? {
                    if !accepts(&facts.modes, voltage) {
                        continue;
                    }
                    let loads = supplied.entry(voltage).or_default();
                    for (far_id, far) in &facts.terminals {
                        if far_id == id {
                            continue;
                        }
                        let Some(far_net) = &far.meets else { continue };
                        let far_end = TerminalRef::new(path, far_id.clone());
                        let mut seen = BTreeSet::from([net.clone()]);
                        flow.loads_on(far_net, Some(&far_end), Some(voltage), &mut seen, loads)?;
                    }
                }
            }
            if supplied.is_empty() {
                unassessed.push(path.to_owned());
                continue;
            }
            assessed += 1;
            let mut worst: Option<Overload> = None;
            for ((millivolts, _), loads) in supplied {
                match flow.draw_of(&loads) {
                    Ok(draw) => {
                        let current = milliamps(draw, millivolts);
                        if current > u128::from(rating)
                            && worst.as_ref().is_none_or(|row| row.milliamps < current)
                        {
                            worst = Some(Overload {
                                subject: path.to_owned(),
                                loads: flow.load_parts_of(&loads)?,
                                milliwatts: draw,
                                milliamps: current,
                                millivolts,
                                limit: rating,
                            });
                        }
                    }
                    Err(message) => {
                        fail(path, message);
                        break;
                    }
                }
            }
            overloads.extend(worst);
            continue;
        }
        for (id, terminal) in &facts.terminals {
            if !terminal
                .modes
                .iter()
                .any(|mode| mode.current_limit_ma.is_some())
            {
                continue;
            }
            let own = TerminalRef::new(path, id.clone());
            let leaf = flow.leaf(&own)?;
            let actual = topology.power_terminal(&leaf)?;
            let (draw, loads, supply) = match actual.direction {
                TerminalDirection::Output => {
                    let loads = flow.loads_behind(&leaf)?;
                    let mut supply = BTreeSet::new();
                    for range in ranges(&actual.modes) {
                        if flow.loads_at_voltage(&leaf, range)? == loads {
                            supply.insert(range);
                        }
                    }
                    (flow.draw_of(&loads), loads, supply)
                }
                TerminalDirection::Input => {
                    let supply = flow.delivered_ranges(&leaf, None)?;
                    (flow.demand(&leaf.part), BTreeSet::from([leaf]), supply)
                }
                TerminalDirection::Inout => continue,
            };
            let subject = own.path();
            let draw = match draw {
                Ok(draw) => draw,
                Err(message) => {
                    fail(&subject, message);
                    continue;
                }
            };
            if draw == 0 {
                continue;
            }
            let limits: Vec<_> = supply
                .into_iter()
                .filter(|&(low, _)| low != 0)
                .filter_map(|delivered| {
                    terminal
                        .modes
                        .iter()
                        .filter(|mode| {
                            within(delivered, (mode.voltage_min_mv, mode.voltage_max_mv))
                        })
                        .filter_map(|mode| mode.current_limit_ma)
                        .max()
                        .map(|limit| (delivered.0, limit))
                })
                .collect();
            if !limits.is_empty() {
                assessed += 1;
            }
            if let Some((millivolts, limit)) = limits
                .into_iter()
                .find(|&(voltage, limit)| milliamps(draw, voltage) > u128::from(limit))
            {
                overloads.push(Overload {
                    subject,
                    loads: flow.load_parts_of(&loads)?,
                    milliwatts: draw,
                    milliamps: milliamps(draw, millivolts),
                    millivolts,
                    limit,
                });
            }
        }
    }
    Ok(PowerBudgetReport {
        errors: rows,
        overloads,
        assessed,
        unassessed,
    })
}

fn power_budget_rows(network: &PowerNetwork, view: &View<'_>) -> Vec<CheckResult> {
    power_budget_report(
        view,
        network
            .parts
            .iter()
            .map(|(path, part)| (path.as_str(), part)),
    )
    .expect("a validated power network names only terminals it holds")
    .into_checks()
}

// --- MK7: connector mating ---------------------------------------------------------------------

/// The refusal of a mating test: one message at every scale. The contact note is given only for
/// a pair that lists each other as mates.
fn mating_refusal(end: &EndFace, note: &str) -> String {
    format!(
        "incompatible or missing connector at {}: face connector {} does not mate conductor {} \
         end {} connector {}{note}",
        end.at,
        end.face.as_deref().unwrap_or("(none)"),
        end.conductor,
        end.end,
        end.own,
    )
}

#[derive(Default)]
pub struct MatingReport {
    ends: u128,
    errors: Vec<CheckResult>,
}

impl MatingReport {
    pub fn names_subjects(&self) -> bool {
        !self.errors.is_empty()
    }

    pub fn include(&mut self, mut other: Self, occurrences: u128) -> Result<(), String> {
        if occurrences != 1 && other.names_subjects() {
            return Err("a connector finding needs the concrete subject paths".to_owned());
        }
        self.ends = other
            .ends
            .checked_mul(occurrences)
            .and_then(|total| self.ends.checked_add(total))
            .ok_or_else(|| "conductor end count overflow".to_owned())?;
        self.errors.append(&mut other.errors);
        Ok(())
    }

    pub fn into_checks(mut self) -> Vec<CheckResult> {
        if self.errors.is_empty() && self.ends > 0 {
            self.errors.push(CONNECTOR_MATING_CHECK.pass(format!(
                "{} conductor end(s) meet a face spelled differently, and each pair mates",
                self.ends
            )));
        }
        self.errors
    }
}

/// MK7 for explicitly modeled conductor ends, shared by the flat and term producers.
pub fn mating_report(
    ends: &[EndFace],
    authored: &[authored_connectors::AuthoredConnector],
) -> MatingReport {
    let mut rows = Vec::new();
    for end in ends {
        let note = match end
            .face
            .as_deref()
            .map(|face| authored_connectors::mating(authored, face, &end.own))
        {
            Some(Mating::Mates) => continue,
            Some(Mating::Contacts(why)) => format!(" ({why})"),
            Some(Mating::NoMate) | None => String::new(),
        };
        rows.push(
            CONNECTOR_MATING_CHECK
                .fail(CheckSeverity::Error, mating_refusal(end, &note))
                .with_details(serde_json::json!({
                    "conductor": end.conductor,
                    "end": end.end,
                    "at": end.at,
                    "own": end.own,
                    "face": end.face,
                })),
        );
    }
    MatingReport {
        errors: rows,
        ends: ends.len() as u128,
    }
}

fn mating_rows(
    ends: &[EndFace],
    authored: &[authored_connectors::AuthoredConnector],
) -> Vec<CheckResult> {
    mating_report(ends, authored).into_checks()
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_model::conductors::PowerTerminal;

    fn mode(min: u64, max: u64, limit: Option<u64>) -> PowerMode {
        PowerMode {
            voltage_min_mv: min,
            voltage_max_mv: max,
            current_limit_ma: limit,
        }
    }

    fn terminal(
        direction: TerminalDirection,
        modes: Vec<PowerMode>,
        meets: Option<TerminalRef>,
    ) -> PowerTerminal {
        PowerTerminal {
            direction,
            modes,
            required: false,
            boundary: false,
            exports: None,
            meets,
        }
    }

    fn part(
        conductor: bool,
        power: Option<u64>,
        rating: Option<u64>,
        modes: Vec<PowerMode>,
        terminals: Vec<(&str, PowerTerminal)>,
    ) -> PowerPart {
        PowerPart {
            conductor,
            power: power.map(|milliwatts| PartPower {
                milliwatts: Some(milliwatts),
            }),
            current_rating_ma: rating,
            modes,
            terminals: terminals
                .into_iter()
                .map(|(id, terminal)| (id.to_string(), terminal))
                .collect(),
        }
    }

    /// A source `s` delivering `delivered` through a rail rated `rail` into a load `l` that
    /// accepts `accepted` and draws `draw` mW.
    fn chain(
        delivered: (u64, u64),
        accepted: (u64, u64),
        rail: (u64, u64),
        limit: Option<u64>,
        draw: u64,
    ) -> PowerNetwork {
        let v = |range: (u64, u64), limit| mode(range.0, range.1, limit);
        PowerNetwork {
            parts: BTreeMap::from([
                (
                    "s".into(),
                    part(
                        false,
                        None,
                        None,
                        vec![],
                        vec![(
                            "p",
                            terminal(TerminalDirection::Output, vec![v(delivered, limit)], None),
                        )],
                    ),
                ),
                (
                    "l".into(),
                    part(
                        false,
                        Some(draw),
                        None,
                        vec![],
                        vec![(
                            "p",
                            terminal(TerminalDirection::Input, vec![v(accepted, None)], None),
                        )],
                    ),
                ),
                (
                    "r".into(),
                    part(
                        true,
                        None,
                        Some(20_000),
                        vec![v(rail, None)],
                        vec![
                            (
                                "a",
                                terminal(
                                    TerminalDirection::Inout,
                                    vec![v(rail, None)],
                                    Some(TerminalRef::new("s", "p")),
                                ),
                            ),
                            (
                                "b",
                                terminal(
                                    TerminalDirection::Inout,
                                    vec![v(rail, None)],
                                    Some(TerminalRef::new("l", "p")),
                                ),
                            ),
                        ],
                    ),
                ),
            ]),
        }
    }

    fn rows(network: &PowerNetwork) -> Vec<CheckResult> {
        conductor_checks(&FabricDef {
            power_network: network.clone(),
            ..FabricDef::default()
        })
    }

    fn failures(rows: &[CheckResult]) -> Vec<(String, String)> {
        rows.iter()
            .filter(|row| !row.passed)
            .map(|row| (row.check_name().to_string(), row.message.clone()))
            .collect()
    }

    #[test]
    fn a_chain_that_fits_passes_each_rule_it_assesses() {
        let network = chain((900, 1000), (800, 1100), (800, 1100), Some(2000), 1_000);
        let rows = rows(&network);
        assert!(failures(&rows).is_empty(), "{:?}", failures(&rows));
        let names: Vec<_> = rows.iter().map(|row| row.check_name()).collect();
        assert!(names.contains(&"P1:DownstreamPowerBudget"), "{names:?}");
        assert!(names.contains(&"P2:PowerLinkCompatibility"), "{names:?}");
    }

    #[test]
    fn a_load_checks_the_voltage_actually_delivered() {
        for (supply, limit, current, fits) in [
            (120_000, 10_000, 12_500, false),
            (120_000, 12_500, 12_500, true),
            (220_000, 10_000, 6_819, true),
        ] {
            let mut network = chain(
                (supply, supply),
                (100_000, 127_000),
                (100_000, 240_000),
                None,
                1_500_000,
            );
            network
                .parts
                .get_mut("l")
                .unwrap()
                .terminals
                .get_mut("p")
                .unwrap()
                .modes = vec![
                mode(100_000, 127_000, Some(limit)),
                mode(200_000, 240_000, Some(10_000)),
            ];
            network.validate().unwrap();
            let failed = failures(&rows(&network));
            if fits {
                assert!(failed.is_empty(), "{failed:?}");
            } else {
                assert_eq!(failed, vec![(
                    "P1:DownstreamPowerBudget".to_owned(),
                    format!("downstream power budget at l/p: the load behind it, 1500000 mW, draws {current} mA at {supply} mV, over its {limit} mA limit"),
                )]);
            }
        }
    }

    #[test]
    fn a_voltage_mode_blocked_by_the_physical_conductor_carries_no_load() {
        let mut network = chain(
            (120_000, 120_000),
            (200_000, 240_000),
            (200_000, 240_000),
            Some(10_000),
            1_500_000,
        );
        network
            .parts
            .get_mut("s")
            .unwrap()
            .terminals
            .get_mut("p")
            .unwrap()
            .modes
            .push(mode(220_000, 220_000, Some(10_000)));
        network.parts.get_mut("r").unwrap().current_rating_ma = Some(10_000);
        let load = network
            .parts
            .get_mut("l")
            .unwrap()
            .terminals
            .get_mut("p")
            .unwrap();
        load.modes = vec![
            mode(100_000, 127_000, Some(10_000)),
            mode(200_000, 240_000, Some(10_000)),
        ];
        let res = rows(&network);
        assert!(failures(&res).is_empty(), "{res:?}");
        assert!(res
            .iter()
            .any(|row| row.check_name() == "P1:DownstreamPowerBudget"
                && row
                    .message
                    .contains("each of 3 power terminal(s) and conductor(s)")));
    }

    #[test]
    fn a_conductor_across_an_inout_junction_checks_the_upstream_supply() {
        let mut network = chain(
            (120_000, 120_000),
            (100_000, 127_000),
            (0, 250_000),
            None,
            1_500_000,
        );
        network.parts.insert(
            "junction".into(),
            part(
                false,
                None,
                None,
                vec![],
                vec![(
                    "p",
                    terminal(TerminalDirection::Inout, vec![mode(0, 250_000, None)], None),
                )],
            ),
        );
        let junction = TerminalRef::new("junction", "p");
        let mut destination = network.parts["r"].clone();
        network
            .parts
            .get_mut("r")
            .unwrap()
            .terminals
            .get_mut("b")
            .unwrap()
            .meets = Some(junction.clone());
        destination.current_rating_ma = Some(10_000);
        destination.terminals.get_mut("a").unwrap().meets = Some(junction);
        network.parts.insert("downstream".into(), destination);
        network.validate().unwrap();
        let view = View::new(&network);
        let failed = failures(&power_budget_rows(&network, &view));
        assert_eq!(failed, vec![(
            "P1:DownstreamPowerBudget".to_owned(),
            "downstream power budget at downstream: the load behind it, 1500000 mW, draws 12500 mA at 120000 mV, over its 10000 mA limit".to_owned(),
        )]);
        network
            .parts
            .get_mut("downstream")
            .unwrap()
            .current_rating_ma = Some(12_500);
        let checked = power_budget_rows(&network, &View::new(&network));
        assert!(failures(&checked).is_empty(), "{checked:?}");
        assert!(checked[0]
            .message
            .contains("each of 2 power terminal(s) and conductor(s)"));
    }

    #[test]
    fn a_source_range_outside_what_the_load_accepts_is_a_power_link_failure() {
        let network = chain((1045, 1155), (855, 945), (800, 1200), None, 1_000);
        let failed = failures(&rows(&network));
        assert_eq!(failed.len(), 1, "{failed:?}");
        assert_eq!(failed[0].0, "P2:PowerLinkCompatibility");
        assert_eq!(
            failed[0].1,
            "power link r: source s/p delivers 1045-1155 mV but load l/p accepts only 855-945 mV"
        );
    }

    #[test]
    fn the_budget_uses_the_low_bound_of_the_range_rounded_up() {
        // 13.5 W at 855 mV is 15789.47 mA, so 15790 mA.
        let network = chain((855, 945), (855, 945), (855, 945), Some(15_789), 13_500);
        let failed = failures(&rows(&network));
        assert_eq!(failed.len(), 1, "{failed:?}");
        assert_eq!(failed[0].0, "P1:DownstreamPowerBudget");
        assert_eq!(
            failed[0].1,
            "downstream power budget at s/p: the load behind it, 13500 mW, draws 15790 mA at 855 \
             mV, over its 15789 mA limit"
        );
        let fits = chain((855, 945), (855, 945), (855, 945), Some(15_790), 13_500);
        assert!(failures(&rows(&fits)).is_empty());
    }

    #[test]
    fn a_conductor_is_judged_at_the_low_bound_of_its_source_not_of_its_own_range() {
        // A cord rated from 0 V (a vendor states its highest voltage only) carries 13.5 W from a
        // source that delivers 855 mV: 15790 mA, inside its 20000 mA. Read at its own lower
        // bound the same cord drew an absurd current (the regression: 420,000,000 mA).
        let fits = chain((855, 945), (855, 945), (0, 945), Some(20_000), 13_500);
        assert!(
            failures(&rows(&fits)).is_empty(),
            "{:?}",
            failures(&rows(&fits))
        );
        // 20 W is 23392 mA at the source's 855 mV: over the cord's 20000 mA, named at 855 mV.
        let over = chain((855, 945), (855, 945), (0, 945), Some(30_000), 20_000);
        let failed = failures(&rows(&over));
        assert_eq!(failed.len(), 1, "{failed:?}");
        assert_eq!(
            failed[0].1,
            "downstream power budget at r: the load behind it, 20000 mW, draws 23392 mA at 855 \
             mV, over its 20000 mA limit"
        );
    }

    #[test]
    fn a_conductor_no_source_meets_is_not_assessed_and_is_named() {
        let mut network = chain((855, 945), (855, 945), (0, 945), Some(20_000), 13_500);
        network
            .parts
            .get_mut("r")
            .unwrap()
            .terminals
            .get_mut("a")
            .unwrap()
            .meets = Some(TerminalRef::new("l", "p"));
        let view = View::new(&network);
        let rows = power_budget_rows(&network, &view);
        assert!(failures(&rows).is_empty(), "{:?}", failures(&rows));
        assert!(
            rows.iter().any(|row| row
                .message
                .contains("not assessed, no source meets 1 conductor(s): r")),
            "{:?}",
            rows.iter().map(|r| r.message.clone()).collect::<Vec<_>>()
        );
    }

    #[test]
    fn one_overloaded_load_is_one_row_naming_the_tightest_limit_and_the_other_points() {
        // 20 W at 855 mV is 23392 mA: over the source's 15000 mA and the rail's 20000 mA.
        let network = chain((855, 945), (855, 945), (855, 945), Some(15_000), 20_000);
        let failed = failures(&rows(&network));
        assert_eq!(failed.len(), 1, "{failed:?}");
        assert_eq!(failed[0].0, "P1:DownstreamPowerBudget");
        assert_eq!(
            failed[0].1,
            "downstream power budget at s/p: the load behind it, 20000 mW, draws 23392 mA at 855 \
             mV, over its 15000 mA limit; the same load (l) also exceeds the limit at 1 other \
             point(s) on its chain: r"
        );
    }

    #[test]
    fn a_required_load_with_no_conductor_is_a_power_load_failure() {
        let mut network = chain((900, 1000), (800, 1100), (800, 1100), None, 1_000);
        network.parts.remove("r");
        network
            .parts
            .get_mut("l")
            .unwrap()
            .terminals
            .get_mut("p")
            .unwrap()
            .required = true;
        let failed = failures(&rows(&network));
        assert_eq!(failed.len(), 1, "{failed:?}");
        assert_eq!(failed[0].0, "P3:PowerLoadSourced");
        assert_eq!(
            failed[0].1,
            "power load l/p has no source: its interface is required and no cord, bus bar or \
             rail is wired to it"
        );
    }

    #[test]
    fn an_end_that_does_not_mate_names_the_face_and_both_connectors() {
        let end = EndFace {
            conductor: "c".into(),
            end: "a".into(),
            at: "SITE/tor/p0".into(),
            own: "LcDuplex".into(),
            face: Some("Mpo12".into()),
        };
        let rows = mating_rows(&[end], &[]);
        let failed = failures(&rows);
        assert_eq!(failed.len(), 1, "{failed:?}");
        assert_eq!(failed[0].0, "MK7:ConnectorMating");
        assert_eq!(
            failed[0].1,
            "incompatible or missing connector at SITE/tor/p0: face connector Mpo12 does not \
             mate conductor c end a connector LcDuplex"
        );
    }

    /// RT-ARCH-974: an end whose spelling is its face's spelling is recorded (and refused) when the
    /// entry lists its mates and not itself, and mates when it lists itself.
    #[test]
    fn an_entry_that_lists_other_mates_does_not_mate_its_own_spelling() {
        let entry =
            |id: &str, mates: serde_json::Value| -> authored_connectors::AuthoredConnector {
                serde_json::from_value(serde_json::json!({
                    "id": id, "kind": "electrical", "positions": 3, "mates_with": mates
                }))
                .unwrap()
            };
        let end = EndFace {
            conductor: "cord".into(),
            end: "b".into(),
            at: "SITE/node/ac".into(),
            own: "IecC13".into(),
            face: Some("IecC13".into()),
        };
        let failed = failures(&mating_rows(
            std::slice::from_ref(&end),
            &[
                entry("IecC13", serde_json::json!(["IecC14"])),
                entry("IecC14", serde_json::json!(["IecC13"])),
            ],
        ));
        assert_eq!(failed.len(), 1, "{failed:?}");
        assert_eq!(
            failed[0].1,
            "incompatible or missing connector at SITE/node/ac: face connector IecC13 does not \
             mate conductor cord end b connector IecC13"
        );
        let passed = failures(&mating_rows(
            std::slice::from_ref(&end),
            &[
                entry("IecC13", serde_json::json!(["IecC13", "IecC14"])),
                entry("IecC14", serde_json::json!(["IecC13"])),
            ],
        ));
        assert!(passed.is_empty(), "{passed:?}");
    }
}
