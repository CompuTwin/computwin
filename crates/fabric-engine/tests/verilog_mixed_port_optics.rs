#![cfg(feature = "verilog")]
//! RT-ARCH-814 4b.3d-small: a switch with link-granular ports and lane-granular
//! faces carries installed optics on both kinds. A slice on a link port is one
//! whole-link face; a slice on a face lane belongs to a four-lane face.
use serde_json::{json, Value};
use std::fs;

const DESIGN: &str = r#"
(* blackbox, rt_spec = "fixture.mixed.v1" *)
module mixed(inout wire down, inout wire [3:0] up); endmodule
module design;
    wire d;
    wire [3:0] u;
    mixed sw(.down(d), .up(u));
endmodule
"#;

fn source() -> Value {
    json!({"title": "Illustrative mixed switch", "reference": "fixture", "revision": "1"})
}

fn mixed(edit: impl Fn(&mut Value)) -> Value {
    let lanes: Vec<String> = (0..4).map(|i| format!("u{i}")).collect();
    let mut terminals = vec![json!({"id": "d0", "logical_index": 0, "modes": ["eth400"],
        "connector": "Mpo12"})];
    terminals.extend(lanes.iter().enumerate().map(|(i, t)| {
        json!({"id": t, "logical_index": i + 1, "modes": ["eth100"], "connector": "Mpo12",
               "lane_group": "face0"})
    }));
    let mut spec = json!({
        "id": "fixture.mixed.v1", "revision": "1", "kind": "switch", "switch_tier": "leaf",
        "source": source(),
        "interfaces": {
            "down": {"direction": "inout", "granularity": "link",
                     "binding": {"kind": "fixed", "terminals": ["d0"]}, "required": false},
            "up": {"direction": "inout", "granularity": "lane",
                   "binding": {"kind": "fixed", "terminals": lanes}, "required": false}},
        "terminals": terminals,
        "lane_groups": [{"id": "face0", "terminals": lanes}],
        "modes": [
            {"id": "eth400", "protocol": "ethernet", "rate_bps": {"literal": 400_000_000_000u64}},
            {"id": "eth100", "protocol": "ethernet",
             "rate_bps": {"literal": 100_000_000_000u64}, "lanes": {"literal": 1}}],
        "port_capacity_partitions": [
            {"id": "cage_down", "form_factor": "OSFP", "capacity_bps": 400_000_000_000u64,
             "slices": [{"terminal": "d0", "capacity_bps": 400_000_000_000u64}],
             "lane_mapping_unknown": "fixture"},
            {"id": "cage_up", "form_factor": "OSFP", "capacity_bps": 400_000_000_000u64,
             "slices": lanes.iter().map(|t| json!({"terminal": t, "capacity_bps": 100_000_000_000u64}))
                 .collect::<Vec<_>>(),
             "lane_mapping_unknown": "fixture"}],
        "transceivers": [
            {"id": "x_down", "partition": "cage_down", "port_index": 0, "catalog_ref": "osfp_400g_mpo12"},
            {"id": "x_up", "partition": "cage_up", "port_index": 1, "catalog_ref": "osfp_400g_mpo12_4x100g"}],
        "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}}
    });
    edit(&mut spec);
    spec
}

fn compile(spec: Value) -> anyhow::Result<crate::phys::PhysicalTestBuild> {
    let dir = tempfile::tempdir().unwrap();
    let specs = json!({"format": "computwin.specifications.v1", "components": [spec]});
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    fs::write(dir.path().join("design.v"), DESIGN).unwrap();
    fs::write(
        dir.path().join("design.json"),
        json!({"format": "computwin.design.v1", "top": "design", "sources": ["design.v"],
               "include_dirs": [], "library_dirs": [], "defines": {},
               "specifications": ["devices.json"], "constraints": [],
               "parameters": {}, "parameter_domains": {}, "objectives": []})
        .to_string(),
    )
    .unwrap();
    crate::phys::build(&dir.path().join("design.v"))
}

fn refusal(spec: Value) -> String {
    match compile(spec) {
        Ok(_) => panic!("a slice that is neither a port nor a face lane was accepted"),
        Err(error) => format!("{error:#}"),
    }
}

#[test]
fn a_link_port_and_a_lane_face_each_carry_an_installed_optic() {
    let compiled = compile(mixed(|_| {})).expect("mixed switch with both optics lowers");
    let optics = &compiled.fabric.transceivers;
    assert_eq!(optics.len(), 2);
    let down = optics.iter().find(|t| t.id.ends_with("x_down")).unwrap();
    assert_eq!(down.connector_ids.len(), 1);
    assert!(down.connector_ids[0].ends_with("/d0"));
    assert_eq!(down.connector_types, vec!["Mpo12"]);
    assert!(
        down.connector_lane_ports.is_empty(),
        "a link port has no lane ports"
    );
    let up = optics.iter().find(|t| t.id.ends_with("x_up")).unwrap();
    assert_eq!(up.connector_ids.len(), 1);
    assert_eq!(up.connector_lane_ports.len(), 1);
    assert_eq!(up.connector_lane_ports[0].len(), 4);
    assert_eq!(up.capacity_bps, 400_000_000_000);
}

#[test]
fn a_link_port_may_stay_bare_next_to_an_optical_lane_face() {
    let compiled = compile(mixed(|spec| {
        spec["port_capacity_partitions"]
            .as_array_mut()
            .unwrap()
            .remove(0);
        spec["transceivers"].as_array_mut().unwrap().remove(0);
    }))
    .expect("a bare link port next to an optical face lowers");
    assert_eq!(compiled.fabric.transceivers.len(), 1);
}

#[test]
fn a_slice_that_is_neither_a_link_port_nor_a_face_lane_is_refused() {
    // A terminal in no interface and no lane group.
    let error = refusal(mixed(|spec| {
        spec["terminals"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id": "s0", "logical_index": 9, "modes": ["eth400"]}));
        spec["port_capacity_partitions"][0]["slices"][0]["terminal"] = json!("s0");
        spec["transceivers"].as_array_mut().unwrap().remove(0);
    }));
    assert!(
        error.contains("face lane or a link-granular port"),
        "{error}"
    );
}

#[test]
fn a_partition_may_not_mix_a_link_port_with_face_lanes() {
    let error = refusal(mixed(|spec| {
        spec["transceivers"].as_array_mut().unwrap().clear();
        let partitions = spec["port_capacity_partitions"].as_array_mut().unwrap();
        partitions[0]["slices"] = json!([
            {"terminal": "d0", "capacity_bps": 400_000_000_000u64},
            {"terminal": "u0", "capacity_bps": 100_000_000_000u64}]);
        partitions[0]["capacity_bps"] = json!(500_000_000_000u64);
        partitions[1]["slices"].as_array_mut().unwrap().remove(0);
        partitions[1]["capacity_bps"] = json!(300_000_000_000u64);
    }));
    assert!(
        error.contains("mixes face lanes and link-granular ports"),
        "{error}"
    );
}
