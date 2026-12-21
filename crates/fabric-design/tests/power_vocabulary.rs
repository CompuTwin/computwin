//! RT-ARCH-387 / RT-ARCH-744 / RT-ARCH-799: the specification format reads the `power` protocol,
//! the serial protocols, the three flat power mode fields and the `current_rating` fact, and
//! range-checks them. Every error names the component and the field.
use fabric_design::specification::{
    HdlPort, PortDirection, SpecificationRegistry, SPECIFICATION_FORMAT,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn component(kind: &str, modes: Value, facts: Value) -> Value {
    json!({
        "id": "fixture.part.v1", "revision": "1", "kind": kind,
        "source": {"title": "Power vocabulary fixture", "reference": "test", "revision": "1"},
        "interfaces": {"p": {"direction": "output", "granularity": "pin",
                             "binding": {"kind": "fixed", "terminals": ["p"]}}},
        "terminals": [{"id": "p", "modes": ["m"]}],
        "modes": modes,
        "facts": facts
    })
}

fn read(component: Value) -> Result<SpecificationRegistry, String> {
    SpecificationRegistry::from_json(
        &json!({"format": SPECIFICATION_FORMAT, "components": [component]}).to_string(),
    )
    .map_err(|error| error.0)
}

fn power(fields: Value) -> Value {
    let mut mode = json!({"id": "m", "protocol": "power"});
    mode.as_object_mut()
        .unwrap()
        .extend(fields.as_object().unwrap().clone());
    json!([mode])
}

fn rejected_mode(fields: Value) -> String {
    read(component("component", power(fields), json!({}))).expect_err("must be rejected")
}

/// Every protocol the example uses and the ticket names is an ordinary protocol on an ordinary
/// terminal: it is read, and it binds, like any other.
#[test]
fn each_serial_protocol_is_accepted_as_an_ordinary_protocol() {
    for protocol in [
        "jtag",
        "uart",
        "spi",
        "i2c",
        "i2s",
        "sd",
        "usb",
        "electrical",
    ] {
        let registry = read(component(
            "component",
            json!([{"id": "m", "protocol": protocol}]),
            json!({}),
        ))
        .unwrap_or_else(|error| panic!("{protocol}: {error}"));
        let ports = BTreeMap::from([(
            "p".to_owned(),
            HdlPort {
                direction: PortDirection::Output,
                width: 1,
            },
        )]);
        let bound = registry
            .bind("fixture.part.v1", &ports, &BTreeMap::new())
            .unwrap_or_else(|error| panic!("{protocol}: {error}"));
        assert_eq!(
            serde_json::to_value(bound.modes["m"].protocol).unwrap(),
            json!(protocol)
        );
        assert_eq!(bound.modes["m"].voltage_min_mv, None);
    }
}

#[test]
fn an_unknown_protocol_is_still_rejected() {
    let error = read(component(
        "component",
        json!([{"id": "m", "protocol": "smoke-signals"}]),
        json!({}),
    ))
    .expect_err("unknown protocol");
    assert!(error.contains("unknown variant `smoke-signals`"), "{error}");
}

#[test]
fn a_power_mode_carries_its_voltage_range_and_current_limit_into_the_bound_mode() {
    let registry = read(component(
        "component",
        power(json!({"voltage_min_mv": 11400, "voltage_max_mv": 12600, "current_limit_ma": 15000})),
        json!({}),
    ))
    .unwrap();
    let ports = BTreeMap::from([(
        "p".to_owned(),
        HdlPort {
            direction: PortDirection::Output,
            width: 1,
        },
    )]);
    let bound = registry
        .bind("fixture.part.v1", &ports, &BTreeMap::new())
        .unwrap();
    let mode = &bound.modes["m"];
    assert_eq!(
        (
            mode.voltage_min_mv,
            mode.voltage_max_mv,
            mode.current_limit_ma
        ),
        (Some(11400), Some(12600), Some(15000))
    );
}

/// A conductor with a voltage range and no current limit is complete: the limit is optional.
#[test]
fn the_current_limit_is_optional() {
    read(component(
        "component",
        power(json!({"voltage_min_mv": 207000, "voltage_max_mv": 253000})),
        json!({}),
    ))
    .unwrap();
}

#[test]
fn a_range_with_min_above_max_names_the_component_the_mode_and_both_values() {
    let error = rejected_mode(json!({"voltage_min_mv": 12600, "voltage_max_mv": 11400}));
    assert!(
        error.contains("specification fixture.part.v1")
            && error.contains("mode m: field voltage_min_mv 12600 exceeds voltage_max_mv 11400"),
        "{error}"
    );
}

#[test]
fn a_zero_voltage_or_current_is_rejected_naming_the_field() {
    for (fields, field) in [
        (
            json!({"voltage_min_mv": 0, "voltage_max_mv": 5}),
            "voltage_min_mv",
        ),
        (
            json!({"voltage_min_mv": 1, "voltage_max_mv": 0}),
            "voltage_max_mv",
        ),
        (
            json!({"voltage_min_mv": 1, "voltage_max_mv": 5, "current_limit_ma": 0}),
            "current_limit_ma",
        ),
    ] {
        let error = rejected_mode(fields);
        assert!(
            error.contains("specification fixture.part.v1")
                && error.contains(&format!("mode m: field {field} must be positive")),
            "{error}"
        );
    }
}

#[test]
fn a_power_mode_must_state_a_whole_range() {
    let error = rejected_mode(json!({"voltage_max_mv": 5}));
    assert!(
        error.contains("mode m: protocol power requires field voltage_min_mv"),
        "{error}"
    );
    let error = rejected_mode(json!({"voltage_min_mv": 5}));
    assert!(
        error.contains("mode m: protocol power requires field voltage_max_mv"),
        "{error}"
    );
    let error = rejected_mode(json!({"current_limit_ma": 5}));
    assert!(
        error.contains("mode m: protocol power requires field voltage_min_mv"),
        "{error}"
    );
}

#[test]
fn the_power_fields_belong_to_the_power_protocol_alone() {
    for field in ["voltage_min_mv", "voltage_max_mv", "current_limit_ma"] {
        let mut mode = json!({"id": "m", "protocol": "electrical"});
        mode[field] = json!(5);
        let error = read(component("component", json!([mode]), json!({})))
            .expect_err("a non-power mode cannot carry power fields");
        assert!(
            error.contains(&format!("mode m: field {field} requires protocol power")),
            "{error}"
        );
    }
}

#[test]
fn a_misspelled_power_field_is_an_unknown_field() {
    let error =
        rejected_mode(json!({"voltage_min_mv": 1, "voltage_max_mv": 5, "voltage_nominal_mv": 3}));
    assert!(
        error.contains("unknown field `voltage_nominal_mv`"),
        "{error}"
    );
}

fn conductor(kind: &str, facts: Value) -> Value {
    let mut conductor = component(
        kind,
        power(json!({"voltage_min_mv": 855, "voltage_max_mv": 945})),
        facts,
    );
    if kind == "internal_link" {
        conductor["internal_link"] = json!({"protocol": "power", "mode": "m",
            "topology": "point_to_point", "bidirectional": false});
        conductor["interfaces"] = json!({
            "a": {"direction": "inout", "granularity": "pin",
                  "binding": {"kind": "fixed", "terminals": ["a"]}},
            "b": {"direction": "inout", "granularity": "pin",
                  "binding": {"kind": "fixed", "terminals": ["b"]}}});
        conductor["terminals"] = json!([{"id": "a", "modes": ["m"]}, {"id": "b", "modes": ["m"]}]);
    }
    conductor
}

#[test]
fn a_conductor_carries_a_current_rating_in_milliamps_into_its_bound_facts() {
    let registry = read(conductor(
        "internal_link",
        json!({"current_rating": {"value": {"literal": 20000}, "unit": "milliamps"}}),
    ))
    .unwrap();
    let ports = BTreeMap::from([
        (
            "a".to_owned(),
            HdlPort {
                direction: PortDirection::Inout,
                width: 1,
            },
        ),
        (
            "b".to_owned(),
            HdlPort {
                direction: PortDirection::Inout,
                width: 1,
            },
        ),
    ]);
    let bound = registry
        .bind("fixture.part.v1", &ports, &BTreeMap::new())
        .unwrap();
    assert_eq!(bound.facts["current_rating"].value, Some(20000));
    assert_eq!(
        serde_json::to_value(bound.facts["current_rating"].unit).unwrap(),
        json!("milliamps")
    );
}

#[test]
fn the_current_rating_may_be_a_parameter() {
    read(conductor(
        "internal_link",
        json!({"current_rating": {"value": {"parameter": "RATING_MA"}, "unit": "milliamps"}}),
    ))
    .unwrap();
}

#[test]
fn a_current_rating_in_another_unit_is_rejected() {
    let error = read(conductor(
        "internal_link",
        json!({"current_rating": {"value": {"literal": 20}, "unit": "millimeters"}}),
    ))
    .expect_err("wrong unit");
    assert!(
        error.contains("fact current_rating requires unit Milliamps"),
        "{error}"
    );
}

#[test]
fn a_zero_current_rating_is_rejected() {
    let error = read(conductor(
        "internal_link",
        json!({"current_rating": {"value": {"literal": 0}, "unit": "milliamps"}}),
    ))
    .expect_err("zero rating");
    assert!(
        error.contains("fact current_rating must be positive"),
        "{error}"
    );
}

#[test]
fn a_current_rating_belongs_to_a_conductor() {
    let error = read(component(
        "component",
        power(json!({"voltage_min_mv": 1, "voltage_max_mv": 5})),
        json!({"current_rating": {"value": {"literal": 20000}, "unit": "milliamps"}}),
    ))
    .expect_err("only a conductor has a rating");
    assert!(
        error.contains("fact current_rating requires a cable, assembly or internal_link"),
        "{error}"
    );
}

/// The specification format is v1; any other document is rejected whole, naming the format found
/// and the format accepted, before any vocabulary is read.
#[test]
fn the_specification_format_is_v1_and_any_other_is_rejected() {
    for other in [
        "racktwin.specifications.v1",
        "computwin.specifications.v2",
        "computwin.specifications.v0",
        "",
    ] {
        let document = json!({
            "format": other,
            "components": [component(
                "component",
                power(json!({"voltage_min_mv": 1, "voltage_max_mv": 5})),
                json!({}),
            )]
        });
        let error = SpecificationRegistry::from_json(&document.to_string())
            .expect_err("another format is not read")
            .0;
        assert_eq!(
            error,
            format!(
                "unsupported specification format: found {other}, accepted \
                 computwin.specifications.v1"
            )
        );
    }
}

/// A passive conductor (a cable or an internal link) may state a voltage range that starts at 0:
/// a vendor rates a cord by its highest voltage only. A terminal's mode may not, and no other
/// power field of a conductor may be 0.
#[test]
fn only_a_conductor_may_start_its_voltage_range_at_zero() {
    let cable = |fields: Value| {
        let mut part = component(
            "cable",
            power(fields),
            json!({"current_rating": {"value": {"literal": 10000}, "unit": "milliamps"}}),
        );
        part["interfaces"] = json!({
            "a": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["a"]}},
            "b": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["b"]}}
        });
        part["terminals"] = json!([
            {"id": "a", "modes": ["m"], "connector": "Plain"},
            {"id": "b", "modes": ["m"], "connector": "Plain"}
        ]);
        part["cable"] = json!({"medium": "copper", "positions": {"literal": 3}});
        read(part)
    };
    cable(json!({"voltage_min_mv": 0, "voltage_max_mv": 250000}))
        .unwrap_or_else(|error| panic!("a cord rated from 0 V is accepted: {error}"));
    let error = cable(json!({"voltage_min_mv": 1, "voltage_max_mv": 0})).unwrap_err();
    assert!(
        error.contains("mode m: field voltage_max_mv must be positive"),
        "{error}"
    );
    // A terminal's mode (an ordinary component) is still refused at 0.
    let error = rejected_mode(json!({"voltage_min_mv": 0, "voltage_max_mv": 5}));
    assert!(
        error.contains("mode m: field voltage_min_mv must be positive"),
        "{error}"
    );
}
