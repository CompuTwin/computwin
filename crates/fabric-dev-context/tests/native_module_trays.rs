//! A module tray and its modules are source-free query entities (RT-ARCH-814 step 4b.3g): the tray
//! is a tray with a height and a module count, a module states its tray and position, not a height.
use crate::support;
use fabric_dev_context::target_session::TargetSession;
use serde_json::{json, Value};

struct Opened {
    _dir: tempfile::TempDir,
    session: TargetSession,
}

/// Build the lane-shuffle example into a sealed `model.sqlite` archive and open a target session.
fn open() -> Opened {
    let dir = tempfile::tempdir().unwrap();
    let model = support::compile_design("lane-shuffle-two-stage", dir.path());
    let session = support::open_target(&model);
    Opened { _dir: dir, session }
}

fn properties_of(opened: &Opened, path: &str, kind: &str) -> Value {
    let detail = support::session_inspect(&opened.session, json!({"kind": kind, "path": path}));
    detail["properties"].clone()
}

#[test]
fn a_module_tray_is_a_tray_entity_and_a_module_states_its_tray_not_a_height() {
    let opened = open();
    // The shuffle tray at U1: 1U, 4 positions, a tray in the hierarchy, no passive role.
    let tray = properties_of(&opened, "plane/eor", "rack_equipment");
    assert_eq!(tray["node_kind"]["value"], "tray");
    assert_eq!(tray["module_positions"]["value"].as_f64(), Some(4.0));
    assert_eq!(tray["height_u"]["value"].as_f64(), Some(1.0));
    assert_eq!(tray["start_u"]["value"].as_f64(), Some(1.0));
    assert_eq!(tray["rack_id"]["value"], "plane");
    assert!(tray.get("equipment_role").is_none());
    // A part in it: its tray and position, and no height of its own.
    let part = properties_of(&opened, "plane/eor/slots[1]/part", "panel");
    assert_eq!(part["tray_id"]["value"], "plane/eor");
    assert_eq!(part["tray_position"]["value"].as_f64(), Some(1.0));
    assert!(part.get("height_u").is_none());
    assert_eq!(part["rack_id"]["value"], "plane");
    // A cassette in the second cassette tray, at U3, position 2.
    let tray = properties_of(&opened, "plane/cassettes[1]/tray", "rack_equipment");
    assert_eq!(tray["start_u"]["value"].as_f64(), Some(3.0));
    let cassette = properties_of(
        &opened,
        "plane/cassettes[1]/tray/slots[2]/cassette",
        "panel",
    );
    assert_eq!(cassette["tray_id"]["value"], "plane/cassettes[1]/tray");
    assert_eq!(cassette["tray_position"]["value"].as_f64(), Some(2.0));
}
