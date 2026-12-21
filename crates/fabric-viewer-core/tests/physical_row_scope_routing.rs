//! RT-ARCH-099: the native viewer's row identity, row extents and cross-row
//! routing are physical. Racks under two different logical topology scopes
//! (Hypercube/Torus nodes) on one physical Row are routed as same-row.
//!
//! Oracles are independent of the viewer: the physical Row comes from
//! `fabric_model::topology_scope::physical_row_owner` over the typed hierarchy,
//! and the logical owner from `topology_scope_owner` with the exact role.

use crate::common;

use std::collections::{BTreeMap, BTreeSet};

use fabric_model::topology_scope::{physical_row_owner, topology_scope_owner, TopologyScopeRole};
use fabric_model::{FabricDef, GraphHierarchyIndex};
use fabric_viewer_core::layout::compute_layout;
use fabric_viewer_core::packed::{build_packed_base, build_packed_cables};

fn hypercube_3d() -> FabricDef {
    common::node_scoped(3, "hypercube_node")
}

fn torus_2d() -> FabricDef {
    common::node_scoped(3, "torus_node")
}

/// Materialize with explicit test connector coordinates (native sources
/// author none); returns the placed fabric as well.
fn placed(fabric: &FabricDef) -> (FabricDef, fabric_model::MaterializedView) {
    let mut fabric = fabric.clone();
    let mut mv = common::materialize(&fabric);
    common::place_connectors(&mut fabric, &mut mv);
    (fabric, mv)
}

/// Summary of the routing facts the viewer exposes for one fixture.
struct Observed {
    physical_rows: BTreeSet<String>,
    same_row_cross_scope: usize,
    cross_row: usize,
}

fn observe(label: &str, fabric: &FabricDef, role: TopologyScopeRole) -> Observed {
    let index = GraphHierarchyIndex::build(&fabric.graph_hierarchy).unwrap();
    let scopes = &fabric.topology_scopes;
    let oracle_row = |rack: &str| {
        physical_row_owner(&index, scopes, rack)
            .unwrap()
            .map(|row| row.path.clone())
    };
    let oracle_scope = |rack: &str| {
        topology_scope_owner(&index, scopes, rack, role)
            .unwrap()
            .map(|scope| scope.path.clone())
            .unwrap_or_else(|| panic!("{label}: rack {rack} has no {role:?} owner"))
    };
    let physical_rows: BTreeSet<String> = fabric
        .racks
        .iter()
        .filter_map(|r| oracle_row(&r.id))
        .collect();

    let (fabric, mv) = placed(fabric);
    let fabric = &fabric;
    // RackDef.row, the native layout row and the packed row identity agree
    // with the independent typed physical Row oracle for every rack.
    let layout = compute_layout(&mv);
    let layout_rows: BTreeMap<_, _> = layout
        .racks
        .iter()
        .map(|r| (r.id.clone(), r.row.clone()))
        .collect();
    for rack in &fabric.racks {
        let expected = oracle_row(&rack.id);
        assert_eq!(rack.row, expected, "{label}: RackDef.row {}", rack.id);
        assert_eq!(
            layout_rows[&rack.id], expected,
            "{label}: layout row {}",
            rack.id
        );
    }
    let (base, maps) = build_packed_base(&mv).unwrap();
    assert_eq!(
        base.string_tables
            .rows
            .iter()
            .cloned()
            .collect::<BTreeSet<_>>(),
        physical_rows,
        "{label}: packed row table is exactly the physical rows"
    );
    for (rack_idx, rack_id) in base.string_tables.rack_ids.iter().enumerate() {
        let row_idx = base.racks[rack_idx][5];
        let packed = (row_idx >= 0.0).then(|| base.string_tables.rows[row_idx as usize].clone());
        assert_eq!(packed, oracle_row(rack_id), "{label}: packed row {rack_id}");
    }

    let packed = build_packed_cables(&fabric.connectors, &mv, &maps).unwrap();
    let mut same_row_cross_scope = 0;
    let mut cross_row = 0;
    for (i, cable) in packed.cables.iter().enumerate() {
        let rack_of = |end: f64| {
            let rack_idx = packed.connectors[end as usize][3];
            assert!(rack_idx >= 0.0);
            base.string_tables.rack_ids[rack_idx as usize].clone()
        };
        let (a, b) = (rack_of(cable[0]), rack_of(cable[1]));
        let (Some(row_a), Some(row_b)) = (oracle_row(&a), oracle_row(&b)) else {
            continue;
        };
        if row_a == row_b {
            if oracle_scope(&a) != oracle_scope(&b) {
                same_row_cross_scope += 1;
            }
            assert_eq!(
                packed.cable_cross_x[i], None,
                "{label}: same physical row cable {a} -> {b} got a cross-row crossing"
            );
        } else if a != b && matches!(packed.cable_segment_type[i], 1 | 3) {
            cross_row += 1;
            assert!(
                packed.cable_cross_x[i].is_some_and(f32::is_finite),
                "{label}: cross-row cable {a} -> {b} lacks its crossing"
            );
        }
    }
    Observed {
        physical_rows,
        same_row_cross_scope,
        cross_row,
    }
}

#[test]
fn hypercube_same_row_cross_node_cables_route_as_same_row() {
    let fabric = hypercube_3d();
    let observed = observe("hypercube", &fabric, TopologyScopeRole::HypercubeNode);
    assert_eq!(observed.physical_rows.len(), 4);
    assert!(
        observed.same_row_cross_scope > 0,
        "non-vacuous same-row cross-node witness"
    );
    assert!(observed.cross_row > 0, "non-vacuous cross-row witness");
}

#[test]
fn torus_same_row_cross_node_cables_route_as_same_row() {
    let fabric = torus_2d();
    let observed = observe("torus_node scopes", &fabric, TopologyScopeRole::TorusNode);
    // Native node-scoped corpus: eight nodes in four physical rows (the
    // legacy 2x3 torus fixture had three).
    assert_eq!(observed.physical_rows.len(), 4);
    assert!(
        observed.same_row_cross_scope > 0,
        "non-vacuous same-row cross-node witness"
    );
    assert!(observed.cross_row > 0, "non-vacuous cross-row witness");
}

/// Mutation control: re-introducing the legacy overload (rack row = its
/// logical node container) makes the viewer route same-physical-row cables
/// as cross-row, which the physical-row oracle above rejects.
#[test]
fn legacy_logical_row_identity_routes_same_row_cables_as_cross_row() {
    let mut fabric = hypercube_3d();
    let index = GraphHierarchyIndex::build(&fabric.graph_hierarchy).unwrap();
    let physical: BTreeMap<String, Option<String>> = fabric
        .racks
        .iter()
        .map(|rack| {
            let row = physical_row_owner(&index, &fabric.topology_scopes, &rack.id)
                .unwrap()
                .map(|row| row.path.clone());
            (rack.id.clone(), row)
        })
        .collect();
    for rack in &mut fabric.racks {
        rack.row = topology_scope_owner(
            &index,
            &fabric.topology_scopes,
            &rack.id,
            TopologyScopeRole::HypercubeNode,
        )
        .unwrap()
        .map(|scope| scope.path.clone());
    }
    let (fabric, mv) = placed(&fabric);
    let (base, maps) = build_packed_base(&mv).unwrap();
    assert_eq!(
        base.string_tables.rows.len(),
        8,
        "legacy model exposes eight logical rows"
    );
    let packed = build_packed_cables(&fabric.connectors, &mv, &maps).unwrap();
    let misrouted = packed
        .cables
        .iter()
        .enumerate()
        .filter(|(i, cable)| {
            let rack = |end: f64| {
                base.string_tables.rack_ids[packed.connectors[end as usize][3] as usize].clone()
            };
            let (a, b) = (rack(cable[0]), rack(cable[1]));
            a != b
                && physical[&a].is_some()
                && physical[&a] == physical[&b]
                && packed.cable_cross_x[*i].is_some()
        })
        .count();
    assert!(
        misrouted > 0,
        "legacy row overload must misroute a same-row cable"
    );
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        observe(
            "legacy hypercube",
            &fabric,
            TopologyScopeRole::HypercubeNode,
        )
    }));
    assert!(
        outcome.is_err(),
        "the physical-row oracle must reject the legacy model"
    );
}
