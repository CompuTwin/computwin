//! `model.sqlite`: sealed physical model snapshot storage and shared reader types.

use crate::build::LocalCell;
use crate::term_graph::Val;
use anyhow::{bail, ensure, Context, Result};
use fabric_model::{
    canonical_json,
    format_id::admit_format,
    normalized::{Cell, ChangeKind, ContextOverride, Model, Order, RowKey, Table, Term, TermKey},
    variants::VariantTable,
};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;

pub mod physical;
mod ranked_fixed_routes;
mod ranked_ports;
pub(crate) mod resolution_ranks;
mod scoped_queries;

use scoped_queries::join_path;
pub(super) use scoped_queries::ModelResolver;
pub use scoped_queries::Resolved;

pub(crate) type RejectionEvidence = (
    String,
    fabric_verilog::constraint_diagnostics::ConstraintFailure,
);

#[derive(Default)]
pub(crate) struct RejectionProofs {
    pub(crate) port: BTreeMap<usize, RejectionEvidence>,
    pub(crate) mode: BTreeMap<usize, RejectionEvidence>,
    pub(crate) rack: BTreeMap<usize, RejectionEvidence>,
    pub(crate) route: BTreeMap<usize, RejectionEvidence>,
    pub(crate) reach: BTreeMap<usize, RejectionEvidence>,
    pub(crate) optical: BTreeMap<usize, RejectionEvidence>,
    pub(crate) verified_warnings: BTreeSet<usize>,
    pub(crate) stock_picks: BTreeMap<usize, Vec<(String, String)>>,
}

impl RejectionProofs {
    fn verify_verdicts(
        &self,
        resolution: &crate::verilog_resolution::ResolutionEvidence,
        allow_unproved_historical_route: bool,
    ) -> Result<()> {
        for (cand_index, candidate) in resolution.candidates.iter().enumerate() {
            if candidate.parameters != resolution.selected {
                continue;
            }
            if candidate.feasible {
                if let Some((axis, _)) = self.first_for(cand_index) {
                    bail!(
                        "persisted candidate {cand_index} is feasible despite {axis} physical rejection"
                    );
                }
                ensure!(
                    candidate.rejection.is_none() && candidate.constraint_failure.is_none(),
                    "persisted feasible candidate {cand_index} carries spurious failure evidence"
                );
            } else {
                ensure!(
                    candidate.objective_ranks.is_none()
                        && candidate.isolation_findings == 0
                        && candidate.constraint_warnings == 0,
                    "rejected persisted candidate {cand_index} carries rank or warning metadata"
                );
                let failure = candidate.constraint_failure.as_ref().with_context(|| {
                    format!("rejected candidate {cand_index} lacks typed failure")
                })?;
                failure.validate()?;
                match self.first_for(cand_index) {
                    Some((axis, (expected_msg, expected_failure))) => {
                        ensure!(
                            candidate.rejection.as_deref() == Some(expected_msg.as_str())
                                && failure == expected_failure,
                            "persisted candidate {cand_index} rejection differs from {axis} physical proof"
                        );
                    }
                    None => {
                        ensure!(
                            allow_unproved_historical_route,
                            "persisted candidate {cand_index} is infeasible without a verified physical rejection"
                        );
                    }
                }
            }
        }
        Ok(())
    }

    pub(crate) fn first_for(
        &self,
        cand_index: usize,
    ) -> Option<(&'static str, &RejectionEvidence)> {
        [
            ("port", &self.port),
            ("mode", &self.mode),
            ("rack", &self.rack),
            ("route", &self.route),
            ("reach", &self.reach),
            ("optical", &self.optical),
        ]
        .into_iter()
        .find_map(|(axis, map)| map.get(&cand_index).map(|ev| (axis, ev)))
    }
}

fn link_request_constraints(
    root: &fabric_verilog::constraints::ConstraintSet,
    mut is_request: impl FnMut(&str) -> Result<bool>,
) -> Result<fabric_verilog::constraints::ConstraintSet> {
    let mut filtered = root.clone();
    let mut obligations = Vec::with_capacity(filtered.obligations.len());
    for o in filtered.obligations {
        if o.kind != fabric_verilog::constraints::ObjectKind::Cell
            || !crate::verilog_link_requests::stock_property(o.property)
            || is_request(&o.target)?
        {
            obligations.push(o);
        }
    }
    filtered.obligations = obligations;
    Ok(filtered)
}

fn hold_rack_candidates(
    saved_rack: &crate::verilog_placement_choice::SavedRackConstraints,
    saved_resolution: &resolution_ranks::SavedResolution,
    rack_geometry: Option<&crate::verilog_placement_choice::RouteRackGeometry>,
    mut reach_replay: Option<ranked_fixed_routes::RackReachReplay>,
    stock_slots: &[crate::verilog_link_requests::Slot<'_>],
    proofs: &mut RejectionProofs,
) -> Result<()> {
    let resolution = saved_resolution.evidence();
    let constraints = saved_rack.constraints();
    let rack_axis = resolution
        .objectives
        .iter()
        .position(|objective| objective == "RT_PREFERRED_RACK_U");
    let (_, racks) = crate::verilog_placement_choice::saved_candidate(constraints, 0)?;
    let selected_candidates: Vec<_> = resolution
        .candidates
        .iter()
        .enumerate()
        .filter(|(_, candidate)| candidate.parameters == resolution.selected)
        .collect();

    let mut current_ports: Option<&[crate::verilog_constraints::PortChoice]> = None;
    let mut current_rack: Option<crate::verilog_placement_choice::PlacementObservation> = None;
    let mut rack_err: Option<anyhow::Error> = None;
    let mut rack_ordinal = 0usize;
    let mut current_stock_outer: Option<(
        &[crate::verilog_constraints::PortChoice],
        &[crate::verilog_placement_choice::PlacementChoice],
        &[crate::verilog_route_choice::RouteChoice],
    )> = None;
    let mut stock_ordinal = 0usize;
    for &(cand_index, candidate) in &selected_candidates {
        if current_ports.is_some_and(|prev| prev != candidate.ports.as_slice()) {
            current_rack = None;
            rack_err = None;
            rack_ordinal = 0;
            current_stock_outer = None;
            stock_ordinal = 0;
        }
        current_ports = Some(candidate.ports.as_slice());
        let stock_outer = (
            candidate.ports.as_slice(),
            candidate.placements.as_slice(),
            candidate.routes.as_slice(),
        );
        if current_stock_outer.is_some_and(|prev| prev != stock_outer) {
            stock_ordinal = 0;
        } else if current_stock_outer.is_some() {
            stock_ordinal += 1;
        }
        current_stock_outer = Some(stock_outer);
        if !candidate.placements.is_empty() || candidate.feasible {
            if current_rack
                .as_ref()
                .is_none_or(|obs| obs.choices != candidate.placements)
            {
                if current_rack.is_some() {
                    rack_ordinal += 1;
                }
                ensure!(
                    rack_ordinal < racks,
                    "persisted rack candidate exceeds authored choices"
                );
                let (obs, _) =
                    crate::verilog_placement_choice::saved_candidate(constraints, rack_ordinal)?;
                rack_err = rack_geometry
                    .as_ref()
                    .map(|geometry| geometry.rejection(&obs.choices, constraints))
                    .transpose()?
                    .flatten();
                current_rack = Some(obs);
            }
            let rack = current_rack
                .as_ref()
                .context("persisted rack candidate lacks authored choices")?;
            ensure!(
                candidate.placements == rack.choices,
                "persisted rack candidate differs from authored choices"
            );
            if let Some(err) = &rack_err {
                ensure!(
                    !candidate.feasible
                        && candidate.objective_ranks.is_none()
                        && candidate.isolation_findings == 0
                        && candidate.constraint_warnings == 0,
                    "persisted rack candidate {cand_index} has inconsistent failure evidence"
                );
                candidate
                    .constraint_failure
                    .as_ref()
                    .context("rejected rack candidate lacks typed evidence")?
                    .validate()?;
                let typed = &err
                    .downcast_ref::<crate::verilog_constraints::ConstraintRejection>()
                    .context("replayed rack rejection lacks typed verdict")?
                    .0;
                let explanation = format!("{err:#}");
                proofs
                    .rack
                    .insert(cand_index, (explanation.clone(), typed.clone()));
                if proofs.port.contains_key(&cand_index) || proofs.mode.contains_key(&cand_index) {
                    continue;
                }
                ensure!(
                    candidate.rejection.as_deref() == Some(explanation.as_str())
                        && candidate.constraint_failure.as_ref() == Some(typed),
                    "persisted rack candidate {cand_index} rejection differs from authored rack geometry"
                );
            } else if candidate.feasible {
                if let Some(replay) = &mut reach_replay {
                    if let Some(err) = replay.rejection(
                        &candidate.ports,
                        &candidate.placements,
                        &candidate.routes,
                        stock_ordinal,
                        stock_slots,
                    )? {
                        bail!(
                            "persisted feasible rack candidate {cand_index} violates physical reach: {err:#}"
                        );
                    }
                }
                if let Some(axis) = rack_axis {
                    let rack_ranks = crate::verilog_placement_choice::rack_ranks_of(
                        &rack.assessments,
                        saved_rack.weights(),
                    )?;
                    ensure!(
                        saved_resolution.objective_axis_tiles_equal(cand_index, axis, &rack_ranks),
                        "persisted rack objective ranks differ from authored candidate order"
                    );
                }
            } else {
                ensure!(
                    candidate.objective_ranks.is_none()
                        && candidate.isolation_findings == 0
                        && candidate.constraint_warnings == 0
                        && candidate.rejection.is_some(),
                    "persisted rack candidate {cand_index} has inconsistent failure evidence"
                );
                candidate
                    .constraint_failure
                    .as_ref()
                    .context("rejected rack candidate lacks typed evidence")?
                    .validate()?;
                if proofs.port.contains_key(&cand_index)
                    || proofs.mode.contains_key(&cand_index)
                    || proofs.route.contains_key(&cand_index)
                {
                    continue;
                }
                let reach_err = if let Some(replay) = &mut reach_replay {
                    replay.rejection(
                        &candidate.ports,
                        &candidate.placements,
                        &candidate.routes,
                        stock_ordinal,
                        stock_slots,
                    )?
                } else {
                    None
                };
                if let Some(err) = reach_err {
                    let typed = &err
                        .downcast_ref::<crate::verilog_constraints::ConstraintRejection>()
                        .context("replayed rack reach rejection lacks typed verdict")?
                        .0;
                    let explanation = format!("{err:#}");
                    proofs
                        .reach
                        .insert(cand_index, (explanation.clone(), typed.clone()));
                    ensure!(
                        candidate.rejection.as_deref() == Some(explanation.as_str())
                            && candidate.constraint_failure.as_ref() == Some(typed),
                        "persisted rack candidate {cand_index} reach rejection differs from authored geometry"
                    );
                } else if rack_geometry.is_some() {
                    ensure!(
                        !has_forged_rack_claim(candidate),
                        "persisted candidate {cand_index} claims a rack placement failure that passed replay"
                    );
                }
            }
        } else {
            ensure!(
                !candidate.ports.is_empty()
                    && candidate.objective_ranks.is_none()
                    && candidate.isolation_findings == 0
                    && candidate.constraint_warnings == 0
                    && candidate.rejection.is_some(),
                "persisted rack candidate omits placements on non-port rejection"
            );
            candidate
                .constraint_failure
                .as_ref()
                .context("rejected rack candidate lacks typed evidence")?
                .validate()?;
        }
    }
    Ok(())
}

fn has_forged_rack_claim(candidate: &crate::verilog_resolution::CandidateOutcome) -> bool {
    let has_diag = candidate
        .constraint_failure
        .as_ref()
        .is_some_and(|failure| {
            failure
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.rack_placement.is_some())
        });
    let has_text = candidate.rejection.as_deref().is_some_and(|msg| {
        msg.starts_with("permitted rack placement on ")
            || msg.contains(" overlap: ")
            || msg.starts_with("physical reach ")
    });
    has_diag || has_text
}

pub(in crate::model_store) fn verify_non_selected_candidates(
    resolution: &crate::verilog_resolution::ResolutionEvidence,
    accepts_isolation: bool,
    accepts_warnings: bool,
) -> Result<()> {
    for candidate in &resolution.candidates {
        if candidate.parameters == resolution.selected {
            continue;
        }
        if candidate.feasible {
            ensure!(
                candidate.rejection.is_none()
                    && candidate.constraint_failure.is_none()
                    && candidate
                        .objective_ranks
                        .as_ref()
                        .is_some_and(|ranks| ranks.len() == resolution.objectives.len())
                    && (candidate.isolation_findings == 0 || accepts_isolation)
                    && (candidate.constraint_warnings == 0 || accepts_warnings),
                "persisted non-selected candidate has inconsistent feasible evidence"
            );
        } else {
            ensure!(
                candidate.rejection.is_some()
                    && candidate.objective_ranks.is_none()
                    && candidate.isolation_findings == 0
                    && candidate.constraint_warnings == 0,
                "persisted non-selected rejected candidate has inconsistent evidence"
            );
            if let Some(failure) = &candidate.constraint_failure {
                failure.validate()?;
            } else {
                ensure!(
                    candidate
                        .rejection
                        .as_deref()
                        .is_some_and(|r| r.starts_with("library precondition ")),
                    "rejected non-selected candidate lacks typed evidence"
                );
            }
        }
    }
    Ok(())
}

/// Number of complete stored-model expansions by the test oracle in this process.
/// Tests use this counter to verify that ordinary readers stay on normalized rows.
pub fn flat_expansions_started() -> usize {
    FLAT_EXPANSIONS.load(std::sync::atomic::Ordering::Relaxed)
}

static FLAT_EXPANSIONS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

thread_local! {
    static FLAT_EXPANSIONS_HERE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// [`flat_expansions_started`] for this thread alone: a test among many that flatten holds a path
/// to a before/after equality of this one (RT-ARCH-1030).
pub fn flat_expansions_on_this_thread() -> usize {
    FLAT_EXPANSIONS_HERE.with(std::cell::Cell::get)
}

/// The model file in a build directory, and its seal beside it.
pub const MODEL_FILE: &str = "model.sqlite";
/// The seal of [`MODEL_FILE`], relative to the build directory.
pub const SEAL_FILE: &str = "trust/model.sqlite.json";
/// The format of the seal beside the file (`trust/model.sqlite.json`).
pub const SEAL_FORMAT: &str = "computwin.model-integrity.v1";
/// The `rollup.kind` that counts every instance.
pub const INSTANCES: &str = "instances";

// ---------------------------------------------------------------------------------------------
// What is stored

/// The producer facts of a term model that are not rows: the specifications and bindings of the
/// parts, and the binding of each term (`components_of` binds once per module type).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TermBindings {
    pub specifications: BTreeMap<String, Value>,
    pub bindings: BTreeMap<String, Value>,
    pub terms: BTreeMap<TermKey, String>,
}

/// The producer fact that holds the optical budgets of the design (`OpticalBudgets`, one row per
/// path class): what `inspect` serves as `optical_budgets` and `validate` reads its optical
/// findings from. NAMING RULE: a producer fact of a term model is named as the flat metadata key
/// it equals (`to_anchored_metadata`), so `optical_budgets` here is the flat `optical_budgets`
/// and the disclosures of a model are `ProducerDisclosures::from_metadata` over its facts
/// ([`StoredModel::disclosures`]).
pub const OPTICAL_BUDGETS_FACT: &str = "optical_budgets";

/// The producer fact that holds the elaboration identity the checked certificate binds
/// (RT-ARCH-1042): `{profile, tool_version, constraints_profile}`.
pub const ELABORATION_FACT: &str = "elaboration";

/// The elaborator's original input order when portable paths cross the project root.
pub(crate) const ELABORATION_INPUT_ORDER_FACT: &str = "elaboration_input_order";

/// Source replay uses the recorded slot allocation and closed panel row packing.
pub(crate) const AUTHORED_CHAIN_COORDINATES_FACT: &str = "authored_chain_coordinates";

pub(crate) const LOCAL_CABLE_MODES_FACT: &str = "local_cable_modes";

pub(crate) const ROOTED_HARD_CABLE_MODES_LAYOUT: &str = "rooted_hard_cable_modes";
pub(crate) const SCOPED_PASSIVE_DEFAULTS_FACT: &str = "scoped_passive_defaults";

/// Source replay retains the producer's cable-name packing order.
pub(crate) const PACKED_CABLE_NAMES_FACT: &str = "packed_cable_names";

/// Retained bound specifications for non-winning stock alternatives when `stock_modes` does not apply.
pub(crate) const STOCK_ALTERNATIVE_BINDINGS_FACT: &str = "stock_alternative_bindings";

/// A derived root fact, outside the design identity, pins the chain row layout
/// for source replay of the artifact that actually wrote it.
pub(crate) const SIBLING_CHAIN_LAYOUT: &str = "sibling_chain_layout";

/// The storage choices source replay must reproduce for a previously sealed model.
#[derive(Clone, Copy, Default)]
pub(crate) struct TermStorageLayout {
    pub power_budget_membership: bool,
    pub power_budget_policy: bool,
    pub latency_bounds: bool,
    pub hop_bounds: bool,
    pub sparse_hop_members: bool,
    pub bandwidth_constraints: bool,
}

impl TermStorageLayout {
    pub const CURRENT: Self = Self {
        power_budget_membership: true,
        power_budget_policy: true,
        latency_bounds: true,
        hop_bounds: true,
        sparse_hop_members: true,
        bandwidth_constraints: true,
    };
}

/// The producer fact that holds the latency bounds of the design (`LatencyBounds`: one record per
/// domain assessed for latency, folded per term, with the findings a warn build records as their
/// messages), named as the flat metadata key it equals. Absent when the design bounds no latency
/// (RT-ARCH-1007).
pub const LATENCY_BOUNDS_FACT: &str = "latency_bounds";

/// The realized link requests of each placing term.
pub const LINK_REQUESTS_FACT: &str = "link_requests";

/// Source provenance of effective rack-unit obligations, grouped by placement class.
pub const RACK_UNIT_CONSTRAINTS_FACT: &str = "rack_unit_constraints";

/// Source provenance of authored translations and turns in saved placement frames.
pub const PLACEMENT_FRAME_CONSTRAINTS_FACT: &str = "placement_frame_constraints";

/// The hop-bound decisions recorded on the term that declares the domain.
pub const HOP_BOUNDS_FACT: &str = "hop_bounds";

/// The words of a model whose seal verified and that lacks the optical budgets fact.
fn no_optical_budgets() -> String {
    format!("the sealed model has no `{OPTICAL_BUDGETS_FACT}` fact")
}

impl StoredModel {
    pub(crate) fn uses_authored_chain_coordinates(&self) -> bool {
        self.producer.get(AUTHORED_CHAIN_COORDINATES_FACT) == Some(&Value::Bool(true))
    }

    pub(crate) fn uses_packed_cable_names(&self) -> bool {
        self.producer.get(PACKED_CABLE_NAMES_FACT) == Some(&Value::Bool(true))
    }

    /// The optical budgets the build decided, as the flat model's `optical_budgets` key.
    pub fn optical_budgets(&self) -> Result<fabric_model::optical::OpticalBudgets> {
        let value = self
            .producer
            .get(OPTICAL_BUDGETS_FACT)
            .with_context(no_optical_budgets)?;
        Ok(serde_json::from_value(value.clone())?)
    }

    /// The latency bounds the build decided; `None` when the design bounds no latency.
    pub fn latency_bounds(&self) -> Result<Option<fabric_model::latency::LatencyBounds>> {
        self.producer
            .get(LATENCY_BOUNDS_FACT)
            .map(|value| Ok(serde_json::from_value(value.clone())?))
            .transpose()
    }

    /// Whether the seal retains the root declaration scope used by its check readers.
    pub fn has_constraint_declarations(&self) -> bool {
        use crate::build::scoped::evaluation_capture::FACT;
        self.producer.contains_key("constraints")
            || self
                .producer
                .get(FACT)
                .is_some_and(|value| value["retained_root"].is_array())
    }

    /// The same root declarations on current and historical storage layouts.
    pub fn constraint_declarations(
        &self,
    ) -> Result<Option<fabric_verilog::constraints::ConstraintSet>> {
        use crate::build::scoped::evaluation_capture::Capture;
        if let Some(value) = self.producer.get("constraints") {
            return Ok(Some(serde::Deserialize::deserialize(value)?));
        }
        let Some(capture) = Capture::read(self)? else {
            return Ok(None);
        };
        capture.declarations()
    }

    /// The producer disclosures of this model: `ProducerDisclosures::from_metadata` over the
    /// stored facts (named as the flat keys they equal).
    pub fn disclosures(&self) -> Result<fabric_model::disclosures::ProducerDisclosures> {
        let constraints = self.producer.get("constraints");
        let captured;
        let constraints = if constraints.is_none() && self.has_constraint_declarations() {
            captured = self
                .constraint_declarations()?
                .map(serde_json::to_value)
                .transpose()?;
            captured.as_ref()
        } else {
            constraints
        };
        fabric_model::disclosures::ProducerDisclosures::from_fields(
            self.producer.get("isolation_encoding"),
            self.producer.get("isolation_constraints"),
            self.producer.get("power_budgets"),
            constraints,
        )
        .context("the stored producer facts of the model")
    }
}

/// One source file the model was built from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceArtifact {
    pub path: String,
    pub sha256: String,
    pub kind: String,
}

/// The absolute authoring order is recoverable from local paths sharing one prefix.
pub(crate) fn input_paths_need_order(sources: &[SourceArtifact]) -> bool {
    sources.iter().any(|source| {
        Path::new(&source.path)
            .components()
            .any(|component| !matches!(component, std::path::Component::Normal(_)))
    })
}

pub(crate) fn captured_input_order(sources: &[SourceArtifact]) -> Option<Value> {
    input_paths_need_order(sources).then(|| {
        sources
            .iter()
            .map(|source| Value::String(source.path.clone()))
            .collect()
    })
}

/// Resolve the captured permutation and check the portions of the original canonical path
/// order that remain provable after replacing the checkout prefix with `..`.
pub(crate) fn ordered_source_artifacts<'a>(
    sources: &'a [SourceArtifact],
    paths: &[String],
) -> Result<Vec<&'a SourceArtifact>> {
    use std::path::Component::{Normal, ParentDir};

    let mut by_path = sources
        .iter()
        .map(|source| (source.path.as_str(), source))
        .collect::<BTreeMap<_, _>>();
    let mut ordered = Vec::with_capacity(paths.len());
    let mut levels: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for (index, path) in paths.iter().enumerate() {
        let source = by_path.remove(path.as_str()).with_context(|| {
            format!("elaboration input order repeats or names an unknown input: {path}")
        })?;
        let mut relative = Path::new(&source.path).components().peekable();
        let mut ascents = 0;
        while relative.next_if_eq(&ParentDir).is_some() {
            ascents += 1;
        }
        let Some(Normal(first)) = relative.next() else {
            bail!("elaboration input order has an invalid project-relative path: {path}")
        };
        ensure!(
            relative.all(|part| matches!(part, Normal(_))),
            "elaboration input order has an invalid project-relative path: {path}"
        );
        levels
            .entry(ascents)
            .or_default()
            .push((index, first, source));
        ordered.push(source);
    }
    ensure!(
        by_path.is_empty(),
        "elaboration input order omits a captured input"
    );

    let mut inner: Option<(usize, usize)> = None;
    for peers in levels.into_values() {
        ensure!(
            peers
                .windows(2)
                .all(|pair| Path::new(&pair[0].2.path) < Path::new(&pair[1].2.path)),
            "elaboration input order reverses paths with a common prefix"
        );
        let first = peers[0].0;
        let last = peers[peers.len() - 1].0;
        inner = Some(if let Some((start, end)) = inner {
            // All inputs below the checkout's child branch must stay together at this ancestor.
            // This branch is a distinct directory from any of the external siblings.
            let insertion = peers.partition_point(|(index, _, _)| *index < start);
            ensure!(
                peers
                    .get(insertion)
                    .is_none_or(|(index, _, _)| *index > end),
                "elaboration input order splits the inputs inside a directory"
            );
            ensure!(
                insertion == 0
                    || insertion == peers.len()
                    || peers[insertion - 1].1 != peers[insertion].1,
                "elaboration input order splits an external sibling directory"
            );
            (start.min(first), end.max(last))
        } else {
            (first, last)
        });
    }
    Ok(ordered)
}

/// Everything `model.sqlite` holds.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredModel {
    /// True when loaded from a normalized physical snapshot (`computwin.physical-snapshot.v1`).
    pub from_physical_snapshot: bool,
    pub model: Model,
    pub bindings: TermBindings,
    /// The producer facts that are not the model. A fact is named as the flat metadata key it
    /// equals (`to_anchored_metadata`: `optical_budgets`, `isolation_constraints`,
    /// `power_budgets`, `constraints`, ...), so [`StoredModel::disclosures`] reads them with the
    /// flat reader, `ProducerDisclosures::from_metadata`.
    pub producer: BTreeMap<String, Value>,
    pub sources: Vec<SourceArtifact>,
    /// The rows of the design report the build decided (one JSON value per check), in report
    /// order.
    pub checks: Vec<Value>,
    /// Flat instances strictly below the root: what the rollup of the root term counts.
    pub instances: u128,
    pub tool_version: String,
    pub evidence_level: String,
    /// The graph facts per term (RT-ARCH-1008).
    pub graph: crate::term_graph::TermGraphs,
}

impl AsRef<Model> for StoredModel {
    fn as_ref(&self) -> &Model {
        &self.model
    }
}

impl StoredModel {
    /// A model with no bindings, producer facts or sources.
    pub fn new(model: Model) -> Result<Self> {
        let instances = rollup_of(&model)?
            .get(&(model.root, INSTANCES.to_owned()))
            .copied()
            .unwrap_or(0);
        Ok(Self {
            from_physical_snapshot: false,
            model,
            bindings: TermBindings::default(),
            producer: BTreeMap::new(),
            sources: Vec::new(),
            checks: Vec::new(),
            instances,
            tool_version: env!("CARGO_PKG_VERSION").to_owned(),
            evidence_level: "diagnostic_only".to_owned(),
            graph: Default::default(),
        })
    }

    /// Whether this model was loaded from a normalized physical snapshot (`computwin.physical-snapshot.v1`).
    pub const fn is_physical(&self) -> bool {
        self.from_physical_snapshot
    }

    /// Whether derived route families should be bundled into multi-axis affine spans.
    pub const fn bundles_derived_routes(&self) -> bool {
        self.from_physical_snapshot
    }

    /// Whether historical sibling-chain packing applies to precomputed graph tables.
    pub fn packs_sibling_chains(&self) -> bool {
        !self.from_physical_snapshot
            && self
                .graph
                .term_fact(i64::from(self.model.root.0), SIBLING_CHAIN_LAYOUT)
                == Some("true")
    }

    /// The component specification shared by every placement of this bound module.
    pub fn term_specification(&self, term: TermKey) -> Option<&Value> {
        let base = self.model.terms.get(&term)?.variant_of.unwrap_or(term);
        let id = self.bindings.terms.get(&base)?;
        let binding = self.bindings.bindings.get(id)?;
        self.bindings
            .specifications
            .get(binding["specification_id"].as_str()?)
    }

    pub fn placements(&self, term: TermKey) -> Result<u128> {
        self.model
            .placement_counts
            .get(&term)
            .copied()
            .with_context(|| format!("the model has no placement count for term {}", term.0))
    }

    /// The flat `FabricDef` of the design, from this stored model alone: no block tree, no build
    /// context ([`crate::build::expand::expand_stored`]), with the source origins replayed.
    pub fn fabric(&self) -> Result<fabric_model::FabricDef> {
        FLAT_EXPANSIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        FLAT_EXPANSIONS_HERE.with(|here| here.set(here.get() + 1));
        crate::build::expand::expand_stored(self)
    }

    /// What the readers outside the producer read of the flat model, from this stored model
    /// alone: the flat `FabricDef` with every key the flat build has, and the three component
    /// tables of the flat persisted model (`components`, `component_bindings`,
    /// `component_specifications`).
    pub fn flat_view(&self) -> Result<FlatView> {
        fabric_model::stage_timing::mark("flat_fabric_view");
        let fabric = self.fabric()?;
        Ok(FlatView {
            fabric,
            components: self.component_paths(),
            component_bindings: self.bindings.bindings.clone(),
            component_specifications: self.bindings.specifications.clone(),
        })
    }

    /// The three component tables of the flat persisted model (`components`,
    /// `component_bindings`, `component_specifications`), without expanding
    /// the `FabricDef`: the bindings plus one walk of the cells.
    pub fn component_tables(&self) -> Result<ComponentTables> {
        Ok(ComponentTables {
            components: self.component_paths(),
            component_bindings: self.bindings.bindings.clone(),
            component_specifications: self.bindings.specifications.clone(),
        })
    }

    /// The binding id of every instance whose type has a binding: the term's id at each cell that
    /// places the term.
    pub(crate) fn component_paths(&self) -> BTreeMap<String, String> {
        let mut components = BTreeMap::new();
        if !self.bindings.terms.is_empty() {
            crate::build::origins::walk_cells(&self.model, |path, cell| {
                if let Some(id) = self.bindings.terms.get(&cell.child) {
                    components.insert(path.to_owned(), id.clone());
                }
            });
        }
        components
    }
}

/// The flat model of a design within the expansion bound, as readers outside the producer read
/// it ([`StoredModel::flat_view`]).
#[derive(Debug, Clone)]
pub struct FlatView {
    pub fabric: fabric_model::FabricDef,
    /// Instance path to the id of its complete binding, for every instance that has one.
    pub components: BTreeMap<String, String>,
    /// The complete bindings by id: the values of `component_bindings` of the flat model.
    pub component_bindings: BTreeMap<String, Value>,
    /// The specifications by key: the values of `component_specifications` of the flat model.
    pub component_specifications: BTreeMap<String, Value>,
}

/// The three component tables of a flat model ([`StoredModel::component_tables`]).
#[derive(Debug, Clone)]
pub struct ComponentTables {
    /// Instance path to the id of its complete binding, for every instance that has one.
    pub components: BTreeMap<String, String>,
    pub component_bindings: BTreeMap<String, Value>,
    pub component_specifications: BTreeMap<String, Value>,
}

/// What the seal file beside the model holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seal {
    pub model_format: fabric_model::format_id::SystemModelFormat,
    /// SHA-256 of the file bytes, hex.
    pub sha256: String,
    /// `sha256:<hex>`.
    pub model_id: String,
    pub evidence_level: String,
    pub graph: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SealFile {
    format: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model_format: Option<fabric_model::format_id::SystemModelFormat>,
    sha256: String,
    model_id: String,
    evidence_level: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    graph: Option<String>,
}

impl Seal {
    pub const fn is_physical(&self) -> bool {
        self.model_format.is_physical()
    }

    pub fn to_json(&self) -> Result<Vec<u8>> {
        Ok(canonical_json::to_vec(&SealFile {
            format: SEAL_FORMAT.to_owned(),
            model_format: Some(self.model_format),
            sha256: self.sha256.clone(),
            model_id: self.model_id.clone(),
            evidence_level: self.evidence_level.clone(),
            graph: self.graph.clone(),
        })?)
    }

    pub fn from_json(bytes: &[u8]) -> Result<Self> {
        use fabric_model::format_id::SystemModelFormat;
        let file: SealFile = serde_json::from_slice(bytes).context("read the model seal")?;
        admit_format("model integrity", &file.format, SEAL_FORMAT).map_err(anyhow::Error::msg)?;
        let Some(model_format) = file.model_format else {
            bail!("missing model_format in model seal");
        };
        ensure!(
            model_format == SystemModelFormat::Physical,
            "expected a physical model seal"
        );
        Ok(Self {
            model_format,
            sha256: file.sha256,
            model_id: file.model_id,
            evidence_level: file.evidence_level,
            graph: file.graph,
        })
    }
}

// ---------------------------------------------------------------------------------------------
// Fields, rows and digests

/// One column value for deterministic term digesting.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum F {
    Null,
    Int(i64),
    Text(String),
}

fn text(s: &str) -> F {
    F::Text(s.to_owned())
}

fn opt(s: &Option<String>) -> F {
    s.as_ref().map_or(F::Null, |s| F::Text(s.clone()))
}

fn put(h: &mut Sha256, f: &F) {
    match f {
        F::Null => h.update(u64::MAX.to_le_bytes()),
        F::Int(n) => {
            let s = n.to_string();
            h.update((s.len() as u64).to_le_bytes());
            h.update(s.as_bytes());
        }
        F::Text(s) => {
            h.update((s.len() as u64).to_le_bytes());
            h.update(s.as_bytes());
        }
    }
}

fn put_int(h: &mut Sha256, n: usize) {
    put(h, &F::Int(n as i64));
}

fn hex(h: Sha256) -> String {
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn int(n: u128, what: &str) -> Result<i64> {
    i64::try_from(n).map_err(|_| anyhow::anyhow!("{what} is {n}, 2^63 or more"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CellRec {
    idx: i64,
    name: String,
    child: i64,
    specification: Option<String>,
    original_module: String,
    source: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TermRec {
    id: i64,
    label: String,
    variant_of: Option<i64>,
    reason: Option<String>,
    placements: i64,
    max_segments: i64,
    cells: Vec<CellRec>,
    /// (tbl, key, value) in primary key order.
    rows: Vec<(String, String, String)>,
}

fn digest_term(r: &TermRec) -> String {
    let mut h = Sha256::new();
    put(&mut h, &text("computwin.model.v1/term"));
    put(&mut h, &F::Int(r.id));
    put(&mut h, &text(&r.label));
    put(&mut h, &r.variant_of.map_or(F::Null, F::Int));
    put(&mut h, &opt(&r.reason));
    put(&mut h, &F::Int(r.placements));
    put(&mut h, &F::Int(r.max_segments));
    put_int(&mut h, r.cells.len());
    for c in &r.cells {
        put(&mut h, &F::Int(c.idx));
        put(&mut h, &text(&c.name));
        put(&mut h, &F::Int(c.child));
        put(&mut h, &opt(&c.specification));
        put(&mut h, &text(&c.original_module));
        put(&mut h, &text(&c.source));
    }
    put_int(&mut h, r.rows.len());
    for (tbl, key, value) in &r.rows {
        put(&mut h, &text(tbl));
        put(&mut h, &text(key));
        put(&mut h, &text(value));
    }
    hex(h)
}

pub(crate) fn json_text(value: &Value) -> Result<String> {
    Ok(String::from_utf8(canonical_json::to_vec(value)?)?)
}

fn empty_model(root: TermKey, components_indexed: bool) -> Model {
    Model {
        terms: BTreeMap::new(),
        placements: Vec::new(),
        placement_counts: BTreeMap::new(),
        variant_contexts: BTreeMap::new(),
        contexts: VariantTable::default(),
        context_overrides: Vec::new(),
        rows: BTreeMap::new(),
        cells: BTreeMap::new(),
        placement_overrides: Vec::new(),
        root,
        root_facts: BTreeMap::new(),
        present: BTreeSet::new(),
        orders: BTreeMap::new(),
        components_indexed,
        ranks: BTreeMap::new(),
    }
}

fn table_of(name: &str) -> Result<Table> {
    Table::ALL
        .iter()
        .copied()
        .find(|t| t.name() == name)
        .with_context(|| format!("unknown table {name}"))
}

fn order_name(order: Order) -> &'static str {
    match order {
        Order::Sorted => "sorted",
        Order::Traversal => "traversal",
        Order::Stored => "stored",
        Order::Construction => "construction",
    }
}

fn order_of(name: &str) -> Result<Order> {
    Ok(match name {
        "sorted" => Order::Sorted,
        "traversal" => Order::Traversal,
        "stored" => Order::Stored,
        "construction" => Order::Construction,
        other => bail!("unknown order {other}"),
    })
}

fn kind_of_label(label: &str) -> Result<ChangeKind> {
    [
        ChangeKind::Position,
        ChangeKind::RackU,
        ChangeKind::FlatCounter,
        ChangeKind::CableId,
        ChangeKind::Scope,
        ChangeKind::LocalName,
        ChangeKind::Other,
    ]
    .into_iter()
    .find(|k| k.label() == label)
    .with_context(|| format!("unknown change kind {label}"))
}

// ---------------------------------------------------------------------------------------------
// The rollup: counts below one placement of a term

/// The structure the rollup is computed over: the base term of each term, the child terms of each
/// base term in cell order, and the part kind of each base term.
struct Shape {
    base: BTreeMap<i64, i64>,
    children: BTreeMap<i64, Vec<i64>>,
    kinds: BTreeMap<i64, String>,
}

type Counts = BTreeMap<String, u128>;

impl Shape {
    fn below(&self, term: i64, memo: &mut BTreeMap<i64, Counts>, depth: usize) -> Result<Counts> {
        let base = self.base.get(&term).copied().unwrap_or(term);
        if let Some(done) = memo.get(&base) {
            return Ok(done.clone());
        }
        ensure!(depth < 10_000, "the cells of term {term} are cyclic");
        let mut counts = Counts::new();
        counts.insert(INSTANCES.to_owned(), 0);
        for child in self.children.get(&base).map(Vec::as_slice).unwrap_or(&[]) {
            let inner = self.below(*child, memo, depth + 1)?;
            *counts.entry(INSTANCES.to_owned()).or_default() += 1;
            for (kind, n) in inner {
                *counts.entry(kind).or_default() += n;
            }
            let cbase = self.base.get(child).copied().unwrap_or(*child);
            if let Some(kind) = self.kinds.get(&cbase) {
                *counts.entry(kind.clone()).or_default() += 1;
            }
        }
        memo.insert(base, counts.clone());
        Ok(counts)
    }

    /// (term, kind) to count, for every term, `instances` always and a kind when above zero.
    fn rollup(&self, terms: &[i64]) -> Result<BTreeMap<(i64, String), u128>> {
        let mut memo = BTreeMap::new();
        let mut out = BTreeMap::new();
        for term in terms {
            for (kind, n) in self.below(*term, &mut memo, 0)? {
                if kind == INSTANCES || n > 0 {
                    out.insert((*term, kind), n);
                }
            }
        }
        Ok(out)
    }
}

fn nets_kind(value: &Value) -> Option<String> {
    value.get("kind").and_then(Value::as_str).map(str::to_owned)
}

fn shape_of(model: &Model) -> Shape {
    let mut base = BTreeMap::new();
    for (key, term) in &model.terms {
        if let Some(of) = term.variant_of {
            base.insert(i64::from(key.0), i64::from(of.0));
        }
    }
    let children = model
        .cells
        .iter()
        .map(|(term, cells)| {
            (
                i64::from(term.0),
                cells.iter().map(|c| i64::from(c.child.0)).collect(),
            )
        })
        .collect();
    let mut kinds = BTreeMap::new();
    for (key, value) in &model.rows {
        if key.table == Table::Nets && key.key.is_empty() {
            if let Some(kind) = nets_kind(value) {
                kinds.insert(i64::from(key.term.0), kind);
            }
        }
    }
    Shape {
        base,
        children,
        kinds,
    }
}

/// The rollup of a model: the instances and the parts of each kind strictly below one placement
/// of each term.
pub fn rollup_of(model: &Model) -> Result<BTreeMap<(TermKey, String), u128>> {
    let terms: Vec<i64> = model.terms.keys().map(|k| i64::from(k.0)).collect();
    Ok(shape_of(model)
        .rollup(&terms)?
        .into_iter()
        .map(|((term, kind), n)| ((TermKey(term as u32), kind), n))
        .collect())
}

fn term_rec(model: &Model, key: TermKey) -> Result<TermRec> {
    let term = &model.terms[&key];
    let placements = model
        .placement_counts
        .get(&key)
        .with_context(|| format!("term {} has no placement count", term.label))?;
    let cells: Vec<CellRec> = model
        .cells
        .get(&key)
        .map(Vec::as_slice)
        .unwrap_or(&[])
        .iter()
        .enumerate()
        .map(|(idx, c)| CellRec {
            idx: idx as i64,
            name: c.name.clone(),
            child: i64::from(c.child.0),
            specification: c.specification.clone(),
            original_module: c.original_module.clone(),
            source: c.source.clone(),
        })
        .collect();
    let first = RowKey {
        term: key,
        table: Table::ALL[0],
        key: String::new(),
    };
    let mut rows = Vec::new();
    for (row, value) in model.rows.range(first..) {
        if row.term != key {
            break;
        }
        rows.push((
            row.table.name().to_owned(),
            row.key.clone(),
            json_text(value)?,
        ));
    }
    rows.sort();
    Ok(TermRec {
        id: i64::from(key.0),
        label: term.label.clone(),
        variant_of: term.variant_of.map(|k| i64::from(k.0)),
        reason: term.reason.clone(),
        placements: int(*placements, "a placement count")?,
        max_segments: model
            .cells_of(key)
            .iter()
            .map(|c| c.name.split('/').count() as i64)
            .max()
            .unwrap_or(0),
        cells,
        rows,
    })
}

/// The digest of one term of a model: its row, its cells and its rows.
pub fn term_digest(model: &Model, term: TermKey) -> Result<String> {
    ensure!(
        model.terms.contains_key(&term),
        "the model has no term {}",
        term.0
    );
    Ok(digest_term(&term_rec(model, term)?))
}

fn file_sha256(path: &Path) -> Result<String> {
    hash_and_copy(File::open(path)?, std::io::sink())
}

fn hash_and_copy(mut file: File, mut destination: impl Write) -> Result<String> {
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        destination.write_all(&buf[..n])?;
    }
    Ok(hex(h))
}

// ---------------------------------------------------------------------------------------------
// Opening

fn uri_of(path: &Path) -> Result<String> {
    let absolute = std::fs::canonicalize(path)
        .with_context(|| format!("open the model {}", path.display()))?;
    let raw = absolute.to_string_lossy().into_owned();
    let mut out = String::from("file:");
    for b in raw.bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out.push_str("?immutable=1");
    Ok(out)
}

/// Exact rows and any additional report proof from one admitted SQLite snapshot.
pub struct SavedReportModel {
    stored: Arc<StoredModel>,
    proofs: ReportProofs,
}

#[derive(Clone, Copy, Default)]
struct ReportProofs {
    fixed_routes: bool,
    rack_port_faces: bool,
}

impl SavedReportModel {
    /// Bind any independently verified installation evidence to the exact model
    /// whose engineering report the caller will re-evaluate.
    pub fn from_physical(stored: Arc<StoredModel>) -> Result<Self> {
        let proofs = match ranked_fixed_routes::installation::verify_rack_ports(&stored)? {
            Some(proofs) => proofs,
            None => ReportProofs {
                fixed_routes: ranked_fixed_routes::installation::verify_named_installation(
                    &stored,
                )?,
                rack_port_faces: false,
            },
        };
        if !proofs.rack_port_faces {
            physical::verify_saved_constraints(&stored)?;
        }
        if let Some(capture) = crate::build::scoped::evaluation_capture::Capture::read(&stored)? {
            physical::verify_rack_search(&stored, &capture)?;
        }
        physical::verify_saved_resolution(&stored)?;
        Ok(Self { stored, proofs })
    }

    pub fn stored(&self) -> &Arc<StoredModel> {
        &self.stored
    }

    pub fn proves_fixed_route_fact(&self, name: &str) -> bool {
        use crate::build::fixed_routes_terms::{assignment_classes, STORED_FACT};
        self.proofs.fixed_routes && matches!(name, STORED_FACT | assignment_classes::FACT)
    }

    /// Every physical port face and rack face frame in this report was checked against its bound specification.
    pub fn proves_rack_port_faces(&self) -> bool {
        self.proofs.rack_port_faces
    }
}

pub struct ViewSnapshot {
    file: std::sync::Mutex<File>,
    permissions: std::fs::Permissions,
}

impl ViewSnapshot {
    pub fn copy_to(&self, destination: &Path) -> Result<()> {
        let mut output = File::create(destination)?;
        output.set_permissions(self.permissions.clone())?;
        self.write_to(&mut output)
    }

    fn write_to(&self, mut output: impl Write) -> Result<()> {
        use std::io::{Seek, SeekFrom};
        let mut offset = 0;
        let mut buffer = vec![0; 64 * 1024];
        loop {
            // Cloned handles share a file position. Seek and read one chunk
            // together, then release the snapshot while the destination writes.
            let n = {
                let mut file = self
                    .file
                    .lock()
                    .map_err(|_| anyhow::anyhow!("snapshot reader lock poisoned"))?;
                file.seek(SeekFrom::Start(offset))?;
                file.read(&mut buffer)?
            };
            if n == 0 {
                return Ok(());
            }
            output.write_all(&buffer[..n])?;
            offset += n as u64;
        }
    }
}

/// Read a whole native query model from the exact archive named by its seal.
pub fn read_sealed(path: &Path, seal: &Seal) -> Result<StoredModel> {
    let db = physical::open_sealed(path, seal)?;
    physical::load_for_graph(&db)
}

/// Read normalized placement and wiring facts without constructing a graph projection.
pub fn read_normalized(path: &Path, seal: &Seal) -> Result<Model> {
    let db = physical::open_sealed(path, seal)?;
    physical::read_normalized(&db)
}

fn copy_model_snapshot(
    path: &Path,
    private: &mut tempfile::NamedTempFile,
) -> Result<(String, std::fs::Permissions)> {
    let source = File::open(path)?;
    let permissions = source.metadata()?.permissions();
    let digest = hash_and_copy(source, private.as_file_mut())?;
    Ok((digest, permissions))
}

#[cfg(all(test, feature = "verilog"))]
mod port_pool_proof_tests;

#[cfg(all(test, feature = "verilog"))]
mod folded_rack_proof_tests;
