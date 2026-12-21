//! RT-ARCH-744: a terminal template generates a run of identical terminals whose count may
//! follow a design parameter. It is expanded when the specification binds to an instance, and it
//! is validated like fixed terminals.
use fabric_design::specification::{
    HdlPort, ParameterValue, PortDirection, SpecificationRegistry, SPECIFICATION_FORMAT,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn spine(template: Value) -> Value {
    json!({
        "id": "fixture.spine.v1", "revision": "1", "kind": "switch", "switch_tier": "spine",
        "source": {"title": "Template fixture", "reference": "test", "revision": "1"},
        "interfaces": {"p": {"direction": "inout", "granularity": "link",
                             "binding": {"kind": "template", "template": "p"}}},
        "modes": [{"id": "eth100", "protocol": "ethernet",
                   "rate_bps": {"literal": 100_000_000_000u64}, "lanes": {"literal": 1}}],
        "terminal_templates": [template]
    })
}

fn template(ports: Value) -> Value {
    json!({"id": "p", "ports": ports, "modes": ["eth100"],
           "connector": "LcDuplex", "topology_direction": "fabric"})
}

fn read(component: Value) -> Result<SpecificationRegistry, String> {
    SpecificationRegistry::from_json(
        &json!({"format": SPECIFICATION_FORMAT, "components": [component]}).to_string(),
    )
    .map_err(|error| error.0)
}

fn bind(
    registry: &SpecificationRegistry,
    width: usize,
    parameters: &[(&str, i64)],
) -> Result<fabric_design::specification::BoundSpecification, String> {
    let ports = BTreeMap::from([(
        "p".to_owned(),
        HdlPort {
            direction: PortDirection::Inout,
            width,
        },
    )]);
    let parameters = parameters
        .iter()
        .map(|(k, v)| ((*k).to_owned(), ParameterValue::Integer(*v)))
        .collect();
    registry
        .bind("fixture.spine.v1", &ports, &parameters)
        .map_err(|e| e.0)
}

#[test]
fn a_parameter_count_generates_that_many_ordered_terminals() {
    let registry = read(spine(template(json!({"parameter": "PORTS"})))).unwrap();
    for count in [1usize, 3, 4096] {
        let bound = bind(&registry, count, &[("PORTS", count as i64)]).unwrap();
        let spec = &bound.specification;
        assert!(
            spec.terminal_templates.is_empty(),
            "the bound form has no template"
        );
        assert_eq!(spec.terminals.len(), count);
        for (ordinal, terminal) in spec.terminals.iter().enumerate() {
            assert_eq!(terminal.id, format!("p{ordinal}"));
            assert_eq!(terminal.logical_index, Some(ordinal as u32));
            assert_eq!(terminal.modes, vec!["eth100"]);
            assert_eq!(terminal.connector.as_deref(), Some("LcDuplex"));
            assert!(terminal.lane_group.is_none());
        }
        // The interface binds the generated terminals in order.
        let ids: Vec<_> = spec.interfaces["p"].binding.terminals().to_vec();
        assert_eq!(ids, (0..count).map(|n| format!("p{n}")).collect::<Vec<_>>());
    }
}

#[test]
fn a_literal_count_needs_no_parameter() {
    let registry = read(spine(template(json!({"literal": 2})))).unwrap();
    let bound = bind(&registry, 2, &[]).unwrap();
    assert_eq!(bound.specification.terminals.len(), 2);
}

#[test]
fn the_hdl_port_width_must_equal_the_generated_count() {
    let registry = read(spine(template(json!({"parameter": "PORTS"})))).unwrap();
    let error = bind(&registry, 5, &[("PORTS", 4)]).unwrap_err();
    assert!(error.contains("width differs"), "{error}");
}

#[test]
fn a_missing_zero_or_unknown_count_is_rejected() {
    let registry = read(spine(template(json!({"parameter": "PORTS"})))).unwrap();
    let error = bind(&registry, 1, &[]).unwrap_err();
    assert!(
        error.contains("missing declared HDL parameter PORTS"),
        "{error}"
    );
    let error = bind(&registry, 1, &[("PORTS", 0)]).unwrap_err();
    assert!(error.contains("must be between 1"), "{error}");
    let error = read(spine(template(json!({"unknown": "chassis not stated"})))).unwrap_err();
    assert!(error.contains("unknown variant `unknown`"), "{error}");
}

#[test]
fn a_template_is_validated_like_fixed_terminals() {
    // An unknown mode, an unknown interface and a clash with a fixed terminal are all refused.
    let mut bad_mode = template(json!({"parameter": "PORTS"}));
    bad_mode["modes"] = json!(["missing"]);
    let error = read(spine(bad_mode)).unwrap_err();
    assert!(error.contains("unknown mode missing"), "{error}");

    let mut bad_interface = spine(template(json!({"parameter": "PORTS"})));
    bad_interface["interfaces"]["p"]["binding"]["template"] = json!("q");
    let error = read(bad_interface).unwrap_err();
    assert!(
        error.contains("binds unknown terminal template q"),
        "{error}"
    );

    let mut unbound = spine(template(json!({"parameter": "PORTS"})));
    unbound["interfaces"]["p"]["binding"] = json!({"kind": "fixed", "terminals": ["p0"]});
    unbound["terminals"] = json!([{"id": "x", "modes": ["eth100"], "logical_index": 0}]);
    let error = read(unbound).unwrap_err();
    assert!(error.contains("exactly one interface"), "{error}");

    let mut clash = spine(template(json!({"parameter": "PORTS"})));
    clash["terminals"] = json!([{"id": "p0", "modes": ["eth100"], "logical_index": 0,
                                  "connector": "LcDuplex"}]);
    let error = read(clash).unwrap_err();
    assert!(error.contains("duplicate terminal p0"), "{error}");

    let mut duplicate = spine(template(json!({"parameter": "PORTS"})));
    duplicate["terminal_templates"] = json!([
        template(json!({"parameter": "PORTS"})),
        template(json!({"parameter": "PORTS"}))
    ]);
    let error = read(duplicate).unwrap_err();
    assert!(error.contains("duplicate terminal template p"), "{error}");
}

#[test]
fn an_interface_bound_to_a_template_must_match_the_hdl_width() {
    let registry = read(spine(template(json!({"parameter": "SHELVES"})))).unwrap();
    assert!(bind(&registry, 12, &[("SHELVES", 12)]).is_ok());
    let error = bind(&registry, 16, &[("SHELVES", 12)]).unwrap_err();
    assert!(
        error.contains("specification width 12, HDL port width 16"),
        "{error}"
    );
}

#[test]
fn a_count_is_a_literal_or_one_parameter_and_a_template_exports_nothing() {
    // The product count and the ordinal export existed for two racks that now declare no
    // terminals (RT-ARCH-814 decision 26); a device's exports are authored terminal by terminal.
    let error = read(spine(template(json!({"product": ["SHELVES", 4]})))).unwrap_err();
    assert!(error.contains("unknown variant `product`"), "{error}");
    let mut exporting = template(json!({"parameter": "PORTS"}));
    exporting["export"] = json!({"instance": ["inner[]"], "interface": "p", "indices": ["N"]});
    let error = read(spine(exporting)).unwrap_err();
    assert!(error.contains("unknown field `export`"), "{error}");
}

fn rack(extra: Value) -> Value {
    let mut rack = json!({
        "id": "fixture.rack.v1", "revision": "1", "kind": "rack",
        "source": {"title": "Rack fixture", "reference": "test", "revision": "1"},
        "facts": {"rack_units": {"value": {"literal": 42}, "unit": "rack_units"}}
    });
    for (key, value) in extra.as_object().unwrap() {
        rack[key] = value.clone();
    }
    rack
}

#[test]
fn a_rack_declares_no_terminals_and_its_ports_bind_without_an_interface() {
    // The rack states what it is; any HDL port is transparent, as a hall's is.
    let registry = read(rack(json!({}))).unwrap();
    let ports = BTreeMap::from([
        (
            "down".to_owned(),
            HdlPort {
                direction: PortDirection::Inout,
                width: 232,
            },
        ),
        (
            "up".to_owned(),
            HdlPort {
                direction: PortDirection::Inout,
                width: 1024,
            },
        ),
    ]);
    let bound = registry
        .bind("fixture.rack.v1", &ports, &BTreeMap::new())
        .unwrap();
    assert!(bound.specification.terminals.is_empty());
    assert!(bound.specification.interfaces.is_empty());
}

#[test]
fn a_rack_keeps_its_inert_modes_but_declares_no_terminal() {
    // `modes` only served the terminals a rack no longer has; authored stand-ins may still point
    // at them, so they are accepted and mean nothing.
    let mode = json!([{"id": "eth100", "protocol": "ethernet",
                       "rate_bps": {"literal": 100_000_000_000u64}, "lanes": {"literal": 1}}]);
    assert!(read(rack(json!({"modes": mode}))).is_ok());
}

#[test]
fn a_rack_that_declares_terminals_is_refused_with_the_reason() {
    let terminal = json!([{"id": "p0", "modes": ["eth100"], "logical_index": 0,
                           "connector": "LcDuplex"}]);
    let interface = json!({"p": {"direction": "inout", "granularity": "link",
                                  "binding": {"kind": "fixed", "terminals": ["p0"]}}});
    let mode = json!([{"id": "eth100", "protocol": "ethernet",
                       "rate_bps": {"literal": 100_000_000_000u64}, "lanes": {"literal": 1}}]);
    let template = json!([{"id": "p", "ports": {"parameter": "PORTS"}, "modes": ["eth100"]}]);
    // RT-ARCH-969: the refusal names the field that blocks and what to do, in one sentence.
    for (what, extra) in [
        ("terminals", json!({"terminals": terminal, "modes": mode})),
        (
            "interfaces",
            json!({"interfaces": interface, "modes": mode}),
        ),
        (
            "terminal_templates",
            json!({"terminal_templates": template, "modes": mode}),
        ),
    ] {
        let error = read(rack(extra)).unwrap_err();
        let sentence = format!(
            "a rack declares no terminals: remove its `{what}` from the specification (its boundary is derived from the design's wiring)"
        );
        assert!(
            error.contains("fixture.rack.v1") && error.contains(&sentence),
            "{what}: {error}"
        );
    }
    let error = read(rack(
        json!({"terminals": terminal, "interfaces": interface, "modes": mode}),
    ))
    .unwrap_err();
    assert!(
        error.contains("remove its `terminals`, `interfaces` from the specification"),
        "{error}"
    );
}

#[test]
fn a_rack_with_an_empty_list_of_terminals_or_interfaces_declares_none() {
    // An empty list declares nothing: only a non-empty field blocks.
    for extra in [
        json!({"terminals": []}),
        json!({"interfaces": {}}),
        json!({"terminal_templates": []}),
    ] {
        assert!(read(rack(extra.clone())).is_ok(), "{extra}");
    }
}

#[test]
fn a_device_still_authors_its_exports() {
    // A device's face is what it exports; an authored terminal export is unchanged.
    let mut device = spine(template(json!({"parameter": "PORTS"})));
    device["terminals"] = json!([{"id": "x", "modes": ["eth100"], "logical_index": 100,
        "export": {"instance": ["chip"], "interface": "q", "bit": 0}}]);
    assert!(read(device).is_ok());
}

// ---- Lane faces and cages (RT-ARCH-814 step 4b.3i-templates) ----------------------------------

use fabric_design::specification::ComponentSpecification;

fn data(name: &str) -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn parameters(parameters: &[(&str, i64)]) -> BTreeMap<String, ParameterValue> {
    parameters
        .iter()
        .map(|(k, v)| ((*k).to_owned(), ParameterValue::Integer(*v)))
        .collect()
}

fn cage_block() -> Value {
    json!({"id": "cage", "form_factor": "OSFP", "capacity_bps": 800_000_000_000u64,
           "slice_capacity_bps": 100_000_000_000u64,
           "lane_mapping_unknown": "Configured source does not supply electrical lane mapping",
           "transceiver": {"id": "xcvr", "catalog_ref": "striped_row_800g_2xmpo12"}})
}

/// A run of 4-lane Mpo12 faces, two to a port.
fn run(id: &str, ports: Value, direction: &str, cage: Option<Value>) -> Value {
    let mut run = json!({"id": id, "ports": ports, "modes": ["eth100"], "connector": "Mpo12",
        "topology_direction": direction, "faces": {"per_port": 2, "lanes": 4}});
    if let Some(cage) = cage {
        run["cage"] = cage;
    }
    run
}

fn without(mut value: Value, keys: &[&str]) -> Value {
    for key in keys {
        value.as_object_mut().unwrap().remove(*key);
    }
    value
}

/// The explicit part with its generated lists removed and the given templates and bindings.
fn templated(explicit: Value, templates: Vec<Value>, bindings: &[(&str, &str)]) -> Value {
    let mut part = without(
        explicit,
        &[
            "terminals",
            "lane_groups",
            "port_capacity_partitions",
            "transceivers",
        ],
    );
    part["terminal_templates"] = json!(templates);
    for (interface, template) in bindings {
        part["interfaces"][*interface]["binding"] =
            json!({"kind": "template", "template": template});
    }
    part
}

fn parse(value: Value) -> ComponentSpecification {
    serde_json::from_value(value).unwrap()
}

/// The law: the templated part expands, field for field, to the explicit one. `expanded_under`
/// is the only field that differs.
fn assert_law(templated: Value, explicit: Value, bound: &[(&str, i64)]) {
    let expanded = parse(templated)
        .expand_terminal_templates(Some(&parameters(bound)))
        .unwrap();
    let mut got = serde_json::to_value(&expanded).unwrap();
    assert!(
        got["expanded_under"].is_string(),
        "the expansion records its parameters"
    );
    got.as_object_mut().unwrap().remove("expanded_under");
    let want = serde_json::to_value(parse(explicit)).unwrap();
    assert_eq!(got, want);
}

fn packed_cage() -> Value {
    let mut cage = cage_block();
    cage["faces_per_cage"] = json!(2);
    cage
}

/// A run of single faces for the packed form.
fn single_faces(id: &str, ports: Value, direction: &str) -> Value {
    let mut run = run(id, ports, direction, Some(packed_cage()));
    run["faces"]["per_port"] = json!(1);
    run
}

#[test]
fn the_explicit_leaf_is_what_two_templated_runs_expand_to() {
    // Five cages of two faces each way: 5 + 5 ports, or 10 + 10 faces packed two to a cage.
    let by_port = templated(
        data("explicit-striped-row-leaf.json"),
        vec![
            run(
                "d",
                json!({"parameter": "DOWN_PORTS"}),
                "down",
                Some(cage_block()),
            ),
            run(
                "u",
                json!({"parameter": "UP_PORTS"}),
                "fabric",
                Some(cage_block()),
            ),
        ],
        &[("down", "d"), ("up", "u")],
    );
    assert_law(
        by_port,
        data("explicit-striped-row-leaf.json"),
        &[("DOWN_PORTS", 5), ("UP_PORTS", 5)],
    );
    let packed = templated(
        data("explicit-striped-row-leaf.json"),
        vec![
            single_faces("d", json!({"parameter": "DOWN_FACES"}), "down"),
            single_faces("u", json!({"parameter": "UP_FACES"}), "fabric"),
        ],
        &[("down", "d"), ("up", "u")],
    );
    assert_law(
        packed,
        data("explicit-striped-row-leaf.json"),
        &[("DOWN_FACES", 10), ("UP_FACES", 10)],
    );
}

#[test]
fn the_explicit_spine_is_what_one_templated_run_expands_to() {
    let part = templated(
        data("explicit-striped-row-spine.json"),
        vec![run(
            "s",
            json!({"parameter": "PORTS"}),
            "fabric",
            Some(cage_block()),
        )],
        &[("p", "s")],
    );
    assert_law(
        part,
        data("explicit-striped-row-spine.json"),
        &[("PORTS", 1)],
    );
}

#[test]
fn the_explicit_four_nic_computer_is_what_one_templated_run_expands_to() {
    // The explicit part names its faces `n<k>f<j>` (NIC k, breakout j); a run names face
    // `f = 2k + j` as `n<f>`. Renaming is the only difference, so the saved text is renamed.
    let mut text = serde_json::to_string(&data("explicit-striped-row-computer-4nic.json")).unwrap();
    for k in 0..4 {
        for j in 0..2 {
            text = text.replace(&format!("n{k}f{j}"), &format!("n{}", 2 * k + j));
        }
    }
    let explicit: Value = serde_json::from_str(&text).unwrap();
    let mut part = templated(
        explicit.clone(),
        vec![run(
            "n",
            json!({"parameter": "NICS"}),
            "up",
            Some(cage_block()),
        )],
        &[("p", "n")],
    );
    part["interfaces"]["p"]["binding"] = json!({"kind": "template", "template": "n"});
    assert_law(part, explicit, &[("NICS", 4)]);
}

fn face_spine(templates: Vec<Value>, extra: Value) -> Value {
    let mut part = json!({
        "id": "fixture.spine.v1", "revision": "1", "kind": "switch", "switch_tier": "spine",
        "source": {"title": "Template fixture", "reference": "test", "revision": "1"},
        "interfaces": {"p": {"direction": "inout", "granularity": "lane",
                             "binding": {"kind": "template", "template": "d"}}},
        "modes": [{"id": "eth100", "protocol": "ethernet",
                   "rate_bps": {"literal": 100_000_000_000u64}, "lanes": {"literal": 1}}],
        "terminal_templates": templates
    });
    for (key, value) in extra.as_object().unwrap() {
        part[key] = value.clone();
    }
    part
}

/// A part with two runs, `d` bound to interface `p` and `u` to interface `q`.
fn two_runs(first: Value, second: Value) -> Value {
    let mut part = face_spine(vec![first, second], json!({}));
    part["interfaces"]["q"] = json!({"direction": "inout", "granularity": "lane",
        "binding": {"kind": "template", "template": "u"}});
    part
}

fn expand(part: Value, bound: &[(&str, i64)]) -> Result<ComponentSpecification, String> {
    parse(part).expand_terminal_templates(Some(&parameters(bound)))
}

#[test]
fn faces_without_a_cage_generate_terminals_and_lane_groups_only() {
    let part = face_spine(
        vec![run("d", json!({"literal": 2}), "fabric", None)],
        json!({}),
    );
    let spec = expand(part, &[]).unwrap();
    assert_eq!(spec.terminals.len(), 16);
    assert_eq!(spec.lane_groups.len(), 4);
    assert_eq!(spec.lane_groups[3].id, "d3");
    assert_eq!(
        spec.lane_groups[3].terminals,
        ["d3_0", "d3_1", "d3_2", "d3_3"]
    );
    assert_eq!(spec.terminals[13].id, "d3_1");
    assert_eq!(spec.terminals[13].lane_group.as_deref(), Some("d3"));
    assert_eq!(spec.terminals[13].logical_index, Some(13));
    assert!(spec.port_capacity_partitions.is_empty() && spec.transceivers.is_empty());
    assert_eq!(spec.interfaces["p"].binding.terminals().len(), 16);
}

#[test]
fn a_cage_without_a_transceiver_generates_partitions_and_no_optic() {
    let mut cage = cage_block();
    cage.as_object_mut().unwrap().remove("transceiver");
    let part = face_spine(
        vec![run("d", json!({"literal": 3}), "fabric", Some(cage))],
        json!({}),
    );
    let spec = expand(part, &[]).unwrap();
    assert_eq!(spec.port_capacity_partitions.len(), 3);
    assert_eq!(spec.port_capacity_partitions[2].id, "cage2");
    assert_eq!(spec.port_capacity_partitions[2].slices.len(), 8);
    assert!(spec.transceivers.is_empty());
}

#[test]
fn a_cage_states_its_optic_index_label_and_part() {
    let mut cage = cage_block();
    cage["transceiver"]["part_number"] = json!("PN-1");
    let part = face_spine(
        vec![run("d", json!({"literal": 2}), "fabric", Some(cage))],
        json!({}),
    );
    let spec = expand(part, &[]).unwrap();
    let optic = &spec.transceivers[1];
    assert_eq!(
        (optic.id.as_str(), optic.partition.as_str()),
        ("xcvr1", "cage1")
    );
    assert_eq!(
        (optic.port_index, optic.port_label.as_deref()),
        (1, Some("2"))
    );
    assert_eq!(
        optic.catalog_ref.as_deref(),
        Some("striped_row_800g_2xmpo12")
    );
    assert_eq!(optic.part_number.as_deref(), Some("PN-1"));
}

#[test]
fn one_face_of_eight_lanes_equals_the_lane_shuffle_leaf_uplink_faces() {
    // specifications/configured/lane-shuffle-800g.json is read, not edited: its leaf has two plain
    // 800G downlinks and two 8-lane uplink faces, each in its own cage with an installed optic.
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../specifications/configured/lane-shuffle-800g.json");
    let file: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let explicit = file["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "lane-shuffle-800g.leaf.v1")
        .unwrap()
        .clone();
    let mut cage = cage_block();
    cage["transceiver"]["catalog_ref"] = json!("osfp_800g_1xmpo16");
    let mut up = run("u", json!({"literal": 2}), "fabric", Some(cage));
    up["connector"] = json!("Mpo16");
    up["faces"] = json!({"per_port": 1, "lanes": 8});
    let down = json!({"id": "d", "ports": {"literal": 2}, "modes": ["eth800"],
                      "connector": "Mpo16", "topology_direction": "down"});
    let part = templated(
        explicit.clone(),
        vec![down, up],
        &[("down", "d"), ("up", "u")],
    );
    let got = serde_json::to_value(expand(part, &[]).unwrap()).unwrap();
    let want = serde_json::to_value(parse(explicit)).unwrap();
    for key in ["terminals", "lane_groups", "interfaces"] {
        assert_eq!(got[key], want[key], "{key}");
    }
    // The explicit leaf also holds two link cages for its downlinks, which a run does not state.
    assert_eq!(
        got["port_capacity_partitions"],
        Value::from(want["port_capacity_partitions"].as_array().unwrap()[..2].to_vec())
    );
    assert_eq!(
        got["transceivers"],
        Value::from(want["transceivers"].as_array().unwrap()[..2].to_vec())
    );
}

#[test]
fn two_runs_share_one_cage_counter() {
    let part = two_runs(
        run("d", json!({"literal": 2}), "down", Some(cage_block())),
        run("u", json!({"literal": 3}), "fabric", Some(cage_block())),
    );
    let spec = expand(part, &[]).unwrap();
    let ids: Vec<_> = spec
        .port_capacity_partitions
        .iter()
        .map(|p| p.id.as_str())
        .collect();
    assert_eq!(ids, ["cage0", "cage1", "cage2", "cage3", "cage4"]);
    assert_eq!(spec.port_capacity_partitions[2].slices[0].terminal, "u0_0");
    assert_eq!(spec.transceivers[2].id, "xcvr2");
    assert_eq!(spec.transceivers[4].port_label.as_deref(), Some("5"));
    // logical_index runs on across the runs.
    assert_eq!(spec.terminals[16].id, "u0_0");
    assert_eq!(spec.terminals[16].logical_index, Some(16));
}

#[test]
fn cage_prefixes_must_match_across_runs() {
    let mut other = cage_block();
    other["id"] = json!("slot");
    let part = two_runs(
        run("d", json!({"literal": 1}), "down", Some(cage_block())),
        run("u", json!({"literal": 1}), "fabric", Some(other)),
    );
    let error = expand(part, &[]).unwrap_err();
    assert!(
        error.contains("terminal template u names its cages slot"),
        "{error}"
    );
}

#[test]
fn a_cage_over_its_capacity_is_refused_with_the_run_named() {
    let mut cage = cage_block();
    cage["capacity_bps"] = json!(700_000_000_000u64);
    let part = face_spine(
        vec![run("d", json!({"literal": 1}), "down", Some(cage))],
        json!({}),
    );
    let error = expand(part, &[]).unwrap_err();
    assert!(
        error.contains("terminal template d") && error.contains("exceeds"),
        "{error}"
    );
}

#[test]
fn a_cage_needs_faces_and_faces_need_positive_sizes() {
    let mut part = face_spine(
        vec![run("d", json!({"literal": 1}), "down", Some(cage_block()))],
        json!({}),
    );
    part["terminal_templates"][0]
        .as_object_mut()
        .unwrap()
        .remove("faces");
    let error = expand(part, &[]).unwrap_err();
    assert!(error.contains("states a cage but no faces"), "{error}");
    let mut part = face_spine(
        vec![run("d", json!({"literal": 1}), "down", None)],
        json!({}),
    );
    part["terminal_templates"][0]["faces"]["lanes"] = json!(0);
    let error = expand(part, &[]).unwrap_err();
    assert!(error.contains("must be positive"), "{error}");
}

#[test]
fn a_generated_id_that_repeats_another_is_refused_naming_both() {
    // Against an authored terminal, lane group, partition and transceiver.
    let authored_terminal = json!({"terminals": [{"id": "d0_0", "modes": ["eth100"]}]});
    let authored_group = json!({"lane_groups": [{"id": "d0", "terminals": []}]});
    let authored_partition = json!({"port_capacity_partitions": [{"id": "cage0",
        "form_factor": "OSFP", "capacity_bps": 1, "lane_mapping_unknown": "x",
        "slices": [{"terminal": "x", "capacity_bps": 1}]}]});
    let authored_optic = json!({"transceivers": [{"id": "xcvr0", "partition": "p",
        "port_index": 0}]});
    for (what, extra, id) in [
        ("terminal", authored_terminal, "d0_0"),
        ("lane group", authored_group, "d0"),
        ("partition", authored_partition, "cage0"),
        ("transceiver", authored_optic, "xcvr0"),
    ] {
        let part = face_spine(
            vec![run("d", json!({"literal": 1}), "down", Some(cage_block()))],
            extra,
        );
        let error = expand(part, &[]).unwrap_err();
        assert!(
            error.contains("terminal template d")
                && error.contains(&format!("{what} {id}"))
                && error.contains("the specification"),
            "{what}: {error}"
        );
    }
    // Against another run: run `a` generates face a10, and run `a1` generates face a1 + 0.
    let mut part = two_runs(
        run("a", json!({"literal": 11}), "down", None),
        run("a1", json!({"literal": 1}), "fabric", None),
    );
    part["interfaces"]["p"]["binding"]["template"] = json!("a");
    part["interfaces"]["q"]["binding"]["template"] = json!("a1");
    let error = expand(part, &[]).unwrap_err();
    assert!(
        error.contains("terminal template a1") && error.contains("terminal template a"),
        "{error}"
    );
}

#[test]
fn a_zero_or_missing_parameter_of_a_face_run_is_refused_naming_both() {
    let part = face_spine(
        vec![run(
            "d",
            json!({"parameter": "PORTS"}),
            "down",
            Some(cage_block()),
        )],
        json!({}),
    );
    let error = expand(part.clone(), &[("PORTS", 0)]).unwrap_err();
    assert!(error.contains("must be between 1"), "{error}");
    // Through bind the specification and the parameter are named.
    let registry = read(part).unwrap();
    let ports = BTreeMap::from([(
        "p".to_owned(),
        HdlPort {
            direction: PortDirection::Inout,
            width: 8,
        },
    )]);
    let error = registry
        .bind("fixture.spine.v1", &ports, &BTreeMap::new())
        .unwrap_err()
        .0;
    assert!(
        error.contains("fixture.spine.v1") && error.contains("PORTS"),
        "{error}"
    );
}

#[test]
fn a_run_of_plain_terminals_expands_as_before() {
    let spec = expand(spine(template(json!({"literal": 3}))), &[]).unwrap();
    let ids: Vec<_> = spec.terminals.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, ["p0", "p1", "p2"]);
    assert!(spec.lane_groups.is_empty() && spec.port_capacity_partitions.is_empty());
    assert!(spec.terminals.iter().all(|t| t.lane_group.is_none()));
}

#[test]
fn faces_pack_across_runs_into_cages_with_a_mixed_cage() {
    // Three down and three up faces, two to a cage: one down cage, one cage holding the last down
    // face and the first up face, one up cage.
    let part = two_runs(
        single_faces("d", json!({"literal": 3}), "down"),
        single_faces("u", json!({"literal": 3}), "fabric"),
    );
    let spec = expand(part.clone(), &[]).unwrap();
    let faces: Vec<Vec<String>> = spec
        .port_capacity_partitions
        .iter()
        .map(|p| {
            p.slices
                .iter()
                .step_by(4)
                .map(|s| s.terminal.trim_end_matches("_0").to_owned())
                .collect()
        })
        .collect();
    assert_eq!(faces, [["d0", "d1"], ["d2", "u0"], ["u1", "u2"]]);
    assert_eq!(spec.transceivers.len(), 3);
    // Faces that do not fill whole cages are refused once the count is known.
    let mut odd = part;
    odd["terminal_templates"][1]["ports"] = json!({"literal": 2});
    let error = expand(odd, &[]).unwrap_err();
    assert!(error.contains("do not fill cages of 2 faces"), "{error}");
    // Runs that share cages state one cage block.
    let mut mismatched = two_runs(
        single_faces("d", json!({"literal": 3}), "down"),
        single_faces("u", json!({"literal": 3}), "fabric"),
    );
    mismatched["terminal_templates"][1]["cage"]["capacity_bps"] = json!(1_600_000_000_000u64);
    let error = expand(mismatched, &[]).unwrap_err();
    assert!(error.contains("must state the same cage block"), "{error}");
}
