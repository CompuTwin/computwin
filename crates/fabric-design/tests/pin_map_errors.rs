//! RT-ARCH-799: a disagreement between an HDL module and its specification names the port or
//! interface and says which of width and direction differs, with both sides.
use fabric_design::specification::{
    HdlPort, PortDirection, SpecificationRegistry, SPECIFICATION_FORMAT,
};
use serde_json::json;
use std::collections::BTreeMap;

const ID: &str = "fixture.cable.v1";

fn registry() -> SpecificationRegistry {
    let component = json!({
        "id": ID, "revision": "1", "kind": "cable",
        "source": {"title": "Pin map fixture", "reference": "test", "revision": "1"},
        "interfaces": {
            "a": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["a"]}},
            "b": {"direction": "input", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["b"]}}
        },
        "terminals": [{"id": "a", "modes": ["eth100"], "connector": "LcDuplex"},
                      {"id": "b", "modes": ["eth100"], "connector": "LcDuplex"}],
        "modes": [{"id": "eth100", "protocol": "ethernet", "lanes": {"literal": 1}, "rate_bps": {"literal": 100000000000u64}}],
        "facts": {"length": {"value": {"literal": 1000}, "unit": "millimeters"}},
        "cable": {"fiber_strands": {"literal": 2}, "medium": "fiber", "positions": {"literal": 2}}
    });
    SpecificationRegistry::from_json(
        &json!({"format": SPECIFICATION_FORMAT, "components": [component]}).to_string(),
    )
    .expect("fixture parses")
}

fn ports(list: &[(&str, PortDirection, usize)]) -> BTreeMap<String, HdlPort> {
    list.iter()
        .map(|(name, direction, width)| {
            (
                (*name).to_owned(),
                HdlPort {
                    direction: *direction,
                    width: *width,
                },
            )
        })
        .collect()
}

fn bind(list: &[(&str, PortDirection, usize)]) -> Result<(), String> {
    registry()
        .bind(ID, &ports(list), &BTreeMap::new())
        .map(|_| ())
        .map_err(|error| error.0)
}

#[test]
fn matching_ports_bind() {
    bind(&[
        ("a", PortDirection::Inout, 1),
        ("b", PortDirection::Input, 1),
    ])
    .expect("binds");
}

#[test]
fn an_hdl_port_without_an_interface_is_named() {
    let error = bind(&[
        ("a", PortDirection::Inout, 1),
        ("b", PortDirection::Input, 1),
        ("spare", PortDirection::Input, 1),
    ])
    .unwrap_err();
    assert!(
        error.contains("HDL port `spare` has no specification interface"),
        "{error}"
    );
    assert!(error.contains(ID), "{error}");
}

#[test]
fn an_interface_without_an_hdl_port_is_named() {
    let error = bind(&[("a", PortDirection::Inout, 1)]).unwrap_err();
    assert!(
        error.contains("specification interface `b` has no HDL port"),
        "{error}"
    );
}

#[test]
fn a_direction_disagreement_says_direction_and_names_both_sides() {
    let error = bind(&[
        ("a", PortDirection::Inout, 1),
        ("b", PortDirection::Output, 1),
    ])
    .unwrap_err();
    assert!(
        error.contains(
            "interface `b`: direction differs, specification direction input, HDL port direction output"
        ),
        "{error}"
    );
    assert!(!error.contains("width"), "only direction differs: {error}");
}

#[test]
fn a_width_disagreement_says_width_and_names_both_sides() {
    let error = bind(&[
        ("a", PortDirection::Inout, 2),
        ("b", PortDirection::Input, 1),
    ])
    .unwrap_err();
    assert!(
        error.contains("interface `a`: width differs, specification width 1, HDL port width 2"),
        "{error}"
    );
    assert!(!error.contains("direction"), "only width differs: {error}");
}

#[test]
fn a_port_that_differs_in_both_reports_both() {
    let error = bind(&[
        ("a", PortDirection::Input, 3),
        ("b", PortDirection::Input, 1),
    ])
    .unwrap_err();
    assert!(
        error.contains("direction differs") && error.contains("width differs"),
        "{error}"
    );
}
