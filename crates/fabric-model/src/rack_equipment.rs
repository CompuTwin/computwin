//! Passive rack inventory, deliberately separate from network devices.
use crate::{schema::NodeKind, FabricDef, GraphHierarchyIndex, PartSpec};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Authored purpose, without inferred service capacity or electrical connections.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RackEquipmentRole {
    Cooling,
    Power,
    /// A rack-mounted tray holding modules (shuffle parts, cassettes) side by side
    /// (RT-ARCH-814 step 4b.3g). It is a hierarchy `Tray`, not a `RackEquipment` node.
    ModuleTray,
}

/// Where a patch-panel module sits: the tray that holds it and its 0-based position there. A
/// module has no rack height of its own (RT-ARCH-814 decision 28).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrayPosition {
    pub tray: String,
    pub position: u32,
}

/// Exact passive physical item and typed rack ownership.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RackEquipmentDef {
    pub path: String,
    pub rack_path: String,
    pub role: RackEquipmentRole,
    pub height_u: u32,
    pub part: Option<PartSpec>,
    /// How many modules a module tray holds side by side; present exactly for `ModuleTray`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub module_positions: Option<u32>,
}

/// Validate inventory against exact hierarchy metadata, never display-name prefixes.
pub fn validate(fabric: &FabricDef) -> Result<(), String> {
    let hierarchy_has = |kind: NodeKind| fabric.graph_hierarchy.iter().any(|n| n.kind == kind);
    if fabric.rack_equipment.is_empty() && !hierarchy_has(NodeKind::RackEquipment) {
        return validate_tray_modules(fabric);
    }
    let hierarchy = GraphHierarchyIndex::build(&fabric.graph_hierarchy)?;
    let mut seen = BTreeSet::new();
    let mut passive = BTreeSet::new();
    for item in &fabric.rack_equipment {
        if item.path.is_empty() || item.height_u == 0 || !seen.insert(item.path.as_str()) {
            return Err(
                "passive rack equipment requires unique identity and positive height".into(),
            );
        }
        // A module tray carries a positive module count; nothing else does.
        let tray = item.role == RackEquipmentRole::ModuleTray;
        if item.module_positions.map_or(tray, |n| !tray || n == 0) {
            return Err(format!(
                "rack equipment '{}' states module_positions exactly when it is a module tray, and positively",
                item.path
            ));
        }
        let node = hierarchy.node(&item.path)?;
        let rack = hierarchy.ancestor(&item.path, NodeKind::Rack)?;
        let kind = if tray {
            NodeKind::Tray
        } else {
            NodeKind::RackEquipment
        };
        if node.kind != kind
            || rack.map(|r| r.path.as_str()) != Some(item.rack_path.as_str())
            || !fabric.racks.iter().any(|r| r.id == item.rack_path)
        {
            return Err(format!(
                "passive equipment '{}' lacks exact typed rack ownership",
                item.path
            ));
        }
        if !tray {
            passive.insert(item.path.as_str());
        }
        if fabric.computes.iter().any(|d| d.path == item.path)
            || fabric.switches.iter().any(|d| d.path == item.path)
            || fabric.groups.iter().any(|g| {
                g.computes.iter().any(|d| d.path == item.path)
                    || g.switches.iter().any(|d| d.path == item.path)
            })
            || fabric.panels.iter().any(|p| p.id == item.path)
        {
            return Err("passive equipment identity overlaps a network device".into());
        }
    }
    let declared: BTreeSet<_> = fabric
        .graph_hierarchy
        .iter()
        .filter(|n| n.kind == NodeKind::RackEquipment)
        .map(|n| n.path.as_str())
        .collect();
    if declared != passive {
        return Err("passive equipment inventory differs from typed hierarchy".into());
    }
    validate_tray_modules(fabric)
}

/// Every module's tray is a module tray of the module's own rack, no two modules of a tray share
/// a position, and every position is below the tray's module count. It reads the module trays of
/// `rack_equipment` and the `panels`, so a caller that holds one rack's rows may run it on them
/// (RT-ARCH-814 step 7j).
pub fn validate_tray_modules(fabric: &FabricDef) -> Result<(), String> {
    let trays: std::collections::BTreeMap<_, _> = fabric
        .rack_equipment
        .iter()
        .filter(|item| item.role == RackEquipmentRole::ModuleTray)
        .map(|item| (item.path.as_str(), item))
        .collect();
    let mut taken = BTreeSet::new();
    for panel in &fabric.panels {
        match (&panel.tray, panel.height_u) {
            (Some(at), None) => {
                let tray = trays.get(at.tray.as_str()).ok_or_else(|| {
                    format!(
                        "panel '{}' names tray '{}', which is not a module tray",
                        panel.id, at.tray
                    )
                })?;
                if tray.rack_path != panel.rack_id
                    || tray.module_positions.is_none_or(|n| at.position >= n)
                    || !taken.insert((at.tray.as_str(), at.position))
                {
                    return Err(format!(
                        "panel '{}' position {} in tray '{}' is outside the tray, in another rack or taken",
                        panel.id, at.position, at.tray
                    ));
                }
            }
            (Some(_), Some(_)) => {
                return Err(format!(
                    "panel '{}' states both a height_u and a tray position; a module has no rack height of its own",
                    panel.id
                ))
            }
            // Neither is a flat panel without a height yet: materialization refuses it.
            (None, _) => {}
        }
    }
    Ok(())
}
