use fabric_design::specification::{SpecificationRegistry, SPECIFICATION_FORMAT};
use serde_json::{json, Value};

fn endpoint(stand_ins: Value) -> Value {
    json!({
        "id": "fixture.endpoint.v1", "revision": "1", "kind": "computer",
        "source": {"title": "Stand-in fixture", "reference": "test", "revision": "1"},
        "stand_ins": stand_ins,
        "interfaces": {"uplink": {"direction": "inout", "granularity": "link",
            "binding": {"kind": "fixed", "terminals": ["nic0"]}}},
        "terminals": [{"id": "nic0", "modes": ["optical1g"], "connector": "LcDuplex", "logical_index": 0}],
        "modes": [{"id": "optical1g", "protocol": "optical", "rate_bps": {"literal": 1000000000}}],
        "facts": {"rack_units": {"value": {"literal": 2}, "unit": "rack_units"}}
    })
}

fn parse(format: &str, component: Value) -> Result<SpecificationRegistry, String> {
    SpecificationRegistry::from_json(
        &json!({"format": format, "components": [component]}).to_string(),
    )
    .map_err(|error| error.0)
}

#[test]
fn stand_ins_are_retained_with_their_real_part_and_reason() {
    let registry = parse(
        SPECIFICATION_FORMAT,
        endpoint(json!([
            {"fact": "/terminals/0/connector", "actual": "2.54 mm UART header pin pair",
             "reason": "no electrical header connector in the catalog"},
            {"fact": "", "actual": "XIAO ESP32S3 module", "reason": "modeled as a generic endpoint"}
        ])),
    )
    .expect("valid stand-ins parse");
    let stand_ins = &registry.components["fixture.endpoint.v1"].stand_ins;
    assert_eq!(stand_ins.len(), 2);
    assert_eq!(stand_ins[0].fact, "/terminals/0/connector");
    assert_eq!(stand_ins[0].actual, "2.54 mm UART header pin pair");
    assert_eq!(stand_ins[1].fact, "");
}

#[test]
fn stand_ins_must_name_an_authored_fact_with_actual_part_and_reason() {
    let cases = [
        (
            json!([{"fact": "/terminals/3/connector", "actual": "x", "reason": "y"}]),
            "does not name an authored fact",
        ),
        (
            json!([{"fact": "/terminals/0/connector", "actual": " ", "reason": "y"}]),
            "non-empty actual part and reason",
        ),
        (
            json!([{"fact": "/terminals/0/connector", "actual": "x", "reason": ""}]),
            "non-empty actual part and reason",
        ),
        (
            json!([{"fact": "/stand_ins", "actual": "x", "reason": "y"}]),
            "cannot mark the stand-in list",
        ),
        (
            json!([{"fact": "/terminals/0/connector", "actual": "x", "reason": "y"},
                   {"fact": "/terminals/0/connector", "actual": "z", "reason": "w"}]),
            "duplicate stand-in fact",
        ),
        (
            json!([{"fact": "/terminals/0/connector", "actual": "x"}]),
            "missing field `reason`",
        ),
    ];
    for (stand_ins, expected) in cases {
        let error = parse(SPECIFICATION_FORMAT, endpoint(stand_ins.clone()))
            .expect_err(&format!("{stand_ins} must be rejected"));
        assert!(error.contains(expected), "{stand_ins}: {error}");
    }
}

/// RT-ARCH-771 (XIAO): the format is checked before the typed parse, so a document in another
/// format that uses vocabulary this format never had still names the format found and accepted.
#[test]
fn a_document_in_another_format_names_the_format_before_its_vocabulary_is_read() {
    let cable = json!({
        "id": "fixture.trunk.v1", "revision": "1", "kind": "cable",
        "source": {"title": "Backplane fixture", "reference": "test", "revision": "1"},
        "interfaces": {},
        "terminals": [],
        "modes": [],
        "cable": {"fiber_strands": {"literal": 2}, "medium": "backplane",
            "positions": {"literal": 2}},
        "facts": {}
    });
    for other in ["racktwin.specifications.v1", "computwin.specifications.v2"] {
        let error = parse(other, cable.clone()).expect_err("another format is rejected");
        assert_eq!(
            error,
            format!(
                "unsupported specification format: found {other}, accepted \
                 computwin.specifications.v1"
            )
        );
    }
}

fn two_port_endpoint(stand_ins: Value) -> Value {
    let mut component = endpoint(stand_ins);
    component["interfaces"]["uplink"]["binding"]["terminals"] = json!(["nic0", "nic1"]);
    component["terminals"] = json!([
        {"id": "nic0", "modes": ["optical1g"], "connector": "LcDuplex", "logical_index": 0},
        {"id": "nic1", "modes": ["optical1g"], "connector": "LcDuplex", "logical_index": 1}
    ]);
    component
}

#[test]
fn selectors_expand_by_wildcard_and_id_with_readable_paths_and_authored_values() {
    let registry = parse(
        SPECIFICATION_FORMAT,
        two_port_endpoint(json!([
            {"fact": "/terminals/*/connector", "actual": "3-pin JST-SH", "reason": "no JST catalog entry"},
            {"fact": "/modes[id=optical1g]/protocol", "actual": "UART 8N1", "reason": "no UART protocol"}
        ])),
    )
    .expect("selectors resolve");
    let resolved = registry.components["fixture.endpoint.v1"]
        .resolved_stand_ins()
        .unwrap();
    let facts: Vec<(&str, &str, Value)> = resolved
        .iter()
        .map(|r| (r.pointer.as_str(), r.display.as_str(), r.authored.clone()))
        .collect();
    assert_eq!(
        facts,
        [
            (
                "/terminals/0/connector",
                "terminals[nic0].connector",
                json!("LcDuplex")
            ),
            (
                "/terminals/1/connector",
                "terminals[nic1].connector",
                json!("LcDuplex")
            ),
            (
                "/modes/0/protocol",
                "modes[optical1g].protocol",
                json!("optical")
            ),
        ]
    );
}

#[test]
fn every_stand_in_problem_is_reported_together() {
    let error = parse(
        SPECIFICATION_FORMAT,
        two_port_endpoint(json!([
            {"fact": "/terminals[id=nic9]/connector", "actual": "x", "reason": "y"},
            {"fact": "/terminals/*/connector", "actual": "x", "reason": "y"},
            {"fact": "/terminals[id=nic1]/connector", "actual": "x", "reason": "y"},
            {"fact": "/modes/0/protocol", "actual": "", "reason": "y"}
        ])),
    )
    .expect_err("several problems");
    assert!(
        error.contains(
            "\"/terminals[id=nic9]/connector\" lists id \"nic9\", which names no element"
        ),
        "{error}"
    );
    assert!(
        error.contains("duplicate stand-in fact terminals[nic1].connector"),
        "{error}"
    );
    assert!(
        error.contains("non-empty actual part and reason"),
        "{error}"
    );
}

#[test]
fn id_lists_and_prefixes_select_groups_and_keep_the_authored_selector() {
    let mut component = two_port_endpoint(json!([
        {"fact": "/terminals[id^=nic]/connector", "actual": "header", "reason": "r"},
        {"fact": "/modes[id=optical1g]/protocol", "actual": "UART", "reason": "r"}
    ]));
    component["interfaces"]["uplink"]["binding"]["terminals"] = json!(["nic0", "nic1"]);
    let registry = parse(SPECIFICATION_FORMAT, component).expect("filters resolve");
    let resolved = registry.components["fixture.endpoint.v1"]
        .resolved_stand_ins()
        .unwrap();
    let facts: Vec<(&str, &str)> = resolved
        .iter()
        .map(|r| (r.selector.as_str(), r.pointer.as_str()))
        .collect();
    assert_eq!(
        facts,
        [
            ("/terminals[id^=nic]/connector", "/terminals/0/connector"),
            ("/terminals[id^=nic]/connector", "/terminals/1/connector"),
            ("/modes[id=optical1g]/protocol", "/modes/0/protocol"),
        ]
    );
    let error = parse(
        SPECIFICATION_FORMAT,
        two_port_endpoint(
            json!([{"fact": "/terminals[kind=x]/connector", "actual": "a", "reason": "r"}]),
        ),
    )
    .expect_err("unknown filter");
    assert!(error.contains("unsupported filter [kind=x]"), "{error}");
    let error = parse(
        SPECIFICATION_FORMAT,
        two_port_endpoint(
            json!([{"fact": "/terminals[id=nic0,nic7]/connector", "actual": "a", "reason": "r"}]),
        ),
    )
    .expect_err("a listed id must exist");
    assert!(
        error.contains("lists id \"nic7\", which names no element"),
        "{error}"
    );
}

#[test]
fn document_stand_ins_apply_wherever_their_selector_resolves() {
    let mut other = endpoint(json!([]));
    other["id"] = json!("fixture.other.v1");
    other["modes"] =
        json!([{"id": "eth", "protocol": "ethernet", "rate_bps": {"literal": 1000000000}}]);
    other["terminals"][0]["modes"] = json!(["eth"]);
    let document = |stand_ins: Value| {
        json!({"format": SPECIFICATION_FORMAT, "stand_ins": stand_ins,
               "components": [endpoint(json!([])), other.clone()]})
        .to_string()
    };
    let registry = SpecificationRegistry::from_json(&document(json!([
        {"fact": "/modes[id=optical1g]/protocol", "actual": "UART 8N1", "reason": "shared"}
    ])))
    .expect("document stand-in applies");
    assert_eq!(
        registry.components["fixture.endpoint.v1"].stand_ins.len(),
        1
    );
    assert!(registry.components["fixture.other.v1"].stand_ins.is_empty());

    let error = SpecificationRegistry::from_json(&document(json!([
        {"fact": "/modes[id=uart9]/protocol", "actual": "x", "reason": "y"}
    ])))
    .expect_err("a document stand-in must apply somewhere");
    assert!(
        error.0.contains("names no authored fact in any component"),
        "{}",
        error.0
    );
}

#[test]
fn omissions_are_retained_with_quantity_and_reason() {
    let mut component = endpoint(json!([]));
    component["omissions"] = json!([
        {"part": "microSD card", "quantity": 1, "reason": "an assembly must end on a device face"},
        {"part": "spine lead", "quantity": 8, "reason": "panels take only optical connectors"}
    ]);
    let registry = parse(SPECIFICATION_FORMAT, component).expect("valid omissions parse");
    let omissions = &registry.components["fixture.endpoint.v1"].omissions;
    assert_eq!(omissions.len(), 2);
    assert_eq!(omissions[1].part, "spine lead");
    assert_eq!(omissions[1].quantity, 8);
}

#[test]
fn every_omission_problem_is_reported_together() {
    let mut component = endpoint(json!([]));
    component["omissions"] = json!([
        {"part": " ", "quantity": 1, "reason": "r"},
        {"part": "lead", "quantity": 0, "reason": "r"},
        {"part": "lead", "quantity": 1, "reason": ""}
    ]);
    let error = parse(SPECIFICATION_FORMAT, component).unwrap_err();
    for expected in [
        "omission 0 names no part",
        "omission \"lead\" has quantity 0",
        "omission part \"lead\" is listed twice",
        "omission \"lead\" gives no reason",
    ] {
        assert!(error.contains(expected), "{expected}: {error}");
    }
    let mut component = endpoint(json!([]));
    component["omissions"] = json!([{"part": "lead", "quantity": 1, "reason": "r", "watts": 2}]);
    assert!(parse(SPECIFICATION_FORMAT, component).is_err());
}
