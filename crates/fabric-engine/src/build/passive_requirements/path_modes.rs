//! Single-source-of-truth canonical passive-path mode solver (`RT-ARCH-1020`).
//!
//! Pure function of `(candidates, mated terminal permissions, step sequence, net-clause signature,
//! preferences, deterministic tie-break order)` — never instance names. Shared identically by:
//! - `Flat` (`verilog_constraints::passive_path_choices`)
//! - `Terms` (`build::uncomposed::paths_step`, `build::bandwidth`, `build::path_classes`,
//!   `term_graph::cable_modes::hop_modes`)
//! - `model_store::verify`

use crate::verilog_internal::{mode_is_admitted, mode_key, ModeKey};
use fabric_verilog::{
    constraints::{ConfiguredCable, ConstraintProperty, ConstraintValue},
    specification::BoundSpecification,
};
use std::collections::{BTreeMap, BTreeSet};

/// One admitted mode candidate on a passive cable segment.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct PassiveModeCandidate {
    pub mode: String,
    pub mode_key: ModeKey,
    pub rate_bps: Option<u64>,
    pub length_nm: Option<u64>,
}

impl PassiveModeCandidate {
    pub fn configured(&self) -> ConfiguredCable {
        ConfiguredCable {
            mode: self.mode.clone(),
            rate_bps: self.rate_bps,
            length_nm: self.length_nm,
        }
    }
}

/// Terminal mode permission summary for a mated endpoint or panel/cable face.
#[derive(Default, Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct TerminalModeSig {
    pub is_device: bool,
    pub transparent_panel: bool,
    pub modes: BTreeSet<ModeKey>,
}

impl TerminalModeSig {
    pub fn from_bound(bound: &BoundSpecification, terminal: u32) -> Option<Self> {
        let term = bound.specification.terminals.get(terminal as usize)?;
        let modes = term
            .modes
            .iter()
            .map(|id| bound.modes.get(id).map(mode_key))
            .collect::<Option<BTreeSet<_>>>()?;
        Some(Self {
            is_device: bound.specification.kind.is_device(),
            transparent_panel: crate::verilog_internal::transparent_panel(bound),
            modes,
        })
    }

    pub fn admits(&self, key: &ModeKey, require_device: bool) -> bool {
        (!require_device || self.is_device)
            && mode_is_admitted(key, &self.modes, self.transparent_panel)
    }
}

/// Narrow a cable specification's mode candidates by its mated terminal permissions.
pub(crate) fn cable_candidates_for_mates(
    bound: &BoundSpecification,
    length_nm: Option<u64>,
    neighbors: &[TerminalModeSig],
    ends: &[TerminalModeSig],
) -> Vec<PassiveModeCandidate> {
    let mut out = Vec::new();
    for (id, mode) in crate::verilog::cable_terminal_modes(bound) {
        let key = mode_key(mode);
        let faces_ok = neighbors.iter().all(|sig| sig.admits(&key, false));
        let ends_ok = ends.iter().all(|sig| sig.admits(&key, true));
        if faces_ok && ends_ok {
            out.push(PassiveModeCandidate {
                mode: id.clone(),
                mode_key: key,
                rate_bps: mode.rate_bps,
                length_nm,
            });
        }
    }
    out
}

/// Narrow a multi-cable passive path's cable candidates purely from its cable and neighbor specs
/// (matching `PassiveSpecs::decide` + `Specs::choose`, plus `length_nm`).
pub(crate) fn cable_candidates_for_passive_segment(
    bound: &BoundSpecification,
    length_nm: Option<u64>,
    neighbors: &[TerminalModeSig],
) -> Vec<PassiveModeCandidate> {
    let mut out = Vec::new();
    for (id, mode) in &bound.modes {
        if !bound
            .specification
            .terminals
            .iter()
            .all(|terminal| terminal.modes.contains(id))
        {
            continue;
        }
        let key = mode_key(mode);
        if neighbors.iter().all(|sig| sig.admits(&key, false)) {
            out.push(PassiveModeCandidate {
                mode: id.clone(),
                mode_key: key,
                rate_bps: mode.rate_bps,
                length_nm,
            });
        }
    }
    out
}

/// Canonical per-cable structural signature in a passive path class.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct PassiveCableClassSig {
    pub stock_id: String,
    pub length_unknown: Option<String>,
    pub candidates: Vec<PassiveModeCandidate>,
}

/// Passive-path-relevant clause property (hashable & totally ordered).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum PassiveClauseProperty {
    RequireMode,
    RequireRateBps,
    MinRateBps,
    MaxLengthMm,
    PreferredMode,
    PreferredCableStock,
    Other,
}

impl PassiveClauseProperty {
    pub fn from_constraint(property: ConstraintProperty) -> Self {
        match property {
            ConstraintProperty::RequireMode => Self::RequireMode,
            ConstraintProperty::RequireRateBps => Self::RequireRateBps,
            ConstraintProperty::MinRateBps => Self::MinRateBps,
            ConstraintProperty::MaxLengthMm => Self::MaxLengthMm,
            ConstraintProperty::PreferredMode => Self::PreferredMode,
            ConstraintProperty::PreferredCableStock => Self::PreferredCableStock,
            _ => Self::Other,
        }
    }

    pub fn as_constraint(self) -> Option<ConstraintProperty> {
        match self {
            Self::RequireMode => Some(ConstraintProperty::RequireMode),
            Self::RequireRateBps => Some(ConstraintProperty::RequireRateBps),
            Self::MinRateBps => Some(ConstraintProperty::MinRateBps),
            Self::MaxLengthMm => Some(ConstraintProperty::MaxLengthMm),
            Self::PreferredMode => Some(ConstraintProperty::PreferredMode),
            Self::PreferredCableStock => Some(ConstraintProperty::PreferredCableStock),
            Self::Other => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::RequireMode => "RT_REQUIRE_MODE",
            Self::RequireRateBps => "RT_REQUIRE_RATE_BPS",
            Self::MinRateBps => "RT_MIN_RATE_BPS",
            Self::MaxLengthMm => "RT_MAX_LENGTH_MM",
            Self::PreferredMode => "RT_PREFERRED_MODE",
            Self::PreferredCableStock => "RT_PREFERRED_CABLE_STOCK",
            Self::Other => "",
        }
    }
}

/// Canonical hashable/ordered representation of a passive-path clause value.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum PassiveClauseValue {
    Text(String),
    Unsigned(u64),
    Alternatives(Vec<String>),
    InvalidPreferenceList,
    InvalidHard,
}

impl PassiveClauseValue {
    pub fn from_constraint(property: ConstraintProperty, value: &ConstraintValue) -> Self {
        match (property, value) {
            (ConstraintProperty::RequireMode, ConstraintValue::Text(s)) => Self::Text(s.clone()),
            (
                ConstraintProperty::RequireRateBps
                | ConstraintProperty::MinRateBps
                | ConstraintProperty::MaxLengthMm,
                ConstraintValue::Unsigned(v),
            ) => Self::Unsigned(*v),
            (
                ConstraintProperty::PreferredMode | ConstraintProperty::PreferredCableStock,
                ConstraintValue::Alternatives(alts),
            ) => Self::Alternatives(alts.clone()),
            (ConstraintProperty::PreferredMode | ConstraintProperty::PreferredCableStock, _) => {
                Self::InvalidPreferenceList
            }
            _ => Self::InvalidHard,
        }
    }
}

/// One active `Net` clause touching one or more cables in the passive path class.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct PassiveNetClause {
    /// Deterministic rank of the net target string (for `select_with` sort order).
    pub target_rank: usize,
    pub property: PassiveClauseProperty,
    pub value: PassiveClauseValue,
    /// Indices into `PassivePathClassKey::cables` reached by this net clause.
    pub cable_indices: Vec<usize>,
}

/// Canonical structural key for one passive path class — NEVER contains instance names.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct PassivePathClassKey {
    pub cables: Vec<PassiveCableClassSig>,
    /// Permutation of `0..cables.len()` giving ascending bytewise cable-identity order
    /// (for deterministic `NeedsOrder` tie-breaking and candidate iteration order).
    pub tie_order: Vec<usize>,
    /// Net clauses touching cables of this path, in authored order.
    pub net_clauses: Vec<PassiveNetClause>,
    /// Manifest optimization objectives (e.g. `["RT_PREFERRED_MODE"]`).
    pub objectives: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PassivePreferenceAssessment {
    pub clause_index: usize,
    pub cable_index: usize,
    pub property: ConstraintProperty,
    pub rank: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PassivePathModeSolution {
    /// Selected configuration per cable index (`0..key.cables.len()`).
    pub cable_modes: Vec<ConfiguredCable>,
    /// Selected `ModeKey` per cable index (`0..key.cables.len()`).
    pub mode_keys: Vec<ModeKey>,
    /// Preference assessments in authored `(clause_index, tie_order cable)` order.
    pub assessments: Vec<PassivePreferenceAssessment>,
    /// All common `ModeKey` tuples admitted across every cable in the path.
    pub common_tuples: Vec<ModeKey>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PassiveModeError {
    InvalidObjective(String),
    DuplicateObjective(String),
    MissingObjective(ConstraintProperty),
    InvalidHardRequirement {
        cable_index: usize,
        message: String,
    },
    ConflictingHard {
        cable_index: usize,
        clause_indices: Vec<usize>,
    },
    MissingRate {
        cable_index: usize,
        mode: Option<String>,
        clause_indices: Vec<usize>,
    },
    MissingLength {
        cable_index: usize,
        reason: Option<String>,
        clause_indices: Vec<usize>,
    },
    InconsistentCandidate {
        cable_index: usize,
        mode: String,
    },
    MissingModeId {
        cable_index: usize,
    },
    IncompleteFacts {
        field_name: &'static str,
        clause_indices: Vec<usize>,
    },
    NoCommonMode {
        clause_indices: Vec<usize>,
    },
    PreferenceError {
        clause_index: usize,
        message: String,
    },
}

pub(crate) fn is_hard_cable_property(property: PassiveClauseProperty) -> bool {
    matches!(
        property,
        PassiveClauseProperty::RequireMode
            | PassiveClauseProperty::RequireRateBps
            | PassiveClauseProperty::MinRateBps
            | PassiveClauseProperty::MaxLengthMm
    )
}

pub(crate) fn pure_preference_rank(
    value: &PassiveClauseValue,
    actual: &str,
) -> std::result::Result<u64, String> {
    let PassiveClauseValue::Alternatives(alternatives) = value else {
        return Err("preference requires an ordered alternatives list".to_owned());
    };
    if alternatives.is_empty() {
        return Err("preference alternatives must be nonempty".to_owned());
    }
    if !alternatives.iter().all(|v| !v.is_empty())
        || alternatives.iter().collect::<BTreeSet<_>>().len() != alternatives.len()
    {
        return Err("preference alternatives must be distinct and nonempty".to_owned());
    }
    u64::try_from(
        alternatives
            .iter()
            .position(|value| value == actual)
            .unwrap_or(alternatives.len()),
    )
    .map_err(|e| e.to_string())
}

fn validate_objectives(
    objectives: &[String],
    net_clauses: &[PassiveNetClause],
) -> std::result::Result<(), PassiveModeError> {
    let mut objective_set = BTreeSet::new();
    for objective in objectives {
        if !matches!(
            objective.as_str(),
            "RT_PREFERRED_MODE"
                | "RT_PREFERRED_CABLE_STOCK"
                | "RT_PREFERRED_DEVICE"
                | "RT_PREFERRED_PORT"
                | "RT_PREFERRED_RACK_U"
                | "RT_PREFERRED_ROUTE"
        ) {
            return Err(PassiveModeError::InvalidObjective(objective.clone()));
        }
        if !objective_set.insert(objective.as_str()) {
            return Err(PassiveModeError::DuplicateObjective(objective.clone()));
        }
    }
    for clause in net_clauses {
        if matches!(
            clause.property,
            PassiveClauseProperty::PreferredMode | PassiveClauseProperty::PreferredCableStock
        ) && !objective_set.contains(clause.property.name())
        {
            return Err(PassiveModeError::MissingObjective(
                clause
                    .property
                    .as_constraint()
                    .expect("preference property"),
            ));
        }
    }
    Ok(())
}

/// Evaluate `candidates` for a single cable `cable_index` against `relevant_clauses`
/// (which must already be sorted by `(target_rank, property)`).
pub(crate) fn select_cable_from_clauses(
    cable_index: usize,
    candidates: &[PassiveModeCandidate],
    length_unknown: Option<&str>,
    relevant_indices: &[usize],
    net_clauses: &[PassiveNetClause],
    objectives: &[String],
) -> std::result::Result<PassiveModeCandidate, PassiveModeError> {
    validate_objectives(objectives, net_clauses)?;

    let mut required_modes = BTreeSet::new();
    let mut required_rates = BTreeSet::new();
    let mut min_rate = None;
    let mut max_length = None;
    for &idx in relevant_indices {
        let clause = &net_clauses[idx];
        match (clause.property, &clause.value) {
            (PassiveClauseProperty::RequireMode, PassiveClauseValue::Text(mode)) => {
                required_modes.insert(mode.as_str());
            }
            (PassiveClauseProperty::RequireRateBps, PassiveClauseValue::Unsigned(rate)) => {
                required_rates.insert(*rate);
            }
            (PassiveClauseProperty::MinRateBps, PassiveClauseValue::Unsigned(rate)) => {
                if *rate == 0 {
                    return Err(PassiveModeError::InvalidHardRequirement {
                        cable_index,
                        message: "minimum configured rate must be positive".to_owned(),
                    });
                }
                min_rate = Some(min_rate.map_or(*rate, |old: u64| old.max(*rate)));
            }
            (PassiveClauseProperty::MaxLengthMm, PassiveClauseValue::Unsigned(length)) => {
                max_length = Some(max_length.map_or(*length, |old: u64| old.min(*length)));
            }
            (
                PassiveClauseProperty::RequireMode
                | PassiveClauseProperty::RequireRateBps
                | PassiveClauseProperty::MinRateBps
                | PassiveClauseProperty::MaxLengthMm,
                _,
            ) => {
                return Err(PassiveModeError::InvalidHardRequirement {
                    cable_index,
                    message: "invalid typed hard requirement on cable".to_owned(),
                });
            }
            _ => {}
        }
    }
    if required_modes.len() > 1
        || required_rates.len() > 1
        || required_rates
            .first()
            .is_some_and(|exact| min_rate.is_some_and(|minimum| *exact < minimum))
    {
        let clause_indices = relevant_indices
            .iter()
            .copied()
            .filter(|&i| {
                matches!(
                    net_clauses[i].property,
                    PassiveClauseProperty::RequireMode
                        | PassiveClauseProperty::RequireRateBps
                        | PassiveClauseProperty::MinRateBps
                )
            })
            .collect();
        return Err(PassiveModeError::ConflictingHard {
            cable_index,
            clause_indices,
        });
    }

    let mut seen: BTreeMap<&str, &PassiveModeCandidate> = BTreeMap::new();
    let mut feasible: Vec<(Vec<u64>, String, &PassiveModeCandidate)> = Vec::new();
    for candidate in candidates {
        if candidate.mode.is_empty() {
            return Err(PassiveModeError::MissingModeId { cable_index });
        }
        if let Some(previous) = seen.insert(candidate.mode.as_str(), candidate) {
            if previous.configured() != candidate.configured() {
                return Err(PassiveModeError::InconsistentCandidate {
                    cable_index,
                    mode: candidate.mode.clone(),
                });
            }
            continue;
        }
        if !required_modes.is_empty() && !required_modes.contains(candidate.mode.as_str()) {
            continue;
        }
        if let Some(rate) = required_rates.first() {
            let Some(actual) = candidate.rate_bps else {
                let clause_indices = relevant_indices
                    .iter()
                    .copied()
                    .filter(|&i| net_clauses[i].property == PassiveClauseProperty::RequireRateBps)
                    .collect();
                return Err(PassiveModeError::MissingRate {
                    cable_index,
                    mode: Some(candidate.mode.clone()),
                    clause_indices,
                });
            };
            if actual != *rate {
                continue;
            }
        }
        if let Some(minimum) = min_rate {
            let Some(actual) = candidate.rate_bps else {
                let clause_indices = relevant_indices
                    .iter()
                    .copied()
                    .filter(|&i| net_clauses[i].property == PassiveClauseProperty::MinRateBps)
                    .collect();
                return Err(PassiveModeError::MissingRate {
                    cable_index,
                    mode: None,
                    clause_indices,
                });
            };
            if actual < minimum {
                continue;
            }
        }
        if let Some(maximum) = max_length {
            let Some(actual) = candidate.length_nm else {
                let clause_indices = relevant_indices
                    .iter()
                    .copied()
                    .filter(|&i| net_clauses[i].property == PassiveClauseProperty::MaxLengthMm)
                    .collect();
                return Err(PassiveModeError::MissingLength {
                    cable_index,
                    reason: length_unknown.map(str::to_owned),
                    clause_indices,
                });
            };
            if u128::from(actual) > u128::from(maximum) * 1_000_000 {
                continue;
            }
        }
        let mut ranks = Vec::new();
        for objective in objectives {
            if objective != "RT_PREFERRED_MODE" {
                continue;
            }
            for &idx in relevant_indices {
                let clause = &net_clauses[idx];
                if clause.property == PassiveClauseProperty::PreferredMode {
                    let rank = pure_preference_rank(&clause.value, &candidate.mode).map_err(
                        |message| PassiveModeError::PreferenceError {
                            clause_index: idx,
                            message,
                        },
                    )?;
                    ranks.push(rank);
                }
            }
        }
        feasible.push((ranks, candidate.mode.clone(), candidate));
    }
    feasible.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    feasible
        .first()
        .map(|(_, _, candidate)| (*candidate).clone())
        .ok_or_else(|| PassiveModeError::NoCommonMode {
            clause_indices: relevant_indices
                .iter()
                .copied()
                .filter(|&i| is_hard_cable_property(net_clauses[i].property))
                .collect(),
        })
}

/// Single canonical solver for a passive path class (`RT-ARCH-1020`).
pub(crate) fn choose_passive_path_modes(
    key: &PassivePathClassKey,
) -> std::result::Result<PassivePathModeSolution, PassiveModeError> {
    if key.cables.is_empty() {
        return Ok(PassivePathModeSolution {
            cable_modes: Vec::new(),
            mode_keys: Vec::new(),
            assessments: Vec::new(),
            common_tuples: Vec::new(),
        });
    }
    validate_objectives(&key.objectives, &key.net_clauses)?;

    // Build per-cable sorted relevant clause indices, matching `CableModeConstraints::select_with`.
    let mut relevant_by_cable: Vec<Vec<usize>> = vec![Vec::new(); key.cables.len()];
    for (ci, clause) in key.net_clauses.iter().enumerate() {
        for &cable_idx in &clause.cable_indices {
            if cable_idx < key.cables.len() {
                relevant_by_cable[cable_idx].push(ci);
            }
        }
    }
    for list in &mut relevant_by_cable {
        list.sort_by_key(|&ci| {
            (
                key.net_clauses[ci].target_rank,
                key.net_clauses[ci].property,
            )
        });
    }

    let order: Vec<usize> = if key.tie_order.len() == key.cables.len() {
        key.tie_order.clone()
    } else {
        (0..key.cables.len()).collect()
    };

    let mut domains: Vec<BTreeMap<ModeKey, Vec<PassiveModeCandidate>>> =
        vec![BTreeMap::new(); key.cables.len()];
    let mut common: Option<BTreeSet<ModeKey>> = None;

    for &cable_idx in &order {
        let cable = &key.cables[cable_idx];
        let relevant = &relevant_by_cable[cable_idx];
        let mut domain: BTreeMap<ModeKey, Vec<PassiveModeCandidate>> = BTreeMap::new();
        for candidate in &cable.candidates {
            match select_cable_from_clauses(
                cable_idx,
                std::slice::from_ref(candidate),
                cable.length_unknown.as_deref(),
                relevant,
                &key.net_clauses,
                &key.objectives,
            ) {
                Ok(chosen) => {
                    domain
                        .entry(chosen.mode_key.clone())
                        .or_default()
                        .push(chosen);
                }
                Err(
                    PassiveModeError::ConflictingHard { .. }
                    | PassiveModeError::NoCommonMode { .. },
                ) => continue,
                Err(err) => return Err(err),
            }
        }
        let keys: BTreeSet<ModeKey> = domain.keys().cloned().collect();
        common = Some(match common {
            None => keys,
            Some(previous) => previous.intersection(&keys).cloned().collect(),
        });
        domains[cable_idx] = domain;
    }

    let common = common.unwrap_or_default();
    let hard_indices: Vec<usize> = key
        .net_clauses
        .iter()
        .enumerate()
        .filter(|(_, c)| is_hard_cable_property(c.property))
        .map(|(i, _)| i)
        .collect();

    if common.is_empty() {
        let facts: Vec<[Option<u64>; 3]> = domains
            .iter()
            .flat_map(|domain| domain.keys())
            .map(|mk| [mk.1, mk.2, mk.3.map(u64::from)])
            .collect();
        for (field, name) in ["rate_bps", "lanes", "generation"].iter().enumerate() {
            if facts.iter().any(|row| row[field].is_none())
                && facts.iter().any(|row| row[field].is_some())
            {
                return Err(PassiveModeError::IncompleteFacts {
                    field_name: name,
                    clause_indices: hard_indices,
                });
            }
        }
        return Err(PassiveModeError::NoCommonMode {
            clause_indices: hard_indices,
        });
    }

    let common_tuples: Vec<ModeKey> = common.iter().cloned().collect();

    // Rank map per tie_order position for fast cable lookup within each net clause.
    let mut tie_pos = vec![0usize; key.cables.len()];
    for (pos, &cable_idx) in order.iter().enumerate() {
        tie_pos[cable_idx] = pos;
    }

    type BestEntry = (
        Vec<Vec<u64>>,
        Vec<String>,
        Vec<ConfiguredCable>,
        Vec<ModeKey>,
        Vec<PassivePreferenceAssessment>,
    );
    let mut best: Option<BestEntry> = None;

    for tuple in common {
        let mut chosen_per_cable = vec![
            PassiveModeCandidate {
                mode: String::new(),
                mode_key: tuple.clone(),
                rate_bps: None,
                length_nm: None,
            };
            key.cables.len()
        ];
        for &cable_idx in &order {
            let cable = &key.cables[cable_idx];
            let subset = &domains[cable_idx][&tuple];
            let chosen = select_cable_from_clauses(
                cable_idx,
                subset,
                cable.length_unknown.as_deref(),
                &relevant_by_cable[cable_idx],
                &key.net_clauses,
                &key.objectives,
            )?;
            chosen_per_cable[cable_idx] = chosen;
        }

        let mut assessments = Vec::new();
        for (ci, clause) in key.net_clauses.iter().enumerate() {
            if !matches!(
                clause.property,
                PassiveClauseProperty::PreferredMode | PassiveClauseProperty::PreferredCableStock
            ) {
                continue;
            }
            let mut cables = clause.cable_indices.clone();
            cables.sort_by_key(|&idx| tie_pos[idx]);
            cables.dedup();
            for cable_idx in cables {
                let actual = if clause.property == PassiveClauseProperty::PreferredMode {
                    chosen_per_cable[cable_idx].mode.as_str()
                } else {
                    key.cables[cable_idx].stock_id.as_str()
                };
                let rank = pure_preference_rank(&clause.value, actual).map_err(|message| {
                    PassiveModeError::PreferenceError {
                        clause_index: ci,
                        message,
                    }
                })?;
                assessments.push(PassivePreferenceAssessment {
                    clause_index: ci,
                    cable_index: cable_idx,
                    property: clause
                        .property
                        .as_constraint()
                        .expect("preference property"),
                    rank,
                });
            }
        }

        assessments.sort_by_key(|row| {
            (
                key.net_clauses[row.clause_index].target_rank,
                tie_pos[row.cable_index],
                row.property,
            )
        });

        let ranks: Vec<Vec<u64>> = key
            .objectives
            .iter()
            .map(|objective| {
                assessments
                    .iter()
                    .filter(|row| row.property.name() == objective)
                    .map(|row| row.rank)
                    .collect()
            })
            .collect();

        // Identity in ascending cable-identity order (`tie_order`).
        let identity: Vec<String> = order
            .iter()
            .map(|&idx| chosen_per_cable[idx].mode.clone())
            .collect();

        let better = best.as_ref().is_none_or(|(prev_ranks, prev_id, _, _, _)| {
            (&ranks, &identity) < (prev_ranks, prev_id)
        });
        if better {
            let cable_modes = chosen_per_cable.iter().map(|c| c.configured()).collect();
            let mode_keys = chosen_per_cable
                .iter()
                .map(|c| c.mode_key.clone())
                .collect();
            best = Some((ranks, identity, cable_modes, mode_keys, assessments));
        }
    }

    let (_, _, cable_modes, mode_keys, assessments) =
        best.expect("common is non-empty so best must be Some");
    Ok(PassivePathModeSolution {
        cable_modes,
        mode_keys,
        assessments,
        common_tuples,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cand(id: &str, rate_gbps: u64, length_nm: Option<u64>) -> PassiveModeCandidate {
        let rate_bps = Some(rate_gbps * 1_000_000_000);
        PassiveModeCandidate {
            mode: id.to_owned(),
            mode_key: ("\"ethernet\"".to_owned(), rate_bps, Some(4), Some(1), None),
            rate_bps,
            length_nm,
        }
    }

    fn cab_sig(stock: &str, cands: Vec<PassiveModeCandidate>) -> PassiveCableClassSig {
        PassiveCableClassSig {
            stock_id: stock.to_owned(),
            length_unknown: None,
            candidates: cands,
        }
    }

    #[test]
    fn mixed_mode_passive_path_under_cable_clauses_and_clause_order_invariance() {
        let m50 = cand("m50", 50, Some(2_000_000_000));
        let m100 = cand("m100", 100, Some(2_000_000_000));
        let m200 = cand("m200", 200, Some(2_000_000_000));
        let cab0 = cab_sig("stock.fiber.a", vec![m50.clone(), m100.clone()]);
        let cab1 = cab_sig("stock.fiber.b", vec![m100.clone(), m200.clone()]);

        let clauses_fwd = vec![
            PassiveNetClause {
                target_rank: 0,
                property: PassiveClauseProperty::RequireRateBps,
                value: PassiveClauseValue::Unsigned(100_000_000_000),
                cable_indices: vec![0],
            },
            PassiveNetClause {
                target_rank: 1,
                property: PassiveClauseProperty::PreferredMode,
                value: PassiveClauseValue::Alternatives(vec![
                    "m200".into(),
                    "m100".into(),
                    "m50".into(),
                ]),
                cable_indices: vec![1],
            },
        ];
        let mut clauses_rev = clauses_fwd.clone();
        clauses_rev.reverse();

        let key_fwd = PassivePathClassKey {
            cables: vec![cab0.clone(), cab1.clone()],
            tie_order: vec![0, 1],
            net_clauses: clauses_fwd,
            objectives: vec!["RT_PREFERRED_MODE".to_owned()],
        };
        let key_rev = PassivePathClassKey {
            cables: vec![cab0.clone(), cab1.clone()],
            tie_order: vec![0, 1],
            net_clauses: clauses_rev,
            objectives: vec!["RT_PREFERRED_MODE".to_owned()],
        };

        let sol_fwd = choose_passive_path_modes(&key_fwd).expect("compatible 100G common mode");
        let sol_rev = choose_passive_path_modes(&key_rev).expect("order-invariant solution");
        assert_eq!(
            sol_fwd.cable_modes,
            vec![m100.configured(), m100.configured()]
        );
        assert_eq!(sol_fwd.cable_modes, sol_rev.cable_modes);
        let summary = |s: &PassivePathModeSolution| {
            s.assessments
                .iter()
                .map(|a| (a.cable_index, a.property, a.rank))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            summary(&sol_fwd),
            vec![(1, ConstraintProperty::PreferredMode, 1)]
        );
        assert_eq!(summary(&sol_fwd), summary(&sol_rev));

        // Conflicting hard clause across cables leaves no common tuple.
        let conflict_key = PassivePathClassKey {
            cables: vec![cab0, cab1],
            tie_order: vec![0, 1],
            net_clauses: vec![
                PassiveNetClause {
                    target_rank: 0,
                    property: PassiveClauseProperty::RequireRateBps,
                    value: PassiveClauseValue::Unsigned(50_000_000_000),
                    cable_indices: vec![0],
                },
                PassiveNetClause {
                    target_rank: 1,
                    property: PassiveClauseProperty::RequireMode,
                    value: PassiveClauseValue::Text("m100".to_owned()),
                    cable_indices: vec![1],
                },
            ],
            objectives: vec![],
        };
        assert!(matches!(
            choose_passive_path_modes(&conflict_key),
            Err(PassiveModeError::NoCommonMode { .. })
        ));
    }

    #[test]
    fn harness_legs_solve_independently_per_leg_key() {
        let m100 = cand("m100", 100, Some(1_000_000_000));
        let m200 = cand("m200", 200, Some(1_000_000_000));
        let m400 = cand("m400", 400, Some(1_000_000_000));

        // Leg 0 reaches an endpoint admitting [m100, m400], leg 1 reaches [m100, m200].
        // With separate preference / hard clauses, each leg resolves cleanly via its own class key.
        let leg0 = PassivePathClassKey {
            cables: vec![cab_sig("harness.leg0", vec![m100.clone(), m400.clone()])],
            tie_order: vec![0],
            net_clauses: vec![PassiveNetClause {
                target_rank: 0,
                property: PassiveClauseProperty::PreferredMode,
                value: PassiveClauseValue::Alternatives(vec!["m400".into(), "m100".into()]),
                cable_indices: vec![0],
            }],
            objectives: vec!["RT_PREFERRED_MODE".to_owned()],
        };
        let leg1 = PassivePathClassKey {
            cables: vec![cab_sig("harness.leg1", vec![m100.clone(), m200.clone()])],
            tie_order: vec![0],
            net_clauses: vec![PassiveNetClause {
                target_rank: 0,
                property: PassiveClauseProperty::RequireRateBps,
                value: PassiveClauseValue::Unsigned(200_000_000_000),
                cable_indices: vec![0],
            }],
            objectives: vec![],
        };

        let sol0 = choose_passive_path_modes(&leg0).expect("leg0 chooses m400");
        let sol1 = choose_passive_path_modes(&leg1).expect("leg1 chooses m200");
        assert_eq!(sol0.cable_modes[0].mode, "m400");
        assert_eq!(sol0.assessments[0].rank, 0);
        assert_eq!(sol1.cable_modes[0].mode, "m200");

        // NeedsOrder fallback deterministically picks the lexicographically smallest common mode.
        let multi_no_pref = PassivePathClassKey {
            cables: vec![cab_sig("harness.leg_tie", vec![m200, m100.clone()])],
            tie_order: vec![0],
            net_clauses: vec![],
            objectives: vec![],
        };
        let tie_sol = choose_passive_path_modes(&multi_no_pref).expect("lex tie-break");
        assert_eq!(tie_sol.cable_modes[0].mode, "m100");
        assert_eq!(tie_sol.common_tuples.len(), 2);
    }
}
