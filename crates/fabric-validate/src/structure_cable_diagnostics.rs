//! Bounded reach diagnostics for standalone structure sources.
//!
//! Every connector-backed two-ended cable and every strand-form cable
//! assembly is compared with the shared straight-line reach index
//! ([`fabric_model::cable_reach`], RT-ARCH-754). An exact span between two
//! authored connector positions is an assessment. A rack-envelope lower bound
//! can only prove under-reach: a met bound is reported as `bounded` and stays
//! unassessed, so the check passes only when every cable has an exact span
//! within its stock. A cable end that cannot be located, including one whose
//! own authored position is unusable, is that cable's unknown geometry. A
//! connector position outside the placed envelope of the rack holding its
//! bound equipment contradicts the authored geometry and fails the check.
//! Only index- and hierarchy-level errors leave the whole fabric unassessed.
//! Route traversal errors belong to the R1/R2 invariants.
//! A native design has no checked connector-catalog authority here, so this
//! check deliberately emits only diagnostic results.

use crate::{CheckDescriptor, CheckResult, CheckSeverity, PipelineStage};
#[cfg(test)]
use fabric_analysis::cable_reach::over_budget;
pub use fabric_analysis::cable_reach::{
    estimated_cable_count, summarize_cable_length_feasibility, summarize_composed_cable_reach,
    MAX_ASSESSED_CABLES,
};
use fabric_analysis::check_summary::CableReachSummary;
use fabric_model::FabricDef;

/// Identity of the bounded modeled cable-reach diagnostic.
pub const CABLE_LENGTH_FEASIBILITY_CHECK: CheckDescriptor =
    CheckDescriptor::new("verify.CableLengthFeasibility", PipelineStage::Graph);

const SOURCE: &str =
    "fabric_verify::structure_cable_diagnostics::diagnose_structure_cable_length_feasibility";
fn bounded_text(value: &str, max_chars: usize) -> String {
    let Some((end, _)) = value.char_indices().nth(max_chars) else {
        return value.to_owned();
    };
    format!("{}…", &value[..end])
}

/// The over-budget row, for the tests that pin the budget.
#[cfg(test)]
fn budget_result(connector_end_count: usize, strand_assembly_count: usize) -> Option<CheckResult> {
    over_budget(connector_end_count, strand_assembly_count)
        .map(|summary| word_cable_length_feasibility(&summary))
}

/// Compare each physical cable's authored stock with its straight-line
/// lower bound from the shared reach index. The report retains only counts
/// and the first example, not one row per cable.
pub fn diagnose_structure_cable_length_feasibility(fabric: &FabricDef) -> CheckResult {
    word_cable_length_feasibility(&summarize_cable_length_feasibility(fabric))
}

/// The row of a cable-reach summary: nothing but the summary is read.
pub fn word_cable_length_feasibility(summary: &CableReachSummary) -> CheckResult {
    let descriptor = CABLE_LENGTH_FEASIBILITY_CHECK;
    let facts = match summary {
        CableReachSummary::OverBudget {
            connector_end_count,
            estimated_cables,
            budget,
        } => {
            return descriptor
                .fail(
                    CheckSeverity::Warning,
                    format!(
                        "modeled cable reach was not assessed for {estimated_cables} physical cable(s): exceeds the {budget}-cable diagnostic budget"
                    ),
                )
                .with_details(serde_json::json!({
                    "source": SOURCE,
                    "evidence_mode": "diagnostic_structure",
                    "connector_end_count": connector_end_count,
                    "estimated_cable_count": estimated_cables,
                    "assessed_cable_count": 0,
                    "under_reach_cable_count": 0,
                    "unassessed_cable_count": estimated_cables,
                    "assessment_budget_cable_count": budget,
                    "reason": "diagnostic_budget_exceeded",
                }));
        }
        CableReachSummary::CouldNot {
            error,
            unassessed_cable_count,
        } => {
            return descriptor
                .fail(
                    CheckSeverity::Warning,
                    format!(
                        "modeled cable reach could not be assessed: {}",
                        bounded_text(error, 512)
                    ),
                )
                .with_details(serde_json::json!({
                    "source": SOURCE,
                    "evidence_mode": "diagnostic_structure",
                    "assessed_cable_count": 0,
                    "under_reach_cable_count": 0,
                    "unassessed_cable_count": unassessed_cable_count,
                }));
        }
        CableReachSummary::Assessed(facts) => facts,
    };
    let assessed = facts.assessed;
    let under_reach = facts.under_reach;
    let unassessed = facts.unassessed;
    let contradicted_geometry = facts.contradicted_geometry;
    let total_cables = facts.physical_cable_count;
    let counts = serde_json::json!({
        "source": SOURCE,
        "evidence_mode": "diagnostic_structure",
        "physical_cable_count": total_cables,
        "assembly_cable_count": facts.assembly_cable_count,
        "assessed_cable_count": assessed,
        "under_reach_cable_count": under_reach,
        "unassessed_cable_count": unassessed,
        "exact_position_assessed_cable_count": facts.exact_position_assessed,
        "rack_envelope_under_reach_cable_count": facts.rack_envelope_under_reach,
        "rack_envelope_bounded_cable_count": facts.rack_envelope_bounded,
        "unknown_stock_cable_count": facts.unknown_stock,
        "unknown_geometry_cable_count": facts.unknown_geometry,
        "contradicted_geometry_cable_count": contradicted_geometry,
    });
    let location = facts
        .single_mate_key
        .clone()
        .map(crate::TopologyLocation::MateKey);
    let locate = |check: CheckResult| match &location {
        Some(location) => check.with_native_location(location.clone()),
        None => check,
    };
    let summary = format!(
        "modeled cable reach: {assessed} assessed, {under_reach} under stock length, {contradicted_geometry} with contradictory geometry, {unassessed} unassessed ({} rack-envelope bounded)",
        facts.rack_envelope_bounded
    );
    if let Some(example) = &facts.first_contradicted {
        return locate(
            descriptor
                .fail(CheckSeverity::Warning, format!("{summary}; {example}"))
                .with_details(counts),
        );
    }
    if let Some(example) = &facts.first_under_reach {
        return locate(
            descriptor
                .fail(CheckSeverity::Warning, format!("{summary}; {example}"))
                .with_details(counts),
        );
    }
    if let Some(example) = &facts.first_unassessed {
        // RT-ARCH-808 finding 36: nothing placed (no rack, no position) leaves nothing to assess
        // against; that is information, not a warning.
        if !facts.any_located && facts.no_racks {
            return locate(
                descriptor
                    .fail(
                        CheckSeverity::Info,
                        format!(
                            "the design has no placement to assess cable reach against: {unassessed} cable(s) unassessed, none of their ends has a position and there are no racks; {example}. To assess a cable, give both its ends a position: RT_CONNECTOR_POSITION_MM on the device pins (the world specification then needs a physical_context), or RT_POSITION_MM on the racks that hold the devices (the rack specification gives the envelope). In constraints.tcl, for example: set_property RT_POSITION_MM {{0 0 0}} [get_cells rack0]  or  set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/left/uplink]  (millimetres, {{x y z}})"
                        ),
                    )
                    .with_details(counts),
            );
        }
        // RT-ARCH-808 finding 34: a warning that authoring can clear says what clears it.
        return locate(
            descriptor
                .fail(
                    CheckSeverity::Warning,
                    format!(
                        "{summary}; {example}. To assess a cable, give both its ends a position: RT_CONNECTOR_POSITION_MM on the device pins (the world specification then needs a physical_context), or RT_POSITION_MM on the racks that hold the devices (the rack specification gives the envelope). In constraints.tcl, for example: set_property RT_POSITION_MM {{0 0 0}} [get_cells rack0]  or  set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/left/uplink]  (millimetres, {{x y z}})"
                    ),
                )
                .with_details(counts),
        );
    }
    if total_cables == 0 && facts.has_connections {
        return descriptor
            .fail(
                CheckSeverity::Warning,
                "logical connections have no validated connector-backed cable reach evidence",
            )
            .with_details(counts);
    }
    descriptor
        .pass(format!(
            "{assessed} modeled physical cable(s) have authored stock at least their exact straight-line connector span; routing and slack are unassessed"
        ))
        .with_details(counts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ValidationReport;
    use fabric_analysis::check_summary::ComposedCableReach;
    use fabric_model::connector_id::ConnectorId;
    use fabric_model::{CableMedium, ConnectorDef, Length, PositionDef};

    fn diagnose(fabric: &FabricDef) -> CheckResult {
        diagnose_structure_cable_length_feasibility(fabric)
    }

    fn node(
        path: &str,
        parent: Option<&str>,
        kind: fabric_model::schema::NodeKind,
        order: u32,
    ) -> fabric_model::GraphHierarchyNodeDef {
        fabric_model::GraphHierarchyNodeDef {
            local_id: path.rsplit('/').next().unwrap().into(),
            path: path.into(),
            parent_path: parent.map(Into::into),
            kind,
            logical_plane_ordinal: None,
            sibling_order: order,
            traversal_order: order,
        }
    }

    fn cable_end(key: &str, port: &str, length_m: f64) -> ConnectorDef {
        ConnectorDef {
            authored_cable_id: None,
            id: ConnectorId::parse(&format!("{key}/{port}")),
            connector_type: "Mpo8".to_string(),
            bind_port: Some(port.to_string()),
            parent: None,
            parent_index: None,
            position: None,
            mate_key: Some(key.to_string()),
            bundle_name: None,
            label: None,
            label_positions: None,
            length_m: Some(length_m),
            part: None,
            medium: Some(CableMedium::Fiber),
        }
    }

    /// Two placed 600 x 1000 x 2000 mm racks `a` and `b`, `b_x` mm apart,
    /// each holding one switch, and one 30 m cable between the switches.
    fn two_rack_fabric(b_x: i64) -> FabricDef {
        use fabric_model::schema::NodeKind;
        let dimension = |value| std::num::NonZeroU64::new(value).unwrap();
        let mut fabric = FabricDef::new("two-racks");
        fabric.graph_hierarchy = vec![
            node("a", None, NodeKind::Rack, 0),
            node("a/sw", Some("a"), NodeKind::Switch, 1),
            node("b", None, NodeKind::Rack, 2),
            node("b/sw", Some("b"), NodeKind::Switch, 3),
        ];
        for (rack, x) in [("a", 0), ("b", b_x)] {
            fabric.switches.push(fabric_model::SwitchDef {
                name: format!("{rack}/sw"),
                path: format!("{rack}/sw"),
                ports: (0..2)
                    .map(|index| fabric_model::PortDef {
                        index,
                        path: format!("{rack}/sw/p{index}"),
                        direction: fabric_model::PortDirection::Down,
                    })
                    .collect(),
                ..fabric_model::SwitchDef::default()
            });
            fabric.racks.push(fabric_model::RackDef {
                id: rack.into(),
                row: None,
                position: None,
                position_3d: Some(PositionDef {
                    x: x as f64 / 1000.0,
                    y: 0.0,
                    z: 0.0,
                }),
                rack_type: "rack".into(),
                template: None,
                part: None,
                rotation_udeg: None,
                orientation: None,
                envelope_mm: Some(fabric_model::RackEnvelopeMm {
                    width_mm: dimension(600),
                    depth_mm: dimension(1000),
                    height_mm: dimension(2000),
                }),
            });
        }
        fabric.connectors = vec![
            cable_end("uplink", "a/sw/p0", 30.0),
            cable_end("uplink", "b/sw/p0", 30.0),
        ];
        fabric
    }

    fn count(result: &CheckResult, key: &str) -> u64 {
        result.details.as_ref().unwrap()[key]
            .as_u64()
            .unwrap_or_else(|| panic!("{key}: {:?}", result.details))
    }

    /// RT-ARCH-754: a rack-envelope bound proves only under-reach. A met
    /// bound is reported as bounded and stays unassessed.
    #[test]
    fn rack_envelope_bounds_prove_only_under_reach() {
        let met = diagnose(&two_rack_fabric(10_000));
        assert!(!met.passed, "a met envelope bound is not an assessment");
        assert_eq!(met.severity, CheckSeverity::Warning);
        assert_eq!(count(&met, "assessed_cable_count"), 0);
        assert_eq!(count(&met, "rack_envelope_bounded_cable_count"), 1);
        assert_eq!(count(&met, "unassessed_cable_count"), 1);
        assert!(
            met.message.contains("rack-envelope lower bound") && met.message.contains("unknown"),
            "{}",
            met.message
        );

        let far = diagnose(&two_rack_fabric(200_000));
        assert!(!far.passed);
        assert_eq!(count(&far, "assessed_cable_count"), 1);
        assert_eq!(count(&far, "under_reach_cable_count"), 1);
        assert_eq!(count(&far, "rack_envelope_under_reach_cable_count"), 1);
        assert!(
            far.message
                .contains("needs at least 197.667619242 m but has 30 m"),
            "{}",
            far.message
        );
    }

    /// RT-ARCH-808 finding 36: a design with nothing placed has nothing to assess against; that
    /// is information, not a warning. A partly placed design still warns.
    #[test]
    fn an_unplaced_design_is_information_and_a_partly_placed_one_warns() {
        let mut unplaced = two_rack_fabric(10_000);
        unplaced.racks.clear();
        let result = diagnose(&unplaced);
        assert!(!result.passed);
        assert_eq!(result.severity, CheckSeverity::Info, "{}", result.message);
        assert!(
            result.message.contains("no placement"),
            "{}",
            result.message
        );
        assert_eq!(count(&result, "assessed_cable_count"), 0);
        assert_eq!(count(&result, "unassessed_cable_count"), 1);

        let mut partly = two_rack_fabric(10_000);
        partly.racks.truncate(1);
        let result = diagnose(&partly);
        assert_eq!(
            result.severity,
            CheckSeverity::Warning,
            "{}",
            result.message
        );
    }

    /// RT-ARCH-754: strand-form assemblies are physical cables; membership
    /// assemblies are counted through their member cables.
    #[test]
    fn cable_assemblies_are_counted_and_assessed() {
        use fabric_model::cable_assembly::{
            AssemblyMember, AssemblyPosition, AssemblyStrand, AssemblyTerminalRole,
            AssemblyTermination, CableAssemblyDef, CableAssemblyTerminal,
            CABLE_ASSEMBLY_SCHEMA_VERSION,
        };
        let mut fabric = two_rack_fabric(20_000);
        let terminal = |id: &str, role, port: &str| CableAssemblyTerminal {
            id: id.into(),
            role,
            connector_type: Some("Mpo8".into()),
            positions: 2,
            termination: AssemblyTermination::Mated {
                bind_port: port.into(),
                lane_ports: Vec::new(),
            },
        };
        let strand = |position| AssemblyStrand {
            a: AssemblyPosition {
                terminal: "common".into(),
                position,
            },
            b: AssemblyPosition {
                terminal: "branch".into(),
                position,
            },
        };
        fabric.cable_assemblies = vec![
            CableAssemblyDef {
                schema_version: CABLE_ASSEMBLY_SCHEMA_VERSION,
                id: "harness".into(),
                part: None,
                medium: CableMedium::Fiber,
                length_nm: Length::from_cm(300),
                terminals: vec![
                    terminal("common", AssemblyTerminalRole::Common, "a/sw/p1"),
                    terminal("branch", AssemblyTerminalRole::Branch, "b/sw/p1"),
                ],
                strands: vec![strand(0), strand(1)],
                members: Vec::new(),
            },
            CableAssemblyDef {
                schema_version: CABLE_ASSEMBLY_SCHEMA_VERSION,
                id: "bundle".into(),
                part: None,
                medium: CableMedium::Fiber,
                length_nm: None,
                terminals: Vec::new(),
                strands: Vec::new(),
                members: vec![AssemblyMember {
                    segment_cable_id: "uplink".into(),
                    a_terminal: "x".into(),
                    b_terminal: "y".into(),
                }],
            },
        ];
        let result = diagnose(&fabric);
        assert_eq!(count(&result, "physical_cable_count"), 2);
        assert_eq!(count(&result, "assembly_cable_count"), 1);
        assert_eq!(count(&result, "under_reach_cable_count"), 1);
        assert_eq!(count(&result, "rack_envelope_under_reach_cable_count"), 1);
        assert!(
            result.message.contains("cable assembly 'harness'"),
            "{}",
            result.message
        );
    }

    /// RT-ARCH-754 review: one cable whose own connector position cannot be
    /// read is that cable's unknown geometry, not a reason to give up on the
    /// whole fabric.
    #[test]
    fn unreadable_connector_position_is_that_cables_unknown_geometry() {
        let mut fabric = two_rack_fabric(200_000);
        fabric
            .connectors
            .extend([cable_end("odd", "x/p0", 3.0), cable_end("odd", "y/p0", 3.0)]);
        // Not a whole nanometer.
        fabric.connectors[2].position = Some(PositionDef {
            x: 0.000_000_000_1,
            y: 0.0,
            z: 0.0,
        });
        fabric.connectors[3].position = Some(PositionDef {
            x: 1.0,
            y: 0.0,
            z: 0.0,
        });
        let result = diagnose(&fabric);
        assert!(
            !result.message.contains("could not be assessed"),
            "{}",
            result.message
        );
        assert_eq!(count(&result, "physical_cable_count"), 2);
        assert_eq!(count(&result, "under_reach_cable_count"), 1);
        assert_eq!(count(&result, "unassessed_cable_count"), 1);
        assert_eq!(count(&result, "unknown_geometry_cable_count"), 1);
    }

    /// RT-ARCH-754 review: a connector position outside the placed envelope
    /// of the rack that holds its bound equipment contradicts the authored
    /// geometry. That is a failure of this check, not unknown geometry.
    #[test]
    fn connector_outside_its_rack_envelope_is_a_failure_not_unknown_geometry() {
        let mut fabric = two_rack_fabric(10_000);
        // Rack a spans x 0..600 mm; 5 m is far outside it.
        fabric.connectors[0].position = Some(PositionDef {
            x: 5.0,
            y: 0.5,
            z: 1.0,
        });
        let result = diagnose(&fabric);
        assert!(!result.passed);
        assert_eq!(count(&result, "contradicted_geometry_cable_count"), 1);
        assert_eq!(count(&result, "unknown_geometry_cable_count"), 0);
        assert_eq!(count(&result, "unassessed_cable_count"), 0);
        assert!(
            result.message.contains("contradicts")
                && result
                    .message
                    .contains("outside the placed envelope of rack a"),
            "{}",
            result.message
        );
        assert!(
            !result.message.contains("could not be located"),
            "{}",
            result.message
        );
    }

    /// RT-ARCH-754 review: an assembly with one unlocated terminal still has
    /// a partial bound from its located pairs; the message prints it and says
    /// the terminal could not be located.
    #[test]
    fn assembly_with_an_unlocated_terminal_prints_its_partial_bound() {
        use fabric_model::cable_assembly::{
            AssemblyPosition, AssemblyStrand, AssemblyTerminalRole, AssemblyTermination,
            CableAssemblyDef, CableAssemblyTerminal, CABLE_ASSEMBLY_SCHEMA_VERSION,
        };
        let mut fabric = two_rack_fabric(20_000);
        fabric.connectors.clear();
        let terminal = |id: &str, role, port: &str| CableAssemblyTerminal {
            id: id.into(),
            role,
            connector_type: Some("Mpo8".into()),
            positions: 2,
            termination: AssemblyTermination::Mated {
                bind_port: port.into(),
                lane_ports: Vec::new(),
            },
        };
        let strand = |b: &str, position| AssemblyStrand {
            a: AssemblyPosition {
                terminal: "common".into(),
                position,
            },
            b: AssemblyPosition {
                terminal: b.into(),
                position: 0,
            },
        };
        fabric.cable_assemblies = vec![CableAssemblyDef {
            schema_version: CABLE_ASSEMBLY_SCHEMA_VERSION,
            id: "harness".into(),
            part: None,
            medium: CableMedium::Fiber,
            length_nm: Length::from_cm(5000),
            terminals: vec![
                terminal("common", AssemblyTerminalRole::Common, "a/sw/p1"),
                terminal("near", AssemblyTerminalRole::Branch, "b/sw/p1"),
                terminal("lost", AssemblyTerminalRole::Branch, "nowhere/p0"),
            ],
            strands: vec![strand("near", 0), strand("lost", 1)],
            members: Vec::new(),
        }];
        let result = diagnose(&fabric);
        assert_eq!(count(&result, "unassessed_cable_count"), 1);
        assert!(
            result
                .message
                .contains("minimum reach at least 17.667619242 m")
                && result
                    .message
                    .contains("terminal lost could not be located"),
            "{}",
            result.message
        );
        assert!(
            !result.message.contains("no placed rack envelope"),
            "{}",
            result.message
        );
    }

    #[test]
    fn unassessed_message_has_no_debug_syntax_or_mate_key_term() {
        let mut fabric = FabricDef::new("unplaced");
        fabric.connectors = vec![
            cable_end("loose", "x/p0", 20.0),
            cable_end("loose", "y/p0", 20.0),
        ];
        let result = diagnose(&fabric);
        assert!(!result.passed);
        assert!(
            result
                .message
                .contains("has stock 20 m and minimum reach unknown"),
            "{}",
            result.message
        );
        for forbidden in ["Some(", "None", "mate key"] {
            assert!(
                !result.message.contains(forbidden),
                "{forbidden}: {}",
                result.message
            );
        }
    }

    #[test]
    fn logical_connections_without_physical_cables_are_not_a_pass() {
        let mut fabric = FabricDef::new("logical-only");
        fabric.connections.push(fabric_model::ConnectionDef {
            src_path: "a/p0".into(),
            dst_path: "b/p0".into(),
            positions: 2,
            length_nm: Some(Length::from_cm(100).unwrap()),
            length_unknown: None,
            cable_name: None,
            segment_cable_ids: Vec::new(),
            bundle_name: None,
            medium: CableMedium::Fiber,
            mate_key: None,
            polarity: None,
        });
        let result = diagnose(&fabric);
        assert!(!result.passed);
        assert_eq!(
            result.message,
            "logical connections have no validated connector-backed cable reach evidence"
        );
        assert_eq!(count(&result, "physical_cable_count"), 0);
        // An exact span within its stock is the only pass.
        let mut exact = FabricDef::new("exact");
        exact.connectors = vec![
            cable_end("pinned", "x/p0", 3.0),
            cable_end("pinned", "y/p0", 3.0),
        ];
        exact.connectors[0].position = Some(PositionDef {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        });
        exact.connectors[1].position = Some(PositionDef {
            x: 3.0,
            y: 0.0,
            z: 0.0,
        });
        let result = diagnose(&exact);
        assert!(result.passed, "{}", result.message);
        assert_eq!(count(&result, "exact_position_assessed_cable_count"), 1);
    }

    #[test]
    fn materialized_only_cable_cannot_pass_without_assessment() {
        let source = "rack.source.p0";
        let target = "rack.target.p0";
        let connector = |from: &str, to: &str| ConnectorDef {
            authored_cable_id: None,
            id: ConnectorId::direct_for_pair(from, to),
            connector_type: "Mpo8".to_string(),
            bind_port: Some(from.to_string()),
            parent: None,
            parent_index: None,
            position: Some(PositionDef {
                x: if from == source { 0.0 } else { 2.0 },
                y: 0.0,
                z: 0.0,
            }),
            mate_key: Some("materialized-only-cable".to_string()),
            bundle_name: None,
            label: None,
            label_positions: None,
            length_m: Some(1.0),
            part: None,
            medium: Some(CableMedium::Fiber),
        };
        let fabric = FabricDef {
            connectors: vec![connector(source, target), connector(target, source)],
            ..FabricDef::default()
        };
        let result = diagnose(&fabric);
        assert_eq!(result.check_name(), "verify.CableLengthFeasibility");
        assert!(!result.passed, "unvisited materialized cable must not pass");
        assert_eq!(result.severity, CheckSeverity::Warning);
        let details = result.details.as_ref().unwrap();
        assert_eq!(details["physical_cable_count"], 1);
        assert_eq!(
            details["assessed_cable_count"].as_u64().unwrap()
                + details["unassessed_cable_count"].as_u64().unwrap(),
            1
        );
        // RT-ARCH-754: the exact span is assessed directly, without a
        // logical connection, so the 2 m span with 1 m stock is under reach.
        assert_eq!(details["under_reach_cable_count"], 1);
    }

    #[test]
    fn scale_budget_is_explicit_unassessed_warning() {
        assert!(budget_result(MAX_ASSESSED_CABLES * 2, 0).is_none());
        assert!(budget_result(MAX_ASSESSED_CABLES * 2, 1).is_some());
        let result = budget_result(MAX_ASSESSED_CABLES * 2 + 2, 0).unwrap();
        assert_eq!(result.check_name(), "verify.CableLengthFeasibility");
        assert_eq!(result.severity, CheckSeverity::Warning);
        assert!(!result.passed);
        let details = result.details.as_ref().unwrap();
        assert_eq!(details["assessed_cable_count"], 0);
        assert_eq!(details["unassessed_cable_count"], MAX_ASSESSED_CABLES + 1);
        assert_eq!(details["reason"], "diagnostic_budget_exceeded");
        let report = ValidationReport::from_checks(vec![result], 0);
        assert_eq!(
            report
                .exact_failed_check_count("verify.CableLengthFeasibility", CheckSeverity::Warning),
            1,
            "the CLI warning-denial policy must see the unassessed budget row"
        );
    }

    /// 7m: the composed summary of a design nothing locates (no position, no placed rack) words
    /// the row the flat summary gives, for one cable and for several, with and without stock,
    /// with and without a rack that places nothing.
    #[test]
    fn the_composed_summary_of_an_unlocated_design_is_the_flat_one() {
        use fabric_analysis::check_summary::FirstCable;
        for (cables, with_unknown_stock, rack) in [
            (1usize, false, false),
            (1, true, false),
            (3, false, false),
            (3, true, false),
            (3, true, true),
        ] {
            let mut fabric = two_rack_fabric(10_000);
            fabric.racks.truncate(if rack { 1 } else { 0 });
            for rack in &mut fabric.racks {
                rack.position_3d = None;
            }
            fabric.connectors.clear();
            for k in 0..cables {
                fabric
                    .connectors
                    .push(cable_end(&format!("k{k}"), &format!("a/sw/p{k}"), 30.0));
                fabric
                    .connectors
                    .push(cable_end(&format!("k{k}"), &format!("b/sw/p{k}"), 30.0));
            }
            let mut unknown = 0;
            if with_unknown_stock {
                fabric.connectors[0].length_m = None;
                fabric.connectors[1].length_m = None;
                unknown = 1;
            }
            let reach = ComposedCableReach {
                connector_ends: fabric.connectors.len() as u64,
                strand_assemblies: 0,
                cables: cables as u64,
                unknown_stock: unknown,
                racks: fabric.racks.len() as u64,
                has_connections: !fabric.connections.is_empty(),
                first: Some(FirstCable {
                    label: "k0".into(),
                    mate_key: "k0".into(),
                    first_end_id: fabric.connectors[0].id.to_string(),
                    stock_nm: (!with_unknown_stock).then_some(30_000_000_000),
                    assembly_reason: None,
                }),
                located: None,
                positioned: None,
            };
            let flat = diagnose(&fabric);
            let composed = word_cable_length_feasibility(&summarize_composed_cable_reach(&reach));
            assert_eq!(
                serde_json::to_value(&flat).unwrap(),
                serde_json::to_value(&composed).unwrap(),
                "{cables} cables, unknown stock {with_unknown_stock}, rack {rack}"
            );
        }
        // Even when a repeated class supplies exact positions, the budget
        // warning is decided from the total physical population.
        let mut positioned = two_rack_fabric(10_000);
        positioned.racks.clear();
        for (end, x) in positioned.connectors.iter_mut().zip([1.0, 2.0]) {
            end.position = Some(PositionDef { x, y: 0.0, z: 0.0 });
        }
        let positioned = summarize_cable_length_feasibility(&positioned);
        assert!(matches!(
            &positioned,
            CableReachSummary::Assessed(facts) if facts.exact_position_assessed == 1
        ));
        let over = ComposedCableReach {
            connector_ends: (MAX_ASSESSED_CABLES * 2 + 2) as u64,
            strand_assemblies: 0,
            cables: 0,
            unknown_stock: 0,
            racks: 0,
            has_connections: true,
            first: None,
            located: None,
            positioned: Some(Box::new(positioned)),
        };
        assert_eq!(
            summarize_composed_cable_reach(&over),
            over_budget(MAX_ASSESSED_CABLES * 2 + 2, 0).unwrap()
        );
    }
}
