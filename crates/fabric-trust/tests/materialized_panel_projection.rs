//! RT-ARCH-111: exact panel projection in materialized trust.
//!
//! Symmetric fallback, asymmetric breakout, and partially populated panels
//! must project identically through the in-memory and base-only
//! materializers, validate without inferred face facts, and keep the same
//! panel commitment after the view is persisted and reopened.

use fabric_engine::materialization::{materialize, materialize_base_only};
use fabric_model::connector_id::{self, PanelSide};
use fabric_model::schema::{NodeKind, WiringPattern, WiringPatternName, WiringPatternStructured};
use fabric_model::{
    ConnectorDef, FabricDef, GraphHierarchyNodeDef, MaterializeDefaults, PatchPanelDef,
    PositionDef, Provenance, RackDef, Unverified,
};
use fabric_trust::{
    fabric_materialized_contract, materialized_view_contract, validate_fabricdef_root,
    validate_materialized_view, MaterializedUnmet, MaterializedValidationError,
};

fn unverified<T>(value: T, source: &str) -> Unverified<T> {
    Unverified::new(
        value,
        Provenance::with_source("materialized-panel-projection-test", source),
    )
}

#[derive(Clone, Copy, Debug)]
enum Shape {
    SymmetricFallback,
    AsymmetricBreakout,
    PartiallyPopulatedBreakout,
}

fn panel_fabric(shape: Shape) -> FabricDef {
    let mut fabric = FabricDef::new("panel-projection-fixture");
    fabric.racks.push(RackDef {
        id: "rack/p".into(),
        // No typed Row ancestor exists, so the exact physical row is
        // unknown (RT-ARCH-099 root obligation).
        row: None,
        position: Some(1),
        position_3d: Some(PositionDef {
            x: 1.0,
            y: 2.0,
            z: 0.0,
        }),
        rack_type: "48U".into(),
        template: None,
        part: None,
        rotation_udeg: None,
        orientation: None,
        envelope_mm: None,
    });
    let (positions, back_positions, front_connector, back_connector, wiring) = match shape {
        Shape::SymmetricFallback => (
            2,
            None,
            None,
            None,
            WiringPattern::Named(WiringPatternName::StraightThrough),
        ),
        Shape::AsymmetricBreakout | Shape::PartiallyPopulatedBreakout => (
            1,
            Some(2),
            Some("Mpo8".to_string()),
            Some("LcDuplex".to_string()),
            WiringPattern::Structured(WiringPatternStructured::Breakout {
                ratio: "1:2".into(),
            }),
        ),
    };
    fabric.panels.push(PatchPanelDef {
        front_ports: None,
        back_ports: None,
        geometry: None,
        row_layout: None,
        id: "panel/p".into(),
        rack_id: "rack/p".into(),
        positions,
        connector_type: "Mpo8".into(),
        panel_type: "projection".into(),
        label: Some("PANEL-P".into()),
        position_3d: None,
        height_u: Some(1),
        tray: None,
        part: None,
        modules: Vec::new(),
        accessories: Vec::new(),
        template: None,
        wiring: Some(wiring),
        front_connector,
        back_connector,
        back_positions,
    });
    let faces: &[(u32, PanelSide, &str)] = match shape {
        Shape::SymmetricFallback => &[
            (0, PanelSide::Front, "Mpo8"),
            (1, PanelSide::Front, "Mpo8"),
            (0, PanelSide::Back, "Mpo8"),
            (1, PanelSide::Back, "Mpo8"),
        ],
        Shape::AsymmetricBreakout => &[
            (0, PanelSide::Front, "Mpo8"),
            (0, PanelSide::Back, "LcDuplex"),
            (1, PanelSide::Back, "LcDuplex"),
        ],
        // Only one back face is populated. Capacity remains the authored two.
        Shape::PartiallyPopulatedBreakout => &[(1, PanelSide::Back, "LcDuplex")],
    };
    for &(position, side, connector_type) in faces {
        fabric.add_connector(ConnectorDef {
            authored_cable_id: None,
            id: connector_id::panel_face("panel/p", position, side),
            connector_type: connector_type.into(),
            bind_port: None,
            parent: Some("panel/p".into()),
            parent_index: Some(position),
            position: None,
            mate_key: None,
            bundle_name: None,
            label: None,
            label_positions: None,
            length_m: None,
            part: None,
            medium: None,
        });
    }
    fabric.graph_hierarchy.extend([
        GraphHierarchyNodeDef {
            local_id: "rack/p".into(),
            path: "rack/p".into(),
            parent_path: None,
            kind: NodeKind::Rack,
            logical_plane_ordinal: None,
            sibling_order: 0,
            traversal_order: 0,
        },
        GraphHierarchyNodeDef {
            local_id: "panel/p".into(),
            path: "panel/p".into(),
            parent_path: Some("rack/p".into()),
            kind: NodeKind::PatchPanel,
            logical_plane_ordinal: None,
            sibling_order: 0,
            traversal_order: 1,
        },
    ]);
    fabric
}

#[test]
fn panel_projections_validate_in_every_materializer_without_inferred_faces() {
    for shape in [
        Shape::SymmetricFallback,
        Shape::AsymmetricBreakout,
        Shape::PartiallyPopulatedBreakout,
    ] {
        let fabric = panel_fabric(shape);
        let source = fabric_materialized_contract(&fabric);
        let source_panels = source.panel_contracts();
        assert_eq!(source_panels.len(), 1, "{shape:?}");

        let normal = materialize(&fabric, MaterializeDefaults::default()).expect("materialize");
        let base = materialize_base_only(&fabric).expect("base-only materialize");
        for (path, view) in [("normal", &normal), ("base-only", &base)] {
            assert_eq!(
                materialized_view_contract(view).panel_contracts(),
                source_panels,
                "{shape:?} {path} panel projection must equal the source contract"
            );
        }

        let panel = &normal.panels[0];
        match shape {
            Shape::SymmetricFallback => {
                // Schema fallback stays a fallback: no duplicated overrides.
                assert_eq!(panel.front_connector, None);
                assert_eq!(panel.back_connector, None);
                assert_eq!(panel.back_positions, None);
                assert_eq!(panel.ports_front.len(), 2);
                assert_eq!(panel.ports_back.len(), 2);
            }
            Shape::AsymmetricBreakout => {
                assert_eq!(panel.front_connector.as_deref(), Some("Mpo8"));
                assert_eq!(panel.back_connector.as_deref(), Some("LcDuplex"));
                assert_eq!(panel.back_positions, Some(2));
                assert_eq!(panel.ports_front.len(), 1);
                assert_eq!(panel.ports_back.len(), 2);
            }
            Shape::PartiallyPopulatedBreakout => {
                // Declared capacity is authored; populated faces are not
                // enumerated or padded into synthetic sentinels.
                assert_eq!(panel.positions, 1);
                assert_eq!(panel.back_positions, Some(2));
                assert!(panel.ports_front.is_empty(), "{:?}", panel.ports_front);
                assert_eq!(panel.ports_back, vec!["panel/p.p1.back".to_string()]);
            }
        }

        let trusted = validate_fabricdef_root(
            fabric_trust::FabricDefRootSource::Generated,
            &crate::materialized_panel_projection::checked_connector_catalog(),
            unverified(&fabric, "panel source"),
        )
        .expect("hash-rooted FabricDef");
        validate_materialized_view(&trusted, unverified(normal, "normal view"))
            .unwrap_or_else(|error| panic!("{shape:?} normal view must mint: {error:?}"));
    }
}

#[test]
fn populated_front_face_list_and_scalar_fields_are_bound() {
    let fabric = panel_fabric(Shape::SymmetricFallback);
    let view = materialize(&fabric, MaterializeDefaults::default()).expect("materialize");
    let trusted = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::materialized_panel_projection::checked_connector_catalog(),
        unverified(&fabric, "panel source"),
    )
    .expect("FabricDef root");
    let mut cases = Vec::new();
    let mut changed = view.clone();
    changed.panels[0].ports_front.pop();
    cases.push(("populated front faces", changed));
    let mut changed = view.clone();
    changed.panels[0].ports_front.reverse();
    cases.push(("front face order", changed));
    let mut changed = view.clone();
    changed.panels[0].connector_type = "LcDuplex".into();
    cases.push(("fallback connector type", changed));
    let mut changed = view.clone();
    changed.panels[0].positions = 3;
    cases.push(("front count", changed));
    let mut changed = view.clone();
    changed.panels[0].panel_type = "forged".into();
    cases.push(("panel type", changed));
    let mut changed = view.clone();
    changed.panels[0].label = None;
    cases.push(("label", changed));
    // A symmetric panel must not gain explicit overrides equal to its fallback.
    let mut changed = view.clone();
    changed.panels[0].back_positions = Some(2);
    cases.push(("redundant back count override", changed));
    let mut changed = view;
    changed.panels[0].back_connector = Some("Mpo8".into());
    cases.push(("redundant back connector override", changed));
    for (field, changed) in cases {
        let error = validate_materialized_view(&trusted, unverified(changed, field))
            .err()
            .unwrap_or_else(|| panic!("changed panel {field} must not mint"));
        let MaterializedValidationError::Unmet(unmet) = error else {
            panic!("expected unmet obligation for {field}, got {error:?}");
        };
        assert!(
            unmet.iter().any(|item| matches!(
                item,
                MaterializedUnmet::PanelPhysicalMismatch { id, .. }
                    | MaterializedUnmet::PanelProjectionInvalid { id, .. }
                    if id == "panel/p"
            )),
            "panel {field} mismatch not reported: {unmet:?}"
        );
    }
}

/// RT-ARCH-361: the explicitly constructed and checked built-in connector
/// catalog this test binds at every FabricDef trust root.
fn checked_connector_catalog() -> fabric_model::connector_geometry::CheckedConnectorCatalog {
    fabric_model::connector_geometry::CheckedConnectorCatalog::select_builtin()
        .expect("built-in connector catalog is checked")
}
