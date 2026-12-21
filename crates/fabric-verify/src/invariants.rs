//! Invariant assertion functions for formal verification.
//!
//! Invariants in 5 categories:
//! - M1-M6: Migrated from Python oracle (intent expansion + reconciliation)
//! - E1-E4, E6-E8: Expansion pipeline materialization (Gap 1)
//! - MK1-MK6: Mate-key reconciliation contract
//! - R1-R5: Cable routing (Gap 7)
//! - C1-C7: Pipeline composition (Gap 5)
//!
//! Each function takes the relevant data and returns Ok(()) or Err with details.
//! Used by: computwin validate and corpus integration tests.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use fabric_analysis::reachability::bfs_reachable;
use fabric_engine::physical_routes::{
    visit_validated_physical_routes_with_catalog, PhysicalCableRole, ValidatedPhysicalCableSegment,
    ValidatedPhysicalRouteView,
};
use fabric_graph::{FabricGraph, Tier};
use fabric_model::breakout::ConnectorSpec;
use fabric_model::cable_geometry::{exact_authored_connector_length, exact_authored_pair_length};
use fabric_model::connector_id::{ConnectorId, PanelSide};
use fabric_model::{ConnectionDef, ConnectorDef, FabricDef, PatchPanelDef};
use fabric_reconcile::{Diff, Lens, ReconcilePlan};
pub use fabric_validate::invariant_descriptors::{
    check, InvariantViolation, ALL_INVARIANT_CHECK_DESCRIPTORS,
};
use fabric_validate::CheckDescriptor;

#[derive(Debug, Clone, Copy)]
enum FabricDefInvariantCheck {
    PortAllocationUnique,
    NicCoverage,
    ConnectorIdUnique,
    PanelPortConservation,
    MediumPreservation,
    NonEmptyOutput,
    CableLengthPositive,
    MateKeyContract,
    ThroughPanelFormula,
    DirectLengthFormula,
    PanelCapacity,
    PanelBalance,
    RouteCompleteness,
}

impl FabricDefInvariantCheck {
    const ALL: &'static [Self] = &[
        Self::PortAllocationUnique,
        Self::NicCoverage,
        Self::ConnectorIdUnique,
        Self::PanelPortConservation,
        Self::MediumPreservation,
        Self::NonEmptyOutput,
        Self::CableLengthPositive,
        Self::MateKeyContract,
        Self::ThroughPanelFormula,
        Self::DirectLengthFormula,
        Self::PanelCapacity,
        Self::PanelBalance,
        Self::RouteCompleteness,
    ];

    const ROUTING: &'static [Self] = &[
        Self::ThroughPanelFormula,
        Self::DirectLengthFormula,
        Self::PanelCapacity,
        Self::PanelBalance,
        Self::RouteCompleteness,
    ];

    const fn descriptors(self) -> &'static [CheckDescriptor] {
        match self {
            Self::PortAllocationUnique => &[check::E1_PORT_ALLOCATION_UNIQUE],
            Self::NicCoverage => &[check::E2_NIC_COVERAGE],
            Self::ConnectorIdUnique => &[check::E3_CONNECTOR_ID_UNIQUE],
            Self::PanelPortConservation => &[check::E4_PANEL_PORT_CONSERVATION],
            Self::MediumPreservation => &[check::E6_MEDIUM_PRESERVATION],
            Self::NonEmptyOutput => &[check::E7_NON_EMPTY_OUTPUT],
            Self::CableLengthPositive => &[check::E8_CABLE_LENGTH_POSITIVE],
            Self::MateKeyContract => &[
                check::MK0_NO_SENTINEL_CABLES,
                check::MK1_MATE_KEY_PAIRING,
                check::MK2_CONNECTOR_CAPACITY,
                check::MK3_CONNECTOR_CAPACITY_MATCH,
                check::MK4_CONNECTOR_MEDIUM_MATCH,
                check::MK5_CABLE_COUNT,
                check::MK6_CONNECTION_STRANDS_MATCH,
            ],
            Self::ThroughPanelFormula => &[check::R1_THROUGH_PANEL_LENGTH],
            Self::DirectLengthFormula => &[check::R2_DIRECT_LENGTH],
            Self::PanelCapacity => &[check::R3_PANEL_CAPACITY],
            Self::PanelBalance => &[check::R4_PANEL_BALANCE],
            Self::RouteCompleteness => &[check::R5_ROUTE_COMPLETENESS],
        }
    }

    fn run(self, def: &FabricDef) -> Result {
        match self {
            Self::PortAllocationUnique => assert_port_allocation_unique(&def.connections),
            Self::NicCoverage => assert_nic_coverage(def),
            Self::ConnectorIdUnique => assert_connector_id_unique(def),
            Self::MediumPreservation => assert_medium_preservation(def),
            Self::NonEmptyOutput => assert_non_empty_fabric(def),
            Self::CableLengthPositive => assert_cable_length_positive(def),
            Self::PanelPortConservation
            | Self::MateKeyContract
            | Self::ThroughPanelFormula
            | Self::DirectLengthFormula
            | Self::PanelBalance => {
                unreachable!("physical invariants require an explicit connector catalog")
            }
            Self::PanelCapacity => assert_panel_capacity(def),
            Self::RouteCompleteness => assert_route_completeness(def),
        }
    }

    fn run_with_catalog(
        self,
        def: &FabricDef,
        connector_catalog: &BTreeMap<String, ConnectorSpec>,
        formulas: &StreamedFormulas,
    ) -> Result {
        match self {
            Self::PanelPortConservation => assert_panel_port_conservation(def, connector_catalog),
            Self::MateKeyContract => assert_mate_key_contract(def, connector_catalog),
            Self::ThroughPanelFormula => {
                assert_through_panel_formula(def, connector_catalog, formulas)
            }
            Self::DirectLengthFormula => {
                assert_direct_length_formula(def, connector_catalog, formulas)
            }
            Self::PanelBalance => assert_panel_balance(def, connector_catalog),
            _ => self.run(def),
        }
    }

    fn record(self, result: Result, violations: &mut Vec<InvariantViolation>) {
        let Err(violation) = result else {
            return;
        };
        if self
            .descriptors()
            .iter()
            .any(|descriptor| descriptor.name() == violation.invariant)
        {
            violations.push(violation);
            return;
        }
        violations.push(InvariantViolation {
            invariant: self.descriptors()[0].name(),
            message: format!(
                "invariant implementation violated its descriptor contract: emitted '{}'",
                violation.invariant
            ),
        });
    }
}

/// Formal checks reached by `check_all_fabricdef_invariants(_indexed)`, the
/// batch executed by production CLI validation.
///
/// The descriptors are projected from the same exhaustive executable suite
/// used by both indexed and unindexed runners, so registration cannot drift
/// from execution through a separately maintained list.
pub fn fabricdef_invariant_check_descriptors() -> impl Iterator<Item = CheckDescriptor> {
    FabricDefInvariantCheck::ALL
        .iter()
        .flat_map(|invariant| invariant.descriptors().iter().copied())
}

type Result = std::result::Result<(), InvariantViolation>;

fn fail(invariant: &'static str, message: String) -> Result {
    Err(InvariantViolation { invariant, message })
}

fn panel_face(connector: &ConnectorDef) -> Option<(&str, PanelSide, u32)> {
    match &connector.id {
        ConnectorId::PanelFace(face) => Some((face.panel_path.as_str(), face.side, face.position)),
        ConnectorId::Direct(_) | ConnectorId::Opaque(_) => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MateKeyContractSummary {
    pub keyed_connectors: usize,
    pub physical_cables: usize,
    pub total_strands: u64,
}

// ============================================================================
// M5-M6: Reconciliation invariants (migrated from Python oracle)
// ============================================================================

/// M5: every diff is exactly one category; total diffs account for all links.
pub fn assert_diff_partition(plan: &ReconcilePlan) -> Result {
    // Each diff is exactly one variant by construction (Rust enum).
    // Check that summary counts add up.
    let counted_missing = plan
        .diffs
        .iter()
        .filter(|d| matches!(d, Diff::Missing { .. }))
        .count();
    let counted_unexpected = plan
        .diffs
        .iter()
        .filter(|d| matches!(d, Diff::Unexpected { .. }))
        .count();
    let counted_conflict = plan
        .diffs
        .iter()
        .filter(|d| matches!(d, Diff::Conflict { .. }))
        .count();
    let counted_stale = plan
        .diffs
        .iter()
        .filter(|d| matches!(d, Diff::Stale { .. }))
        .count();

    if counted_missing != plan.summary.missing {
        return fail(
            check::M5_DIFF_PARTITION.name(),
            format!(
                "missing count mismatch: counted {} vs summary {}",
                counted_missing, plan.summary.missing,
            ),
        );
    }
    if counted_unexpected != plan.summary.unexpected {
        return fail(
            check::M5_DIFF_PARTITION.name(),
            format!(
                "unexpected count mismatch: counted {} vs summary {}",
                counted_unexpected, plan.summary.unexpected,
            ),
        );
    }
    if counted_conflict != plan.summary.conflicts {
        return fail(
            check::M5_DIFF_PARTITION.name(),
            format!(
                "conflict count mismatch: counted {} vs summary {}",
                counted_conflict, plan.summary.conflicts,
            ),
        );
    }
    if counted_stale != plan.summary.stale {
        return fail(
            check::M5_DIFF_PARTITION.name(),
            format!(
                "stale count mismatch: counted {} vs summary {}",
                counted_stale, plan.summary.stale,
            ),
        );
    }

    // Matched, conflicting and stale links consume one entry from each side.
    // Widen before summing: persisted summary counts must not overflow usize.
    let paired = plan.summary.matched as u128 + counted_conflict as u128 + counted_stale as u128;
    let observed_accounted = paired + counted_unexpected as u128;
    if observed_accounted != plan.summary.total_observed as u128 {
        return fail(
            check::M5_DIFF_PARTITION.name(),
            format!(
                "observed link accounting mismatch: classified {observed_accounted} vs total {}",
                plan.summary.total_observed,
            ),
        );
    }
    let desired_accounted = paired + counted_missing as u128;
    let total_desired = plan.summary.total_desired as u128;
    if desired_accounted > total_desired
        || (plan.lens != Lens::ObservedOnly && desired_accounted != total_desired)
    {
        return fail(
            check::M5_DIFF_PARTITION.name(),
            format!(
                "desired link accounting mismatch under {:?}: classified {desired_accounted} vs total {total_desired}",
                plan.lens,
            ),
        );
    }
    Ok(())
}

/// M6: lens parameter correctly constrains classification.
/// - ObservedOnly: no Missing diffs (unobserved desired links are "skipped")
/// - Unexpected observed links are retained under every lens.
/// - The recorded plan lens must match the lens being checked.
pub fn assert_lens_consistency(plan: &ReconcilePlan, lens: Lens) -> Result {
    if plan.lens != lens {
        return fail(
            check::M6_LENS_CONSISTENCY.name(),
            format!(
                "plan records {:?} lens, but {:?} was requested",
                plan.lens, lens
            ),
        );
    }
    match lens {
        Lens::ObservedOnly => {
            let missing = plan
                .diffs
                .iter()
                .filter(|d| matches!(d, Diff::Missing { .. }))
                .count();
            if missing > 0 {
                return fail(
                    check::M6_LENS_CONSISTENCY.name(),
                    format!(
                        "ObservedOnly lens produced {} Missing diffs (should be 0)",
                        missing,
                    ),
                );
            }
        }
        Lens::Mixed | Lens::DesiredOnly => {
            // Both lenses retain observed-only links as Unexpected.
        }
    }
    Ok(())
}

// ============================================================================
// E1-E4, E6-E8: Expansion pipeline materialization invariants (Gap 1)
// ============================================================================

/// E1: no port path appears as source in more than one connection,
/// and no port path appears as destination in more than one connection.
/// Bidirectional links (A→B and B→A) are allowed — the same port can be
/// src in one connection and dst in another.
pub fn assert_port_allocation_unique(connections: &[ConnectionDef]) -> Result {
    let mut seen_src: HashSet<&str> = HashSet::new();
    let mut seen_dst: HashSet<&str> = HashSet::new();
    for conn in connections {
        if !seen_src.insert(&conn.src_path) {
            return fail(
                check::E1_PORT_ALLOCATION_UNIQUE.name(),
                format!(
                    "src_path '{}' used as source in multiple connections",
                    conn.src_path,
                ),
            );
        }
        if !seen_dst.insert(&conn.dst_path) {
            // Check if this dst appears as src elsewhere (bidirectional pair) — that's OK.
            // Only fail if the same dst_path is targeted by two different sources.
            return fail(
                check::E1_PORT_ALLOCATION_UNIQUE.name(),
                format!(
                    "dst_path '{}' used as destination in multiple connections",
                    conn.dst_path,
                ),
            );
        }
    }
    Ok(())
}

/// E2: when the design declares an external network, every compute NIC port
/// that exists appears in a connection. A design that declares no switch,
/// panel or cable has no network for its NICs to be covered by, so its
/// optional NICs stay modeled without an obligation.
pub fn assert_nic_coverage(def: &FabricDef) -> Result {
    if !external_network_declared(def, check::E2_NIC_COVERAGE.name())? {
        return Ok(());
    }
    // The model's own record order (computes, then group computes, each in port order), first
    // sight of a path only: the examples of the message below are the first uncovered of these.
    let mut nic_paths: HashSet<String> = HashSet::new();
    let mut nic_order: Vec<&str> = Vec::new();
    let all_computes = def
        .computes
        .iter()
        .chain(def.groups.iter().flat_map(|group| group.computes.iter()));
    for port in all_computes.flat_map(|compute| compute.ports.iter()) {
        if nic_paths.insert(port.path.clone()) {
            nic_order.push(port.path.as_str());
        }
    }
    if nic_paths.is_empty() {
        return Ok(());
    }
    let mut connected_nics: HashSet<&str> = HashSet::new();
    // A conductor (a trace or a bus) joins its terminals as a cable does (RT-ARCH-992).
    let conductor_ports = def.conductor_port_paths();
    for nic in &nic_paths {
        if conductor_ports.contains(nic) {
            connected_nics.insert(nic);
        }
    }
    for conn in &def.connections {
        if nic_paths.contains(&conn.src_path) {
            connected_nics.insert(&conn.src_path);
        }
        if nic_paths.contains(&conn.dst_path) {
            connected_nics.insert(&conn.dst_path);
        }
    }
    let missing: Vec<&str> = nic_order
        .iter()
        .copied()
        .filter(|p| !connected_nics.contains(p))
        .collect();
    if !missing.is_empty() {
        return fail(
            check::E2_NIC_COVERAGE.name(),
            fabric_model::check_words::nics_not_connected(missing.len(), &missing),
        );
    }
    Ok(())
}

/// E3: all connector IDs are globally unique.
pub fn assert_connector_id_unique(def: &FabricDef) -> Result {
    let mut seen: HashSet<&fabric_model::connector_id::ConnectorId> = HashSet::new();
    for conn in &def.connectors {
        if !seen.insert(&conn.id) {
            return fail(
                check::E3_CONNECTOR_ID_UNIQUE.name(),
                format!("duplicate connector ID: '{}'", conn.id),
            );
        }
    }
    Ok(())
}

/// E4: each panel conserves exact active Tx/Rx-pair capacity across its faces
/// (`panel-balance/v1`, declared capacity only):
///
/// `front_positions * |active_pairs(front_type)| == back_positions *
/// |active_pairs(back_type)|`, with missing back fields falling back to the
/// symmetric front declaration and an unknown profile failing closed. E4 never
/// consults cable allocation, populated-row counts or route evidence.
///
/// Breakout changes connector-shell cardinality, so one MPO16 front face can
/// legitimately map to eight LC duplex back faces. Capacity derives only from
/// the caller-selected connector catalog.
pub fn assert_panel_port_conservation(
    def: &FabricDef,
    connector_catalog: &BTreeMap<String, ConnectorSpec>,
) -> Result {
    fabric_model::check_words::catalog_profiles_valid(connector_catalog).map_err(|message| {
        InvariantViolation {
            invariant: check::E4_PANEL_PORT_CONSERVATION.name(),
            message,
        }
    })?;

    let mut panels = HashMap::<&str, &PatchPanelDef>::with_capacity(def.panels.len());
    for panel in &def.panels {
        if panels.insert(panel.id.as_str(), panel).is_some() {
            return fail(
                check::E4_PANEL_PORT_CONSERVATION.name(),
                format!("duplicate panel identity '{}'", panel.id),
            );
        }
    }

    for connector in &def.connectors {
        if let Some((panel_path, side, position)) = panel_face(connector) {
            let Some(panel) = panels.get(panel_path) else {
                return fail(
                    check::E4_PANEL_PORT_CONSERVATION.name(),
                    format!("panel-face connector references unknown panel '{panel_path}'"),
                );
            };
            connector_catalog
                .get(&connector.connector_type)
                .ok_or_else(|| InvariantViolation {
                    invariant: check::E4_PANEL_PORT_CONSERVATION.name(),
                    message: format!(
                        "panel-face connector '{}' has unknown connector_type '{}'; \
                         catalog-relative active-pair capacity is unavailable",
                        connector.id, connector.connector_type
                    ),
                })?;
            let (side_name, position_count, expected_connector_type) = match side {
                PanelSide::Front => (
                    "front",
                    panel.positions,
                    panel
                        .front_connector_type_at(position)
                        .unwrap_or(panel.effective_front_connector_type()),
                ),
                PanelSide::Back => (
                    "back",
                    panel.effective_back_positions(),
                    panel
                        .back_connector_type_at(position)
                        .unwrap_or(panel.effective_back_connector_type()),
                ),
            };
            if position >= position_count {
                return fail(
                    check::E4_PANEL_PORT_CONSERVATION.name(),
                    format!(
                        "panel-face connector '{}' selects {} position {}, but panel '{}' declares {} {} position(s)",
                        connector.id, side_name, position, panel.id, position_count, side_name
                    ),
                );
            }
            if connector.connector_type != expected_connector_type {
                return fail(
                    check::E4_PANEL_PORT_CONSERVATION.name(),
                    format!(
                        "panel-face connector '{}' has connector_type '{}', but panel '{}' declares effective {} connector_type '{}'",
                        connector.id,
                        connector.connector_type,
                        panel.id,
                        side_name,
                        expected_connector_type
                    ),
                );
            }
        }
    }

    fabric_model::check_words::panel_capacities(&def.panels, connector_catalog).map_err(|message| {
        InvariantViolation {
            invariant: check::E4_PANEL_PORT_CONSERVATION.name(),
            message,
        }
    })
}

/// E6: cable medium is preserved through expansion.
pub fn assert_medium_preservation(def: &FabricDef) -> Result {
    // Check that connectors and their paired connections use the same medium.
    let conn_by_mate: HashMap<&str, &ConnectionDef> = def
        .connections
        .iter()
        .filter_map(|c| c.mate_key.as_deref().map(|k| (k, c)))
        .collect();
    for connector in &def.connectors {
        if let Some(ref mate_key) = connector.mate_key {
            if let Some(conn) = conn_by_mate.get(mate_key.as_str()) {
                if connector.medium != Some(conn.medium) {
                    return fail(
                        check::E6_MEDIUM_PRESERVATION.name(),
                        format!(
                            "mate_key '{}': connector medium {:?} != connection medium {:?}",
                            mate_key, connector.medium, conn.medium,
                        ),
                    );
                }
            }
        }
    }
    Ok(())
}

/// E7: satisfiable pattern inputs produce non-empty connections.
pub fn assert_non_empty_output(connections: &[ConnectionDef]) -> Result {
    if connections.is_empty() {
        return fail(
            check::E7_NON_EMPTY_OUTPUT.name(),
            fabric_model::check_words::NO_CONNECTIONS.to_string(),
        );
    }
    Ok(())
}

/// E8: all cable lengths > 0. An explicitly unknown length (RT-ARCH-794)
/// is not a length and must carry its authored reason.
pub fn assert_cable_length_positive(def: &FabricDef) -> Result {
    for (i, conn) in def.connections.iter().enumerate() {
        if conn.length_nm.is_none() && conn.length_unknown.is_none() {
            return fail(
                check::E8_CABLE_LENGTH_POSITIVE.name(),
                format!(
                    "connection[{}] '{}' -> '{}': length is neither known nor explicitly unknown",
                    i, conn.src_path, conn.dst_path,
                ),
            );
        }
        if conn.length_nm == Some(fabric_model::Length::ZERO) {
            return fail(
                check::E8_CABLE_LENGTH_POSITIVE.name(),
                format!(
                    "connection[{}] '{}' -> '{}': length is 0",
                    i, conn.src_path, conn.dst_path,
                ),
            );
        }
    }
    Ok(())
}

// ============================================================================
// MK1-MK6: Mate-key reconciliation contract
// ============================================================================

fn connector_capacity(
    conn: &ConnectorDef,
    connector_catalog: &BTreeMap<String, ConnectorSpec>,
) -> Option<u16> {
    connector_catalog
        .get(&conn.connector_type)
        .map(|connector| u16::from(connector.position_count))
}

fn is_no_match_mate_key(key: &str) -> bool {
    fabric_model::check_words::is_no_match_mate_key(key)
}

/// Summarize the physical cable contract implied by connector mate keys.
///
/// This is the Rust-side counterpart of `formal/tla/MateKeyReconciliation.tla`:
/// every real mate key must group exactly two connectors, both ends must have
/// equal nonzero capacity and medium, and physical cable/strand counts are
/// derived from those groups. Connectors without a mate key are ignored here so
/// imported/partial topologies can still be represented; generated fabrics are
/// expected to key every cable-producing connector. Capacity is resolved only
/// from the caller's explicit connector catalog.
pub fn mate_key_contract_summary(
    def: &FabricDef,
    connector_catalog: &BTreeMap<String, ConnectorSpec>,
) -> std::result::Result<MateKeyContractSummary, InvariantViolation> {
    for (name, profile) in connector_catalog {
        profile.validate().map_err(|error| InvariantViolation {
            invariant: check::MK2_CONNECTOR_CAPACITY.name(),
            message: format!("connector catalog profile '{name}' is invalid: {error}"),
        })?;
    }

    // Key order: the same input names the same first offender every run.
    let mut mate_groups: BTreeMap<&str, Vec<&ConnectorDef>> = BTreeMap::new();
    for connector in &def.connectors {
        if let Some(key) = connector.mate_key.as_deref() {
            if key.is_empty() {
                return Err(InvariantViolation {
                    invariant: check::MK1_MATE_KEY_PAIRING.name(),
                    message: format!("connector '{}' has empty mate_key", connector.id),
                });
            }
            if is_no_match_mate_key(key) {
                return Err(InvariantViolation {
                    invariant: check::MK0_NO_SENTINEL_CABLES.name(),
                    message: fabric_model::check_words::no_match_sentinel(
                        &connector.id.to_string(),
                        key,
                    ),
                });
            }
            mate_groups.entry(key).or_default().push(connector);
        }
    }

    let mut total_strands = 0_u64;

    for (key, group) in &mate_groups {
        if group.len() != 2 {
            return Err(InvariantViolation {
                invariant: check::MK1_MATE_KEY_PAIRING.name(),
                message: format!(
                    "mate_key '{}' has {} connector(s), expected exactly 2",
                    key,
                    group.len(),
                ),
            });
        }

        let a = group[0];
        let b = group[1];
        let cap_a = connector_capacity(a, connector_catalog).ok_or_else(|| InvariantViolation {
            invariant: check::MK2_CONNECTOR_CAPACITY.name(),
            message: format!(
                "connector '{}' has unknown connector_type '{}'",
                a.id, a.connector_type,
            ),
        })?;
        let cap_b = connector_capacity(b, connector_catalog).ok_or_else(|| InvariantViolation {
            invariant: check::MK2_CONNECTOR_CAPACITY.name(),
            message: format!(
                "connector '{}' has unknown connector_type '{}'",
                b.id, b.connector_type,
            ),
        })?;

        if cap_a == 0 || cap_b == 0 {
            return Err(InvariantViolation {
                invariant: check::MK2_CONNECTOR_CAPACITY.name(),
                message: format!(
                    "mate_key '{}' has zero-capacity connector(s): {}={}, {}={}",
                    key, a.id, cap_a, b.id, cap_b,
                ),
            });
        }

        if cap_a != cap_b {
            return Err(InvariantViolation {
                invariant: check::MK3_CONNECTOR_CAPACITY_MATCH.name(),
                message: format!(
                    "mate_key '{}' capacity mismatch: {} has {}, {} has {}",
                    key, a.id, cap_a, b.id, cap_b,
                ),
            });
        }

        let Some(a_medium) = a.medium else {
            return Err(InvariantViolation {
                invariant: check::MK4_CONNECTOR_MEDIUM_MATCH.name(),
                message: format!(
                    "mate_key '{}' connector '{}' has no exact cable medium",
                    key, a.id,
                ),
            });
        };
        let Some(b_medium) = b.medium else {
            return Err(InvariantViolation {
                invariant: check::MK4_CONNECTOR_MEDIUM_MATCH.name(),
                message: format!(
                    "mate_key '{}' connector '{}' has no exact cable medium",
                    key, b.id,
                ),
            });
        };
        if a_medium != b_medium {
            return Err(InvariantViolation {
                invariant: check::MK4_CONNECTOR_MEDIUM_MATCH.name(),
                message: format!(
                    "mate_key '{}' medium mismatch: {} has {:?}, {} has {:?}",
                    key, a.id, a.medium, b.id, b.medium,
                ),
            });
        }

        total_strands += cap_a as u64;
    }

    Ok(MateKeyContractSummary {
        keyed_connectors: mate_groups.values().map(|group| group.len()).sum(),
        physical_cables: mate_groups.len(),
        total_strands,
    })
}

/// MK1-MK6: keyed connectors form valid physical cables, and direct
/// connection mate keys agree with connector-derived strand counts when the
/// same key is present at both layers.
pub fn assert_mate_key_contract(
    def: &FabricDef,
    connector_catalog: &BTreeMap<String, ConnectorSpec>,
) -> Result {
    let summary = mate_key_contract_summary(def, connector_catalog)?;
    if summary.keyed_connectors != summary.physical_cables * 2 {
        return fail(
            check::MK5_CABLE_COUNT.name(),
            format!(
                "{} keyed connectors imply {} cables, expected exactly 2 connectors per cable",
                summary.keyed_connectors, summary.physical_cables,
            ),
        );
    }

    let mut capacities_by_key: HashMap<&str, u16> = HashMap::new();
    let mut mate_groups: HashMap<&str, Vec<&ConnectorDef>> = HashMap::new();
    for connector in &def.connectors {
        if let Some(key) = connector.mate_key.as_deref() {
            mate_groups.entry(key).or_default().push(connector);
        }
    }
    for (key, group) in &mate_groups {
        if group.len() == 2 {
            if let Some(capacity) = connector_capacity(group[0], connector_catalog) {
                capacities_by_key.insert(key, capacity);
            }
        }
    }

    for conn in &def.connections {
        let Some(key) = conn.mate_key.as_deref() else {
            continue;
        };
        let Some(capacity) = capacities_by_key.get(key).copied() else {
            continue;
        };
        if conn.positions != capacity {
            return fail(
                check::MK6_CONNECTION_STRANDS_MATCH.name(),
                format!(
                    "connection mate_key '{}' has {} strands, connector pair capacity is {}",
                    key, conn.positions, capacity,
                ),
            );
        }
    }

    Ok(())
}

// ============================================================================
// R1-R5: Cable routing invariants (Gap 7)
// ============================================================================

/// R1: through-panel connection length is consistent with materialized segments.
///
/// `FabricDef` does not retain the original through-panel cable spec, but the
/// materialized connectors carry per-segment lengths. This checks that each
/// segment mate-key group propagates one length to both ends and that each
/// logical connection total equals its own traced source patch, typed trunk,
/// and destination patch lengths.
fn assert_through_panel_formula(
    def: &FabricDef,
    connector_catalog: &BTreeMap<String, ConnectorSpec>,
    formulas: &StreamedFormulas,
) -> Result {
    let mate_groups = connectors_by_mate_key(def);

    // Every medium is checked: copper is not the NVLink role, and legacy rows
    // without connectors have no mate groups or traced segments.
    let has_panel_route_evidence = def
        .connectors
        .iter()
        .any(|connector| matches!(&connector.id, ConnectorId::PanelFace(_)));
    for (mate_key, group) in &mate_groups {
        if group.len() < 2 {
            continue;
        }
        if group.len() == 2 {
            checked_mate_pair_length_cm(
                mate_key,
                group[0],
                group[1],
                check::R1_THROUGH_PANEL_LENGTH.name(),
            )?;
            continue;
        }
        let first_len =
            checked_connector_length_cm(group[0], check::R1_THROUGH_PANEL_LENGTH.name())?;
        for connector in group.iter().skip(1) {
            if let Some(first_len) = first_len {
                match checked_connector_length_cm(connector, check::R1_THROUGH_PANEL_LENGTH.name())?
                {
                    Some(length) if length == first_len => {}
                    Some(length) => {
                        return fail(
                            check::R1_THROUGH_PANEL_LENGTH.name(),
                            format!(
                                "mate_key '{}': connector '{}' length {} differs from {}",
                                mate_key, connector.id, length, first_len,
                            ),
                        );
                    }
                    None => {
                        return fail(
                            check::R1_THROUGH_PANEL_LENGTH.name(),
                            format!(
                                "mate_key '{}': connector '{}' is missing segment length",
                                mate_key, connector.id,
                            ),
                        );
                    }
                }
            }
        }
    }

    if def.connectors.is_empty() {
        return Ok(());
    }

    let streamed = formulas.get(def, connector_catalog);
    if let Some(violation) = &streamed.first_r1_violation {
        return Err(violation.clone());
    }
    if has_panel_route_evidence {
        if let Err(error) = &streamed.traversal {
            return fail(
                check::R1_THROUGH_PANEL_LENGTH.name(),
                format!("cannot validate exact physical cable routes: {error}"),
            );
        }
    }

    Ok(())
}

/// R2: direct connection length matches the materialized endpoint connectors.
fn assert_direct_length_formula(
    def: &FabricDef,
    connector_catalog: &BTreeMap<String, ConnectorSpec>,
    formulas: &StreamedFormulas,
) -> Result {
    if def.connectors.is_empty() {
        return Ok(());
    }
    let streamed = formulas.get(def, connector_catalog);
    if let Some(violation) = &streamed.first_r2_violation {
        return Err(violation.clone());
    }
    if let Err(error) = &streamed.traversal {
        return fail(
            check::R2_DIRECT_LENGTH.name(),
            format!("cannot validate exact physical cable routes: {error}"),
        );
    }
    Ok(())
}

/// R3: no panel receives more connections than its port count.
pub fn assert_panel_capacity(def: &FabricDef) -> Result {
    let panels: HashMap<&str, _> = def.panels.iter().map(|p| (p.id.as_str(), p)).collect();
    let mut front_positions: HashMap<String, HashSet<u32>> = HashMap::new();
    let mut back_positions: HashMap<String, HashSet<u32>> = HashMap::new();

    for connector in &def.connectors {
        if let Some((panel_path, side, position)) = panel_face(connector) {
            let Some(panel) = panels.get(panel_path) else {
                return fail(
                    check::R3_PANEL_CAPACITY.name(),
                    format!(
                        "panel-face connector references unknown panel '{}'",
                        panel_path
                    ),
                );
            };
            let capacity = match side {
                PanelSide::Front => panel.positions,
                PanelSide::Back => panel.back_positions.unwrap_or(panel.positions),
            };
            if position >= capacity {
                return fail(
                    check::R3_PANEL_CAPACITY.name(),
                    format!(
                        "panel '{}': {} position {} outside capacity {}",
                        panel_path,
                        side.as_str(),
                        position,
                        capacity,
                    ),
                );
            }
            match side {
                PanelSide::Front => {
                    front_positions
                        .entry(panel_path.to_string())
                        .or_default()
                        .insert(position);
                }
                PanelSide::Back => {
                    back_positions
                        .entry(panel_path.to_string())
                        .or_default()
                        .insert(position);
                }
            }
        }
    }

    for panel in &def.panels {
        let front_used = front_positions
            .get(panel.id.as_str())
            .map(HashSet::len)
            .unwrap_or(0);
        let back_used = back_positions
            .get(panel.id.as_str())
            .map(HashSet::len)
            .unwrap_or(0);
        let front_capacity = panel.positions as usize;
        let back_capacity = panel.back_positions.unwrap_or(panel.positions) as usize;
        if front_used > front_capacity {
            return fail(
                check::R3_PANEL_CAPACITY.name(),
                format!(
                    "panel '{}': {} front positions > {} front capacity",
                    panel.id, front_used, front_capacity,
                ),
            );
        }
        if back_used > back_capacity {
            return fail(
                check::R3_PANEL_CAPACITY.name(),
                format!(
                    "panel '{}': {} back positions > {} back capacity",
                    panel.id, back_used, back_capacity,
                ),
            );
        }
    }
    Ok(())
}

/// R4 (panel-balance/v1): exact route-allocation balance per panel.
///
/// Normative formula:
/// a panel-face termination is *route-allocated* when it is one end of a
/// cable (it has a mate key) whose unique peer is not a panel face, i.e. a
/// patch from equipment into the panel. Every route-allocated termination on
/// one face must have at least one allocated termination (any cable end) at a
/// position the panel's authored wiring maps it to on the opposite face of the
/// same typed panel. Trunk-to-trunk terminations without a patched partner are
/// unallocated structured-cabling capacity and carry no obligation.
///
/// R4 is independent of E4: it never consults declared active-pair capacity
/// or the connector catalog, and E4 never consults cable allocation. Missing
/// wiring, unknown or duplicate panels, ambiguous mate groups, duplicate
/// faces, and out-of-range positions fail closed instead of being skipped.
pub fn assert_panel_balance(
    def: &FabricDef,
    _connector_catalog: &BTreeMap<String, ConnectorSpec>,
) -> Result {
    let mut panels = HashMap::<&str, (usize, &PatchPanelDef)>::with_capacity(def.panels.len());
    for panel in &def.panels {
        panels.entry(panel.id.as_str()).or_insert((0, panel)).0 += 1;
    }
    let mut faces = HashMap::<&ConnectorId, (usize, bool)>::new();
    let mut mates = HashMap::<&str, Vec<&ConnectorDef>>::new();
    for connector in &def.connectors {
        if matches!(connector.id, ConnectorId::PanelFace(_)) {
            let entry = faces.entry(&connector.id).or_insert((0, false));
            entry.0 += 1;
            entry.1 |= connector.mate_key.is_some();
        }
        if let Some(key) = connector.mate_key.as_deref() {
            mates.entry(key).or_default().push(connector);
        }
    }
    let lookup = PanelBalanceLookup {
        panel: &|id| match panels.get(id).copied() {
            None => Ok(None),
            Some((1, panel)) => Ok(Some(panel)),
            Some((conflicts, _)) => Err(format!(
                "duplicate panel identity '{id}' ({conflicts} declarations)"
            )),
        },
        face_allocated: &|id| match faces.get(id).copied() {
            None => Ok(false),
            Some((1, allocated)) => Ok(allocated),
            Some((conflicts, _)) => Err(format!(
                "panel face '{id}' has {conflicts} connector declarations"
            )),
        },
        peer: &|connector, key| {
            let group = mates.get(key).map(Vec::as_slice).unwrap_or(&[]);
            unique_mate_peer(connector, key, group.iter().copied())
        },
    };
    for panel in &def.panels {
        let (count, _) = panels[panel.id.as_str()];
        let panel_id = panel.id.as_str();
        if count > 1 {
            return fail(
                check::R4_PANEL_BALANCE.name(),
                format!("duplicate panel identity '{panel_id}' ({count} declarations)"),
            );
        }
    }
    for connector in &def.connectors {
        check_panel_route_allocation(connector, &lookup)?;
    }
    Ok(())
}

struct PanelBalanceLookup<'l, 'f> {
    panel: &'l dyn Fn(&str) -> std::result::Result<Option<&'f PatchPanelDef>, String>,
    face_allocated: &'l dyn Fn(&ConnectorId) -> std::result::Result<bool, String>,
    peer: &'l dyn Fn(&'f ConnectorDef, &str) -> std::result::Result<&'f ConnectorDef, String>,
}

fn unique_mate_peer<'f>(
    connector: &'f ConnectorDef,
    key: &str,
    group: impl ExactSizeIterator<Item = &'f ConnectorDef>,
) -> std::result::Result<&'f ConnectorDef, String> {
    let count = group.len();
    if count != 2 {
        return Err(format!(
            "mate key '{key}' of panel face '{}' has {count} cable ends; \
             exact route evidence requires exactly 2",
            connector.id
        ));
    }
    let mut peers = group.filter(|peer| !std::ptr::eq(*peer, connector));
    match (peers.next(), peers.next()) {
        (Some(peer), None) => Ok(peer),
        _ => Err(format!(
            "mate key '{key}' of panel face '{}' has no unique peer",
            connector.id
        )),
    }
}

fn check_panel_route_allocation<'f>(
    connector: &'f ConnectorDef,
    lookup: &PanelBalanceLookup<'_, 'f>,
) -> Result {
    let r4 = |message: String| InvariantViolation {
        invariant: check::R4_PANEL_BALANCE.name(),
        message,
    };
    let ConnectorId::PanelFace(face) = &connector.id else {
        return Ok(());
    };
    let Some(key) = connector.mate_key.as_deref() else {
        // Populated inventory without a cable is not an allocation.
        return Ok(());
    };
    let peer = (lookup.peer)(connector, key).map_err(r4)?;
    if matches!(peer.id, ConnectorId::PanelFace(_)) {
        // Trunk end: obligations originate only from route patches.
        return Ok(());
    }
    let panel = (lookup.panel)(&face.panel_path)
        .map_err(r4)?
        .ok_or_else(|| {
            r4(format!(
                "route-allocated panel face '{}' references unknown panel '{}'",
                connector.id, face.panel_path
            ))
        })?;
    let wiring = panel.wiring.as_ref().ok_or_else(|| {
        r4(format!(
            "unsupported: panel '{}' has no authoritative wiring, so the allocation \
             partner of route-allocated face '{}' is unknown",
            panel.id, connector.id
        ))
    })?;
    let front = panel.positions;
    let back = panel.effective_back_positions();
    let (capacity, opposite, partners) = match face.side {
        PanelSide::Front => (
            front,
            PanelSide::Back,
            wiring.map_front_to_back(face.position, front, back),
        ),
        PanelSide::Back => (
            back,
            PanelSide::Front,
            wiring.map_back_to_front_positions(face.position, front, back),
        ),
    };
    if face.position >= capacity {
        return Err(r4(format!(
            "route-allocated panel face '{}' is outside declared {} capacity {}",
            connector.id,
            face.side.as_str(),
            capacity
        )));
    }
    let partners = partners.map_err(|error| {
        r4(format!(
            "panel '{}' wiring cannot map route-allocated face '{}': {error}",
            panel.id, connector.id
        ))
    })?;
    for &position in &partners {
        let partner = ConnectorId::panel_face_at(&panel.id, position, opposite);
        if (lookup.face_allocated)(&partner).map_err(r4)? {
            return Ok(());
        }
    }
    Err(r4(format!(
        "panel '{}': route-allocated {} position {} (mate key '{}') has no allocated \
         {} termination at wired position(s) {:?}",
        panel.id,
        face.side.as_str(),
        face.position,
        key,
        opposite.as_str(),
        partners
    )))
}

/// R5: through-panel connections have exactly 3 legs (patch + trunk + patch).
pub fn assert_route_completeness(def: &FabricDef) -> Result {
    // Through-panel routes are represented as connector pairs with mate_keys.
    // Each through-panel cable should have exactly 2 connectors with the same mate_key
    // (one front, one back). The 3 legs are: source->panel_front, panel_front->panel_back
    // (internal), panel_back->destination. We verify the mate_key pairing.
    let mut mate_counts: HashMap<&str, usize> = HashMap::new();
    for connector in &def.connectors {
        if let Some(ref mk) = connector.mate_key {
            *mate_counts.entry(mk.as_str()).or_insert(0) += 1;
        }
    }
    for (mk, count) in &mate_counts {
        if *count != 2 {
            return fail(
                check::R5_ROUTE_COMPLETENESS.name(),
                format!(
                    "mate_key '{}': {} connectors (expected exactly 2)",
                    mk, count,
                ),
            );
        }
    }
    Ok(())
}

// ============================================================================
// C1-C7: Pipeline composition invariants (Gap 5)
// ============================================================================

/// Crossbar vertices and edges of fabric switches. NVLink envelopes get no
/// switch crossbar, matching the envelope rule lowering applies: a switch
/// whose typed auxiliary kind is NvSwitch, in a model with internal topology
/// or carrying the reserved `nvlink` tier. A tier name alone never decides.
fn switch_crossbar_stats(def: &FabricDef) -> (u64, u64) {
    let mut vertices = 0_u64;
    let mut edges = 0_u64;

    for sw in def
        .switches
        .iter()
        .chain(def.groups.iter().flat_map(|g| &g.switches))
    {
        if (def.internal_topology.is_some() || sw.tier == "nvlink")
            && def.auxiliary_switch_kinds.get(&sw.path)
                == Some(&fabric_model::schema::NodeKind::NvSwitch)
        {
            continue;
        }
        let port_count = if sw.ports.is_empty() {
            sw.num_ports as u64
        } else {
            sw.ports.len() as u64
        };
        if port_count >= 2 {
            vertices += 1;
            edges += port_count;
        }
    }

    (vertices, edges)
}

fn compute_crossbar_stats(def: &FabricDef) -> (u64, u64) {
    let mut vertices = 0_u64;
    let mut edges = 0_u64;

    for compute in def
        .computes
        .iter()
        .chain(def.groups.iter().flat_map(|g| &g.computes))
    {
        if def.internal_topology.is_some() && !compute.nvlink_ports.is_empty() {
            continue;
        }
        let port_count = (compute.ports.len() + compute.nvlink_ports.len()) as u64;
        if compute.num_nvlink_ports > 0 && port_count >= 2 {
            vertices += 1;
            edges += port_count;
        }
    }

    (vertices, edges)
}

/// Independent oracle over declared chip forwarding and external bindings.
fn component_forwarding_stats(def: &FabricDef) -> (u64, u64) {
    let Some(view) = &def.internal_topology else {
        return (0, 0);
    };
    let mut vertices = 0;
    let mut edges = 0;
    for instance in &view.instances {
        for component in &instance.topology.components {
            // The crossbar of an NVLink chip. Any other part that forwards is joined by the
            // internal graph's hub, which `internal_topology_vertices` counts.
            if !component.is_nvlink_chip() {
                continue;
            }
            let ports = instance
                .bindings
                .iter()
                .filter(|b| b.endpoint.component == component.id)
                .count() as u64;
            if ports >= 2 {
                vertices += 1;
                edges += ports;
            }
        }
    }
    (vertices, edges)
}

/// Expected graph vertices after engine GraphIR lowering adds synthetic crossbars.
pub fn expected_graph_vertex_count(def: &FabricDef) -> u64 {
    let (switch_crossbar_vertices, _) = switch_crossbar_stats(def);
    let (compute_crossbar_vertices, _) = compute_crossbar_stats(def);
    let (component_vertices, _) = component_forwarding_stats(def);
    def.count_vertices()
        + switch_crossbar_vertices
        + compute_crossbar_vertices
        + component_vertices
        + internal_topology_vertices(def)
}

/// Vertices the internal topology adds to the graph: its terminals and net hubs
/// (RT-ARCH-799). A model whose internal topology is not well formed adds none; the
/// edge count and the topology check report it.
fn internal_topology_vertices(def: &FabricDef) -> u64 {
    def.internal_graph().map_or(0, |rows| rows.vertex_count())
}

/// Expected graph edges after engine GraphIR lowering adds synthetic crossbar stars.
///
/// Connector-backed counting fails on a connector type the catalog cannot
/// resolve (RT-ARCH-766) instead of silently counting zero.
pub fn expected_graph_edge_count(def: &FabricDef) -> std::result::Result<u64, String> {
    let (_, switch_crossbar_edges) = switch_crossbar_stats(def);
    let (_, compute_crossbar_edges) = compute_crossbar_stats(def);
    let (_, component_edges) = component_forwarding_stats(def);
    let internal_edges = def.internal_graph()?.edge_count();
    // GraphIR lowering chooses its physical source by declaration presence,
    // not by the resulting strand sum. An explicit nonempty `connections`
    // table therefore suppresses connector-backed fallback even when every
    // declared connection has zero strands.
    let physical_edges = if def.connections.is_empty() {
        def.count_edges()?
    } else {
        def.connections
            .iter()
            .map(|connection| u64::from(connection.positions))
            .sum()
    };
    Ok(physical_edges
        + switch_crossbar_edges
        + compute_crossbar_edges
        + component_edges
        + internal_edges
        + def
            .internal_topology
            .as_ref()
            .map_or(0, |v| v.logical_links.len() as u64))
}

/// C1: graph vertex count matches FabricDef ports plus synthetic crossbars.
pub fn assert_vertex_count(def: &FabricDef, graph: &FabricGraph) -> Result {
    let expected = expected_graph_vertex_count(def);
    let actual = graph.num_vertices();
    if actual != expected {
        return fail(
            check::C1_VERTEX_COUNT.name(),
            format!(
                "graph has {} vertices, FabricDef expects {}",
                actual, expected,
            ),
        );
    }
    Ok(())
}

/// C2: graph edge count matches FabricDef strands plus synthetic crossbar stars.
pub fn assert_edge_count(def: &FabricDef, graph: &FabricGraph) -> Result {
    let expected = match expected_graph_edge_count(def) {
        Ok(expected) => expected,
        Err(error) => {
            return fail(
                check::C2_EDGE_COUNT.name(),
                format!("FabricDef edge count cannot be derived: {error}"),
            )
        }
    };
    let actual = graph.num_edges();
    if actual != expected {
        return fail(
            check::C2_EDGE_COUNT.name(),
            format!("graph has {} edges, FabricDef expects {}", actual, expected,),
        );
    }
    Ok(())
}

/// C3: every compute reaches every other compute via undirected connectivity.
///
/// Uses BFS from the first compute vertex to check full connectivity.
/// For undirected graphs, single-source BFS suffices to verify the compute tier
/// is fully connected (O(V+E) complexity).
///
/// Returns Ok(()) if:
/// - No computes exist in the fabric
/// - All computes are reachable from the first compute
///
/// Returns Err if any compute is unreachable from the first compute
/// (indicating the fabric is partitioned at the compute tier).
pub fn assert_full_reachability(graph: &FabricGraph) -> Result {
    let computes: Vec<u32> = graph
        .vertices_in_tier(Tier::Compute)
        .map(|v| v.index())
        .collect();

    // If no computes, trivially satisfied
    let Some(&first) = computes.first() else {
        return Ok(());
    };

    // Run BFS from first compute
    let reached = bfs_reachable(graph, first);

    // Check if all computes are reachable
    if let Some(unreached) = computes
        .iter()
        .copied()
        .find(|v| !reached.reachable.contains(*v))
    {
        let unreached_path = graph
            .vertex(unreached)
            .map(|v| v.path().to_string())
            .unwrap_or_else(|| "<unknown>".to_string());
        let first_path = graph
            .vertex(first)
            .map(|v| v.path().to_string())
            .unwrap_or_else(|| "<unknown>".to_string());

        return fail(
            "C3",
            format!(
                "compute vertex {} is not reachable from compute vertex {}; \
                 fabric is partitioned — check tier wiring",
                unreached_path, first_path
            ),
        );
    }

    Ok(())
}

/// C7: declared compute NICs retain their type and exact physical strand adjacency.
/// Synthetic forwarding edges are excluded using typed crossbar endpoints.
pub fn assert_nic_coverage_graph(def: &FabricDef, graph: &FabricGraph) -> Result {
    assert_nic_coverage(def).map_err(|v| InvariantViolation {
        invariant: check::C7_NIC_COVERAGE_GRAPH.name(),
        message: v.message,
    })?;
    let nic_paths: BTreeSet<&str> = def
        .computes
        .iter()
        .chain(def.groups.iter().flat_map(|group| &group.computes))
        .flat_map(|compute| compute.ports.iter().map(|port| port.path.as_str()))
        .collect();
    for path in &nic_paths {
        let Some(vertex) = graph.vertex_by_path(path) else {
            return fail(
                check::C7_NIC_COVERAGE_GRAPH.name(),
                format!("compute NIC {path} is missing from graph"),
            );
        };
        if vertex.node_type() != fabric_graph::NodeType::ComputeNic {
            return fail(
                check::C7_NIC_COVERAGE_GRAPH.name(),
                format!("compute NIC {path} has graph type {:?}", vertex.node_type()),
            );
        }
    }

    fn pair(a: &str, b: &str) -> (String, String) {
        if a <= b {
            (a.to_owned(), b.to_owned())
        } else {
            (b.to_owned(), a.to_owned())
        }
    }

    let mut expected = BTreeMap::<(String, String), u64>::new();
    for connection in &def.connections {
        if nic_paths.contains(connection.src_path.as_str())
            || nic_paths.contains(connection.dst_path.as_str())
        {
            *expected
                .entry(pair(&connection.src_path, &connection.dst_path))
                .or_default() += u64::from(connection.positions);
        }
    }
    let mut actual = BTreeMap::<(String, String), u64>::new();
    for edge in graph.edges() {
        let Some((a, b)) = edge.endpoints() else {
            return fail(
                check::C7_NIC_COVERAGE_GRAPH.name(),
                "graph edge has unresolved endpoints".into(),
            );
        };
        if a.node_type() == fabric_graph::NodeType::CrossbarPort
            || b.node_type() == fabric_graph::NodeType::CrossbarPort
        {
            continue;
        }
        // Strand adjacency is physical cable adjacency. An internal link or a forwarding
        // edge may end on a NIC's vertex (the vertex a chip terminal merges into), and is
        // not a strand.
        if edge.relation() != fabric_graph::EdgeRelation::PhysicalCable {
            continue;
        }
        if nic_paths.contains(a.path()) || nic_paths.contains(b.path()) {
            *actual.entry(pair(a.path(), b.path())).or_default() += 1;
        }
    }
    if expected != actual {
        return fail(
            check::C7_NIC_COVERAGE_GRAPH.name(),
            format!(
                "graph NIC strand edges differ from declared connections; expected differences {:?}; actual differences {:?}",
                expected.iter().filter(|(key, count)| actual.get(*key) != Some(*count)).take(3).collect::<Vec<_>>(),
                actual.iter().filter(|(key, count)| expected.get(*key) != Some(*count)).take(3).collect::<Vec<_>>(),
            ),
        );
    }
    Ok(())
}

// ============================================================================
// Shared-index FabricDef invariant runner
// ============================================================================

/// Whether the checks that need a network apply: they do exactly when the
/// design declares one. The reachability domains are validated first, including
/// for direct callers.
fn external_network_declared(
    def: &FabricDef,
    invariant: &'static str,
) -> std::result::Result<bool, InvariantViolation> {
    def.validate_required_reachability_domains()
        .map_err(|message| InvariantViolation { invariant, message })?;
    Ok(def.declares_external_network())
}

/// E7: what the design declares is nonempty. Declared switches, panels or
/// connectors need cabling; a design that declares none has no output to
/// require.
fn assert_non_empty_fabric(def: &FabricDef) -> Result {
    if external_network_declared(def, check::E7_NON_EMPTY_OUTPUT.name())? {
        if let Some(view) = &def.internal_topology {
            if !view.logical_links.is_empty() {
                view.validate_fabric(def)
                    .map_err(|message| InvariantViolation {
                        invariant: check::E7_NON_EMPTY_OUTPUT.name(),
                        message,
                    })?;
                return Ok(());
            }
        }
        // A conductor is a connection at every scale (RT-ARCH-992).
        if !def.conductor_ends().is_empty() {
            return Ok(());
        }
        assert_non_empty_output(&def.connections)
    } else {
        Ok(())
    }
}

fn checked_connector_length_cm(
    connector: &ConnectorDef,
    invariant: &'static str,
) -> std::result::Result<Option<fabric_model::Length>, InvariantViolation> {
    exact_authored_connector_length(connector).map_err(|error| InvariantViolation {
        invariant,
        message: error.to_string(),
    })
}

fn checked_mate_pair_length_cm(
    mate_key: &str,
    first: &ConnectorDef,
    second: &ConnectorDef,
    invariant: &'static str,
) -> std::result::Result<Option<fabric_model::Length>, InvariantViolation> {
    exact_authored_pair_length(first, second).map_err(|error| InvariantViolation {
        invariant,
        message: format!("mate_key '{mate_key}': {error}"),
    })
}

#[derive(Default)]
struct PreparedR1RouteFacts {
    segment_count: usize,
    source_patch_count: usize,
    destination_patch_count: usize,
    missing_source_patch_length: bool,
    missing_trunk_length: bool,
    missing_destination_patch_length: bool,
    total_length: fabric_model::Length,
    length_sum_overflow: bool,
}

impl PreparedR1RouteFacts {
    fn observe(&mut self, segment: ValidatedPhysicalCableSegment<'_>) {
        self.segment_count += 1;
        let missing = segment.length.is_none();
        match segment.role {
            PhysicalCableRole::PatchSrc => {
                self.source_patch_count += 1;
                self.missing_source_patch_length |= missing;
            }
            PhysicalCableRole::Trunk => self.missing_trunk_length |= missing,
            PhysicalCableRole::PatchDst => {
                self.destination_patch_count += 1;
                self.missing_destination_patch_length |= missing;
            }
            PhysicalCableRole::Direct | PhysicalCableRole::Patch => {
                unreachable!("R1 facts accept only R1 cable roles")
            }
        }
        if let Some(length) = segment.length {
            if !self.length_sum_overflow {
                match self.total_length.checked_add(length) {
                    Some(total) => self.total_length = total,
                    None => self.length_sum_overflow = true,
                }
            }
        }
    }
}

fn prepared_route_formula_violations<E>(
    connection: &ConnectionDef,
    route: ValidatedPhysicalRouteView<'_>,
    mut observe_segment: impl FnMut(ValidatedPhysicalCableSegment<'_>) -> std::result::Result<(), E>,
) -> std::result::Result<(Option<InvariantViolation>, Option<InvariantViolation>), E> {
    let diagnostic_route = route;
    let mut r1_facts = PreparedR1RouteFacts::default();
    let mut first_r2_violation = None;
    for segment in route.cable_segments() {
        observe_segment(segment)?;
        match segment.role {
            PhysicalCableRole::PatchSrc
            | PhysicalCableRole::Trunk
            | PhysicalCableRole::PatchDst => r1_facts.observe(segment),
            PhysicalCableRole::Direct if first_r2_violation.is_none() => {
                first_r2_violation = prepared_r2_segment_violation(connection, segment);
            }
            PhysicalCableRole::Direct | PhysicalCableRole::Patch => {}
        }
    }
    Ok((
        prepared_r1_route_violation(connection, r1_facts, diagnostic_route),
        first_r2_violation,
    ))
}

thread_local! {
    static FORMULA_TRAVERSALS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many times the calling thread has traversed every physical route for R1 and R2. One run
/// of the invariants traverses once and answers both (RT-ARCH-760); a guard reads this before
/// and after.
pub fn route_formula_traversals() -> usize {
    FORMULA_TRAVERSALS.with(|count| count.get())
}

/// The R1 and R2 answers of one traversal of every physical route, computed on first use and
/// shared by both checks of one invariant run.
#[derive(Default)]
struct StreamedFormulas(std::cell::OnceCell<StreamedFormulaViolations>);

struct StreamedFormulaViolations {
    first_r1_violation: Option<InvariantViolation>,
    first_r2_violation: Option<InvariantViolation>,
    /// The traversal's failure, rendered, since an `anyhow::Error` cannot be shared.
    traversal: std::result::Result<(), String>,
}

impl StreamedFormulas {
    fn get(
        &self,
        fabric: &FabricDef,
        catalog: &BTreeMap<String, ConnectorSpec>,
    ) -> &StreamedFormulaViolations {
        self.0.get_or_init(|| {
            let (first_r1_violation, first_r2_violation, traversal) =
                collect_streamed_formula_violations(fabric, catalog);
            StreamedFormulaViolations {
                first_r1_violation,
                first_r2_violation,
                traversal: traversal.map_err(|error| format!("{error:#}")),
            }
        })
    }
}

fn collect_streamed_formula_violations(
    fabric: &FabricDef,
    catalog: &BTreeMap<String, ConnectorSpec>,
) -> (
    Option<InvariantViolation>,
    Option<InvariantViolation>,
    anyhow::Result<()>,
) {
    FORMULA_TRAVERSALS.with(|count| count.set(count.get() + 1));
    let mut first_r1_violation = None;
    let mut first_r2_violation = None;
    let traversal =
        visit_validated_physical_routes_with_catalog(fabric, catalog, |_, connection, route| {
            let (r1_violation, r2_violation) =
                prepared_route_formula_violations(connection, route, |_| {
                    Ok::<(), anyhow::Error>(())
                })?;
            if first_r1_violation.is_none() {
                first_r1_violation = r1_violation;
            }
            if first_r2_violation.is_none() {
                first_r2_violation = r2_violation;
            }
            Ok(())
        })
        .map(|_| ());
    (first_r1_violation, first_r2_violation, traversal)
}

fn prepared_r1_route_violation(
    connection: &ConnectionDef,
    facts: PreparedR1RouteFacts,
    route: ValidatedPhysicalRouteView<'_>,
) -> Option<InvariantViolation> {
    // An explicitly unknown length (RT-ARCH-794) has no sum to check.
    if facts.segment_count == 0 || connection.length_nm.is_none() {
        return None;
    }
    let missing = |segment: &str| InvariantViolation {
        invariant: check::R1_THROUGH_PANEL_LENGTH.name(),
        message: format!(
            "through-panel connection '{}' -> '{}': traced {segment} cable is missing length",
            connection.src_path, connection.dst_path,
        ),
    };
    if facts.source_patch_count == 0 || facts.missing_source_patch_length {
        return Some(missing("source patch"));
    }
    if facts.destination_patch_count == 0 || facts.missing_destination_patch_length {
        return Some(missing("destination patch"));
    }
    if facts.missing_trunk_length {
        return Some(missing("trunk"));
    }
    if facts.length_sum_overflow {
        return Some(InvariantViolation {
            invariant: check::R1_THROUGH_PANEL_LENGTH.name(),
            message: format!(
                "through-panel connection '{}' -> '{}': segment length sum overflows u32",
                connection.src_path, connection.dst_path,
            ),
        });
    }
    if connection.length_nm == Some(facts.total_length) {
        None
    } else {
        let traced_segments = format_prepared_r1_segment_sum(route);
        Some(InvariantViolation {
            invariant: check::R1_THROUGH_PANEL_LENGTH.name(),
            message: format!(
                "through-panel connection '{}' -> '{}': length {} != traced segments {} = {}",
                connection.src_path,
                connection.dst_path,
                connection.length_nm.expect("unknown lengths return early"),
                traced_segments,
                facts.total_length,
            ),
        })
    }
}

fn format_prepared_r1_segment_sum(route: ValidatedPhysicalRouteView<'_>) -> String {
    use std::fmt::Write as _;

    let mut rendered = String::new();
    for segment in route.cable_segments() {
        if !matches!(
            segment.role,
            PhysicalCableRole::PatchSrc | PhysicalCableRole::Trunk | PhysicalCableRole::PatchDst
        ) {
            continue;
        }
        let length = segment
            .length
            .expect("R1 mismatch rendering follows exact length preflight");
        if !rendered.is_empty() {
            rendered.push_str(" + ");
        }
        write!(&mut rendered, "{length}").expect("writing to String cannot fail");
    }
    rendered
}

fn prepared_r2_segment_violation(
    connection: &ConnectionDef,
    segment: ValidatedPhysicalCableSegment<'_>,
) -> Option<InvariantViolation> {
    if connection.length_nm == Some(fabric_model::Length::ZERO)
        || segment.role != PhysicalCableRole::Direct
    {
        return None;
    }
    let Some(connection_length) = connection.length_nm else {
        // RT-ARCH-794: an unknown connection length must not hide a known cable.
        return segment.length.map(|length| InvariantViolation {
            invariant: check::R2_DIRECT_LENGTH.name(),
            message: format!(
                "direct connection '{}' -> '{}': length is unknown but traced cable '{}' is {}",
                connection.src_path, connection.dst_path, segment.mate_key, length,
            ),
        });
    };
    match segment.length {
        Some(length) if length == connection_length => None,
        Some(length) => Some(InvariantViolation {
            invariant: check::R2_DIRECT_LENGTH.name(),
            message: format!(
                "direct connection '{}' -> '{}': traced cable '{}' length {} != connection \
                 length {}",
                connection.src_path,
                connection.dst_path,
                segment.mate_key,
                length,
                connection_length,
            ),
        }),
        None => Some(InvariantViolation {
            invariant: check::R2_DIRECT_LENGTH.name(),
            message: format!(
                "direct connection '{}' -> '{}': traced cable '{}' is missing length",
                connection.src_path, connection.dst_path, segment.mate_key,
            ),
        }),
    }
}

// ============================================================================
// Batch runners
// ============================================================================

/// Run all cable routing invariants (R1-R5) using one caller-selected catalog.
pub fn check_cable_routing_invariants(
    def: &FabricDef,
    connector_catalog: &BTreeMap<String, ConnectorSpec>,
) -> Vec<InvariantViolation> {
    let mut violations = Vec::new();
    let formulas = StreamedFormulas::default();
    for invariant in FabricDefInvariantCheck::ROUTING {
        invariant.record(
            invariant.run_with_catalog(def, connector_catalog, &formulas),
            &mut violations,
        );
    }
    violations
}

/// Run all applicable invariants on a FabricDef (E1-E4, E6-E8, MK1-MK6, R1-R5).
/// Used by computwin validate and diag corpus tests.
pub fn check_all_fabricdef_invariants(
    def: &FabricDef,
    connector_catalog: &BTreeMap<String, ConnectorSpec>,
) -> Vec<InvariantViolation> {
    let mut violations = Vec::new();
    let formulas = StreamedFormulas::default();
    for invariant in FabricDefInvariantCheck::ALL {
        invariant.record(
            invariant.run_with_catalog(def, connector_catalog, &formulas),
            &mut violations,
        );
    }
    violations
}

// ============================================================================
// Helpers
// ============================================================================

/// Mate groups in key order, so the first reported offender is stable.
fn connectors_by_mate_key(def: &FabricDef) -> BTreeMap<&str, Vec<&ConnectorDef>> {
    let mut groups: BTreeMap<&str, Vec<&ConnectorDef>> = BTreeMap::new();
    for connector in &def.connectors {
        if let Some(mate_key) = connector.mate_key.as_deref() {
            groups.entry(mate_key).or_default().push(connector);
        }
    }
    groups
}

#[cfg(test)]
mod nic_coverage_order_tests {
    use super::*;
    use fabric_model::{ComputeDef, GroupDef, PortDef, SwitchDef};

    fn compute(path: &str, ports: u32) -> ComputeDef {
        ComputeDef {
            name: path.into(),
            path: path.into(),
            num_nics: ports,
            ports: (0..ports)
                .map(|index| PortDef {
                    index,
                    path: format!("{path}/nic{index}"),
                    direction: Default::default(),
                })
                .collect(),
            ..ComputeDef::default()
        }
    }

    /// E2's examples are the first five uncovered NICs in the model's record order (computes,
    /// then group computes, each in port order), whatever order a hash container gives. The
    /// paths run backwards in the alphabet, so the record order is not the sorted order either.
    #[test]
    fn nic_coverage_examples_follow_record_order() {
        let mut def = FabricDef::default();
        def.switches.push(SwitchDef::default());
        for node in (0..20).rev() {
            def.computes.push(compute(&format!("top/node{node:02}"), 2));
        }
        let mut group = GroupDef::default();
        for node in (0..20).rev() {
            group
                .computes
                .push(compute(&format!("grp/node{node:02}"), 2));
        }
        def.groups.push(group);
        let message = assert_nic_coverage(&def).unwrap_err().message;
        assert_eq!(
            message,
            "80 compute NICs not in any connection: [\"top/node19/nic0\", \"top/node19/nic1\", \
             \"top/node18/nic0\", \"top/node18/nic1\", \"top/node17/nic0\"]"
        );
    }
}
