#![cfg(feature = "verilog")]
//! RT-ARCH-797: board-scale lengths and positions are exact. Authors write
//! units; CompuTwin holds integer nanometers and never rounds.
use serde_json::{json, Value};
use std::{fs, path::Path};

const ASSIGNMENT: &str = "set_property RT_ROUTE_POLICY fixed [get_cells site/cable]\nset_property RT_ROUTE_SEGMENTS {run} [get_cells site/cable]\n";

/// A one-segment route between two decimal-millimeter connector positions,
/// with the cable stock authored in micrometers.
fn board(
    left_mm: &str,
    right_mm: &str,
    polyline_m: [[f64; 3]; 2],
    stock_um: u64,
) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct");
    for name in ["design.v", "design.json", "devices.json"] {
        fs::copy(source.join(name), dir.path().join(name)).unwrap();
    }
    let path = dir.path().join("design.v");
    let design = fs::read_to_string(&path).unwrap().replace(
        "module design;",
        "(* rt_spec = \"example.board.v1\" *) module site;",
    );
    fs::write(
        &path,
        format!("{design}\nmodule design; site site(); endmodule\n"),
    )
    .unwrap();
    let path = dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    specs["components"][1]["facts"]["length"] =
        json!({"value": {"literal": stock_um}, "unit": "micrometers"});
    specs["components"].as_array_mut().unwrap().push(json!({
        "id":"example.board.v1","revision":"1","kind":"datacenter",
        "source":{"title":"Board-scale geometry","reference":"fixture","revision":"1"},
        "physical_context":{
            "facility":{"units":"m","rooms":[{"id":"room","bounds":{"min":[0,0,0],"max":[1,1,1]}}]},
            "pathways":[{"id":"trace","name":"Trace","room":"room","segments":[
                {"id":"run","from":"left","to":"right","polyline":polyline_m}]}],
            "route_policies":[{"id":"fixed","objective":"manual"}]
        }
    }));
    fs::write(path, serde_json::to_vec(&specs).unwrap()).unwrap();
    let path = dir.path().join("design.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    manifest["constraints"] = json!(["constraints.tcl"]);
    fs::write(path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    fs::write(
        dir.path().join("constraints.tcl"),
        format!(
            "set_property RT_CONNECTOR_POSITION_MM {{{left_mm}}} [get_pins site/left/uplink]\n\
             set_property RT_CONNECTOR_POSITION_MM {{{right_mm}}} [get_pins site/right/uplink]\n\
             {ASSIGNMENT}"
        ),
    )
    .unwrap();
    dir
}

/// A 40.02 mm route between connectors at x = 1 mm and x = 41.02 mm.
fn spike(stock_um: u64) -> tempfile::TempDir {
    board(
        "1 2 1",
        "41.02 2 1",
        [[0.001, 0.002, 0.001], [0.04102, 0.002, 0.001]],
        stock_um,
    )
}

/// Mark-1's spike cases: centimeter storage could not tell these apart.
#[test]
fn stock_shorter_than_route_by_ten_micrometers_is_rejected() {
    let error = match crate::phys::build(&spike(40_010).path().join("design.v")) {
        Ok(_) => panic!("40.01 mm stock must not fit 40.02 mm route"),
        Err(error) => error,
    };
    let message = format!("{error:#}");
    assert!(
        message
            .contains("authored cable stock is shorter than assigned route (40.01 mm < 40.02 mm)"),
        "{message}"
    );
    for stock_um in [40_020, 40_030] {
        let dir = spike(stock_um);
        let compiled = crate::phys::build(&dir.path().join("design.v"))
            .unwrap_or_else(|error| panic!("{stock_um} um stock must fit: {error:#}"));
        let view =
            fabric_engine::materialization::materialize(&compiled.fabric, Default::default())
                .unwrap();
        let view = serde_json::to_value(view).unwrap();
        assert_eq!(view["cable_routes"][0]["status"], "valid");
        assert_eq!(view["cable_routes"][0]["length_m"], 0.04002);
        assert_eq!(
            compiled.fabric.connections[0].length_nm.unwrap().nm(),
            stock_um * 1_000
        );
    }
}

#[test]
fn decimal_millimeter_connector_position_persists_and_reopens_exactly() {
    let dir = board(
        "12.8375 2 1",
        "52.8375 2 1",
        [[0.0128375, 0.002, 0.001], [0.0528375, 0.002, 0.001]],
        40_000,
    );
    let compiled = crate::phys::build(&dir.path().join("design.v")).unwrap();
    let exact = |fabric: &fabric_model::FabricDef| {
        let mut xs = fabric
            .connectors
            .iter()
            .filter_map(|c| c.position)
            .map(|p| fabric_model::numeric::exact_nanometers(p.x).unwrap())
            .collect::<Vec<_>>();
        xs.sort();
        xs
    };
    assert_eq!(exact(&compiled.fabric), vec![12_837_500, 52_837_500]);
    drop(dir);
    let (_stored, reopened) = compiled.reopen().unwrap();
    assert_eq!(exact(&reopened.fabric), vec![12_837_500, 52_837_500]);
    compiled.assert_round_trip();
}

#[test]
fn coordinate_finer_than_one_nanometer_is_rejected_with_value_and_unit() {
    let dir = board(
        "1.0000001 2 1",
        "41.02 2 1",
        [[0.001, 0.002, 0.001], [0.04102, 0.002, 0.001]],
        40_030,
    );
    let message = match crate::phys::build(&dir.path().join("design.v")) {
        Ok(_) => panic!("sub-nanometer coordinate must reject"),
        Err(error) => format!("{error:#}"),
    };
    assert!(
        message.contains("coordinate 1.0000001 mm is finer than one nanometer"),
        "{message}"
    );
}
