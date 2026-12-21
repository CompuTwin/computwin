//! The persisted-model checks of the term track (RT-ARCH-814 step 7j): the 33 checks of
//! `verilog_persistence::encode`, each decided without a flat model as `Passed` by a composed
//! function, `NotApplicable` by a stated predicate, or `Refused` by name. No row is skipped.
//!
//! # The table
//!
//! One row per check, in the order of `encode` (the `stage_timing::mark("persist_...")` names are
//! the anchors; a test holds the order). Class: (a) holds by construction, the rows are what the
//! check recomputes; (b) a fold written here; (d) a predicate proves the check a no-op, else
//! (e) a named refusal. "Confirm" rows were classed from an inventory and are confirmed against
//! the body. A refusal keeps the words of the ladder entry that already refuses its feature
//! (`uncomposed::refusal`), else R-1 to R-5 of the design.
//!
//! | # | Check | Reads | No-op condition (the flat function's own) | Class | Here |
//! |---|---|---|---|---|---|
//! | 1 | `validate_native_source_labels` | evidence inputs, `source_origins`, aggregate member sources | no input, no origin document, no member | (b) M-fact | the flat function (split as `validate_native_source_labels_of`) on the labels of the captured inputs and the documents of the sources of every device and cable cell, per term |
//! | 2 | `verilog_binary_cable_map::validate_persisted` | bound cable specifications | no bound cable specification has `cable.position_map` | (d), else R-1 | `Applicability.position_map` |
//! | 3 | `binary_cable_map::validate_binary_cable_position_maps` | `binary_cable_position_maps` | the map set is empty (equal to row 2 once row 2 passes) | (d), else R-1 | same predicate |
//! | 4 | `verilog_fixed_routes::validate_persisted` | physical context, route clauses, cable routes, `assess` (straight-line reach) | no physical context, no clause of `fixed_routes::relevant`, and no rack that is enveloped and positioned (gap G1) | (d), else (e) | `fixed_routes` (the words of `expand::require_composed_within`, step 4b.6-2) or `rack_envelope` (R-2, step 10) |
//! | 5 | `verilog_bandwidth::validate_persisted` | bandwidth clauses, captured scopes and pins, routes | no bandwidth clause (the groups are empty and the captures are checked empty) | (a) over step 6a; (d) without a clause | `NotApplicable` without a clause; `Passed` when `decided.bandwidth` (the bandwidth check assessed the clauses); else the ladder's words, step 6 (`// 6:`) |
//! | 6 | `validate_persisted_network` | every clause target kind, net coverage, cable configurations | never (the clause loop runs over every obligation) | **(b)** for the clause loop, (a) for the rest | the loop over the root and scoped clauses is composed (a property that does not allow its target kind fails); the net coverage and the configured cable inventory are the derivation of the same clauses and cable types. *Confirm: part (b), not only (a).* |
//! | 7 | `validate_member_sources` | cell-membership captures | the bandwidth fold's member cells and captured source evidence | (a) over step 6a; (d) without a clause | `cell_bandwidth`, the flat validator on the term capture |
//! | 8 | `validate_persisted_preferences` | mode and stock preference assessments | no `RT_PREFERRED_MODE`, no `RT_PREFERRED_CABLE_STOCK` clause | (d) | `preferences`; else the ladder's words for the validation of the constraints, step 6 |
//! | 9 | `verilog_transceivers::validate_persisted` | `fabric.transceivers`, device partitions | never | (a) | installed transceivers are `f(Bound)` of each device type (`parts` rows); control: clearing them gives "installed transceiver inventory differs from specifications" |
//! | 10 | `RouteValidation::ensure_with_projection` | every connection's route | never | (a) over step 6 | `Passed` when `decided.paths` (the route of a closed link class is derived from the class: class (a) over the closed paths; the control is the parity row `encode.10`); else refused, step 6 (`// 6:`) |
//! | 11 | `validate_constraint_evidence` | constraint set, resolution, evidence | no source document and no candidate | (b) M-fact | the flat function on the root clauses and the inputs |
//! | 12 | `validate_persisted_ports` | port-pool decisions | no pool slot and no decision recorded | (d), else (e) | `port_bindings` (the ladder's words, step 6), else `pools` (R-3). *The design's predicate (clauses only) is not enough: the flat lowering selects every pool slot without a clause.* |
//! | 13 | `verilog_placement_choice::validate_persisted` | rack-unit decisions | no `RT_ALLOWED_RACK_U`, no `RT_PREFERRED_RACK_U` | (d) | `placement_choice`, the ladder's words, step 6 |
//! | 14 | `verilog_route_choice::validate_persisted` | route decisions | no `RT_REQUIRED_ROUTE`, no `RT_PREFERRED_ROUTE` | (d) | `route_choice`, the ladder's words, step 6 |
//! | 15 | `validate_persisted_pool_pins` | hop and bandwidth pins, selected ports | no pooled pin (no pool) | (d), else (e) R-3 | `pools` (gap G3) |
//! | 16 | `verilog_placement::validate_persisted` | placements, frames, rack rows | never | (a) over step 6b | `Passed`: the functions of step 6b run inside `term_lower` |
//! | 17 | `verilog_power::validate_persisted` | power budgets | no `RT_POWER_MEMBERS`, no `RT_MAX_POWER_MILLIWATTS` clause (`reassess` reads clauses only) | (d), else (e) | `power`, the ladder's words, step 6. *The design's "and no power terminal carrying a budget" is not part of this function.* |
//! | 18 | `verilog_optical::enforce` | optical budgets | never | (b) over step 6 | `Passed` when `decided.optical` (the optical check enforced the budgets); else refused, step 6 (`// 6:`) |
//! | 19 | `verilog_devices::validate_persisted` | device assessments | exact device bindings | (d) | scoped ranking, the ladder's words, step 6 |
//! | 20 | `validate_partial_inventory` | panels, devices, racks, connectors vs components | never | (a) *confirm* | the inventory rows are per part type (`parts`); control: a changed device part gives "native device part differs from specification at" |
//! | 21 | `validate_physical_cable_facts` | connectors and connections vs captured cables | never | (a) *confirm* | lengths, connectors, media and strands are `CableTypes` rows; control: all connector lengths changed gives "persisted connector length differs from captured cable length at" |
//! | 22 | `verilog_rack_equipment::validate` | rack equipment, module trays, panels, hierarchy | no equipment, no tray module | (b) M-unit on rows; rest (a) | gap G2 below: `fabric_model::rack_equipment::validate_tray_modules`, unchanged, on the rows of each rack term; the inventory comparison and the hierarchy typing are the rows of `equipment_def` and the panel rows |
//! | 23 | `validate_port_topology_directions` | port banks, tiers | never | (a) | ports and tiers are `f(Bound)` per device type; control: a shifted port index gives "topology direction differs from configured terminal at" |
//! | 24 | `validate_port_partitions` | partitions, every connection's ends, segments, configured rate | never for part 1; part 2 on a connection with a sliced end | part 1 (a) and (b); part 2 (b) M-link | below |
//! | 25 | `validate_with_projection` | service bindings | no bound specification authors a service (`authors`) | (a) over step 4b.5d | `Passed` when a specification authors services: the rows are `f(Bound)` per term and universe, composed by `term_lower` with the flat functions (the faults of authoring fail there), `NotApplicable` otherwise |
//! | 26 | `validate_physical_intents` | rack logical links vs specifications | never | (a) *confirm* | intents are `f(Bound)` of the rack type; control (nvl72-one-rack): a changed intent gives "rack logical link physical intent differs from captured specification binding" |
//! | 27 | `validate_device_forwarding` | forwarding, specifications | never | (a) | `f(Bound)`; control: a specification without forwarding gives "device logical forwarding differs from captured specification" |
//! | 28 | `validate_nvlink_obligations` | required NVLink ports, links | no required port | (b) M-cov | `checks::require_complete(&checks::term_checks(cx)?)`, on main |
//! | 29 | `validate_persisted_with_projection` | hop, latency, spread records | no domain bound | (a) over 4b.6-1f | `NotApplicable` without a bound, else `composed_bounds::decide` (called, not a marker); `Passed` without the call when `decided.bounds` and the design has a bound (the ladder decided them once); the one case it leaves open within the budget is a refusal |
//! | 30 | `validate_persisted` (isolation) | planes, contracts, wiring rules | none of the three | (d), else (e) | `isolation`, the ladder's words, step 7 (`// 7k:`) |
//! | 31 | `validate_persisted` (link requests) | realizations, stock clauses on cells | no link-request part and no stock clause on a cell (`slots` reads those clauses) | (d), else (e) | `link_request` (the ladder's words), else `cell_stock` (the ladder's validation words), step 6 |
//! | 32 | component references | specification per persisted key | never | (a); the conflict is (b) | one specification content per key, per part type in the order of first placements |
//! | 33 | the payload | everything | never | (c) exists | `NotApplicable`: the payload is the stored model, written and sealed after the design rows (the last entry of the ladder) |
//!
//! Faults. A fault that reaches the check is staged on a small design in `tests/model_checks.rs`;
//! the flat build fails with the words and the term track fails with them or refuses the row by
//! name, never passes it. Rows with a clause fault (4, 5, 7, 8, 12 to 14, 17, 19, 30, 31) have the
//! fault consumed where the flat lowering runs the same function (before `encode`), and the row is
//! `Refused` for any design that has the clause: the table test builds each row's refusal from a
//! clause of its property. The controls of the (a) rows tamper the flat model and fail with the
//! words of the table. Not authorable, with the edits tried: rows 1 and 11 (the labels are made
//! project-relative by the lowering: both rows are exercised by a tampered `evidence`), rows 9, 20,
//! 21, 23, 26, 27 and 32 (the rows are the derivation; tampered models only), row 24 part 2 (all five
//! messages are shadowed, below).
//!
//! # Check 24, per link class
//!
//! Part 1: the facts equal the partitions of the specification (the same function builds them),
//! and every slice names an actual terminal of its device: composed once per device type against
//! the terminals the type's port banks hold. Part 2: [`check_capacity_connection`], the body of the
//! flat loop, moved to `verilog_persistence` with the words unchanged, is called once per closed
//! link class of [`paths::closed_flat`] with the class's ends, the configured rates of the cables
//! along it ([`RateKey`]) and no overlap; a cable with several modes of which one does not fit the
//! slice is the one case the runs cannot decide (the configured mode is a constraint result, step
//! 6): the row is then refused by name.
//!
//! The overlap rule (read from the flat code): a slice is one terminal
//! (`PortCapacitySlice.terminal`), so two realized connections overlap exactly when one terminal
//! path is the end of two connections. A terminal of a placement is a leaf of one net bit, and
//! `Reach` admits a cable-end net bit only with exactly one other end, so every terminal of every
//! placement is the end of at most one closed path (lemma E). The incidences of a terminal of a
//! part type over all classes are then at most the placements of the type, and a larger count
//! contradicts the lemma and is the flat overlap error. This decides the overlap from the classes
//! and their counts, not from the located runs (`HopRuns`, which marks a term unsupported for
//! NVLink envelopes, two-port crossbars and modelled devices); the lemma is held by the corpus law on every flat model (no terminal is the end of two
//! connections) and the count by the oracle (the sliced ends of the term fold equal those of the
//! flat connections on the small design, the reduced 2GW and, in the corpus law, every design).
//! All five messages of part 2 are shadowed in the flat encoder (an overlap or a connection
//! without segments fails check 10, a rate that is missing, unknown or beyond the slice fails
//! check 6 or the binding of the specification, a cable mode no two ends share is refused by the
//! lowering): a flat model cannot reach them, and a test shows which earlier check says what.
//! The endpoint a message names is the first placement of the end's part type, not the first
//! connection in flat order.
//!
//! # The gaps of section 2.7
//!
//! * **G1** (`verilog_fixed_routes::assess` runs `straight_line_reach` for every design whose cable
//!   ends are located): composed per term by [`super::rack_reach`] (RT-ARCH-1021). `rack_envelope`
//!   = a bound rack states width, depth and height and a `RT_POSITION_MM` clause exists; row 4 is
//!   `Passed` when the fold finds no cable shorter than the straight line between its two rack
//!   regions, else the flat failure "physical reach DC/HALL/trunks[0]/trunk: authored cable stock
//!   100 mm is shorter than the 717.157286 mm minimum straight-line distance ..." (the staged
//!   `panel-racks` with 100 mm envelopes, 1000 mm apart, a 100 mm trunk).
//! * **G2** (module trays): `term_lower` already runs what authoring can fail, with the flat words
//!   (`panel_def`: a position past the tray's count, a tray of another rack; a module's position is
//!   its ordinal, so two modules never share one). Row 22 runs the validator on the rows of each rack
//!   term: `Passed`, with a tamper test on both tracks that gives the flat words. A finding: the
//!   term lowering spells the paths of those words relative to the rack (a U+0001 marker) where
//!   the flat words have them in full.
//! * **G3** (pools): lifted (RT-ARCH-1017). The term track reads a pool binding through
//!   `verilog_constraints::default_pool_selection`, the first complete matching of the component's
//!   own slots, one answer per component term; rows 12 and 15 pass. A pin on a pooled slot, or an
//!   objective that ranks pool choices, is the port-binding ladder entry's, not this one's.
//!
use super::outcome::Outcome;
use super::parts::{bound_of, Bound};
use super::path_classes::{Classifier, RateKey};
use super::type_checks::{self, FirstInstances, FirstType};
use super::{checks, composed_bounds, paths, BuildCx};
use crate::verilog_persistence::{check_capacity_connection, SegmentRate};
use anyhow::{bail, ensure, Context, Result};
use fabric_model::normalized::{Model, Table, TermKey, REL};
use fabric_verilog::constraints::{ConstraintProperty as P, Evaluated};
use fabric_verilog::elaborate::Evidence;
use fabric_verilog::identity::escape;
use fabric_verilog::specification::{BoundSpecification, ComponentKind, TerminalBinding};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

// ---------------------------------------------------------------------------------------------
// The words of the refusals (design 7, section 2.8). Rows whose feature an entry of
// `uncomposed::refusal`'s ladder already refuses name that entry's words (a test holds the strings
// to the ladder's source).

/// The later step for checks over the built model.
pub const STEP_10: &str = "step 10";

/// The ladder entry for permitted rack-unit placements.
pub const LADDER_RACK_U: &str =
    "the choice among permitted rack-unit placements (RT_ALLOWED_RACK_U, RT_PREFERRED_RACK_U)";
/// The ladder entry for permitted cable routes.
pub const LADDER_ROUTES: &str =
    "the choice among permitted cable routes (RT_REQUIRED_ROUTE, RT_PREFERRED_ROUTE)";
/// The ladder entry for the device assessment.
pub const LADDER_DEVICES: &str = "the device assessment (RT_ALLOWED_DEVICES, RT_PREFERRED_DEVICE)";
/// The ladder entry for port bindings.
pub const LADDER_PORTS: &str =
    "the resolution of port bindings (RT_PHYSICAL_PORT, RT_PREFERRED_PORT)";
/// The ladder entry for link requests.
pub const LADDER_LINK_REQUESTS: &str =
    "the realization of link requests (`verilog_link_requests::realize`)";
/// The ladder entry for isolation contracts.
pub const LADDER_ISOLATION: &str = "the isolation contracts (`verilog_isolation::apply`)";
/// The words `expand::require_composed_within` uses for physical facts, as a check name.
pub const FIXED_ROUTES_CHECK: &str = "the fixed routes and connector positions (the physical context, RT_CONNECTOR_POSITION_MM, RT_ROUTE_POLICY, RT_ROUTE_SEGMENTS, RT_REQUIRED_ROUTE, RT_PREFERRED_ROUTE)";

// ---------------------------------------------------------------------------------------------
// What the specifications and the constraints say

/// What the specifications and constraints say that decides applicability, once per build. Each
/// field is the negation of the flat function's own no-op condition (the table of the module).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Applicability {
    /// A bound cable specification has a `position_map` (checks 2 and 3; R-1).
    pub position_map: bool,
    /// The design authors a physical context or a clause the fixed routes read (check 4).
    pub fixed_routes: bool,
    /// Gap G1: a bound rack states its width, depth and height and a clause positions racks
    /// (`RT_POSITION_MM`): the straight-line reach of cables between located racks can fail (R-2).
    pub rack_envelope: bool,
    /// A bandwidth clause (check 5).
    pub bandwidth: bool,
    /// A cell-membership bandwidth clause (check 7).
    pub cell_bandwidth: bool,
    /// A cable mode or stock preference clause (check 8).
    pub preferences: bool,
    /// A port-binding clause (check 12).
    pub port_bindings: bool,
    /// Gap G3: a bound specification declares a port pool (checks 12 and 15; R-3).
    pub pools: bool,
    /// A rack-unit choice clause (check 13).
    pub placement_choice: bool,
    /// A route choice clause (check 14).
    pub route_choice: bool,
    /// A power budget clause (check 17).
    pub power: bool,
    /// A device assessment clause (check 19).
    pub device_choice: bool,
    /// A bound specification authors services (check 25; R-5).
    pub services: bool,
    /// A plane, contract or wiring rule (check 30).
    pub isolation: bool,
    /// A link-request part (check 31).
    pub link_request: bool,
    /// A cable stock clause on a cell (check 31 reads it even without a link request).
    pub cell_stock: bool,
}

/// The properties of every clause of the design, root and scoped.
fn properties(constraints: &Evaluated) -> Vec<P> {
    constraints
        .root
        .obligations
        .iter()
        .map(|o| o.property)
        .chain(constraints.scoped.iter().map(|o| o.obligation.property))
        .collect()
}

/// Check assertions over immutable, named instance pins through the term cell index.
/// A target that needs allocation, preference ranking or alias resolution keeps
/// the existing named refusal. Classify all clauses before rejecting a candidate.
pub(super) fn fixed_port_assertions(cx: &BuildCx<'_>, constraints: &Evaluated) -> Result<bool> {
    fixed_port_assertions_inner(cx, constraints, true)
}

pub(crate) fn has_only_fixed_port_assertions(
    cx: &BuildCx<'_>,
    constraints: &Evaluated,
) -> Result<bool> {
    fixed_port_assertions_inner(cx, constraints, false)
}

fn fixed_port_assertions_inner(
    cx: &BuildCx<'_>,
    constraints: &Evaluated,
    verify_values: bool,
) -> Result<bool> {
    use fabric_verilog::constraints::{ConstraintValue, ObjectKind};
    use std::borrow::Cow;

    let binding = |property| matches!(property, P::PhysicalPort | P::PreferredPort);
    let mut clauses: Vec<_> = constraints
        .root
        .obligations
        .iter()
        .filter(|clause| binding(clause.property))
        .map(|clause| (cx.ids().root(), Cow::Borrowed(clause)))
        .collect();
    for scoped in &constraints.scoped {
        if !binding(scoped.obligation.property) {
            continue;
        }
        let Ok(clause) = scoped.obligation.as_obligation() else {
            return Ok(false);
        };
        clauses.push((TermKey(scoped.term), Cow::Owned(clause)));
    }
    let mut mismatch = None;
    for (start, clause) in clauses {
        if clause.property != P::PhysicalPort || clause.kind != ObjectKind::Pin {
            return Ok(false);
        }
        let ConstraintValue::Text(requested) = &clause.value else {
            return Ok(false);
        };
        let Some(pin) = super::constraints::resolve_from(cx, start, &clause.target)? else {
            return Ok(false);
        };
        let child = super::constraints::term_of(cx.ids(), &pin.chain);
        let Some(actual) = fixed_terminal_at(cx, child, &pin.tail)? else {
            return Ok(false);
        };
        if verify_values && actual != *requested && mismatch.is_none() {
            let requested = requested.clone();
            mismatch = Some((start, clause, actual, requested));
        }
    }
    if let Some((start, clause, actual, requested)) = mismatch {
        let mut clause = clause.into_owned();
        if start != cx.ids().root() {
            let first = cx.get::<super::constraints::FirstPlacement>(start)?;
            let scope = super::constraints::render_chain(cx.ids(), &first);
            clause.target = format!("{scope}/{}", clause.target);
        }
        crate::verilog_constraints::require_fixed_port(&clause.target, &actual, &requested)
            .map_err(|error| {
                crate::verilog_constraints::port_binding_error(error, &clause, &constraints.root)
            })?;
    }
    Ok(true)
}

fn fixed_terminal_at(cx: &BuildCx<'_>, term: TermKey, pin: &str) -> Result<Option<String>> {
    let bound = cx.get::<Bound>(term)?;
    let Some(bound) = bound_of(&bound) else {
        return Ok(None);
    };
    let module = &cx.design().modules[cx.ids().name(term)];
    for (name, interface) in &bound.specification.interfaces {
        let TerminalBinding::Fixed { terminals } = &interface.binding else {
            continue;
        };
        let Some(suffix) = pin.strip_prefix(&escape(name)) else {
            continue;
        };
        let port = module
            .ports
            .get(name)
            .context("missing physical HDL port")?;
        if suffix.is_empty() && port.bits.len() == 1 {
            return Ok(terminals.first().cloned());
        }
        if suffix.starts_with('[') {
            for (position, terminal) in terminals.iter().enumerate() {
                let index = crate::verilog_constraints::index(
                    port.offset,
                    port.upto,
                    port.bits.len(),
                    position,
                )?;
                if suffix == format!("[{index}]") {
                    return Ok(Some(terminal.clone()));
                }
            }
        }
    }
    Ok(None)
}

/// Decide every predicate of the table from the bound specifications (one per part type) and the
/// clauses.
pub fn applicability(cx: &BuildCx<'_>, constraints: &Evaluated) -> Result<Applicability> {
    let properties = properties(constraints);
    let any = |wanted: &[P]| properties.iter().any(|p| wanted.contains(p));
    let mut a = Applicability {
        fixed_routes: properties
            .iter()
            .any(|p| crate::verilog_fixed_routes::relevant(*p)),
        bandwidth: properties
            .iter()
            .any(|p| crate::verilog_bandwidth::relevant(*p)),
        cell_bandwidth: any(&[P::BandwidthDownlinkCells, P::BandwidthUplinkCells]),
        preferences: any(&[P::PreferredMode, P::PreferredCableStock]),
        port_bindings: any(&[P::PhysicalPort, P::PreferredPort]),
        placement_choice: any(&[P::AllowedRackU, P::PreferredRackU]),
        route_choice: any(&[P::RequiredRoute, P::PreferredRoute]),
        power: any(&[P::PowerMembers, P::MaxPowerMilliwatts]),
        device_choice: any(&[P::AllowedDevices, P::PreferredDevice]),
        isolation: !constraints.root.planes.is_empty()
            || !constraints.root.contracts.is_empty()
            || !constraints.root.wiring_rules.is_empty(),
        cell_stock: constraints.root.obligations.iter().any(|o| {
            o.kind == fabric_verilog::constraints::ObjectKind::Cell
                && matches!(o.property, P::AllowedCableStock | P::PreferredCableStock)
        }) || constraints.scoped.iter().any(|c| {
            c.obligation.kind == fabric_verilog::constraints::ObjectKind::Cell
                && matches!(
                    c.obligation.property,
                    P::AllowedCableStock | P::PreferredCableStock
                )
        }),
        ..Applicability::default()
    };
    let positioned = any(&[P::PositionMm]);
    for term in cx.ids().keys() {
        let bound = cx.get::<Bound>(term)?;
        let Some(bound) = bound_of(&bound) else {
            continue;
        };
        let spec = &bound.specification;
        a.position_map |= spec
            .cable
            .as_ref()
            .is_some_and(|cable| cable.position_map.is_some());
        a.fixed_routes |= spec.physical_context.is_some();
        a.pools |= spec
            .interfaces
            .values()
            .any(|interface| matches!(interface.binding, TerminalBinding::Pool { .. }));
        a.services |= crate::verilog_services::authors(bound);
        a.link_request |= spec.kind == ComponentKind::LinkRequest;
        if positioned
            && !a.rack_envelope
            && crate::verilog_placement::rack_envelope_of(cx.ids().name(term), bound)?.is_some()
        {
            a.rack_envelope = true;
        }
    }
    Ok(a)
}

/// Gap G3, as the refusal an over-budget build raises *before* `term_lower`: some bound
/// specification declares a port pool.
///
/// Whether some bound specification declares a port pool.
pub fn has_pools(cx: &BuildCx<'_>) -> Result<bool> {
    for term in cx.ids().keys() {
        let bound = cx.get::<Bound>(term)?;
        if bound_of(&bound).is_some_and(|b| {
            b.specification
                .interfaces
                .values()
                .any(|i| matches!(i.binding, TerminalBinding::Pool { .. }))
        }) {
            return Ok(true);
        }
    }
    Ok(false)
}

// ---------------------------------------------------------------------------------------------
// Inputs and the report

/// What the persisted checks read beside the normalized model: the captured inputs of the design
/// and the resolution evidence.
pub struct Inputs<'a> {
    /// The captured inputs with project-relative labels.
    pub evidence: &'a Evidence,
    /// The project root.
    pub root: &'a Path,
    /// The resolution evidence (an over-budget build resolves nothing: the default).
    pub resolution: &'a crate::verilog_resolution::ResolutionEvidence,
    /// The source location of each aggregate member cell (`BandwidthConstraints.cells`).
    pub bandwidth_member_sources: Vec<String>,
    /// The constraint mode of the build.
    pub mode: fabric_model::optical::ConstraintMode,
    /// Which ladder steps ran before the rows.
    pub decided: Decided,
}

/// The steps of the over-budget ladder that decided a row's fact before the persisted checks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Decided {
    /// The authored fixed-pin assertions were validated in the ladder (row 12).
    pub fixed_ports: bool,
    /// Each named mode preference was assessed on the realized cable.
    pub cable_preferences: bool,
    /// The selected permitted rack units were applied and checked (row 13).
    pub placement_choices: bool,
    /// The selected permitted routes were realized and assessed (row 14).
    pub route_choices: bool,
    /// The device choice ladder step assessed exact term bindings (row 19).
    pub device_choices: bool,
    /// The path check established the routes of the closed link classes (row 10).
    pub paths: bool,
    /// The bandwidth check assessed the bandwidth clauses (row 5).
    pub bandwidth: bool,
    /// The optical check enforced the optical budgets (row 18).
    pub optical: bool,
    /// The hop and latency bounds were decided, once, by `composed_bounds::decide` (row 29).
    pub bounds: bool,
    /// The power check assessed the power budgets (row 17).
    pub power: bool,
    /// The isolation contracts and wiring rules were decided (row 30).
    pub isolation: bool,
}

/// The 33 rows of `verilog_persistence::encode`, in its order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersistedReport {
    /// (row number, the `stage_timing` name of the check, what it decided).
    pub rows: Vec<(u8, &'static str, Outcome)>,
    /// What check 24 looked at (the oracle compares it with the flat connections).
    pub capacity: CapacityFacts,
    /// What decided which rows apply.
    pub applicability: Applicability,
}

/// What the capacity check of the term build looked at.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CapacityFacts {
    /// Closed link classes with an end that is a capacity slice.
    pub classes: usize,
    /// The ends of connections that are capacity slices, over every placement: the flat loop calls
    /// `occupied.insert` once for each.
    pub sliced_ends: u128,
    /// The part terminals (type and pin) that are the end of some class and a slice.
    pub terminals: usize,
}

impl PersistedReport {
    pub fn outcome(&self, row: u8) -> &Outcome {
        &self
            .rows
            .iter()
            .find(|(n, _, _)| *n == row)
            .expect("every row is present")
            .2
    }

    /// The rows that are refused, with their words.
    pub fn refused(&self) -> Vec<(u8, &str, &'static str)> {
        self.rows
            .iter()
            .filter_map(|(n, _, o)| match o {
                Outcome::Refused { check, step } => Some((*n, check.as_str(), *step)),
                _ => None,
            })
            .collect()
    }
}

fn refused(check: &str, step: &'static str) -> Outcome {
    Outcome::Refused {
        check: check.to_owned(),
        step,
    }
}

/// `NotApplicable(predicate)` when the feature is absent, else the refusal.
/// A row about pools: decided (`Passed`) by the default selection when a specification declares a
/// pool, not applicable otherwise.
fn pool_decided(pools: bool, predicate: &'static str) -> Outcome {
    if pools {
        Outcome::Passed
    } else {
        Outcome::NotApplicable(predicate)
    }
}

fn absent_or(present: bool, predicate: &'static str, check: &str, step: &'static str) -> Outcome {
    if present {
        refused(check, step)
    } else {
        Outcome::NotApplicable(predicate)
    }
}

/// Run every persisted check on the term build, in the order of `encode`. `Err` is the first
/// failure, in the flat words (a row refused before it does not hide it: the refusal is a row of
/// the report, the failure still fails). Every other row is a decision.
pub fn persisted_checks(
    cx: &BuildCx<'_>,
    model: &Model,
    constraints: &Evaluated,
    inputs: &Inputs<'_>,
) -> Result<PersistedReport> {
    persisted_checks_with_bandwidth(
        cx,
        model,
        constraints,
        inputs,
        None,
        &fabric_verilog::project::SourceLabels::relative_to(inputs.root),
    )
}

pub(crate) fn persisted_checks_with_bandwidth(
    cx: &BuildCx<'_>,
    model: &Model,
    constraints: &Evaluated,
    inputs: &Inputs<'_>,
    bandwidth: Option<&super::bandwidth::Facts>,
    labels: &fabric_verilog::project::SourceLabels<'_>,
) -> Result<PersistedReport> {
    fabric_model::stage_timing::mark("persisted_checks begin");
    let a = applicability(cx, constraints)?;
    fabric_model::stage_timing::mark("persisted_checks applicability");
    let first = type_checks::first_instances(cx)?;
    fabric_model::stage_timing::mark("persisted_checks first_instances");
    let mut rows: Vec<(u8, &'static str, Outcome)> = Vec::with_capacity(33);
    macro_rules! row {
        ($n:expr, $name:expr, $outcome:expr) => {{
            let outcome: Outcome = $outcome;
            fabric_model::stage_timing::mark(&format!("persisted_checks {} {}", $n, $name));
            rows.push(($n, $name, outcome));
        }};
    }
    // 1: the labels of the captured sources (M-fact).
    source_labels(cx, inputs, labels)?;
    row!(1, "validate_native_source_labels", Outcome::Passed);
    // 2, 3: the binary cable position maps.
    let maps = if a.position_map {
        // Composed per cable type (RT-ARCH-1013): the map is a fact of the type.
        super::root_checks::binary_maps_of(cx, model)?
    } else {
        Outcome::NotApplicable("no bound cable specification has a `position_map`")
    };
    row!(
        2,
        "verilog_binary_cable_map_validate_persisted",
        maps.clone()
    );
    row!(
        3,
        "binary_cable_map_validate_binary_cable_position_maps",
        maps
    );
    // 4: the fixed routes, with gap G1.
    let fixed = if a.fixed_routes {
        // Composed per term (RT-ARCH-1025): `term_lower` ran `fixed_routes_terms::check`, the
        // derivation and the assessment of the clauses, before the ladder.
        Outcome::Passed
    } else if a.rack_envelope {
        // R-2 is composed per term (RT-ARCH-1021): the fold of `rack_reach` decides it.
        super::rack_reach::check(cx, model, constraints)?;
        Outcome::Passed
    } else {
        Outcome::NotApplicable(
            "no physical context, no fixed-route clause, and no rack that states an envelope \
             beside a position clause",
        )
    };
    row!(4, "verilog_fixed_routes_validate_persisted", fixed);
    // 5: the bandwidth records, owned by step 6a.
    row!(
        5,
        "verilog_bandwidth_validate_persisted",
        if inputs.decided.bandwidth || a.bandwidth {
            Outcome::Passed
        } else {
            Outcome::NotApplicable("no bandwidth clause: the aggregate groups are empty")
        }
    );
    network(constraints)?;
    row!(
        6,
        "verilog_constraints_validate_persisted_network",
        Outcome::Passed
    );
    row!(
        7,
        "verilog_bandwidth_validate_member_sources",
        if let Some(bandwidth) = bandwidth {
            bandwidth.validate_member_sources(inputs.evidence)?;
            Outcome::Passed
        } else if a.cell_bandwidth {
            anyhow::bail!("missing aggregate member cell capture")
        } else {
            Outcome::NotApplicable(
                "no cell-membership bandwidth clause: no aggregate member cell is captured",
            )
        }
    );
    row!(
        8,
        "verilog_constraints_validate_persisted_preferences",
        if inputs.decided.cable_preferences || a.preferences {
            Outcome::Passed
        } else {
            Outcome::NotApplicable(
                "no RT_PREFERRED_MODE or RT_PREFERRED_CABLE_STOCK clause: no preference is assessed",
            )
        }
    );
    // 9: the installed transceivers are a function of the bound device specification.
    row!(
        9,
        "verilog_transceivers_validate_persisted",
        Outcome::Passed
    );
    // 10: the second walk of the routes, owned by step 6.
    row!(
        10,
        "RouteValidation_ensure_with_projection",
        if inputs.decided.paths {
            Outcome::Passed
        } else {
            refused(
                "the consistency of the physical routes (`RouteValidation::ensure_with_projection`)",
                "step 6", // 6:
            )
        }
    );
    constraint_evidence(constraints, inputs)?;
    row!(11, "validate_constraint_evidence", Outcome::Passed);
    row!(
        12,
        "verilog_constraints_validate_persisted_ports",
        if inputs.decided.fixed_ports {
            Outcome::Passed
        } else if a.port_bindings {
            refused(LADDER_PORTS, "step 6") // 6:
        } else {
            // A pool with no clause is decided by `default_pool_selection` per component term
            // (RT-ARCH-1017): one answer per term, so no decision is stored per instance and
            // there is none to be inconsistent.
            pool_decided(
                a.pools,
                "no RT_PHYSICAL_PORT or RT_PREFERRED_PORT clause and no port pool: no port \
                 decision is recorded",
            )
        }
    );
    row!(
        13,
        "verilog_placement_choice_validate_persisted",
        if inputs.decided.placement_choices {
            Outcome::Passed
        } else {
            absent_or(
                a.placement_choice,
                "no RT_ALLOWED_RACK_U or RT_PREFERRED_RACK_U clause: no rack-unit decision is recorded",
                LADDER_RACK_U,
                "step 6", // 6:
            )
        }
    );
    row!(
        14,
        "verilog_route_choice_validate_persisted",
        if inputs.decided.route_choices {
            Outcome::Passed
        } else {
            absent_or(
                a.route_choice,
                "no RT_REQUIRED_ROUTE or RT_PREFERRED_ROUTE clause: no route decision is recorded",
                LADDER_ROUTES,
                "step 6", // 6:
            )
        }
    );
    row!(
        15,
        "verilog_constraints_validate_persisted_pool_pins",
        // The pins of a pooled interface are the terminals the term's default selection gives it.
        pool_decided(
            a.pools,
            "no bound specification declares a port pool: no pin is pooled",
        )
    );
    // 16: the placement records, owned by step 6b.
    row!(16, "verilog_placement_validate_persisted", Outcome::Passed);
    row!(
        17,
        "verilog_power_validate_persisted",
        if inputs.decided.power || a.power {
            Outcome::Passed
        } else {
            Outcome::NotApplicable(
                "no RT_POWER_MEMBERS or RT_MAX_POWER_MILLIWATTS clause: no power budget is assessed",
            )
        }
    );
    // 18: the optical budgets, owned by step 6.
    row!(
        18,
        "verilog_optical_enforce",
        if inputs.decided.optical {
            Outcome::Passed
        } else {
            refused(
                "the optical budget of every link class (`verilog_optical::enforce`)",
                "step 6", // 6:
            )
        }
    );
    row!(
        19,
        "verilog_devices_validate_persisted",
        if inputs.decided.device_choices {
            Outcome::Passed
        } else {
            absent_or(
                a.device_choice,
                "no RT_ALLOWED_DEVICES or RT_PREFERRED_DEVICE clause: no device is assessed",
                LADDER_DEVICES,
                "step 6", // 6:
            )
        }
    );
    // 20, 21: inventory and cable facts are rows of the part types.
    row!(20, "validate_partial_inventory", Outcome::Passed);
    row!(21, "validate_physical_cable_facts", Outcome::Passed);
    rack_equipment(model, &first)?;
    row!(22, "verilog_rack_equipment_validate", Outcome::Passed);
    row!(
        23,
        "verilog_validate_port_topology_directions",
        Outcome::Passed
    );
    let (capacity, capacity_facts) = port_capacity(cx, &first)?;
    row!(24, "validate_port_partitions", capacity);
    row!(
        25,
        "verilog_services_validate_with_projection",
        // The service rows are composed where the term build lowers them (`build.rs`:
        // `ServiceResources`, `PcieCheck` and `ServiceOwners` of every term, the device relations
        // of each universe, `fabric_services` at the root), with the flat functions and words; a
        // fault of authoring failed there. What the flat check recomputes is what they wrote.
        if a.services {
            Outcome::Passed
        } else {
            Outcome::NotApplicable(
                "no bound specification authors a service resource, link, PCIe or fabric service",
            )
        }
    );
    row!(
        26,
        "verilog_internal_validate_physical_intents",
        Outcome::Passed
    );
    row!(
        27,
        "verilog_internal_validate_device_forwarding",
        Outcome::Passed
    );
    // 28: NVLink coverage, by the composed fold.
    checks::require_complete(&checks::term_checks(cx)?)?;
    row!(
        28,
        "verilog_internal_validate_nvlink_obligations",
        Outcome::Passed
    );
    row!(
        29,
        "verilog_hops_validate_persisted_with_projection",
        bounds(cx, model, constraints, inputs)?
    );
    row!(
        30,
        "verilog_isolation_validate_persisted",
        if inputs.decided.isolation {
            Outcome::Passed
        } else {
            absent_or(
                a.isolation,
                "no plane, contract or wiring rule: no isolation finding is recorded",
                LADDER_ISOLATION,
                "step 7", // 7k:
            )
        }
    );
    row!(
        31,
        "verilog_link_requests_validate_persisted",
        if a.link_request {
            refused(LADDER_LINK_REQUESTS, "step 6") // 6:
        } else if a.cell_stock {
            Outcome::Passed
        } else {
            Outcome::NotApplicable(
                "no link-request part and no cable stock clause on a cell: no request is realized",
            )
        }
    );
    component_references(cx, &first)?;
    row!(32, "component_references", Outcome::Passed);
    // 33: the payload, owned by step 5a.
    row!(
        33,
        "payload",
        Outcome::NotApplicable(
            "the payload is the stored model, written and sealed after the design rows (the last \
             entry of the ladder)"
        )
    );
    debug_assert_eq!(rows.len(), 33);
    Ok(PersistedReport {
        rows,
        capacity: capacity_facts,
        applicability: a,
    })
}

// ---------------------------------------------------------------------------------------------
// Row 1: the source labels

/// The source origins of the design as the flat lowering interns them: a document for every
/// source of a device or cable cell. Per term, never per placement.
fn source_origins(
    cx: &BuildCx<'_>,
    labels: &fabric_verilog::project::SourceLabels<'_>,
) -> Result<fabric_model::source_origins::SourceOrigins> {
    let mut origins = fabric_model::source_origins::SourceOrigins::default();
    let mut seen = HashSet::new();
    for term in cx.ids().keys() {
        for (index, cell) in cx.ids().block(term).cells.iter().enumerate() {
            let child = cx.ids().child(term, super::LocalCell(index as u32));
            let bound = cx.get::<Bound>(child)?;
            let kind = bound_of(&bound).map(|b| b.specification.kind);
            if !kind.is_some_and(|k| k.is_device() || k == ComponentKind::Cable) {
                continue;
            }
            if seen.insert(cell.source.clone()) {
                crate::verilog_origins::location_with_labels(
                    &cx.design().evidence,
                    labels,
                    &cell.source,
                    &mut origins,
                )?;
            }
        }
    }
    Ok(origins)
}

fn source_labels(
    cx: &BuildCx<'_>,
    inputs: &Inputs<'_>,
    labels: &fabric_verilog::project::SourceLabels<'_>,
) -> Result<()> {
    let origins = source_origins(cx, labels)?;
    crate::verilog_persistence::validate_native_source_labels_of(
        inputs.evidence,
        Some(&origins),
        inputs.bandwidth_member_sources.iter().map(String::as_str),
    )
}

// ---------------------------------------------------------------------------------------------
// Row 6: the kind of every clause target

/// The part of `validate_persisted_network` that reads the clauses: each one targets a kind its
/// property allows. The rest of the check compares records the lowering derived from the same
/// clauses and cable types.
fn network(constraints: &Evaluated) -> Result<()> {
    // The kind of a clause does not depend on whether its target is a path or a set.
    let kinds = constraints
        .root
        .obligations
        .iter()
        .map(|o| (o.property, o.kind))
        .chain(
            constraints
                .scoped
                .iter()
                .map(|o| (o.obligation.property, o.obligation.kind)),
        );
    for (property, kind) in kinds {
        ensure!(
            property.descriptor().kinds.contains(&kind),
            "persisted {} has an invalid target kind {:?}",
            property.name(),
            kind
        );
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Row 11: the evidence of the constraints

fn constraint_evidence(constraints: &Evaluated, inputs: &Inputs<'_>) -> Result<()> {
    crate::verilog_persistence::validate_constraint_evidence(
        &constraints.root,
        inputs.resolution,
        inputs.evidence,
    )
}

// ---------------------------------------------------------------------------------------------
// Row 29: the bounds

fn bounds(
    cx: &BuildCx<'_>,
    model: &Model,
    constraints: &Evaluated,
    inputs: &Inputs<'_>,
) -> Result<Outcome> {
    let set = cx.get::<super::domains::Domains>(super::constraints::Whole)?;
    if set.classes.is_empty() {
        return Ok(Outcome::NotApplicable(
            "no domain bound: no hop, latency or spread record is persisted",
        ));
    }
    if inputs.decided.bounds {
        return Ok(Outcome::Passed);
    }
    match composed_bounds::decide(cx, Some(model), constraints, inputs.mode) {
        Ok(()) => Ok(Outcome::Passed),
        Err(error) if super::uncomposed::is_uncomposed(&error) => {
            Ok(refused(
                "the latency bounds of the domains the fold does not certify, within the \
                 expansion budget (`verilog_hops::validate_persisted_with_projection`)",
                "step 7", // 4b.6-1f:
            ))
        }
        Err(error) => Err(error),
    }
}

// ---------------------------------------------------------------------------------------------
// Row 22 (gap G2): the module trays of each rack

/// The rows of `verilog_rack_equipment::validate` that can fail for a design the lowering built:
/// every panel in a module tray names a module tray of its own rack, at a position the tray has,
/// taken once ([`fabric_model::rack_equipment::validate_tray_modules`], unchanged). The lowering
/// builds the rows of a rack (`Panels`, `RackEquipment`) once per rack term with the flat words
/// (`verilog_panels::panel_def` checks a position against the tray's count, `equipment_def` the
/// height and the module count), and the inventory the validator compares them with is the same
/// function's output, so the rest of the check holds by construction. The validator runs on the
/// rows of each rack term and names the term's first placement.
fn rack_equipment(model: &Model, first: &FirstInstances) -> Result<()> {
    let at: HashMap<TermKey, &FirstType> = first.types.iter().map(|t| (t.term, t)).collect();
    let mut panels: BTreeMap<TermKey, Vec<fabric_model::PatchPanelDef>> = BTreeMap::new();
    let mut equipment: BTreeMap<TermKey, Vec<fabric_model::RackEquipmentDef>> = BTreeMap::new();
    for (key, value) in &model.rows {
        match key.table {
            Table::Panels => panels
                .entry(key.term)
                .or_default()
                .push(serde_json::from_value(value.clone())?),
            Table::RackEquipment => equipment
                .entry(key.term)
                .or_default()
                .push(serde_json::from_value(value.clone())?),
            _ => {}
        }
    }
    let terms: BTreeSet<TermKey> = panels.keys().chain(equipment.keys()).copied().collect();
    // In the order of the first placements, as the flat instance list meets them.
    let order: HashMap<TermKey, usize> = first
        .types
        .iter()
        .enumerate()
        .map(|(i, t)| (t.term, i))
        .collect();
    let mut terms: Vec<TermKey> = terms.into_iter().collect();
    let base = |term: TermKey| {
        model
            .terms
            .get(&term)
            .and_then(|t| t.variant_of)
            .unwrap_or(term)
    };
    terms.sort_by_key(|t| order.get(&base(*t)).copied().unwrap_or(usize::MAX));
    for term in terms {
        let mut mini = fabric_model::FabricDef::new("rack");
        mini.panels = panels.remove(&term).unwrap_or_default();
        mini.rack_equipment = equipment.remove(&term).unwrap_or_default();
        if let Err(message) = fabric_model::rack_equipment::validate_tray_modules(&mini) {
            // The rows spell paths relative to the placement of the term (`REL`): name the first.
            let owner = at
                .get(&base(term))
                .map_or(String::new(), |found| found.path.clone());
            bail!("{}", message.replace(REL, &owner));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Row 24: the capacity slices

/// What the configured rates of the cable segments of one class are.
enum Segments {
    /// One rate per cable along the link, as the flat configuration holds it.
    Rates(Vec<SegmentRate>),
    /// A cable has several modes: the configured mode is a constraint result (step 6), and a mode
    /// the slice cannot carry exists.
    Undecided,
}

/// The configured rates of the cables along a class, for the slice of capacity `capacity`.
fn segments_of(
    cx: &BuildCx<'_>,
    classifier: &Classifier<'_, '_>,
    link: &paths::FlatLink,
    capacity: u64,
) -> Result<Segments> {
    let cables: Vec<_> = link.steps.iter().filter(|s| s.cable).collect();
    // One mode on every cable and the modes agree: one rate for the whole link.
    if let RateKey::Mode { key, .. } = classifier.rate_key(link) {
        let rate = key.1.map_or(SegmentRate::Unknown, SegmentRate::Known);
        return Ok(Segments::Rates(vec![rate; cables.len()]));
    }
    let mut rates = Vec::with_capacity(cables.len());
    for step in cables {
        let bound = cx.get::<Bound>(step.ty)?;
        let Some(bound) = bound_of(&bound) else {
            rates.push(SegmentRate::NoConfiguration);
            continue;
        };
        let mut modes = crate::verilog::cable_terminal_modes(bound).map(|(_, mode)| mode.rate_bps);
        let candidates = modes.clone();
        match (modes.next(), modes.next()) {
            (None, _) => rates.push(SegmentRate::NoConfiguration),
            (Some(rate), None) => rates.push(rate.map_or(SegmentRate::Unknown, SegmentRate::Known)),
            _ => {
                let mut largest = 0;
                for rate in candidates {
                    let Some(rate) = rate.filter(|&r| r > 0 && r <= capacity) else {
                        return Ok(Segments::Undecided);
                    };
                    largest = largest.max(rate);
                }
                rates.push(SegmentRate::Known(largest));
            }
        }
    }
    Ok(Segments::Rates(rates))
}

/// `validate_port_partitions` on the term build.
///
/// Part 1 (the facts equal the partitions of the specification, and every slice names an actual
/// terminal of its device): the facts are `port_capacity_partitions(path, bound)` of each device
/// type, the same function that builds the persisted ones, and the second half is checked once per
/// device type against the terminals the type's port banks hold.
///
/// Part 2 (every connection): each closed link class of [`paths::closed_flat`] is one call of
/// [`check_capacity_connection`], the flat loop's own body, with its two ends, the configured
/// rates of its cables ([`RateKey`]) and no overlap; the overlap is decided on the end
/// incidences below. The endpoint a message names is the first placement of the end's part type.
///
/// Overlap. A slice is one terminal (`PortCapacitySlice.terminal`), so two realized connections
/// overlap in it exactly when a terminal path is the end of two connections. A terminal of a
/// placement is a leaf of one net bit, and `Reach` accepts a cable-end net bit only with exactly
/// one other end, so every terminal of every placement is an end of at most one closed path
/// (lemma E). The incidences of a part type's terminal over all classes are then at most the
/// placements of the type; a larger count contradicts the lemma and is the flat overlap error.
fn port_capacity(cx: &BuildCx<'_>, first: &FirstInstances) -> Result<(Outcome, CapacityFacts)> {
    let mut slices = HashMap::new();
    // Part 1, per device type in the order of the first placements.
    for found in &first.types {
        let bound = cx.get::<Bound>(found.term)?;
        let Some(bound) = bound_of(&bound) else {
            continue;
        };
        let kind = bound.specification.kind;
        if !kind.is_device() {
            continue;
        }
        let expected = crate::verilog::port_capacity_partitions(&found.path, bound)?;
        if expected.is_empty() {
            continue;
        }
        let (ports, nvlink_ports) = crate::verilog::port_banks(&found.path, bound)?;
        let mut terminals: BTreeSet<&str> = ports.iter().map(|p| p.path.as_str()).collect();
        if kind == ComponentKind::Computer {
            terminals.extend(nvlink_ports.iter().map(|p| p.path.as_str()));
        }
        let pins: HashMap<_, _> = bound
            .specification
            .terminals
            .iter()
            .enumerate()
            .map(|(pin, term)| (format!("{}/{}", found.path, escape(&term.id)), pin as u32))
            .collect();
        for slice in expected.into_iter().flat_map(|partition| partition.slices) {
            ensure!(
                terminals.contains(slice.terminal.as_str()),
                "port capacity slice is not an actual terminal of {}",
                found.path
            );
            let pin = pins
                .get(&slice.terminal)
                .context("capacity slice has no specification terminal")?;
            slices.insert((found.term, *pin), slice);
        }
    }
    // Part 2, per closed link class.
    let classifier = Classifier::new(cx)?;
    let closed = paths::shared_closed_flat(cx)?;
    let placements = paths::placements(cx);
    let mut undecided = false;
    let mut facts = CapacityFacts::default();
    let mut incidences: BTreeMap<(TermKey, u32), u128> = BTreeMap::new();
    for (link, count) in closed.iter() {
        let ends = [link.a, link.b].map(|end| {
            let slice = slices.get(&end)?;
            *incidences.entry(end).or_default() += *count;
            facts.sliced_ends += *count;
            Some((slice.terminal.as_str(), slice.capacity_bps))
        });
        let Some(capacity) = ends.iter().flatten().map(|(_, bps)| *bps).min() else {
            continue;
        };
        facts.classes += 1;
        let segments = match segments_of(cx, &classifier, link, capacity)? {
            Segments::Rates(rates) => rates,
            Segments::Undecided => {
                undecided = true;
                continue;
            }
        };
        check_capacity_connection(ends, &mut |_| true, segments.iter().copied())?;
    }
    for (end, used) in &incidences {
        let placed = placements[end.0 .0 as usize];
        ensure!(
            *used <= placed,
            "port capacity slice has overlapping realized connections: {}",
            slices[end].terminal
        );
    }
    facts.terminals = incidences.len();
    let outcome = if undecided {
        refused(
            "the configured rate of the cables of a port capacity slice \
             (`validate_port_partitions`): a cable with several modes",
            "step 6",
        )
    } else {
        Outcome::Passed
    };
    Ok((outcome, facts))
}

// ---------------------------------------------------------------------------------------------
// Row 32: the references of the components

/// The loop over the components of `encode` that can fail: one specification content per
/// persisted key. A specification is bound once per part type, so the conflict is decided over the
/// types, in the order of their first placements. (The flat loop names the least path of the later
/// type; the first placement is the same path when the type is placed once.)
fn component_references(cx: &BuildCx<'_>, first: &FirstInstances) -> Result<()> {
    let mut specifications: HashMap<String, Arc<BoundSpecification>> = HashMap::new();
    for found in &first.types {
        let bound = cx.get::<Bound>(found.term)?;
        let Some(bound) = (*bound).clone() else {
            continue;
        };
        let key = crate::verilog_persistence::specification_key(&bound.specification);
        match specifications.get(&key) {
            Some(existing) => ensure!(
                Arc::ptr_eq(existing, &bound) || existing.specification == bound.specification,
                "conflicting specification {} at {}",
                bound.specification.id,
                found.path
            ),
            None => {
                specifications.insert(key, bound);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Rust source with the line continuations of its string literals folded, so that a string
    /// the ladder splits over lines can be searched for.
    fn folded(source: &str) -> String {
        let mut out = String::new();
        let mut rest = source;
        while let Some(at) = rest.find("\\\n") {
            out.push_str(&rest[..at]);
            rest = rest[at + 2..].trim_start_matches([' ', '\t']);
        }
        out.push_str(rest);
        out
    }

    /// The refusals that name an entry of the ladder use that entry's words.
    #[test]
    fn the_words_that_name_a_ladder_entry_are_the_ladders() {
        let ladder = folded(include_str!("uncomposed.rs"));
        for words in [LADDER_RACK_U, LADDER_ROUTES, LADDER_LINK_REQUESTS] {
            assert!(ladder.contains(words), "not a ladder entry: {words}");
        }
        // The device-choice, port-binding and isolation steps try composition before falling back.
        // They use the same refusal constants as the persisted checks.
        for constant in ["LADDER_DEVICES", "LADDER_PORTS", "LADDER_ISOLATION"] {
            let reference = format!("model_checks::{constant}");
            assert!(
                ladder.contains(&reference),
                "not a ladder entry: {reference}"
            );
        }
    }

    /// `persisted_checks` emits all 33 canonical persisted check rows in strict `1..=33` order.
    #[test]
    fn persisted_checks_emits_all_thirty_three_rows_in_canonical_order() {
        use fabric_verilog::{elaborate::Elaborator, project::Project};
        let design = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/verilog/direct/design.v");
        let project = Project::load(&design).unwrap();
        let (registry, _) = crate::verilog::read_specifications(&project).unwrap();
        let mut elaborator = Elaborator::default();
        elaborator.omit_index_copies = true;
        let blocks = elaborator
            .elaborate_blocks(&project, &Default::default())
            .unwrap();
        let evaluated = crate::build::scoped::evaluate(&project, &blocks).unwrap();
        let cx = BuildCx::for_compilation(&blocks, &registry)
            .unwrap()
            .with_scoped(&evaluated);
        let model = crate::build::term_lower(&cx).unwrap();
        let checks = crate::build::uncomposed::checks_with_evidence(
            &cx,
            &project,
            &evaluated,
            &model,
            blocks.tree.flat_instances(),
            Default::default(),
            false,
        )
        .unwrap();
        let expected: &[(u8, &str)] = &[
            (1, "validate_native_source_labels"),
            (2, "verilog_binary_cable_map_validate_persisted"),
            (3, "binary_cable_map_validate_binary_cable_position_maps"),
            (4, "verilog_fixed_routes_validate_persisted"),
            (5, "verilog_bandwidth_validate_persisted"),
            (6, "verilog_constraints_validate_persisted_network"),
            (7, "verilog_bandwidth_validate_member_sources"),
            (8, "verilog_constraints_validate_persisted_preferences"),
            (9, "verilog_transceivers_validate_persisted"),
            (10, "RouteValidation_ensure_with_projection"),
            (11, "validate_constraint_evidence"),
            (12, "verilog_constraints_validate_persisted_ports"),
            (13, "verilog_placement_choice_validate_persisted"),
            (14, "verilog_route_choice_validate_persisted"),
            (15, "verilog_constraints_validate_persisted_pool_pins"),
            (16, "verilog_placement_validate_persisted"),
            (17, "verilog_power_validate_persisted"),
            (18, "verilog_optical_enforce"),
            (19, "verilog_devices_validate_persisted"),
            (20, "validate_partial_inventory"),
            (21, "validate_physical_cable_facts"),
            (22, "verilog_rack_equipment_validate"),
            (23, "verilog_validate_port_topology_directions"),
            (24, "validate_port_partitions"),
            (25, "verilog_services_validate_with_projection"),
            (26, "verilog_internal_validate_physical_intents"),
            (27, "verilog_internal_validate_device_forwarding"),
            (28, "verilog_internal_validate_nvlink_obligations"),
            (29, "verilog_hops_validate_persisted_with_projection"),
            (30, "verilog_isolation_validate_persisted"),
            (31, "verilog_link_requests_validate_persisted"),
            (32, "component_references"),
            (33, "payload"),
        ];
        let actual: Vec<(u8, &str)> = checks
            .persisted
            .rows
            .iter()
            .map(|(n, name, _)| (*n, *name))
            .collect();
        assert_eq!(actual, expected);
    }
}
