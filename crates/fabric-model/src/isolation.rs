//! Plane contract findings (RT-ARCH-742): violations of a plane contract whose
//! `RT_CONTRACT_SEVERITY` is `warning` are accepted and listed. The engine
//! computes them; models persist them under [`ISOLATION_FINDINGS_ENCODING`]
//! and reload compares them with the recomputation.
use serde::{Deserialize, Serialize};

/// Format of the persisted contract evidence: the accepted findings in
/// `isolation_constraints.findings` and the per-candidate finding counts in
/// the resolution evidence (RT-ARCH-765). It is present iff the design declares a `warning`
/// plane contract; a model carrying findings without it is rejected on reload.
pub const ISOLATION_FINDINGS_ENCODING: &str = "computwin.isolation-findings.v1";

/// What a contract finding is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IsolationFindingKind {
    /// One element is in two planes of a contract that requires its kind disjoint.
    SharedElement,
    /// A link claimed by one plane lands on a switch of another plane.
    CrossingLink,
    /// A pair of judged endpoints is connected in fewer planes than `RT_CONTRACT_MIN_PLANES`.
    PairBelowMin,
    /// Losing one element loses more planes than `RT_CONTRACT_MAX_PLANES_LOST` allows for some
    /// pair, or leaves some pair below `RT_CONTRACT_MIN_PLANES`.
    SingleFailure,
    /// A wiring rule's from port reaches a different port than the rule's pattern says
    /// (RT-ARCH-812).
    WiringMismatch,
    /// A wiring rule's from port has no link in the built model.
    WiringMissing,
}

impl IsolationFindingKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SharedElement => "shared_element",
            Self::CrossingLink => "crossing_link",
            Self::PairBelowMin => "pair_below_min",
            Self::SingleFailure => "single_failure",
            Self::WiringMismatch => "wiring_mismatch",
            Self::WiringMissing => "wiring_missing",
        }
    }

    /// Whether a wiring rule, not a plane contract, produced the finding.
    pub fn is_wiring(self) -> bool {
        matches!(self, Self::WiringMismatch | Self::WiringMissing)
    }
}

/// Contract severity, recorded on each finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IsolationSeverity {
    Error,
    Warning,
}

/// One observable contract violation: an element shared by planes, or a link
/// crossing from one plane into another.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IsolationFinding {
    pub contract: String,
    pub severity: IsolationSeverity,
    pub kind: IsolationFindingKind,
    /// The planes the element is in, or the two planes a link joins, sorted.
    pub planes: Vec<String>,
    /// Readable summary; the fields below are complete.
    pub message: String,
    /// `shared_element`: the shared element (a switch, crossbar or rack path, a cable or
    /// assembly id, or a lane's port path).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element: Option<String>,
    /// `shared_element`: `switch`, `crossbar`, `cable`, `assembly`, `lane` or `rack`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element_kind: Option<String>,
    /// `shared_element`: the enclosing element when the finest shared element is a lane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// `shared_element`: the links that pulled the element into a plane that did not list it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub via: Vec<String>,
    /// `crossing_link`: the link, named by its two device ports.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// `crossing_link`: the link's two device ports, first the claiming plane's side.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ports: Vec<String>,
    /// `crossing_link`: the cable or assembly ids the link runs over.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assembly: Vec<String>,
    /// `shared_element`, `pair_below_min` and `single_failure`: one pair of endpoints the fact is
    /// about (for `pair_below_min`, the pair itself), as endpoint cell paths.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sample_pair: Vec<String>,
    /// `pair_below_min`: the planes the pair is connected in, out of `plane_count`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connected_planes: Option<u32>,
    /// `pair_below_min`: the number of planes of the contract.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plane_count: Option<u32>,
    /// `pair_below_min` and `single_failure`: the contract's `RT_CONTRACT_MIN_PLANES`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_planes: Option<u32>,
    /// `single_failure`: the contract's `RT_CONTRACT_MAX_PLANES_LOST`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_planes_lost: Option<u32>,
    /// `pair_below_min`: how many pairs are connected in `connected_planes` planes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count_of_pairs: Option<u64>,
    /// `single_failure`: how many pairs the failure leaves in violation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pairs_affected: Option<u64>,
    /// `single_failure`: the planes the sample pair loses.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub planes_lost: Vec<String>,
    /// `single_failure`: the planes the sample pair keeps.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remaining_planes: Vec<String>,
    /// `wiring_mismatch` and `wiring_missing`: the from port of the rule's pattern, as a device
    /// port path (`contract` then names the wiring rule and `planes` is empty).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_port: Option<String>,
    /// `wiring_mismatch` and `wiring_missing`: the port the pattern says `from_port` reaches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_port: Option<String>,
    /// `wiring_mismatch`: the far end `from_port` actually has in the built model (several
    /// far ends are joined with `, `).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actual_port: Option<String>,
}

impl IsolationFinding {
    /// A finding with only its identity set; the caller fills the fields its kind uses.
    pub fn new(
        contract: &str,
        severity: IsolationSeverity,
        kind: IsolationFindingKind,
        planes: Vec<String>,
        message: String,
    ) -> Self {
        Self {
            contract: contract.to_owned(),
            severity,
            kind,
            planes,
            message,
            element: None,
            element_kind: None,
            parent: None,
            via: Vec::new(),
            link: None,
            ports: Vec::new(),
            assembly: Vec::new(),
            sample_pair: Vec::new(),
            connected_planes: None,
            plane_count: None,
            min_planes: None,
            max_planes_lost: None,
            count_of_pairs: None,
            pairs_affected: None,
            planes_lost: Vec::new(),
            remaining_planes: Vec::new(),
            from_port: None,
            expected_port: None,
            actual_port: None,
        }
    }
}

/// What one single-element failure does to the judged pairs of a contract: the element separates
/// pairs in at least one of its planes, and it is not an endpoint's own fate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ElementCut {
    /// `switch`, `cable`, `assembly` or `lane`.
    pub element_kind: String,
    /// A switch path, a cable or assembly id, or a lane port path.
    pub element: String,
    /// The planes the element is in.
    pub planes: Vec<String>,
    /// Pairs that lose at least one plane.
    pub pairs_affected: u64,
    /// Pairs left connected in fewer than the contract's effective minimum planes.
    pub pairs_below_min: u64,
    /// The most planes any pair loses.
    pub max_lost: u32,
    /// Every pair it separates contains one endpoint (a host's own landing on a fabric element,
    /// such as a management host on a spine half): the cut is judged by the same standing, and
    /// the flag says whose fate it is.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub local: bool,
}

/// The verdict facts of one contract that graph checks need, persisted beside the findings and
/// recomputed from the captured constraints and model on reload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContractRecord {
    pub contract: String,
    pub planes: Vec<String>,
    /// `RT_CONTRACT_MIN_PLANES`; judging uses 1 when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_planes: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_planes_lost: Option<u32>,
    pub endpoints: u64,
    pub pairs: u64,
    /// Distinct plane-connectivity signatures among the judged endpoints.
    pub classes: u64,
    /// The fewest planes any judged pair is connected in.
    pub min_connected: u32,
    /// Elements whose loss separates only pairs of one endpoint (that endpoint's own fate), recorded
    /// or not.
    pub endpoint_local_cuts: u64,
    /// Elements that needed a recomputation of their planes' components.
    pub recomputed_elements: u64,
    /// Every single element that separates pairs, sorted by kind and element, except the
    /// endpoint-local ones that are an endpoint's own fate (a switch, a lane, or a cable or
    /// assembly whose links all end on that endpoint); those are only counted in
    /// `endpoint_local_cuts`. A cable or assembly inside the fabric that only one endpoint depends
    /// on is recorded with `local` set.
    pub cuts: Vec<ElementCut>,
    /// Switch path to the plane indexes (into `planes`) it is in.
    pub plane_switches: std::collections::BTreeMap<String, Vec<u32>>,
}

/// How a contract judges one element.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// Loses a plane for some pair; the contract holds.
    Degraded,
    /// Leaves some pair below the contract's minimum.
    Critical,
}

impl ContractRecord {
    pub fn effective_min_planes(&self) -> u32 {
        self.min_planes.unwrap_or(1)
    }

    /// A usability hint when `RT_CONTRACT_MIN_PLANES` leaves no room for the plane loss the
    /// contract allows: with `N` planes, any single failure in a plane drops a pair it serves to
    /// `N - 1` planes, so `k > N - m` (`m` is `RT_CONTRACT_MAX_PLANES_LOST`, 1 when absent) makes
    /// every element of every plane a `single_failure`. That is correct by definition and almost
    /// never what "both planes intact" meant. A contract over one plane has no plane loss to
    /// survive and gets no hint.
    pub fn authoring_hint(&self) -> Option<String> {
        let n = self.planes.len() as u32;
        let k = self.min_planes?;
        let m = self.max_planes_lost.unwrap_or(1);
        if n < 2 || k <= n.saturating_sub(m) {
            return None;
        }
        Some(format!(
            "contract {}: MIN_PLANES {k} with {n} planes means any single failure in a plane violates it; for 'survive one plane loss' use MIN_PLANES <= {} (N - MAX_PLANES_LOST)",
            self.contract,
            n.saturating_sub(m)
        ))
    }

    /// The recorded cut of `element` of `kind`, if the contract found one.
    pub fn cut(&self, kind: &str, element: &str) -> Option<&ElementCut> {
        self.cuts
            .iter()
            .find(|cut| cut.element_kind == kind && cut.element == element)
    }

    pub fn standing(cut: &ElementCut) -> Standing {
        if cut.pairs_below_min > 0 {
            Standing::Critical
        } else {
            Standing::Degraded
        }
    }

    /// Whether `device` (a switch path) is in one of the contract's planes, and in how many.
    pub fn switch_planes(&self, device: &str) -> Option<usize> {
        self.plane_switches.get(device).map(Vec::len)
    }

    /// An endpoint-local loss of `planes_touched` planes leaves every pair connected in at least
    /// `min_connected - planes_touched` planes: critical only when that is below the minimum.
    pub fn local_standing(&self, planes_touched: usize) -> Standing {
        if (self.min_connected as usize).saturating_sub(planes_touched)
            < self.effective_min_planes() as usize
        {
            Standing::Critical
        } else {
            Standing::Degraded
        }
    }
}

/// The "Isolation findings" block, one line per finding; empty without
/// findings. Validate and `target describe` print the same lines.
pub fn lines(findings: &[IsolationFinding]) -> Vec<String> {
    if findings.is_empty() {
        return Vec::new();
    }
    let wiring = findings.iter().filter(|f| f.kind.is_wiring()).count();
    let severity = match wiring {
        0 => "RT_CONTRACT_SEVERITY",
        n if n == findings.len() => "RT_WIRING_SEVERITY",
        _ => "RT_CONTRACT_SEVERITY or RT_WIRING_SEVERITY",
    };
    std::iter::once(format!(
        "Isolation findings (accepted with {severity} warning): {}",
        findings.len()
    ))
    .chain(findings.iter().map(|finding| {
        format!(
            "  ⚠ {} {}: {}",
            if finding.kind.is_wiring() {
                "wiring rule"
            } else {
                "plane contract"
            },
            finding.contract,
            finding.message
        )
    }))
    .collect()
}
