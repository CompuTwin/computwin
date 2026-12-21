//! RT-ARCH-817: the specification format reads the optical loss vocabulary (a cable's
//! `attenuation`, a passive part's `mated_pairs` and `internal_loss`, an optical mode's
//! `max_channel_insertion_loss` and `reach`, a connector's `mated_pair_loss`) and checks each
//! value: units exact, whole numbers, no parameter, optical places only, and a source that cites
//! or marks the value configured intent. A specification without them is unchanged.
use fabric_design::specification::{SpecificationRegistry, SPECIFICATION_FORMAT};
use serde_json::{json, Value};

const CONFIGURED: &str = "Configured optical vocabulary fixture";

fn source(title: &str, reference: &str, revision: &str) -> Value {
    json!({"title": title, "reference": reference, "revision": revision})
}

fn cable(medium: &str, attenuation: Value, source: Value) -> Value {
    let mut cable = json!({"medium": medium, "positions": {"literal": 12}});
    if let Some(value) = attenuation.as_object() {
        if !value.is_empty() {
            cable["attenuation"] = attenuation;
        }
    }
    json!({
        "id": "fixture.cable.v1", "revision": "1", "kind": "cable", "source": source,
        "cable": cable,
        "interfaces": {"a": {"direction": "inout", "granularity": "link",
                             "binding": {"kind": "fixed", "terminals": ["a0"]}},
                       "b": {"direction": "inout", "granularity": "link",
                             "binding": {"kind": "fixed", "terminals": ["b0"]}}},
        "terminals": [{"id": "a0", "modes": ["m"], "connector": "Mpo12"},
                      {"id": "b0", "modes": ["m"], "connector": "Mpo12"}],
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

fn device(mode: Value, connector: &str) -> Value {
    json!({
        "id": "fixture.device.v1", "revision": "1", "kind": "switch",
        "source": source(CONFIGURED, "test", "1"),
        "interfaces": {"p": {"direction": "inout", "granularity": "link",
                             "binding": {"kind": "fixed", "terminals": ["p0"]}}},
        "terminals": [{"id": "p0", "modes": ["m"], "connector": connector,
                       "logical_index": 0}],
        "modes": [mode]
    })
}

fn read_with(connectors: Value, component: Value) -> Result<(), String> {
    let registry = SpecificationRegistry::from_json(
        &json!({"format": SPECIFICATION_FORMAT, "connectors": connectors, "components": [component]})
            .to_string(),
    )
    .map_err(|error| error.0)?;
    registry.connector_catalog().map(|_| ()).map_err(|e| e.0)
}

fn read(component: Value) -> Result<(), String> {
    read_with(json!([]), component)
}

fn att(value: Value, unit: &str) -> Value {
    json!({"value": value, "unit": unit})
}

fn configured() -> Value {
    source(CONFIGURED, "test", "1")
}

#[test]
fn a_fiber_cable_states_its_attenuation_in_millidecibels_per_kilometer() {
    read(cable(
        "fiber",
        att(json!({"literal": 400}), "millidecibels_per_kilometer"),
        configured(),
    ))
    .unwrap();
    // An explicit unknown is a stated gap, not a value.
    read(cable(
        "fiber",
        att(
            json!({"unknown": "not stated"}),
            "millidecibels_per_kilometer",
        ),
        configured(),
    ))
    .unwrap();
}

#[test]
fn attenuation_is_refused_on_copper() {
    let error = read(cable(
        "copper",
        att(json!({"literal": 400}), "millidecibels_per_kilometer"),
        configured(),
    ))
    .unwrap_err();
    assert!(error.contains("fiber fact"), "{error}");
}

#[test]
fn units_are_exact_and_values_are_whole_literals() {
    for (value, unit, wants) in [
        (
            json!({"literal": 400}),
            "millidecibels",
            "millidecibels_per_kilometer",
        ),
        (json!({"literal": 400}), "milliwatts", "must be stated in"),
        (
            json!({"parameter": "ATT"}),
            "millidecibels_per_kilometer",
            "parameter cannot supply",
        ),
    ] {
        let error = read(cable("fiber", att(value, unit), configured())).unwrap_err();
        assert!(
            error.contains(wants) || error.to_lowercase().contains(wants),
            "{unit}: {error}"
        );
    }
    // Negative and fractional values do not parse as whole numbers.
    for value in [json!({"literal": -1}), json!({"literal": 0.5})] {
        let error = read(cable(
            "fiber",
            att(value, "millidecibels_per_kilometer"),
            configured(),
        ))
        .unwrap_err();
        assert!(!error.is_empty());
    }
}

#[test]
fn a_loss_value_needs_a_source_that_cites_or_is_configured() {
    let value = att(json!({"literal": 400}), "millidecibels_per_kilometer");
    // Configured intent is accepted.
    read(cable("fiber", value.clone(), configured())).unwrap();
    // A citation needs a URL reference and a retrieval date.
    read(cable(
        "fiber",
        value.clone(),
        source(
            "Fiber datasheet",
            "https://example.com/fiber.pdf",
            "revision C, retrieved 2026-11-16",
        ),
    ))
    .unwrap();
    for bad in [
        source("Fiber datasheet", "fiber.pdf", "retrieved 2026-11-16"),
        source(
            "Fiber datasheet",
            "https://example.com/fiber.pdf",
            "revision C",
        ),
        source("", "https://example.com/fiber.pdf", "2026-11-16"),
    ] {
        let error = read(cable("fiber", value.clone(), bad)).unwrap_err();
        assert!(
            error.contains("loss") || error.contains("source"),
            "{error}"
        );
    }
    // A component that states no loss value is not held to the rule.
    read(cable(
        "fiber",
        json!({}),
        source("Anything", "anywhere", "1"),
    ))
    .unwrap();
}

#[test]
fn a_passive_part_states_one_or_two_mated_pairs_and_an_explicit_internal_loss() {
    for pairs in [1, 2] {
        read(panel(json!({"mated_pairs": pairs}), configured())).unwrap();
    }
    for pairs in [0, 3] {
        let error = read(panel(json!({"mated_pairs": pairs}), configured())).unwrap_err();
        assert!(error.contains("mated_pairs"), "{error}");
    }
    // Zero is a stated value; it is read as zero, distinct from absent.
    let zero = att(json!({"literal": 0}), "millidecibels");
    read(panel(json!({"internal_loss": zero}), configured())).unwrap();
    let registry = SpecificationRegistry::from_json(
        &json!({"format": SPECIFICATION_FORMAT,
                "components": [panel(json!({"internal_loss": att(json!({"literal": 0}), "millidecibels")}), configured())]})
        .to_string(),
    )
    .unwrap();
    let part = &registry.components["fixture.panel.v1"];
    assert!(part.panel.as_ref().unwrap().internal_loss.is_some());
    assert!(part.panel.as_ref().unwrap().mated_pairs.is_none());
    // The wrong unit is refused.
    let error = read(panel(
        json!({"internal_loss": att(json!({"literal": 10}), "millimeters")}),
        configured(),
    ))
    .unwrap_err();
    assert!(error.contains("must be stated in"), "{error}");
}

#[test]
fn an_optical_mode_states_its_budget_in_millidecibels_and_its_reach_as_a_length() {
    let mode = json!({"id": "m", "protocol": "ethernet",
        "max_channel_insertion_loss": att(json!({"literal": 3000}), "millidecibels"),
        "reach": att(json!({"literal": 500}), "meters")});
    read(device(mode, "Mpo12")).unwrap();
    for (field, quantity, wants) in [
        (
            "max_channel_insertion_loss",
            att(json!({"literal": 3}), "meters"),
            "must be stated in",
        ),
        (
            "reach",
            att(json!({"literal": 3000}), "millidecibels"),
            "a length unit",
        ),
    ] {
        let mut mode = json!({"id": "m", "protocol": "ethernet"});
        mode[field] = quantity;
        let error = read(device(mode, "Mpo12")).unwrap_err();
        assert!(error.contains(wants), "{field}: {error}");
    }
}

#[test]
fn loss_fields_are_refused_on_a_mode_that_is_not_optical() {
    let mode = json!({"id": "m", "protocol": "ethernet",
        "max_channel_insertion_loss": att(json!({"literal": 3000}), "millidecibels")});
    // A terminal on an electrical connector the design authors: not optical.
    let electrical = json!([{"id": "Header2", "kind": "electrical", "positions": 2}]);
    let error = read_with(electrical.clone(), device(mode.clone(), "Header2")).unwrap_err();
    assert!(error.contains("optical"), "{error}");
    // The same mode on an authored optical connector, or with the optical protocol, is accepted.
    let optical = json!([{"id": "Ferrule2", "kind": "optical", "positions": 2}]);
    read_with(optical, device(mode.clone(), "Ferrule2")).unwrap();
    let mut protocol = mode;
    protocol["protocol"] = json!("optical");
    read_with(electrical, device(protocol, "Header2")).unwrap();
}

#[test]
fn a_specification_without_loss_facts_serializes_without_them() {
    let registry = SpecificationRegistry::from_json(
        &json!({"format": SPECIFICATION_FORMAT,
                "components": [panel(json!({}), source("Anything", "anywhere", "1")),
                               device(json!({"id": "m", "protocol": "ethernet"}), "Mpo12")]})
        .to_string(),
    )
    .unwrap();
    let text = serde_json::to_string(&registry.components).unwrap();
    for key in [
        "attenuation",
        "mated_pairs",
        "internal_loss",
        "max_channel_insertion_loss",
        "reach",
    ] {
        assert!(!text.contains(key), "{key} must not appear: {text}");
    }
}

#[test]
fn a_connector_states_its_pair_loss_on_an_optical_entry_with_a_source() {
    let entry = |loss: Value| {
        json!([{"id": "Mpo12", "kind": "optical", "positions": 12,
                "active_pairs": [{"tx_position": 0, "rx_position": 8},
                                 {"tx_position": 1, "rx_position": 9},
                                 {"tx_position": 2, "rx_position": 10},
                                 {"tx_position": 3, "rx_position": 11}],
                "mated_pair_loss": loss}])
    };
    let part = panel(json!({}), source("Anything", "anywhere", "1"));
    read_with(
        entry(json!({"millidecibels": 350, "source": configured()})),
        part.clone(),
    )
    .unwrap();
    let error = read_with(
        entry(json!({"millidecibels": 350, "source": source("Datasheet", "binder", "3")})),
        part,
    )
    .unwrap_err();
    assert!(
        error.contains("Mpo12") && error.contains("cite its source"),
        "{error}"
    );
}

// ---- RT-ARCH-818: latency values, picoseconds, the same source rule ----

#[test]
fn latency_facts_are_whole_picoseconds_in_their_own_units_with_a_source() {
    let mut with_delay = cable("fiber", json!({}), configured());
    with_delay["cable"]["propagation_delay"] =
        att(json!({"literal": 5000}), "picoseconds_per_meter");
    read(with_delay.clone()).unwrap();
    let mut wrong = with_delay.clone();
    wrong["cable"]["propagation_delay"]["unit"] = json!("picoseconds");
    assert!(read(wrong).unwrap_err().contains("picoseconds_per_meter"));
    let mut fraction = with_delay.clone();
    fraction["cable"]["propagation_delay"]["value"] = json!({"literal": 4.9});
    assert!(read(fraction).is_err());
    // The source rule: configured, or cited with a URL and a retrieval date.
    let mut uncited = with_delay.clone();
    uncited["source"] = source("Vendor datasheet", "a binder", "3");
    assert!(read(uncited).unwrap_err().contains("must cite its source"));
    let mut cited = with_delay;
    cited["source"] = source(
        "Vendor datasheet",
        "https://example.com/ds.pdf",
        "2026-11-17",
    );
    read(cited).unwrap();
    // A panel's internal latency: zero is a stated value.
    read(panel(
        json!({"internal_latency": att(json!({"literal": 0}), "picoseconds")}),
        configured(),
    ))
    .unwrap();
    let error = read(panel(
        json!({"internal_latency": att(json!({"literal": 0}), "millidecibels")}),
        configured(),
    ))
    .unwrap_err();
    assert!(error.contains("picoseconds"), "{error}");
    // A mode's forwarding latency; its optic latency needs an optical mode.
    let mode = json!({"id": "m", "protocol": "ethernet",
        "forwarding_latency": att(json!({"literal": 7_000_000}), "picoseconds"),
        "optic_latency": att(json!({"literal": 1000}), "picoseconds")});
    read(device(mode.clone(), "Mpo12")).unwrap();
    let electrical = json!([{"id": "Header2", "kind": "electrical", "positions": 2}]);
    let error = read_with(electrical, device(mode, "Header2")).unwrap_err();
    assert!(error.contains("optic latency"), "{error}");
}
