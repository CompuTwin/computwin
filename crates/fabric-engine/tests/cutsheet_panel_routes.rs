//! RT-ARCH-115: a model whose panel endpoints are typed faces traces every panel-routed logical
//! connection as an exact `PatchSrc -> Trunk -> PatchDst` route, and a model whose panel
//! endpoints are opaque (no typed face) cannot establish physical routes (RT-ARCH-809: the models
//! are the native `cutsheet-sample-infer` design and a mutation of it, not saved imports).
//!
//! The design is eight computers patched 1 m to the faces of their rack panel, 3 m trunks to the
//! leaf rack's panel and 1 m drops to the leaf; each routed connection is therefore 5 m.

use std::{path::PathBuf, sync::Arc};

use fabric_engine::physical_routes::{
    diagnose_physical_route_for_connection, diagnose_physical_routes, PhysicalCableRole,
    PhysicalRouteSegment,
};
use fabric_model::FabricDef;

const COMPUTERS: usize = 8;
const PATCH_NM: u64 = 1_000_000_000;
const TRUNK_NM: u64 = 3_000_000_000;

fn design() -> FabricDef {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs/cutsheet-sample-infer/design.v");
    let archive = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::build_archive(
        &path,
        archive.path(),
        Default::default(),
        false,
    )
    .unwrap();
    let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    fabric_engine::model_store::physical::load_primary(&db)
        .unwrap()
        .fabric()
        .unwrap()
}

/// Strip what makes a panel endpoint a typed face: the panels no longer declare their faces, and
/// the connectors on them are bound to no face, so each endpoint is only an opaque name.
fn make_panel_endpoints_opaque(fabric: &mut FabricDef) {
    for panel in &mut fabric.panels {
        panel.front_ports = None;
        panel.back_ports = None;
    }
    for connector in &mut fabric.connectors {
        if connector
            .bind_port
            .as_deref()
            .is_some_and(|p| p.contains("/panel/"))
        {
            connector.bind_port = None;
        }
    }
}

#[test]
fn opaque_panel_endpoints_cannot_establish_physical_routes() {
    let typed = design();
    assert!(
        diagnose_physical_routes(Arc::new(typed.clone())).is_ok(),
        "the typed model establishes its routes"
    );
    let mut opaque = typed;
    make_panel_endpoints_opaque(&mut opaque);
    let error = diagnose_physical_routes(Arc::new(opaque))
        .err()
        .expect("opaque panel endpoints must not be promoted to panel faces");
    assert!(
        format!("{error:#}").contains("route terminated at an unbound non-panel connector"),
        "{error:#}"
    );
}

#[test]
fn typed_panel_faces_trace_exact_patch_trunk_patch_routes() {
    let fabric = design();

    // The panels carry the authored declaration of their faces: the specification's front and
    // back positions, one typed face per position, and no face on any other name.
    assert_eq!(fabric.panels.len(), 2);
    for panel in &fabric.panels {
        assert_eq!(panel.positions as usize, COMPUTERS);
        assert_eq!(panel.effective_back_positions() as usize, COMPUTERS);
        assert_eq!(
            panel.front_ports.as_deref(),
            Some(
                &(0..COMPUTERS)
                    .map(|i| format!("{}/f{i}", panel.id))
                    .collect::<Vec<_>>()[..]
            )
        );
        assert_eq!(
            panel.back_ports.as_deref(),
            Some(
                &(0..COMPUTERS)
                    .map(|i| format!("{}/b{i}", panel.id))
                    .collect::<Vec<_>>()[..]
            )
        );
    }
    // Every connector on a panel is bound to one of the panel's declared faces, and every
    // declared face carries exactly one cable.
    let faces: Vec<&String> = fabric
        .panels
        .iter()
        .flat_map(|p| p.front_ports.iter().chain(&p.back_ports).flatten())
        .collect();
    let mut bound: Vec<&String> = fabric
        .connectors
        .iter()
        .filter_map(|c| c.bind_port.as_ref())
        .filter(|p| p.contains("/panel/"))
        .collect();
    bound.sort();
    let mut declared = faces.clone();
    declared.sort();
    assert_eq!(bound, declared, "no opaque panel endpoint survives");

    let fabric = Arc::new(fabric);
    let index = diagnose_physical_routes(Arc::clone(&fabric)).expect("exact physical routes");
    let mut through_panel = 0;
    for (ordinal, connection) in fabric.connections.iter().enumerate() {
        let route = diagnose_physical_route_for_connection(&index, ordinal)
            .expect("trace")
            .into_route_for_diagnostic_rendering();
        let cables = route
            .segments
            .iter()
            .filter_map(|segment| match segment {
                PhysicalRouteSegment::Cable {
                    mate_key,
                    role,
                    length,
                    ..
                } => Some((mate_key.clone(), *role, *length)),
                PhysicalRouteSegment::PanelCross { .. } => None,
            })
            .collect::<Vec<_>>();
        if connection.segment_cable_ids.len() == 1 {
            // A direct cable: the uplinks.
            assert_eq!(cables.len(), 1);
            continue;
        }
        through_panel += 1;
        let mut authored = connection.segment_cable_ids.clone();
        let mut traced = cables
            .iter()
            .map(|(mate_key, _, _)| mate_key.clone())
            .collect::<Vec<_>>();
        authored.sort();
        traced.sort();
        assert_eq!(
            traced, authored,
            "route follows the exact authored segment cable IDs"
        );
        assert_eq!(
            cables.iter().map(|(_, role, _)| *role).collect::<Vec<_>>(),
            vec![
                PhysicalCableRole::PatchSrc,
                PhysicalCableRole::Trunk,
                PhysicalCableRole::PatchDst
            ]
        );
        let lengths = cables
            .iter()
            .map(|(_, _, length)| length.expect("authored segment length").nm())
            .collect::<Vec<_>>();
        assert_eq!(lengths, [PATCH_NM, TRUNK_NM, PATCH_NM]);
        assert_eq!(
            connection.length_nm.unwrap().nm(),
            lengths.iter().sum::<u64>()
        );
    }
    // One routed connection per computer; the other connections are direct cables.
    assert_eq!(through_panel, COMPUTERS);
    assert_eq!(fabric.connections.len(), 2 * COMPUTERS);
}

/// RT-ARCH-180: the cut-sheet import under a `computwin.cutsheet-panels/v1`
/// contract with two noncommuting shuffled panels. A source port crosses a
/// panel from its front position to its back position, so the contract's
/// bindings must agree with the authored wiring.
///
/// pp1 wiring `[1,2,0]` (front 0 -> back 1, 1 -> 2, 2 -> 0) with source ports
/// p1, p2, p3 at front 0, 1, 2 and therefore back 1, 2, 0. pp2 wiring
/// `[1,0,2]` with q1, q2, q3 at front 0, 1, 2 and back 1, 0, 2. Trunk `i`
/// joins pp1 back `p_i` to pp2 back `q_i`.
#[test]
fn cutsheet_panel_contract_keeps_shuffled_wiring_and_rejects_contradicting_bindings() {
    use fabric_model::{
        connector_id::{ConnectorId, PanelSide},
        parse_cutsheet_with_panel_contract, CutSheetOptions, CutSheetPanelContract,
    };
    use serde_json::{json, Value};

    let directory = tempfile::tempdir().unwrap();
    let mut sheet = String::from(
        "cable_id,a_device,a_port,a_type,b_device,b_port,b_type,connector_a,connector_b,strands,length_m,cable_type,bundle,status\n",
    );
    for (i, q) in [1, 2, 3].into_iter().enumerate() {
        sheet += &format!(
            "PATCH-A{q},leaf-01,ports/leaf-01/p{i},interface,pp1,panels/pp1/p{q},front_port,LcDuplex,LcDuplex,2,1.5,patch,,active\n\
             TRUNK-{q},pp1,panels/pp1/p{q},rear_port,pp2,panels/pp2/q{q},rear_port,LcDuplex,LcDuplex,2,15.0,trunk,,active\n\
             PATCH-B{q},pp2,panels/pp2/q{q},front_port,spine-01,ports/spine-01/p{i},interface,LcDuplex,LcDuplex,2,1.5,patch,,active\n"
        );
    }
    let sheet_path = directory.path().join("sheet.csv");
    std::fs::write(&sheet_path, sheet).unwrap();
    let devices_path = directory.path().join("devices.json");
    std::fs::write(
        &devices_path,
        json!({
            "format": "computwin.cutsheet-devices/v1",
            "switch_tiers": ["leaf", "spine"],
            "devices": [
                {"name": "leaf-01", "type": "switch", "tier": "leaf", "height_u": 1},
                {"name": "spine-01", "type": "switch", "tier": "spine", "height_u": 1},
                {"name": "pp1", "type": "patch_panel", "height_u": 1},
                {"name": "pp2", "type": "patch_panel", "height_u": 1}
            ]
        })
        .to_string(),
    )
    .unwrap();
    let bindings = |names: &str, positions: [u32; 3]| -> Value {
        Value::Array(
            positions
                .iter()
                .enumerate()
                .map(|(i, position)| {
                    json!({"source_port": format!("panels/{names}{}", i + 1), "position": position})
                })
                .collect(),
        )
    };
    let contract = |wiring_one: Value| -> String {
        let face = json!({"positions": 3, "connector": "LcDuplex"});
        json!({
            "format": "computwin.cutsheet-panels/v1",
            "panels": [
                {"device": "pp1", "front": face, "back": face, "wiring": wiring_one,
                 "front_bindings": bindings("pp1/p", [0, 1, 2]),
                 "back_bindings": bindings("pp1/p", [1, 2, 0])},
                {"device": "pp2", "front": face, "back": face,
                 "wiring": {"type":"shuffle","mapping":[1,0,2]},
                 "front_bindings": bindings("pp2/q", [0, 1, 2]),
                 "back_bindings": bindings("pp2/q", [1, 0, 2])}
            ]
        })
        .to_string()
    };
    let import = |contract: &str| {
        let contract = CutSheetPanelContract::from_json(contract)?;
        let options = CutSheetOptions {
            device_metadata: Some(devices_path.clone()),
            medium: Some(fabric_model::CableMedium::Fiber),
            ..CutSheetOptions::default()
        };
        parse_cutsheet_with_panel_contract(
            std::fs::File::open(&sheet_path).unwrap(),
            &options,
            Some(&contract),
        )
    };

    let cycle = json!({"type":"shuffle","mapping":[1,2,0]});
    let result = import(&contract(cycle.clone())).unwrap();
    for (panel, wiring) in [
        ("pp1", cycle.clone()),
        ("pp2", json!({"type":"shuffle","mapping":[1,0,2]})),
    ] {
        let found = result.fabric.panels.iter().find(|p| p.id == panel).unwrap();
        assert_eq!(
            serde_json::to_value(found.wiring.as_ref().unwrap()).unwrap(),
            wiring,
            "{panel}"
        );
    }
    // Every source port is bound to its hand-enumerated typed face.
    let mut actual: Vec<(String, bool, String, u32)> = result
        .panel_bindings
        .iter()
        .map(|b| {
            assert_eq!(
                b.connector,
                ConnectorId::panel_face_at(&b.panel, b.position, b.side)
            );
            (
                b.panel.clone(),
                b.side == PanelSide::Back,
                b.source_port.clone(),
                b.position,
            )
        })
        .collect();
    actual.sort();
    let mut expected = Vec::new();
    for (panel, names, front, back) in [
        ("pp1", "pp1/p", [0, 1, 2], [1, 2, 0]),
        ("pp2", "pp2/q", [0, 1, 2], [1, 0, 2]),
    ] {
        for i in 0..3 {
            let port = format!("panels/{names}{}", i + 1);
            expected.push((panel.to_owned(), false, port.clone(), front[i]));
            expected.push((panel.to_owned(), true, port, back[i]));
        }
    }
    expected.sort();
    assert_eq!(actual, expected);
    // The sheet's three logical links are leaf p_i to spine p_i.
    assert_eq!(result.fabric.connections.len(), 3);

    // Controls: a contract whose pp1 wiring is the inverse, the identity or a
    // different cycle contradicts the bindings of the first crossing.
    for (case, wiring, maps_to) in [
        ("inverse", json!({"type":"shuffle","mapping":[2,0,1]}), 2),
        ("identity", json!("straight_through"), 0),
        ("reverse", json!("reverse"), 2),
    ] {
        let error = import(&contract(wiring)).err().expect(case).to_string();
        let wanted = format!(
            "panel 'pp1' source port 'panels/pp1/p1' crosses front position 0 to back position 1, \
             but the authored wiring maps front 0 to [{maps_to}]"
        );
        assert!(error.contains(&wanted), "{case}: {error}");
    }
}
