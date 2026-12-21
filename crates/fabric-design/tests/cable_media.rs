//! RT-ARCH-740: cable media without a native consumer are rejected when the
//! specification is read, not accepted and then refused by the engine.
use fabric_design::specification::{SpecificationRegistry, SPECIFICATION_FORMAT};
use serde_json::json;

fn cable(medium: &str) -> Result<SpecificationRegistry, String> {
    let component = json!({
        "id": "fixture.cable.v1", "revision": "1", "kind": "cable",
        "source": {"title": "Media fixture", "reference": "test", "revision": "1"},
        "interfaces": {
            "a": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["a"]}},
            "b": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["b"]}}
        },
        "terminals": [{"id": "a", "modes": ["eth100"], "connector": "LcDuplex"},
                      {"id": "b", "modes": ["eth100"], "connector": "LcDuplex"}],
        "modes": [{"id": "eth100", "protocol": "ethernet", "lanes": {"literal": 1}, "rate_bps": {"literal": 100000000000u64}}],
        "facts": {"length": {"value": {"literal": 1000}, "unit": "millimeters"}},
        "cable": {"fiber_strands": {"literal": 2}, "medium": medium, "positions": {"literal": 2}}
    });
    // Strand counts belong only to fiber; other media stand without them.
    let mut component = component;
    if medium != "fiber" {
        component["cable"]
            .as_object_mut()
            .unwrap()
            .remove("fiber_strands");
    }
    SpecificationRegistry::from_json(
        &json!({"format": SPECIFICATION_FORMAT, "components": [component]}).to_string(),
    )
    .map_err(|error| error.0)
}

#[test]
fn fiber_and_copper_are_the_only_cable_media() {
    cable("fiber").expect("fiber parses");
    for medium in ["backplane", "electrical"] {
        let error = cable(medium).expect_err(medium);
        assert!(
            error.contains(&format!("unknown variant `{medium}`")) && error.contains("`copper`"),
            "{medium}: {error}"
        );
    }
}

/// A cable has a connector per end (RT-ARCH-974): the connector of an end is the `connector` of the
/// cable's terminal for that end, a cable whose ends differ states each on its terminal, and the
/// retired cable-level `connector` is refused by name, never read.
fn cable_with(edit: impl FnOnce(&mut serde_json::Value)) -> Result<SpecificationRegistry, String> {
    let mut component = json!({
        "id": "fixture.cord.v1", "revision": "1", "kind": "cable",
        "source": {"title": "Cord fixture", "reference": "test", "revision": "1"},
        "interfaces": {
            "a": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["a"]}},
            "b": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["b"]}}
        },
        "terminals": [{"id": "a", "modes": ["eth100"], "connector": "LcDuplex"},
                      {"id": "b", "modes": ["eth100"], "connector": "Sn"}],
        "modes": [{"id": "eth100", "protocol": "ethernet", "lanes": {"literal": 1}, "rate_bps": {"literal": 100000000000u64}}],
        "facts": {"length": {"value": {"literal": 1000}, "unit": "millimeters"}},
        "cable": {"fiber_strands": {"literal": 2}, "medium": "fiber", "positions": {"literal": 2}}
    });
    edit(&mut component);
    SpecificationRegistry::from_json(
        &json!({"format": SPECIFICATION_FORMAT, "components": [component]}).to_string(),
    )
    .map_err(|error| error.0)
}

#[test]
fn a_cable_states_a_connector_on_each_end_and_the_cable_level_connector_is_refused() {
    cable_with(|_| {}).expect("two different ends state one connector each on their terminals");
    let error = cable_with(|component| {
        component["cable"]["connector"] = json!("LcDuplex");
    })
    .expect_err("the cable-level connector is refused");
    assert!(
        error.contains("a cable declares no connector: remove `cable.connector`")
            && error.contains("`connector` of its terminal (`a`, `b`)"),
        "{error}"
    );
    let error = cable_with(|component| {
        component["terminals"][1]
            .as_object_mut()
            .unwrap()
            .remove("connector");
    })
    .expect_err("an end without a connector is refused");
    assert!(
        error.contains("cable terminal b states no connector"),
        "{error}"
    );
}
