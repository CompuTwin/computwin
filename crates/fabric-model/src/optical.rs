//! The optical loss budget of a fiber link (RT-ARCH-817): the persisted per path class results
//! of the check, the constraint mode that decides whether an over-budget link fails the build,
//! and the rule that every loss value cites a source or is marked configured intent.
//!
//! Loss is whole millidecibels, lengths are whole nanometers, and nothing is rounded in favour of
//! a link: a cable's loss is length times attenuation rounded up to the next millidecibel.
use serde::{Deserialize, Serialize};

/// How a failed assessment of a finished model is treated (RT-ARCH-817). `strict` is the default
/// and fails the build; `warn` records the same finding as a warning and the build continues.
///
/// It governs assessments only: checks of the finished model whose failure does not change what
/// is built. A constraint that decides the model (placement, rack units, link requests, port and
/// device choices, wiring) and a malformed constraint always fail.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConstraintMode {
    #[default]
    Strict,
    Warn,
}

impl ConstraintMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Strict => "strict",
            Self::Warn => "warn",
        }
    }
}

impl std::str::FromStr for ConstraintMode {
    type Err = String;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "strict" => Ok(Self::Strict),
            "warn" => Ok(Self::Warn),
            other => Err(format!(
                "constraint mode {other:?} is not `strict` or `warn`"
            )),
        }
    }
}

/// The kind of fiber (RT-ARCH-817): what an optic requires and what a cable or passive part holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FiberType {
    SingleMode,
    Multimode,
}

impl FiberType {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SingleMode => "single_mode",
            Self::Multimode => "multimode",
        }
    }
}

/// The grade of a fiber. Within a type the declaration order is the order of quality: `os1` below
/// `os2`, and `om1` below `om2` below `om3` below `om4` below `om5`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FiberGrade {
    Os1,
    Os2,
    Om1,
    Om2,
    Om3,
    Om4,
    Om5,
}

impl FiberGrade {
    pub const fn fiber_type(self) -> FiberType {
        match self {
            Self::Os1 | Self::Os2 => FiberType::SingleMode,
            Self::Om1 | Self::Om2 | Self::Om3 | Self::Om4 | Self::Om5 => FiberType::Multimode,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Os1 => "os1",
            Self::Os2 => "os2",
            Self::Om1 => "om1",
            Self::Om2 => "om2",
            Self::Om3 => "om3",
            Self::Om4 => "om4",
            Self::Om5 => "om5",
        }
    }
}

/// Whether the fiber of a link is the kind its optics need (RT-ARCH-817).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FiberState {
    /// Every end and every component states its type and they agree.
    Matched,
    /// Two stated types disagree. A finding.
    Mismatch,
    /// Not mismatched, and a type is unstated. Never a pass.
    Unknown,
}

/// Whether every transmitter of a link lands on a receiver (RT-ARCH-817).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolarityState {
    /// Each transmit position arrives on a receive position of the far end, in both directions.
    Correct,
    /// A transmitter meets a transmitter, or a position leaves its lane. A finding.
    Wrong,
    /// A position map of a part on the path is unstated. Never a pass.
    Unknown,
}

/// The assessments of a finished model that `--constraints warn` governs today.
pub const WARN_GOVERNED_ASSESSMENTS: &[&str] = &["optical_budget", "latency_bound"];

/// The assessments that follow the same rule later (RT-ARCH-817): they fail the build whatever the
/// mode until each is converted, deliberately not in this pass.
pub const WARN_PENDING_ASSESSMENTS: &[&str] = &[
    "hop_bound",
    "bandwidth_bound",
    "oversubscription_bound",
    "power_budget",
];

/// Check that a loss value's source either cites a standard clause or datasheet (a URL and the
/// retrieval date) or says it is configured intent (the title starts with `Configured`, as every
/// configured hardware fact says it). The fields are the three of `SourceEvidence`.
pub fn check_loss_source(title: &str, reference: &str, revision: &str) -> Result<(), String> {
    if title.trim().is_empty() || reference.trim().is_empty() || revision.trim().is_empty() {
        return Err(
            "a loss or latency value needs a source with a title, a reference and a revision"
                .into(),
        );
    }
    if title.starts_with("Configured") {
        return Ok(());
    }
    let cited = (reference.starts_with("https://") || reference.starts_with("http://"))
        && contains_date(revision);
    if cited {
        Ok(())
    } else {
        Err(format!(
            "a loss or latency value must cite its source (a URL reference and a retrieval date YYYY-MM-DD in \
             the revision) or be marked configured intent (a source title starting with \
             `Configured`); source {title:?} does neither"
        ))
    }
}

/// Whether `text` holds a `YYYY-MM-DD` date.
fn contains_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.windows(10).any(|w| {
        w.iter().enumerate().all(|(i, b)| match i {
            4 | 7 => *b == b'-',
            _ => b.is_ascii_digit(),
        })
    })
}

/// The state of an optical link or path class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkState {
    /// Every term is stated and the loss and length are within the budget and the reach.
    WithinBudget,
    /// The terms that are stated alone exceed the budget or the reach; true whatever the
    /// unstated terms are.
    OverBudget,
    /// Not over budget, and at least one term is unstated. Never a pass.
    Unknown,
}

impl LinkState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::WithinBudget => "within_budget",
            Self::OverBudget => "over_budget",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    Cable,
    Panel,
}

/// One part along the link: a cable (with its `length` fact) or a passive part crossing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpticalStep {
    pub kind: StepKind,
    /// The specification id of the part.
    pub specification: String,
    /// A cable's own length, absent when the cable states none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length_nm: Option<u64>,
    /// The connector of the front and of the back face a panel crossing uses; panels only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub front_connector: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub back_connector: Option<String>,
}

/// One end of a link: the device specification and the mode the link ends on.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpticalEnd {
    pub specification: String,
    pub mode: String,
}

/// A stated term that adds loss.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpticalContribution {
    /// Index into the class's `path`.
    pub step: usize,
    pub component: String,
    /// `attenuation`, `mated_pair` (one pair of an adapter), `front_mated_pair`,
    /// `back_mated_pair` or `internal_loss`.
    pub term: String,
    /// The connector grade of a mated pair.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connector: Option<String>,
    pub loss_mdb: u64,
}

/// A term the link needs and its component does not state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpticalUnstated {
    /// The part (`step` names it) or, for an end, the device mode `SPECIFICATION mode MODE`.
    pub component: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<usize>,
    /// `length`, `attenuation`, `mated_pairs`, `mated_pair_loss`, `internal_loss`,
    /// `max_channel_insertion_loss` or `reach`.
    pub term: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connector: Option<String>,
}

/// The result for every link of one path class: the same ends, the same parts and cable lengths.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpticalClass {
    pub from: OpticalEnd,
    pub to: OpticalEnd,
    pub path: Vec<OpticalStep>,
    pub links: u64,
    pub state: LinkState,
    /// The sum of the stated loss terms.
    pub loss_mdb: u64,
    /// The sum of the stated cable lengths.
    pub length_nm: u64,
    /// The smaller stated `max_channel_insertion_loss` of the two ends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_mdb: Option<u64>,
    /// The smaller stated `reach` of the two ends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reach_nm: Option<u64>,
    /// Budget minus loss. Present when the state is known; negative is the shortfall (at least
    /// that much when terms are unstated). Absent for an unknown link that is not over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub margin_mdb: Option<i64>,
    /// Reach minus length, with the same presence rule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reach_margin_nm: Option<i64>,
    pub contributions: Vec<OpticalContribution>,
    /// The terms not stated; the loss and reach terms are nonempty exactly when the state is not
    /// `within_budget` for want of facts, and still listed for an over-budget class. The fiber and
    /// polarity terms (`fiber`, `grade`, `fiber_type`, `polarity`, `face_adapter`, `fiber_map`,
    /// `lane`, `reach_GRADE`) are listed too; they make `fiber` or `polarity` unknown and leave
    /// `state` as the loss and reach verdict.
    pub unstated: Vec<OpticalUnstated>,
    /// The link of the class with the least margin, ties by name: `SRC -> DST`.
    pub worst_link: String,
    /// Whether the fiber of every cable and passive part is the type both end optics require
    /// (RT-ARCH-817). Independent of `state`, which is the loss and reach verdict.
    pub fiber: FiberState,
    /// Each stated type that disagrees with another stated type; nonempty exactly when `fiber` is
    /// `mismatch`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fiber_mismatches: Vec<FiberMismatch>,
    /// The lowest grade among the stated grades on the path, the one the reach is judged on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worst_grade: Option<FiberGrade>,
    /// Whether every transmit position arrives on a receive position of the far end, lane for
    /// lane, in both directions (RT-ARCH-817). Independent of `state`.
    pub polarity: PolarityState,
    /// How the positions of the class's worst link compose along the path; present when
    /// `polarity` is `correct` or `wrong`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub polarity_walk: Option<PolarityWalk>,
}

/// One stated fiber type that disagrees with another (RT-ARCH-817).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FiberMismatch {
    /// The component that differs: a specification id, or `SPEC mode MODE` for an end.
    pub component: String,
    /// Index into the class's `path`; absent for an end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<usize>,
    pub found: FiberType,
    /// What it was compared with: the end (`SPEC mode MODE`) whose stated type differs.
    pub against: String,
    pub expected: FiberType,
}

/// A direction of light along a link: from the `from` end's transmitter, or from its receiver
/// (the far end's transmitter, read backwards).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolarityDirection {
    Transmit,
    Receive,
}

/// How a position failed to reach the right place (RT-ARCH-817).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolarityFaultKind {
    /// The transmit position arrived on the far end's transmit position.
    TransmitterMeetsTransmitter,
    /// The far end's transmit position, read backwards, arrived on this end's transmit position.
    ReceiverMeetsReceiver,
    /// The position left the lane the link follows: it is a position of another lane or unused.
    WrongLane,
}

/// The first place a link's positions go wrong.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolarityFault {
    pub direction: PolarityDirection,
    pub kind: PolarityFaultKind,
    /// Index into the class's `path` of the step where the transmitter meets a transmitter, or
    /// where the position leaves its lane.
    pub step: usize,
}

/// The map a step states, as the designer wrote it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolarityStepMap {
    pub step: usize,
    pub component: String,
    /// `type_a`, or `front key_up_key_down, fiber_map crossed, back key_up_key_down`; an unstated
    /// part reads `unstated`.
    pub map: String,
}

/// The composition of the position maps along one link of a class, from the `from` end.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolarityWalk {
    /// The lane ordinal of the link on the `from` end's face.
    pub lane: u32,
    /// The position of the `from` end's transmit position at the start and after each step.
    pub transmit: Vec<u16>,
    /// The same for the `from` end's receive position.
    pub receive: Vec<u16>,
    pub maps: Vec<PolarityStepMap>,
    /// Absent when polarity is correct.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fault: Option<PolarityFault>,
}

/// The persisted result of the check (`optical_budgets`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpticalBudgets {
    /// The constraint mode the model was built under.
    pub constraints: ConstraintMode,
    pub classes: Vec<OpticalClass>,
}

/// Millidecibels as decibels with three decimals, for messages.
pub fn db(millidecibels: i128) -> String {
    let sign = if millidecibels < 0 { "-" } else { "" };
    let abs = millidecibels.unsigned_abs();
    format!("{sign}{}.{:03} dB", abs / 1000, abs % 1000)
}

/// Nanometers as meters with up to nine decimals trimmed to at most three, rounded up.
pub fn meters(nanometers: i128) -> String {
    let sign = if nanometers < 0 { "-" } else { "" };
    let abs = nanometers.unsigned_abs();
    let mm = abs.div_ceil(1_000_000);
    format!("{sign}{}.{:03} m", mm / 1000, mm % 1000)
}

impl OpticalClass {
    /// The finding for an over-budget class, naming the link, the components with their
    /// contributions and the shortfall.
    pub fn over_budget_message(&self) -> String {
        let mut reasons = Vec::new();
        if let (Some(budget), Some(margin)) = (self.budget_mdb, self.margin_mdb) {
            if margin < 0 {
                reasons.push(format!(
                    "loss {} exceeds the budget {} by {}",
                    db(self.loss_mdb.into()),
                    db(budget.into()),
                    db(-i128::from(margin))
                ));
            }
        }
        if let (Some(reach), Some(margin)) = (self.reach_nm, self.reach_margin_nm) {
            if margin < 0 {
                reasons.push(format!(
                    "length {} exceeds the reach {} by {}",
                    meters(self.length_nm.into()),
                    meters(reach.into()),
                    meters(-i128::from(margin))
                ));
            }
        }
        let parts = self
            .contributions
            .iter()
            .map(|c| {
                format!(
                    "{} {}{} {}",
                    c.component,
                    c.term,
                    c.connector
                        .as_ref()
                        .map(|k| format!(" ({k})"))
                        .unwrap_or_default(),
                    db(c.loss_mdb.into())
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "optical link {} ({} {} to {} {}, {} link(s)) is over budget: {}; contributions: {}",
            self.worst_link,
            self.from.specification,
            self.from.mode,
            self.to.specification,
            self.to.mode,
            self.links,
            reasons.join("; "),
            parts
        )
    }
}

impl OpticalClass {
    /// The finding for a fiber type mismatch: the link, each component that disagrees and both
    /// types.
    pub fn fiber_message(&self) -> String {
        let parts = self
            .fiber_mismatches
            .iter()
            .map(|m| {
                format!(
                    "{}{} is {} but {} requires {}",
                    m.component,
                    m.step.map(|s| format!(" (step {s})")).unwrap_or_default(),
                    m.found.as_str(),
                    m.against,
                    m.expected.as_str()
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
        format!(
            "optical link {} ({} {} to {} {}, {} link(s)) has the wrong fiber type: {}",
            self.worst_link,
            self.from.specification,
            self.from.mode,
            self.to.specification,
            self.to.mode,
            self.links,
            parts
        )
    }

    /// The finding for a wrong polarity: the link, the lane, where the positions go wrong and the
    /// maps of the components on the path.
    pub fn polarity_message(&self) -> String {
        let walk = self.polarity_walk.as_ref();
        let place = walk
            .and_then(|w| w.fault.as_ref())
            .map(|fault| {
                let component = self
                    .path
                    .get(fault.step)
                    .map_or("?", |step| step.specification.as_str());
                let what = match fault.kind {
                    PolarityFaultKind::TransmitterMeetsTransmitter => {
                        "the transmitter meets a transmitter"
                    }
                    PolarityFaultKind::ReceiverMeetsReceiver => "the receiver meets a receiver",
                    PolarityFaultKind::WrongLane => "the position leaves its lane",
                };
                format!(
                    "{what} at step {} ({component}), light from the {} end's {}",
                    fault.step,
                    self.from.specification,
                    match fault.direction {
                        PolarityDirection::Transmit => "transmitter",
                        PolarityDirection::Receive => "receiver",
                    }
                )
            })
            .unwrap_or_else(|| "a transmitter does not land on a receiver".to_owned());
        let maps = walk
            .map(|w| {
                w.maps
                    .iter()
                    .map(|m| format!("step {} {}: {}", m.step, m.component, m.map))
                    .collect::<Vec<_>>()
                    .join("; ")
            })
            .unwrap_or_default();
        format!(
            "optical link {} ({} {} to {} {}, {} link(s), lane {}) has the wrong polarity: {}; maps: {}",
            self.worst_link,
            self.from.specification,
            self.from.mode,
            self.to.specification,
            self.to.mode,
            self.links,
            walk.map_or(0, |w| w.lane),
            place,
            maps
        )
    }

    /// Whether the class is a finding of any kind: over budget or over reach, a fiber type
    /// mismatch, or a wrong polarity.
    pub fn is_finding(&self) -> bool {
        self.state == LinkState::OverBudget
            || self.fiber == FiberState::Mismatch
            || self.polarity == PolarityState::Wrong
    }

    /// Every finding of the class, each a message.
    pub fn finding_messages(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.state == LinkState::OverBudget {
            out.push(self.over_budget_message());
        }
        if self.fiber == FiberState::Mismatch {
            out.push(self.fiber_message());
        }
        if self.polarity == PolarityState::Wrong {
            out.push(self.polarity_message());
        }
        out
    }
}

impl OpticalBudgets {
    /// The classes that are over budget; with `warn` these are the recorded warnings.
    pub fn over_budget(&self) -> impl Iterator<Item = &OpticalClass> {
        self.classes
            .iter()
            .filter(|class| class.state == LinkState::OverBudget)
    }

    /// The classes that are a finding of any kind (over budget or reach, a fiber type mismatch, a
    /// wrong polarity); with `warn` these are the recorded warnings.
    pub fn findings(&self) -> impl Iterator<Item = &OpticalClass> {
        self.classes.iter().filter(|class| class.is_finding())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_source_cites_or_is_configured() {
        assert!(check_loss_source("Configured fixture", "ticket", "1").is_ok());
        assert!(check_loss_source(
            "Corning datasheet",
            "https://example.com/sheet.pdf",
            "rev 3, retrieved 2026-11-16"
        )
        .is_ok());
        for (title, reference, revision) in [
            ("Corning datasheet", "sheet.pdf", "retrieved 2026-11-16"),
            ("Corning datasheet", "https://example.com", "rev 3"),
            (
                "Corning datasheet",
                "https://example.com",
                "retrieved 2026-1-16",
            ),
            ("", "https://example.com", "2026-11-16"),
            ("Vendor", "", "2026-11-16"),
        ] {
            assert!(
                check_loss_source(title, reference, revision).is_err(),
                "{title} {reference} {revision}"
            );
        }
    }

    #[test]
    fn the_mode_parses_and_the_assessment_lists_do_not_overlap() {
        assert_eq!("strict".parse(), Ok(ConstraintMode::Strict));
        assert_eq!("warn".parse(), Ok(ConstraintMode::Warn));
        assert!("lenient".parse::<ConstraintMode>().is_err());
        assert_eq!(ConstraintMode::default(), ConstraintMode::Strict);
        for governed in WARN_GOVERNED_ASSESSMENTS {
            assert!(!WARN_PENDING_ASSESSMENTS.contains(governed), "{governed}");
        }
        assert_eq!(
            WARN_GOVERNED_ASSESSMENTS,
            ["optical_budget", "latency_bound"]
        );
    }

    #[test]
    fn decibels_print_exactly() {
        assert_eq!(db(3_000), "3.000 dB");
        assert_eq!(db(-250), "-0.250 dB");
        assert_eq!(db(1), "0.001 dB");
        assert_eq!(meters(1_500_000_000), "1.500 m");
        assert_eq!(meters(1_000_001), "0.002 m");
    }
}
