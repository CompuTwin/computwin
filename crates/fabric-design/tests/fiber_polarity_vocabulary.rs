//! RT-ARCH-817, "Fiber type, grade and polarity": the specification format reads a cable's
//! `fiber` and `polarity`, a passive part's `fiber`, `face_adapter` and `fiber_map`, and an
//! optical mode's `fiber_type` and `reach` per grade, and checks each: a grade belongs to its
//! type, a multimode fiber states its grade, a copper cable states none, `type_c` is refused on a
//! duplex cord, an adapter of one mated pair has one adapter and no map, a by-grade reach states
//! the type, and every fact has a source that cites or is configured intent. A specification
//! without them is unchanged.
use fabric_design::specification::{
    FaceAdapter, FiberGrade, FiberMap, FiberType, PanelFaceAdapter, PanelFiber, Reach,
    SpecificationRegistry, SPECIFICATION_FORMAT,
};
use fabric_model::PolarityType;
use serde_json::{json, Value};

const CONFIGURED: &str = "Configured fiber and polarity fixture";

fn source(title: &str, reference: &str, revision: &str) -> Value {
    json!({"title": title, "reference": reference, "revision": revision})
}

fn configured() -> Value {
    source(CONFIGURED, "test", "1")
}

fn cable(medium: &str, connector: &str, positions: u64, extra: Value, source: Value) -> Value {
    let mut cable = json!({"medium": medium, "positions": {"literal": positions}});
    cable
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    json!({
        "id": "fixture.cable.v1", "revision": "1", "kind": "cable", "source": source,
        "cable": cable,
        "interfaces": {"a": {"direction": "inout", "granularity": "link",
                             "binding": {"kind": "fixed", "terminals": ["a0"]}},
                       "b": {"direction": "inout", "granularity": "link",
                             "binding": {"kind": "fixed", "terminals": ["b0"]}}},
        "terminals": [{"id": "a0", "modes": ["m"], "connector": connector},
                      {"id": "b0", "modes": ["m"], "connector": connector}],
        "modes": [{"id": "m", "protocol": "ethernet"}]
    })
}

fn panel(extra: Value, source: Value) -> Value {
    let mut panel = json!({"front": ["f"], "back": ["b"], "wiring": "straight_through",
                           "strand_continuity": "identity", "signal_model": "transparent"});
    panel
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    json!({
        "id": "fixture.panel.v1", "revision": "1", "kind": "panel", "source": source,
        "panel": panel,
        "interfaces": {"front": {"direction": "inout", "granularity": "link",
                                 "binding": {"kind": "fixed", "terminals": ["f"]}},
                       "back": {"direction": "inout", "granularity": "link",
                                "binding": {"kind": "fixed", "terminals": ["b"]}}},
        "terminals": [{"id": "f", "modes": ["m"], "connector": "Mpo12"},
                      {"id": "b", "modes": ["m"], "connector": "Mpo12"}],
        "modes": [{"id": "m", "protocol": "ethernet"}]
    })
}

fn device(mode: Value) -> Value {
    json!({
        "id": "fixture.device.v1", "revision": "1", "kind": "switch",
        "source": configured(),
        "interfaces": {"p": {"direction": "inout", "granularity": "link",
                             "binding": {"kind": "fixed", "terminals": ["p0"]}}},
        "terminals": [{"id": "p0", "modes": ["m"], "connector": "Mpo12", "logical_index": 0}],
        "modes": [mode]
    })
}

fn read(component: Value) -> Result<SpecificationRegistry, String> {
    let registry = SpecificationRegistry::from_json(
        &json!({"format": SPECIFICATION_FORMAT, "components": [component]}).to_string(),
    )
    .map_err(|error| error.0)?;
    registry.connector_catalog().map_err(|e| e.0)?;
    Ok(registry)
}

fn refused(component: Value, wants: &str) {
    let error = read(component).map(|_| ()).unwrap_err();
    assert!(error.contains(wants), "wanted {wants:?}, got {error}");
}

fn meters(value: u64) -> Value {
    json!({"value": {"literal": value}, "unit": "meters"})
}

#[test]
fn a_fiber_cable_states_its_fiber_and_manufactured_polarity() {
    for (fiber, polarity) in [
        (json!({"type": "single_mode"}), "type_a"),
        (json!({"type": "single_mode", "grade": "os2"}), "type_b"),
        (json!({"type": "multimode", "grade": "om4"}), "type_c"),
    ] {
        let registry = read(cable(
            "fiber",
            "Mpo12",
            12,
            json!({"fiber": fiber, "polarity": polarity}),
            configured(),
        ))
        .unwrap();
        let cable = registry.components["fixture.cable.v1"]
            .cable
            .as_ref()
            .unwrap();
        let wanted = if fiber["type"] == "multimode" {
            FiberType::Multimode
        } else {
            FiberType::SingleMode
        };
        assert_eq!(cable.fiber.unwrap().fiber_type, wanted);
        assert_eq!(
            cable.polarity,
            Some(match polarity {
                "type_a" => PolarityType::TypeA,
                "type_b" => PolarityType::TypeB,
                _ => PolarityType::TypeC,
            })
        );
    }
    // The grade is read as the grade.
    let registry = read(cable(
        "fiber",
        "Mpo12",
        12,
        json!({"fiber": {"type": "multimode", "grade": "om5"}}),
        configured(),
    ))
    .unwrap();
    let fiber = registry.components["fixture.cable.v1"]
        .cable
        .as_ref()
        .unwrap()
        .fiber
        .unwrap();
    assert_eq!(fiber.grade, Some(FiberGrade::Om5));
}

#[test]
fn a_grade_belongs_to_its_type_and_a_multimode_fiber_states_one() {
    refused(
        cable(
            "fiber",
            "Mpo12",
            12,
            json!({"fiber": {"type": "single_mode", "grade": "om3"}}),
            configured(),
        ),
        "not a single_mode grade",
    );
    refused(
        cable(
            "fiber",
            "Mpo12",
            12,
            json!({"fiber": {"type": "multimode", "grade": "os2"}}),
            configured(),
        ),
        "not a multimode grade",
    );
    refused(
        cable(
            "fiber",
            "Mpo12",
            12,
            json!({"fiber": {"type": "multimode"}}),
            configured(),
        ),
        "states its grade",
    );
    refused(
        cable(
            "fiber",
            "Mpo12",
            12,
            json!({"fiber": {"type": "ultraviolet"}}),
            configured(),
        ),
        "ultraviolet",
    );
    // A single-mode cable may leave its grade out.
    read(cable(
        "fiber",
        "Mpo12",
        12,
        json!({"fiber": {"type": "single_mode"}}),
        configured(),
    ))
    .unwrap();
}

#[test]
fn a_copper_cable_states_no_fiber_or_polarity() {
    refused(
        cable(
            "copper",
            "Mpo12",
            12,
            json!({"fiber": {"type": "single_mode"}}),
            configured(),
        ),
        "fiber fact",
    );
    refused(
        cable(
            "copper",
            "Mpo12",
            12,
            json!({"polarity": "type_a"}),
            configured(),
        ),
        "fiber fact",
    );
}

#[test]
fn a_polarity_type_is_named_and_defined_on_the_cable_connector() {
    refused(
        cable(
            "fiber",
            "Mpo12",
            12,
            json!({"polarity": "type_d"}),
            configured(),
        ),
        "type_d",
    );
    // Type C pair-flips; a duplex cord is straight or crossed.
    refused(
        cable(
            "fiber",
            "LcDuplex",
            2,
            json!({"polarity": "type_c"}),
            configured(),
        ),
        "2-position",
    );
    for polarity in ["type_a", "type_b"] {
        read(cable(
            "fiber",
            "LcDuplex",
            2,
            json!({"polarity": polarity}),
            configured(),
        ))
        .unwrap();
    }
    // A cable with a strand map states no named type in this pass.
    let mut with_breakouts = cable(
        "fiber",
        "Mpo12",
        12,
        json!({"polarity": "type_a"}),
        configured(),
    );
    with_breakouts["breakouts"] = json!([{"id": "x", "terminals": ["a0"]}]);
    assert!(read(with_breakouts).is_err());
}

#[test]
fn a_passive_part_states_its_fiber_adapters_and_map() {
    let registry = read(panel(
        json!({"mated_pairs": 2,
               "fiber": {"type": "single_mode", "grade": "os2"},
               "face_adapter": {"front": "key_up_key_down", "back": "key_up_key_up"},
               "fiber_map": "crossed"}),
        configured(),
    ))
    .unwrap();
    let panel = registry.components["fixture.panel.v1"]
        .panel
        .as_ref()
        .unwrap();
    assert_eq!(panel.fiber_map, Some(FiberMap::Crossed));
    let Some(PanelFaceAdapter::Sides(sides)) = panel.face_adapter else {
        panic!("two sides")
    };
    assert_eq!(sides.front, Some(FaceAdapter::KeyUpKeyDown));
    assert_eq!(sides.back, Some(FaceAdapter::KeyUpKeyUp));
    assert!(matches!(panel.fiber, Some(PanelFiber::Inside(_))));
    // An adapter of one mated pair holds none inside, and has one adapter and no map.
    let registry = read(panel_one_pair(json!({
        "mated_pairs": 1, "fiber": "none", "face_adapter": "key_up_key_up"
    })))
    .unwrap();
    let panel = registry.components["fixture.panel.v1"]
        .panel
        .as_ref()
        .unwrap();
    assert!(matches!(panel.fiber, Some(PanelFiber::None(_))));
    assert_eq!(
        panel.face_adapter,
        Some(PanelFaceAdapter::One(FaceAdapter::KeyUpKeyUp))
    );
    assert_eq!(panel.fiber_map, None);
}

fn panel_one_pair(extra: Value) -> Value {
    panel(extra, configured())
}

#[test]
fn an_adapter_of_one_mated_pair_and_a_part_with_fiber_inside_are_told_apart() {
    // "none" is a stated fact, distinct from an unstated fiber.
    let registry = read(panel_one_pair(json!({"mated_pairs": 1}))).unwrap();
    assert!(registry.components["fixture.panel.v1"]
        .panel
        .as_ref()
        .unwrap()
        .fiber
        .is_none());
    refused(
        panel_one_pair(json!({"mated_pairs": 1, "fiber": {"type": "single_mode", "grade": "os2"}})),
        "adapter holds none inside",
    );
    refused(
        panel_one_pair(json!({"mated_pairs": 2, "fiber": "none"})),
        "mated_pairs is 2",
    );
    refused(
        panel_one_pair(json!({"fiber": "inside"})),
        "data did not match",
    );
    // The adapter per side belongs to a part with fiber inside; one value to an adapter.
    refused(
        panel_one_pair(json!({"mated_pairs": 2, "face_adapter": "key_up_key_down"})),
        "mated_pairs is 2",
    );
    refused(
        panel_one_pair(json!({"mated_pairs": 1, "face_adapter": {"front": "key_up_key_down"}})),
        "mated_pairs is 1",
    );
    // An adapter of one mated pair has no map inside.
    refused(
        panel_one_pair(json!({"mated_pairs": 1, "fiber_map": "crossed"})),
        "an adapter of one mated pair has none",
    );
    refused(
        panel_one_pair(json!({"face_adapter": "key_up_key_down", "fiber_map": "crossed"})),
        "an adapter of one mated pair has none",
    );
    // The names are closed.
    refused(
        panel_one_pair(json!({"mated_pairs": 2, "face_adapter": {"front": "key_down_key_down"}})),
        "data did not match",
    );
    refused(
        panel_one_pair(json!({"mated_pairs": 2, "fiber_map": "twisted"})),
        "twisted",
    );
}

#[test]
fn an_optical_mode_states_the_fiber_type_it_requires_and_its_reach_by_grade() {
    let mode = json!({"id": "m", "protocol": "ethernet", "fiber_type": "multimode",
        "reach": {"by_grade": {"om3": meters(70), "om4": meters(100)}}});
    let registry = read(device(mode)).unwrap();
    let mode = &registry.components["fixture.device.v1"].modes[0];
    assert_eq!(mode.fiber_type, Some(FiberType::Multimode));
    let Some(Reach::ByGrade(by_grade)) = &mode.reach else {
        panic!("a reach by grade")
    };
    assert_eq!(by_grade.by_grade.len(), 2);
    assert!(by_grade.by_grade.contains_key(&FiberGrade::Om4));
    // A single reach is still valid, with or without the type.
    read(device(
        json!({"id": "m", "protocol": "ethernet", "reach": meters(500)}),
    ))
    .unwrap();
    read(device(
        json!({"id": "m", "protocol": "ethernet", "fiber_type": "single_mode",
        "reach": meters(500)}),
    ))
    .unwrap();
    // A reach by grade states the type, every grade belongs to it, and each is a length.
    refused(
        device(json!({"id": "m", "protocol": "ethernet",
            "reach": {"by_grade": {"om3": meters(70)}}})),
        "must state fiber_type",
    );
    refused(
        device(
            json!({"id": "m", "protocol": "ethernet", "fiber_type": "single_mode",
            "reach": {"by_grade": {"om3": meters(70)}}}),
        ),
        "not a single_mode grade",
    );
    refused(
        device(
            json!({"id": "m", "protocol": "ethernet", "fiber_type": "multimode",
            "reach": {"by_grade": {"om3": {"value": {"literal": 70}, "unit": "millidecibels"}}}}),
        ),
        "a length unit",
    );
    refused(
        device(
            json!({"id": "m", "protocol": "ethernet", "fiber_type": "multimode",
            "reach": {"by_grade": {}}}),
        ),
        "states no grade",
    );
    refused(
        device(
            json!({"id": "m", "protocol": "ethernet", "fiber_type": "multimode",
            "reach": {"by_grade": {"om3": {"value": {"parameter": "R"}, "unit": "meters"}}}}),
        ),
        "parameter cannot supply",
    );
}

#[test]
fn every_new_fact_needs_a_source_that_cites_or_is_configured() {
    let uncited = source("Vendor datasheet", "a binder", "3");
    let cited = source(
        "Vendor datasheet",
        "https://example.com/sheet.pdf",
        "rev 3, retrieved 2026-11-17",
    );
    for fiber_fact in [
        json!({"fiber": {"type": "single_mode", "grade": "os2"}}),
        json!({"polarity": "type_a"}),
    ] {
        refused(
            cable("fiber", "Mpo12", 12, fiber_fact.clone(), uncited.clone()),
            "must cite its source",
        );
        read(cable("fiber", "Mpo12", 12, fiber_fact, cited.clone())).unwrap();
    }
    for panel_fact in [
        json!({"fiber": {"type": "single_mode", "grade": "os2"}}),
        json!({"fiber": "none"}),
        json!({"mated_pairs": 2, "face_adapter": {"front": "key_up_key_down"}}),
        json!({"mated_pairs": 2, "fiber_map": "straight"}),
    ] {
        refused(
            panel(panel_fact.clone(), uncited.clone()),
            "must cite its source",
        );
        read(panel(panel_fact, cited.clone())).unwrap();
    }
    for mode in [
        json!({"id": "m", "protocol": "ethernet", "fiber_type": "single_mode"}),
        json!({"id": "m", "protocol": "ethernet", "fiber_type": "multimode",
               "reach": {"by_grade": {"om4": meters(100)}}}),
    ] {
        let mut component = device(mode);
        component["source"] = uncited.clone();
        refused(component.clone(), "must cite its source");
        component["source"] = cited.clone();
        read(component).unwrap();
    }
}

#[test]
fn the_fiber_type_is_an_optical_fact_and_a_specification_without_the_new_facts_is_unchanged() {
    // A terminal on an electrical connector the design authors is not optical: it states no
    // fiber type.
    let mode = json!({"id": "m", "protocol": "ethernet", "fiber_type": "single_mode"});
    let mut component = device(mode);
    component["terminals"][0]["connector"] = json!("Header2");
    let registry = SpecificationRegistry::from_json(
        &json!({"format": SPECIFICATION_FORMAT,
                "connectors": [{"id": "Header2", "kind": "electrical", "positions": 2}],
                "components": [component]})
        .to_string(),
    )
    .unwrap();
    let error = registry.connector_catalog().map(|_| ()).unwrap_err().0;
    assert!(error.contains("optical"), "{error}");
    // A specification that states none of them serializes without them.
    let plain = read(cable("fiber", "Mpo12", 12, json!({}), configured())).unwrap();
    let text = serde_json::to_string(&plain.components["fixture.cable.v1"]).unwrap();
    for key in [
        "\"fiber\":",
        "\"polarity\":",
        "\"fiber_type\":",
        "\"by_grade\":",
    ] {
        assert!(!text.contains(key), "{key} in {text}");
    }
    let plain = read(panel(json!({}), configured())).unwrap();
    let text = serde_json::to_string(&plain.components["fixture.panel.v1"]).unwrap();
    for key in ["\"fiber\":", "\"face_adapter\":", "\"fiber_map\":"] {
        assert!(!text.contains(key), "{key} in {text}");
    }
}
