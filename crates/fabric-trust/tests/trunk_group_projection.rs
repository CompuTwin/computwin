//! RT-ARCH-135: the materialized trust boundary re-derives trunk groups from
//! the same projection as materialization and rejects forged trunk groups.

use std::collections::BTreeMap;

use fabric_engine::materialization::materialize;
use fabric_model::{
    CableClassSpec, CableMedium, CableWeightOverrideSpec, ConnectorDef, FabricDef,
    MaterializeDefaults, MaterializedView, PatchPanelDef, Pathway, PathwaySegment, PositionDef,
    RackDef, SplitPolicy, TrunkWeightOverrideSpec,
};
use fabric_trust::{validate_materialized, MaterializedUnmet};

fn rack(id: &str, row: &str, x: f64) -> RackDef {
    RackDef {
        id: id.to_string(),
        row: Some(row.to_string()),
        position: Some(0),
        position_3d: Some(PositionDef { x, y: 0.0, z: 0.0 }),
        rack_type: "compute".to_string(),
        template: None,
        part: None,
        rotation_udeg: None,
        orientation: None,
        envelope_mm: None,
    }
}

fn panel(id: &str, rack_id: &str) -> PatchPanelDef {
    PatchPanelDef {
        front_ports: None,
        back_ports: None,
        geometry: None,
        row_layout: None,
        id: id.to_string(),
        rack_id: rack_id.to_string(),
        positions: 4,
        connector_type: "Mpo8".to_string(),
        panel_type: "MPO8".to_string(),
        label: None,
        position_3d: None,
        height_u: Some(1),
        tray: None,
        part: None,
        modules: vec![],
        accessories: vec![],
        template: None,
        wiring: None,
        front_connector: None,
        back_connector: None,
        back_positions: None,
    }
}

fn connector(id: String, x: f64, i: usize) -> ConnectorDef {
    ConnectorDef {
        authored_cable_id: None,
        id: id.into(),
        connector_type: "Mpo8".to_string(),
        bind_port: None,
        parent: None,
        parent_index: None,
        position: Some(PositionDef {
            x,
            y: 2.0,
            z: i as f64 * 0.02,
        }),
        mate_key: Some(format!("trunk.{i}")),
        bundle_name: None,
        label: None,
        label_positions: None,
        length_m: Some(4.0),
        part: None,
        medium: Some(CableMedium::Fiber),
    }
}

fn weighted_trunk_fabric() -> FabricDef {
    let mut fabric = FabricDef::new("trust-weighted-trunks");
    fabric.cable_classes = BTreeMap::from([(
        "mpo8".to_string(),
        CableClassSpec {
            strands: Some(8),
            connector_type: Some("Mpo8".to_string()),
            media: Some("fiber".to_string()),
            weight_kg_per_m: Some(0.38),
            source: Some("vendor".to_string()),
            ..Default::default()
        },
    )]);
    fabric.cable_overrides.push(CableWeightOverrideSpec {
        selector: "trunk.*".to_string(),
        cable_class: Some("mpo8".to_string()),
        ..Default::default()
    });
    fabric.trunk_overrides.push(TrunkWeightOverrideSpec {
        selector: "trunk:leaf0->rack0".to_string(),
        weight_kg_per_m: Some(2.0),
        source: Some("measured".to_string()),
    });
    fabric.pathways.push(Pathway {
        id: Some("compute-to-leaf".to_string()),
        name: "Compute to leaf".to_string(),
        pathway_type: "tray".to_string(),
        description: None,
        room: None,
        max_kg_per_m: Some(40.0),
        max_fill_ratio: None,
        segments: vec![PathwaySegment {
            id: Some("main".to_string()),
            polyline: vec![[0.0, 2.0, 0.0], [4.0, 2.0, 0.0]],
            max_bundle_kg_per_m: Some(1.0),
            split_policy: Some(SplitPolicy::Auto),
            ..Default::default()
        }],
    });
    fabric.add_rack(rack("rack0", "compute", 0.0));
    fabric.add_rack(rack("leaf0", "leaf", 4.0));
    fabric.add_panel(panel("rack0.pp", "rack0"));
    fabric.add_panel(panel("leaf0.pp", "leaf0"));
    for i in 0..4 {
        fabric.add_connector(connector(format!("rack0.pp.p{i}.front"), 0.0, i));
        fabric.add_connector(connector(format!("leaf0.pp.p{i}.front"), 4.0, i));
    }
    fabric
}

fn trunk_unmet(fabric: &FabricDef, view: &MaterializedView) -> Vec<MaterializedUnmet> {
    validate_materialized(fabric, view)
        .into_iter()
        .filter(|unmet| format!("{unmet:?}").contains("TrunkGroup"))
        .collect()
}

#[test]
fn faithful_trunk_groups_are_accepted_and_forged_trunk_groups_are_rejected() {
    let fabric = weighted_trunk_fabric();
    let view = materialize(&fabric, MaterializeDefaults::default()).expect("materialize");
    assert_eq!(
        view.trunk_groups.len(),
        2,
        "2.0 kg/m override splits under 1.0"
    );
    assert!(
        trunk_unmet(&fabric, &view).is_empty(),
        "faithful trunk groups must be accepted"
    );

    let mut forgeries: Vec<(&str, Box<dyn Fn(&mut MaterializedView)>)> = vec![
        (
            "class-derived total mass under an override",
            Box::new(|view| {
                for group in &mut view.trunk_groups {
                    group.total_weight_kg = 0.38 * 2.0 * 4.0;
                }
            }),
        ),
        (
            "linear mass",
            Box::new(|view| view.trunk_groups[0].weight_kg_per_m = 0.5),
        ),
        (
            "fabricated violation",
            Box::new(|view| {
                view.trunk_groups[0]
                    .violations
                    .push("max_bundle_kg_per_m".to_string())
            }),
        ),
        (
            "dropped split",
            Box::new(|view| {
                view.trunk_groups.truncate(1);
            }),
        ),
        (
            "unassessed obligation erased",
            Box::new(|view| {
                let mut value = serde_json::to_value(&view.trunk_groups[0]).unwrap();
                value.as_object_mut().unwrap().remove("unassessed");
                view.trunk_groups[0] = serde_json::from_value(value).unwrap();
            }),
        ),
        (
            "limit removed",
            Box::new(|view| view.trunk_groups[0].max_bundle_kg_per_m = None),
        ),
    ];
    for (name, forge) in forgeries.drain(..) {
        let mut forged = view.clone();
        forge(&mut forged);
        assert!(
            !trunk_unmet(&fabric, &forged).is_empty(),
            "forged trunk groups ({name}) must be rejected"
        );
    }
}
