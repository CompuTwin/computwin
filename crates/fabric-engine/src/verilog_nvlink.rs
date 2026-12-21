//! Preserve chip ownership of exported NVLink terminals in native graph hierarchy.
use anyhow::{Context, Result};
use fabric_model::{FabricDef, GraphHierarchyNodeDef};
use std::collections::{BTreeSet, HashMap, HashSet};

pub(crate) fn project_hierarchy(
    fabric: &mut FabricDef,
    projection: &fabric_model::nvlink_projection::NvlinkProjection,
) -> Result<()> {
    if projection.ports.is_empty() {
        return Ok(());
    }
    // These indexes are only queried, never used to determine output order.
    // Keep existing duplicates for the finalizer, and defer overflow checks
    // until a child is actually appended under that parent.
    let mut paths = HashSet::with_capacity(fabric.graph_hierarchy.len());
    let mut sibling_maxima = HashMap::<String, u32>::new();
    for node in &fabric.graph_hierarchy {
        #[cfg(test)]
        tests::visit_hierarchy();
        paths.insert(node.path.clone());
        if let Some(parent) = &node.parent_path {
            sibling_maxima
                .entry(parent.clone())
                .and_modify(|order| *order = (*order).max(node.sibling_order))
                .or_insert(node.sibling_order);
        }
    }
    let mut added = BTreeSet::new();
    for owner in projection.ports.values() {
        let Some(component) = &owner.component else {
            anyhow::ensure!(
                owner.path == owner.envelope,
                "device forwarding owner differs from enclosure"
            );
            continue;
        };
        if !added.insert(owner.path.clone()) {
            continue;
        }
        #[cfg(test)]
        tests::visit_hierarchy();
        anyhow::ensure!(
            !paths.contains(&owner.path),
            "duplicate NVLink chip hierarchy identity {}",
            owner.path
        );
        #[cfg(test)]
        tests::visit_hierarchy();
        let sibling_order = sibling_maxima
            .get(&owner.envelope)
            .copied()
            .map_or(Some(0), |n| n.checked_add(1))
            .context("NVLink sibling order overflow")?;
        fabric.graph_hierarchy.push(GraphHierarchyNodeDef {
            local_id: component.clone(),
            path: owner.path.clone(),
            parent_path: Some(owner.envelope.clone()),
            kind: owner.kind.clone(),
            logical_plane_ordinal: None,
            sibling_order,
            traversal_order: fabric.graph_hierarchy.len().try_into()?,
        });
        paths.insert(owner.path.clone());
        sibling_maxima.insert(owner.envelope.clone(), sibling_order);
    }
    fabric
        .finalize_graph_hierarchy()
        .map_err(anyhow::Error::msg)?;
    fabric
        .internal_topology
        .as_mut()
        .context("missing NVLink topology")?
        .hierarchy = fabric.graph_hierarchy.clone();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_model::{
        internal_topology::InternalTopologyView, schema::NodeKind, PortDef, PortDirection,
        SwitchDef,
    };
    use std::cell::Cell;

    thread_local! {
        static HIERARCHY_VISITS: Cell<usize> = const { Cell::new(0) };
    }

    pub(super) fn visit_hierarchy() {
        HIERARCHY_VISITS.with(|count| count.set(count.get() + 1));
    }

    fn row(path: &str, parent: Option<&str>, sibling: u32) -> GraphHierarchyNodeDef {
        GraphHierarchyNodeDef {
            local_id: path.rsplit('/').next().unwrap().into(),
            path: path.into(),
            parent_path: parent.map(String::from),
            kind: NodeKind::NvSwitch,
            logical_plane_ordinal: None,
            sibling_order: sibling,
            traversal_order: sibling,
        }
    }

    fn fixture(chips: usize, unrelated: usize) -> FabricDef {
        let mut fabric = FabricDef::default();
        fabric.graph_hierarchy.push(row("tray", None, 0));
        for n in 0..unrelated {
            fabric
                .graph_hierarchy
                .push(row(&format!("other{n}"), None, (n + 1) as u32));
        }
        let mut ports = Vec::new();
        let mut components = Vec::new();
        let mut bindings = Vec::new();
        for n in 0..chips {
            let id = format!("chip{n:04}");
            components.push(serde_json::json!({
                "id": id, "kind": "network_asic", "ports": ["a", "b"],
                "port_modes": {"a": [{"protocol": "nvlink"}], "b": [{"protocol": "nvlink"}]}
            }));
            for (offset, port) in ["a", "b"].iter().enumerate() {
                let index = (2 * n + offset) as u32;
                let path = format!("tray/port{index:04}");
                bindings.push(serde_json::json!({
                    "endpoint": {"component": id, "port": port}, "fabric_port_path": path
                }));
                ports.push(PortDef {
                    index,
                    path,
                    direction: PortDirection::Fabric,
                });
            }
        }
        fabric.switches.push(SwitchDef {
            name: "tray".into(),
            path: "tray".into(),
            tier: "nvlink".into(),
            num_ports: ports.len() as u32,
            ports,
            ..Default::default()
        });
        fabric
            .auxiliary_switch_kinds
            .insert("tray".into(), NodeKind::NvSwitch);
        fabric.internal_topology = Some(InternalTopologyView {
            instances: vec![serde_json::from_value(serde_json::json!({
                "owner_path": "tray", "template": "test",
                "topology": {"components": components, "links": []}, "bindings": bindings
            }))
            .unwrap()],
            hierarchy: fabric.graph_hierarchy.clone(),
            ..Default::default()
        });
        fabric
    }

    // Original algorithm remains an oracle for order and error precedence.
    fn scanned_projection(fabric: &mut FabricDef) -> Result<()> {
        let projection = fabric.nvlink_projection().map_err(anyhow::Error::msg)?;
        if projection.ports.is_empty() {
            return Ok(());
        }
        let mut added = BTreeSet::new();
        for owner in projection.ports.values() {
            let Some(component) = &owner.component else {
                anyhow::ensure!(
                    owner.path == owner.envelope,
                    "device forwarding owner differs from enclosure"
                );
                continue;
            };
            if !added.insert(owner.path.clone()) {
                continue;
            }
            anyhow::ensure!(
                !fabric.graph_hierarchy.iter().any(|n| n.path == owner.path),
                "duplicate NVLink chip hierarchy identity {}",
                owner.path
            );
            let sibling_order = fabric
                .graph_hierarchy
                .iter()
                .filter(|n| n.parent_path.as_deref() == Some(owner.envelope.as_str()))
                .map(|n| n.sibling_order)
                .max()
                .map_or(Some(0), |n| n.checked_add(1))
                .context("NVLink sibling order overflow")?;
            fabric.graph_hierarchy.push(GraphHierarchyNodeDef {
                local_id: component.clone(),
                path: owner.path.clone(),
                parent_path: Some(owner.envelope.clone()),
                kind: owner.kind.clone(),
                logical_plane_ordinal: None,
                sibling_order,
                traversal_order: fabric.graph_hierarchy.len().try_into()?,
            });
        }
        fabric
            .finalize_graph_hierarchy()
            .map_err(anyhow::Error::msg)?;
        fabric
            .internal_topology
            .as_mut()
            .context("missing NVLink topology")?
            .hierarchy = fabric.graph_hierarchy.clone();
        Ok(())
    }

    fn compare(mut actual: FabricDef) -> (FabricDef, Option<String>) {
        let mut expected = actual.clone();
        let old_error = scanned_projection(&mut expected)
            .err()
            .map(|e| e.to_string());
        let error = actual
            .nvlink_projection()
            .map_err(anyhow::Error::msg)
            .and_then(|projection| project_hierarchy(&mut actual, &projection))
            .err()
            .map(|e| e.to_string());
        assert_eq!(error, old_error);
        assert_eq!(
            serde_json::to_vec(&actual).unwrap(),
            serde_json::to_vec(&expected).unwrap()
        );
        (actual, error)
    }

    #[test]
    fn hierarchy_search_does_not_rescan_existing_rows_for_each_chip() {
        for (chips, unrelated) in [(2, 2), (16, 64), (32, 1024)] {
            let mut fabric = fixture(chips, unrelated);
            let initial = fabric.graph_hierarchy.len();
            HIERARCHY_VISITS.with(|count| count.set(0));
            let projection = fabric.nvlink_projection().unwrap();
            project_hierarchy(&mut fabric, &projection).unwrap();
            let visits = HIERARCHY_VISITS.with(Cell::get);
            assert!(
                visits <= initial + 4 * chips,
                "{chips} chips and {initial} initial rows required {visits} visits"
            );
            assert_eq!(fabric.graph_hierarchy.len(), initial + chips);
        }
    }

    #[test]
    fn repeated_ports_append_each_chip_once_in_projection_order() {
        let (fabric, error) = compare(fixture(3, 2));
        assert!(error.is_none());
        let chips: Vec<_> = fabric
            .graph_hierarchy
            .iter()
            .filter(|row| row.parent_path.as_deref() == Some("tray"))
            .map(|row| (row.path.as_str(), row.sibling_order))
            .collect();
        assert_eq!(
            chips,
            [
                ("tray/chip0000", 0),
                ("tray/chip0001", 1),
                ("tray/chip0002", 2)
            ]
        );
    }

    #[test]
    fn existing_chip_collision_and_error_precedence_are_preserved() {
        let mut fabric = fixture(2, 0);
        fabric
            .graph_hierarchy
            .push(row("tray/chip0000", Some("tray"), u32::MAX));
        let (_, error) = compare(fabric);
        assert_eq!(
            error.as_deref(),
            Some("duplicate NVLink chip hierarchy identity tray/chip0000")
        );
    }

    #[test]
    fn sibling_overflow_is_checked_only_for_the_parent_receiving_a_chip() {
        let mut same_parent = fixture(2, 1);
        same_parent
            .graph_hierarchy
            .push(row("tray/existing", Some("tray"), u32::MAX));
        assert_eq!(
            compare(same_parent).1.as_deref(),
            Some("NVLink sibling order overflow")
        );
        let mut unrelated = fixture(2, 1);
        unrelated
            .graph_hierarchy
            .push(row("other0/existing", Some("other0"), u32::MAX));
        assert!(compare(unrelated).1.is_none());
    }

    #[test]
    fn finalizer_keeps_ownership_of_existing_duplicates_and_sibling_gaps() {
        let mut compatible = fixture(2, 1);
        compatible
            .graph_hierarchy
            .push(compatible.graph_hierarchy[0].clone());
        compatible
            .graph_hierarchy
            .push(row("tray/older", Some("tray"), 8));
        compatible
            .graph_hierarchy
            .push(row("tray/oldest", Some("tray"), 2));
        let (actual, error) = compare(compatible);
        assert!(error.is_none());
        assert_eq!(
            actual
                .graph_hierarchy
                .iter()
                .filter(|r| r.parent_path.as_deref() == Some("tray"))
                .map(|r| r.path.as_str())
                .collect::<Vec<_>>(),
            [
                "tray/older",
                "tray/oldest",
                "tray/chip0000",
                "tray/chip0001"
            ]
        );
        let mut contradictory = fixture(2, 1);
        let mut duplicate = contradictory.graph_hierarchy[0].clone();
        duplicate.local_id = "different".into();
        contradictory.graph_hierarchy.push(duplicate);
        assert!(compare(contradictory)
            .1
            .unwrap()
            .contains("contradictory parent/kind/logical-plane evidence"));
    }

    #[test]
    fn empty_projection_and_boundary_only_forwarding_preserve_behavior() {
        assert!(compare(FabricDef::default()).1.is_none());
        let mut missing = fixture(1, 0);
        missing.internal_topology = None;
        assert!(compare(missing)
            .1
            .unwrap()
            .contains("requires internal topology"));
        let mut boundary = fixture(1, 0);
        let view = boundary.internal_topology.as_mut().unwrap();
        view.instances.clear();
        view.device_forwarding = vec![serde_json::from_value(serde_json::json!({
            "owner_path": "tray", "forwarding": "all_ports",
            "port_modes": {"tray/port0000": [{"protocol": "nvlink"}],
                "tray/port0001": [{"protocol": "nvlink"}]}
        }))
        .unwrap()];
        let (actual, error) = compare(boundary);
        assert!(error.is_none());
        assert_eq!(actual.graph_hierarchy.len(), 1);
    }
}
