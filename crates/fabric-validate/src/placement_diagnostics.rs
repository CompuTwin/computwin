//! Rack placement coverage (RT-ARCH-772, XIAO dogfooding).
//!
//! A design that places some devices in racks (`RT_RACK_U`) but leaves others
//! unplaced gets a warning naming the unplaced ones. A design that places
//! every device, or none, emits no row: rack-contained designs without any
//! elevation are a supported authoring style.

use std::collections::BTreeMap;

use crate::{CheckDescriptor, CheckResult, CheckSeverity, PipelineStage};
use fabric_analysis::check_summary::{
    PlacementCoverageSummary, UnplacedDevice, PLACEMENT_DETAIL_SAMPLE, PLACEMENT_MESSAGE_SAMPLE,
};
use fabric_model::schema::NodeKind;
use fabric_model::{FabricDef, GraphHierarchyNodeDef};

/// Identity of the fail-only rack placement coverage warning.
pub const RACK_PLACEMENT_COVERAGE_CHECK: CheckDescriptor =
    CheckDescriptor::new("verify.RackPlacementCoverage", PipelineStage::Graph);

/// Warn when at least one top-level device is placed and at least one is not.
///
/// A top-level device is a switch, compute, patch panel, rack equipment or
/// NVSwitch hierarchy node with no device ancestor. It is placed when it or an
/// ancestor has a rack placement or a typed rack-elevation absence.
pub fn diagnose_rack_placement_coverage(fabric: &FabricDef) -> Option<CheckResult> {
    word_rack_placement_coverage(&summarize_rack_placement_coverage(fabric))
}

/// Count the top-level devices that are placed and keep the first unplaced ones, in hierarchy
/// order.
pub fn summarize_rack_placement_coverage(fabric: &FabricDef) -> PlacementCoverageSummary {
    let by_path = fabric
        .graph_hierarchy
        .iter()
        .map(|node| (node.path.as_str(), node))
        .collect::<BTreeMap<_, _>>();
    let ancestors = |node: &'_ GraphHierarchyNodeDef| {
        let mut chain = Vec::new();
        let mut current = node.parent_path.as_deref();
        while let Some(path) = current {
            let Some(parent) = by_path.get(path) else {
                break;
            };
            chain.push(*parent);
            current = parent.parent_path.as_deref();
        }
        chain
    };
    let covered = |path: &str| {
        fabric.device_rack_placements.contains_key(path)
            || fabric.rack_elevation_absences.contains_key(path)
    };

    let mut placed = 0usize;
    let mut unplaced_total = 0usize;
    let mut unplaced_sample = Vec::new();
    for node in &fabric.graph_hierarchy {
        if !node.kind.is_device() {
            continue;
        }
        let chain = ancestors(node);
        if chain.iter().any(|ancestor| ancestor.kind.is_device()) {
            continue;
        }
        if covered(&node.path) || chain.iter().any(|ancestor| covered(&ancestor.path)) {
            placed += 1;
        } else {
            unplaced_total += 1;
            if unplaced_sample.len() < PLACEMENT_DETAIL_SAMPLE {
                let rack = chain
                    .iter()
                    .find(|ancestor| ancestor.kind == NodeKind::Rack)
                    .map(|rack| rack.path.clone());
                unplaced_sample.push(UnplacedDevice {
                    path: node.path.clone(),
                    rack,
                });
            }
        }
    }
    PlacementCoverageSummary {
        placed,
        unplaced_total,
        unplaced_sample,
    }
}

/// The row of a placement summary, or none when no top-level device is placed or every one is:
/// nothing but the summary is read.
pub fn word_rack_placement_coverage(summary: &PlacementCoverageSummary) -> Option<CheckResult> {
    if summary.placed == 0 || summary.unplaced_total == 0 {
        return None;
    }

    let total = summary.placed + summary.unplaced_total;
    let describe = |device: &UnplacedDevice| match &device.rack {
        Some(rack) => format!("{} (inside rack {rack})", device.path),
        None => format!("{} (no rack ancestor)", device.path),
    };
    let listed = summary
        .unplaced_sample
        .iter()
        .take(PLACEMENT_MESSAGE_SAMPLE)
        .map(describe)
        .collect::<Vec<_>>()
        .join(", ");
    let more = summary
        .unplaced_total
        .saturating_sub(PLACEMENT_MESSAGE_SAMPLE);
    let more = if more > 0 {
        format!(", and {more} more")
    } else {
        String::new()
    };
    Some(
        RACK_PLACEMENT_COVERAGE_CHECK
            .fail(
                CheckSeverity::Warning,
                format!(
                    "{} of {total} devices have no rack placement while the others are placed: {listed}{more}",
                    summary.unplaced_total
                ),
            )
            .with_details(serde_json::json!({
                "devices": total,
                "placed": summary.placed,
                "unplaced": summary.unplaced_total,
                "sample_unplaced": summary
                    .unplaced_sample
                    .iter()
                    .take(PLACEMENT_DETAIL_SAMPLE)
                    .map(|device| serde_json::json!({"device": device.path, "rack": device.rack}))
                    .collect::<Vec<_>>(),
            })),
    )
}
