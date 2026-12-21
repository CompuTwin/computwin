#![cfg(feature = "verilog")]
//! The five facility-evolution projects share one 32-computer hall; they differ in the authored
//! facility context (RT-ARCH-809). The hall is verified by formulas and analysis, and the authored
//! context is checked against the specification that supplies it.
use crate::facility_source_oracle::{
    assert_authored_context, assert_geometry_diagnostics, assert_mutations_rejected,
    authored_context, check, compile_path, copied, BuiltFacility,
};
use serde_json::Value;

fn compile(name: &str) -> BuiltFacility {
    let dir = copied(name);
    compile_path(&dir.path().join("design.v"))
        .unwrap_or_else(|e| panic!("native facility {name}: {e:#}"))
}

#[test]
fn every_facility_evolution_step_is_the_same_hall_with_its_authored_context() {
    let mut contexts = Vec::new();
    for name in [
        "01_ideal",
        "02_column_introduced",
        "03_column_bypass",
        "04_weighted_trunks",
        "05_segment_limited_split",
    ] {
        let native = compile(name);
        check(&native);
        let context = authored_context(&format!("facility-evolution-{name}"));
        assert_authored_context(&native.fabric, &context);
        let mv = fabric_engine::materialization::materialize(&native.fabric, Default::default())
            .unwrap();
        assert_geometry_diagnostics(&mv, &context);
        let obstacles = context["facility"]["obstacles"]
            .as_array()
            .map_or(0, |o| o.len());
        assert_eq!(
            native.fabric.facility.as_ref().unwrap().obstacles.len(),
            obstacles
        );
        assert_eq!(native.fabric.pathways.len(), 2);
        assert_eq!(native.fabric.route_policies.len(), 1);
        assert!(native.fabric.route_policies[0].avoid_obstacles);
        assert_eq!(native.fabric.route_policies[0].max_length_m, Some(22.0));
        contexts.push(context["facility"].clone());
    }
    assert_ne!(
        contexts[0], contexts[1],
        "the column step changes the facility"
    );
}

#[test]
fn bypass_step_blocks_the_straight_segment_and_offers_a_detour() {
    let native = compile("03_column_bypass");
    let value = serde_json::to_value(&native.fabric).unwrap();
    let segments = value["pathways"][0]["segments"].as_array().unwrap();
    assert_eq!(segments.len(), 3);
    assert_eq!(segments[0]["blocked"], true);
    assert_eq!(segments[0]["blocked_by"], serde_json::json!(["column-a3"]));
    // The blocked segment runs through the column; the detour leaves the column's keepout.
    let column = &value["facility"]["obstacles"][0];
    let (cx, cz) = (
        column["shape"]["center"][0].as_f64().unwrap(),
        column["shape"]["center"][1].as_f64().unwrap(),
    );
    let reach =
        column["shape"]["radius_m"].as_f64().unwrap() + column["keepout_m"].as_f64().unwrap();
    let near = |seg: &Value| {
        seg["polyline"].as_array().unwrap().windows(2).any(|w| {
            let (a, b) = (&w[0], &w[1]);
            // Distance from the column centre to the segment in the floor plane (x, z).
            let p = |v: &Value| (v[0].as_f64().unwrap(), v[2].as_f64().unwrap());
            let ((ax, az), (bx, bz)) = (p(a), p(b));
            let (dx, dz) = (bx - ax, bz - az);
            let t = (((cx - ax) * dx + (cz - az) * dz) / (dx * dx + dz * dz)).clamp(0.0, 1.0);
            ((ax + t * dx - cx).hypot(az + t * dz - cz)) < reach
        })
    };
    for seg in &segments[..3] {
        assert_eq!(
            seg["blocked"].as_bool().unwrap_or(false),
            near(seg),
            "{}: blocked exactly when it passes within the column keepout",
            seg["id"]
        );
    }
    assert!(native.fabric.cable_route_assignments.is_empty());
    let mv =
        fabric_engine::materialization::materialize(&native.fabric, Default::default()).unwrap();
    assert!(
        mv.cable_routes.is_empty(),
        "bypass descriptions do not assign routes"
    );
}

#[test]
fn facility_hall_mutations_are_rejected() {
    assert_mutations_rejected(&compile("01_ideal").fabric);
}
