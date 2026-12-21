//! RT-ARCH-121: contradictory lane-face and breakout pinouts reject at specification load,
//! before any instance is elaborated, and consistent declarations remain accepted.
use fabric_verilog::specification::*;
use serde_json::{json, Value};

/// One switch with four 100G lane terminals on an MPO-8 face and four LC branch terminals.
fn document() -> Value {
    let lane = |id: &str, index: u32| json!({"id":id,"modes":["eth100"],"connector":"Mpo8","logical_index":index,"lane_group":"face0"});
    let branch = |id: &str, index: u32| json!({"id":id,"modes":["eth25", "eth100"],"connector":"LcDuplex","logical_index":index});
    json!({"format":"computwin.specifications.v1","components":[{
        "id":"fixture.switch.v1","revision":"1","kind":"switch",
        "source":{"title":"Authored fixture","reference":"fixture:switch","revision":"1"},
        "interfaces":{
            "lanes":{"direction":"inout","granularity":"lane",
                "binding":{"kind":"fixed","terminals":["l0","l1","l2","l3"]}},
            "up":{"direction":"inout","granularity":"link",
                "binding":{"kind":"fixed","terminals":["up"]}},
            "branches":{"direction":"inout","granularity":"link",
                "binding":{"kind":"fixed","terminals":["b0","b1","b2","b3"]}}},
        "terminals":[lane("l0",0),lane("l1",1),lane("l2",2),lane("l3",3),
            {"id":"up","modes":["eth100"],"connector":"LcDuplex","logical_index":4},
            branch("b0",5),branch("b1",6),branch("b2",7),branch("b3",8)],
        "modes":[
            {"id":"eth25","protocol":"ethernet","rate_bps":{"literal":25000000000_u64},"lanes":{"literal":1}},
            {"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000_u64},"lanes":{"literal":1}},
            {"id":"ib100","protocol":"infiniband","rate_bps":{"literal":100000000000_u64},"lanes":{"literal":1}}],
        "lane_groups":[{"id":"face0","terminals":["l0","l1","l2","l3"]}],
        "breakouts":[{"id":"split","upstream":"up","downstream":["b0","b1","b2","b3"]}]
    }]})
}

fn rejects(doc: &Value, expected: &str) {
    let error = SpecificationRegistry::from_json(&doc.to_string())
        .expect_err("contradictory pinout must reject at specification load");
    assert!(error.to_string().contains(expected), "{error}");
}

#[test]
fn consistent_lane_face_and_breakout_pinout_is_accepted() {
    SpecificationRegistry::from_json(&document().to_string())
        .expect("four lanes on one MPO-8 face and a 4x25G-capable breakout are consistent");
}

#[test]
fn lane_face_mixing_connector_geometry_rejects() {
    let mut doc = document();
    doc["components"][0]["terminals"][3]["connector"] = json!("Mpo12");
    rejects(&doc, "lane group face0 mixes connector geometry");
    doc["components"][0]["terminals"][3]
        .as_object_mut()
        .unwrap()
        .remove("connector");
    rejects(&doc, "lane group face0 mixes connector geometry");
}

#[test]
fn lane_face_count_must_equal_known_connector_active_pairs() {
    let mut doc = document();
    // MPO-16 carries eight active pairs; four lane terminals cannot fill one face.
    for terminal in 0..4 {
        doc["components"][0]["terminals"][terminal]["connector"] = json!("Mpo16");
    }
    rejects(
        &doc,
        "lane group face0 has 4 lanes but connector Mpo16 carries 8",
    );
    // An uncatalogued connector keeps an unknown pair count; it is not guessed.
    for terminal in 0..4 {
        doc["components"][0]["terminals"][terminal]["connector"] = json!("vendor_backplane_x4");
    }
    SpecificationRegistry::from_json(&doc.to_string())
        .expect("unknown connector geometry stays unknown rather than rejected");
}

#[test]
fn breakout_terminals_have_exclusive_ownership() {
    let mut doc = document();
    doc["components"][0]["breakouts"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"again","upstream":"l0","downstream":["b3"]}));
    rejects(&doc, "terminal b3 belongs to multiple breakouts");
    let mut doc = document();
    doc["components"][0]["breakouts"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"nested","upstream":"b0","downstream":["l0"]}));
    rejects(&doc, "terminal b0 belongs to multiple breakouts");
}

#[test]
fn breakout_branches_share_a_protocol_with_the_upstream_terminal() {
    let mut doc = document();
    doc["components"][0]["terminals"][7]["modes"] = json!(["ib100"]);
    rejects(
        &doc,
        "breakout split terminal b2 shares no protocol with upstream up",
    );
}

#[test]
fn breakout_cannot_create_capacity_beyond_its_upstream_terminal() {
    let mut doc = document();
    // Every branch requires at least 100G, so four branches need 400G from a 100G upstream.
    for terminal in 5..9 {
        doc["components"][0]["terminals"][terminal]["modes"] = json!(["eth100"]);
    }
    rejects(
        &doc,
        "breakout split requires at least 400000000000 bit/s downstream but upstream up supports at most 100000000000",
    );
    // Unknown or parameterized rates are not compared: absent facts are not fabricated.
    doc["components"][0]["modes"][1]["rate_bps"] = json!({"unknown":"vendor rate unpublished"});
    SpecificationRegistry::from_json(&doc.to_string())
        .expect("an unknown upstream rate is not a contradiction");
}
