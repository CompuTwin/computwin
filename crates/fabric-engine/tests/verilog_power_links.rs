#![cfg(feature = "verilog")]
//! RT-ARCH-387 / RT-ARCH-799: power compatibility is part of the mode compatibility of a link.
//!
//! A power terminal's direction is the Verilog port direction (`output` sources, `input` loads)
//! and its mode carries a voltage range. A link or cable joining power terminals joins an output
//! to an input; the source's range lies within the range the load accepts (at the terminal and at
//! every wrapper that exports it) and within the range the conductor is rated for. The fixtures
//! are illustrative parts, not vendor facts. Each test states the rule it pins.
use serde_json::{json, Value};
use std::fs;

/// A power terminal's direction and the voltage range, in millivolts, its mode states.
type Power = (&'static str, (u64, u64));

/// Specification files, an optional connector catalog and the HDL of one design.
struct Case {
    components: Vec<Value>,
    connectors: Option<Value>,
    design: String,
}

fn source() -> Value {
    json!({"title": "Illustrative power fixture", "reference": "fixture", "revision": "1"})
}

fn interface(direction: &str, terminal: &str) -> Value {
    json!({"direction": direction, "granularity": "link",
           "binding": {"kind": "fixed", "terminals": [terminal]}, "required": true})
}

fn power_mode(min: u64, max: u64) -> Value {
    json!({"id": "v", "protocol": "power", "voltage_min_mv": min, "voltage_max_mv": max,
           "current_limit_ma": 1000})
}

/// A part with one power terminal `p` behind interface `p`.
fn part(id: &str, kind: &str, (direction, (min, max)): Power) -> Value {
    json!({"id": id, "revision": "1", "kind": kind, "source": source(),
           "interfaces": {"p": interface(direction, "p")},
           "terminals": [{"id": "p", "modes": ["v"]}],
           "modes": [power_mode(min, max)], "facts": {}})
}

/// A two-terminal conductor on a board (a bus bar, a plane or a trace).
fn rail(min: u64, max: u64) -> Value {
    json!({"id": "fx.rail.v1", "revision": "1", "kind": "internal_link", "source": source(),
           "interfaces": {"a": interface("inout", "a"), "b": interface("inout", "b")},
           "terminals": [{"id": "a", "modes": ["v"]}, {"id": "b", "modes": ["v"]}],
           "modes": [{"id": "v", "protocol": "power", "voltage_min_mv": min,
                      "voltage_max_mv": max}],
           "facts": {"current_rating": {"value": {"literal": 20000}, "unit": "milliamps"}},
           "internal_link": {"protocol": "power", "mode": "v", "topology": "point_to_point",
                             "bidirectional": false}})
}

fn board() -> Value {
    json!({"id": "fx.board.v1", "revision": "1", "kind": "board", "source": source(),
           "interfaces": {}, "terminals": [], "modes": [], "facts": {}})
}

/// A board carrying a source `s`, a load `d` and a rail between them.
fn board_case(source: Power, load: Power, rail_range: (u64, u64)) -> Case {
    Case {
        components: vec![
            board(),
            part("fx.src.v1", "component", source),
            part("fx.dst.v1", "component", load),
            rail(rail_range.0, rail_range.1),
        ],
        connectors: None,
        // HDL port directions must match the specification's.
        design: format!(
            r#"
(* blackbox, rt_spec = "fx.src.v1" *) module src({} wire p); endmodule
(* blackbox, rt_spec = "fx.dst.v1" *) module dst({} wire p); endmodule
(* blackbox, rt_spec = "fx.rail.v1" *) module rail(inout wire a, b); endmodule
(* rt_spec = "fx.board.v1" *)
module board;
    wire w1, w2;
    src s(.p(w1));
    dst d(.p(w2));
    rail r(.a(w1), .b(w2));
endmodule
module design;
    board b();
endmodule
"#,
            source.0, load.0
        ),
    }
}

/// The same board with the other end behind a wrapper `d` that exports its child `k`.
fn wrapped_case(source: Power, wrapper: Power, inner: Power, rail_range: (u64, u64)) -> Case {
    let mut exporter = part("fx.wrapper.v1", "component", wrapper);
    exporter["terminals"][0]["export"] = json!({"instance": ["k"], "interface": "p", "bit": 0});
    Case {
        components: vec![
            board(),
            part("fx.src.v1", "component", source),
            exporter,
            part("fx.inner.v1", "component", inner),
            rail(rail_range.0, rail_range.1),
        ],
        connectors: None,
        design: format!(
            r#"
(* blackbox, rt_spec = "fx.src.v1" *) module src({} wire p); endmodule
(* blackbox, rt_spec = "fx.inner.v1" *) module inner({} wire p); endmodule
(* blackbox, rt_spec = "fx.rail.v1" *) module rail(inout wire a, b); endmodule
(* rt_spec = "fx.wrapper.v1" *)
module wrapper({} wire p);
    inner k(.p(p));
endmodule
(* rt_spec = "fx.board.v1" *)
module board;
    wire w1, w2;
    src s(.p(w1));
    wrapper d(.p(w2));
    rail r(.a(w1), .b(w2));
endmodule
module design;
    board b();
endmodule
"#,
            source.0, inner.0, wrapper.0
        ),
    }
}

/// Two computers joined by a cord: a cable is checked the same way as a board link.
fn cord_case(source: Power, load: Power, cord_range: (u64, u64)) -> Case {
    let computer = |id: &str, (direction, (min, max)): Power| {
        json!({"id": id, "revision": "1", "kind": "computer", "source": self::source(),
               "interfaces": {"p": interface(direction, "p")},
               "terminals": [{"id": "p", "logical_index": 0, "modes": ["v"],
                              "connector": "PwrPlug"}],
               "modes": [power_mode(min, max)],
               "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}}})
    };
    let cord = json!({"id": "fx.cord.v1", "revision": "1", "kind": "cable",
        "source": self::source(),
        "interfaces": {"a": interface("inout", "a"), "b": interface("inout", "b")},
        "terminals": [{"id": "a", "modes": ["v"], "connector": "PwrPlug"},
                      {"id": "b", "modes": ["v"], "connector": "PwrPlug"}],
        "modes": [{"id": "v", "protocol": "power", "voltage_min_mv": cord_range.0,
                   "voltage_max_mv": cord_range.1}],
        "cable": {"medium": "copper", "positions": {"literal": 2}},
        "facts": {"length": {"value": {"literal": 1000}, "unit": "millimeters"},
                  "current_rating": {"value": {"literal": 10000}, "unit": "milliamps"}}});
    Case {
        components: vec![
            computer("fx.supply.v1", source),
            computer("fx.node.v1", load),
            cord,
        ],
        connectors: Some(json!([{"id": "PwrPlug", "kind": "electrical", "positions": 2}])),
        design: format!(
            r#"
(* blackbox, rt_spec = "fx.supply.v1" *) module supply({} wire p); endmodule
(* blackbox, rt_spec = "fx.node.v1" *) module node({} wire p); endmodule
(* blackbox, rt_spec = "fx.cord.v1" *) module cord(inout wire a, b); endmodule
module design;
    wire x, y;
    supply s(.p(x));
    node n(.p(y));
    cord c(.a(x), .b(y));
endmodule
"#,
            source.0, load.0
        ),
    }
}

#[derive(Debug)]
struct PowerLinksModel {
    fabric: fabric_model::FabricDef,
}

fn build_power_links_entry(entry: &std::path::Path) -> anyhow::Result<PowerLinksModel> {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;

    let archive = tempfile::tempdir()?;
    physical::build_archive_with(
        entry,
        archive.path(),
        ConstraintMode::Strict,
        false,
        physical::ArchiveHooks {
            allow_failed_graph_checks: true,
            allow_failed_conductor_checks: true,
            ..Default::default()
        },
    )?;
    let (_, db) = physical::open_archive(archive.path())?;
    let stored = physical::load_primary(&db)?;
    Ok(PowerLinksModel {
        fabric: stored.fabric()?,
    })
}

fn compile(case: Case) -> anyhow::Result<PowerLinksModel> {
    let dir = tempfile::tempdir().unwrap();
    let mut specs = json!({"format": "computwin.specifications.v1", "components": case.components});
    if let Some(connectors) = case.connectors {
        specs["connectors"] = connectors;
    }
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    fs::write(dir.path().join("design.v"), case.design).unwrap();
    fs::write(
        dir.path().join("design.json"),
        json!({"format": "computwin.design.v1", "top": "design", "sources": ["design.v"],
               "include_dirs": [], "library_dirs": [], "defines": {},
               "specifications": ["devices.json"], "constraints": [],
               "parameters": {}, "parameter_domains": {}, "objectives": []})
        .to_string(),
    )
    .unwrap();
    build_power_links_entry(&dir.path().join("design.v"))
}

/// The failed rows of the rules over the built model: the power link rule
/// (`P2:PowerLinkCompatibility`) and its neighbours, as `validate` reports them.
fn failed_rows(model: &PowerLinksModel) -> Vec<(String, String)> {
    fabric_verify::conductor_checks::conductor_checks(&model.fabric)
        .into_iter()
        .filter(|row| !row.passed)
        .map(|row| (row.check_name().to_string(), row.message))
        .collect()
}

fn accepted(case: Case) -> PowerLinksModel {
    let model = compile(case).unwrap_or_else(|error| panic!("{error:#}"));
    let failed = failed_rows(&model);
    assert!(failed.is_empty(), "{failed:?}");
    model
}

/// The message a design is refused with: a lowering error, or the failed row of a rule over the
/// built model.
fn rejected(case: Case) -> String {
    match compile(case) {
        Ok(model) => {
            let failed = failed_rows(&model);
            assert!(!failed.is_empty(), "the design must be rejected");
            failed
                .into_iter()
                .map(|(rule, message)| format!("{rule}: {message}"))
                .collect::<Vec<_>>()
                .join("; ")
        }
        Err(error) => format!("{error:#}"),
    }
}

/// A regulator rail into a die rail: the passing link, and the model carries the power modes.
#[test]
fn an_output_into_an_input_inside_its_range_passes_and_the_model_carries_the_modes() {
    let model = accepted(board_case(
        ("output", (855, 945)),
        ("input", (855, 945)),
        (855, 945),
    ));
    let view = model
        .fabric
        .internal_topology
        .as_ref()
        .expect("internal topology");
    let board = view
        .instances
        .iter()
        .find(|i| i.owner_path == "b")
        .expect("board topology");
    let modes: Vec<_> = board
        .topology
        .components
        .iter()
        .flat_map(|c| c.port_modes.values().flatten())
        .collect();
    assert!(
        modes.iter().any(|m| m.protocol == "power"
            && m.voltage_min_mv == Some(855)
            && m.voltage_max_mv == Some(945)
            && m.current_limit_ma == Some(1000)),
        "{modes:?}"
    );
    assert!(board.topology.links.iter().any(|l| l.medium == "power"));
}

/// The load may accept more than the source delivers: containment, not equality.
#[test]
fn a_load_that_accepts_a_wider_range_than_the_source_delivers_passes() {
    accepted(board_case(
        ("output", (900, 930)),
        ("input", (855, 945)),
        (855, 945),
    ));
}

#[test]
fn two_outputs_cannot_be_joined() {
    let error = rejected(board_case(
        ("output", (855, 945)),
        ("output", (855, 945)),
        (855, 945),
    ));
    assert!(
        error.contains("power link b/r must join an output to an input")
            && error.contains("b/s/p (output)")
            && error.contains("b/d/p (output)"),
        "{error}"
    );
}

#[test]
fn two_inputs_cannot_be_joined() {
    let error = rejected(board_case(
        ("input", (855, 945)),
        ("input", (855, 945)),
        (855, 945),
    ));
    assert!(
        error.contains("power link b/r must join an output to an input")
            && error.contains("b/s/p (input)")
            && error.contains("b/d/p (input)"),
        "{error}"
    );
}

/// A power terminal with no direction cannot say which way power flows.
#[test]
fn an_inout_power_terminal_cannot_be_joined() {
    let error = rejected(board_case(
        ("output", (855, 945)),
        ("inout", (855, 945)),
        (855, 945),
    ));
    assert!(
        error.contains("power link b/r must join an output to an input")
            && error.contains("b/d/p (inout)"),
        "{error}"
    );
}

/// Case A5's shape: a regulator output off the die rail. The message names both terminals and
/// both ranges.
#[test]
fn a_source_range_off_the_load_range_names_both_terminals_and_ranges() {
    let error = rejected(board_case(
        ("output", (1045, 1155)),
        ("input", (855, 945)),
        (1045, 1155),
    ));
    assert!(
        error.contains(
            "power link b/r: source b/s/p delivers 1045-1155 mV but load b/d/p accepts only 855-945 mV"
        ),
        "{error}"
    );
}

/// Overlap is not enough: a source that can deliver outside what the load accepts is refused.
#[test]
fn a_source_range_that_only_overlaps_the_load_range_is_refused() {
    let error = rejected(board_case(
        ("output", (855, 1000)),
        ("input", (855, 945)),
        (855, 1000),
    ));
    assert!(
        error.contains("source b/s/p delivers 855-1000 mV but load b/d/p accepts only 855-945 mV"),
        "{error}"
    );
}

/// The conductor must be rated for the range the source delivers.
#[test]
fn a_conductor_rated_below_the_source_range_is_refused() {
    let error = rejected(board_case(
        ("output", (855, 945)),
        ("input", (800, 1000)),
        (900, 930),
    ));
    assert!(
        error.contains("power link b/r: source b/s/p delivers 855-945 mV to load b/d/p")
            && error.contains("beyond the 900-930 mV the conductor is rated for"),
        "{error}"
    );
}

/// A board input narrower than the regulator input it exports (the site-to-die 12 V input into a
/// buck): the wrapper may promise less than the part inside accepts.
#[test]
fn a_wrapper_input_inside_the_exported_input_passes() {
    accepted(wrapped_case(
        ("output", (11400, 12600)),
        ("input", (11400, 12600)),
        ("input", (10800, 13200)),
        (11400, 12600),
    ));
}

#[test]
fn a_wrapper_input_wider_than_the_exported_input_is_refused() {
    let error = rejected(wrapped_case(
        ("output", (11400, 12600)),
        ("input", (10000, 12600)),
        ("input", (10800, 13200)),
        (11400, 12600),
    ));
    assert!(
        error.contains(
            "P2:PowerLinkCompatibility: power link b/d/p: source b/d/p delivers 10000-12600 mV"
        ) && error.contains("but load b/d/k/p accepts only 10800-13200 mV"),
        "{error}"
    );
}

/// The load side of the link also meets the wrapper's narrower promise.
#[test]
fn a_source_outside_the_wrapper_input_is_refused_even_when_the_inner_input_accepts_it() {
    let error = rejected(wrapped_case(
        ("output", (10800, 13200)),
        ("input", (11400, 12600)),
        ("input", (10800, 13200)),
        (10800, 13200),
    ));
    assert!(
        error.contains("source b/s/p delivers 10800-13200 mV")
            && error.contains("load b/d/k/p (exported as b/d/p) accepts only 11400-12600 mV"),
        "{error}"
    );
}

/// An output wrapper states a range that contains what the exported output delivers. Here the
/// wrapper is the source of the link and the part `s` is the load.
#[test]
fn a_wrapper_output_must_contain_the_exported_output() {
    accepted(wrapped_case(
        ("input", (800, 1000)),
        ("output", (800, 1000)),
        ("output", (855, 945)),
        (855, 945),
    ));
    let error = rejected(wrapped_case(
        ("input", (800, 1000)),
        ("output", (900, 930)),
        ("output", (855, 945)),
        (855, 945),
    ));
    assert!(
        error.contains(
            "P2:PowerLinkCompatibility: power link b/d/p: source b/d/k/p delivers 855-945 mV"
        ) && error.contains("but load b/d/p accepts only 900-930 mV"),
        "{error}"
    );
}

#[test]
fn a_cord_from_an_output_to_an_input_passes() {
    accepted(cord_case(
        ("output", (207000, 253000)),
        ("input", (207000, 253000)),
        (207000, 253000),
    ));
}

#[test]
fn a_cord_between_two_outputs_is_refused() {
    let error = rejected(cord_case(
        ("output", (207000, 253000)),
        ("output", (207000, 253000)),
        (207000, 253000),
    ));
    assert!(
        error.contains("power link c must join an output to an input")
            && error.contains("s/p (output)")
            && error.contains("n/p (output)"),
        "{error}"
    );
}

#[test]
fn a_cord_between_two_inputs_is_refused() {
    let error = rejected(cord_case(
        ("input", (207000, 253000)),
        ("input", (207000, 253000)),
        (207000, 253000),
    ));
    assert!(
        error.contains("power link c must join an output to an input"),
        "{error}"
    );
}

#[test]
fn a_cord_into_a_load_off_its_voltage_names_both_terminals_and_ranges() {
    let error = rejected(cord_case(
        ("output", (207000, 253000)),
        ("input", (11400, 12600)),
        (207000, 253000),
    ));
    assert!(
        error.contains(
            "power link c: source s/p delivers 207000-253000 mV but load n/p accepts only 11400-12600 mV"
        ),
        "{error}"
    );
}

/// A cord rated for a narrower range than the source delivers is refused as a conductor.
#[test]
fn a_cord_rated_below_the_source_range_is_refused() {
    let error = rejected(cord_case(
        ("output", (207000, 253000)),
        ("input", (207000, 253000)),
        (207000, 230000),
    ));
    assert!(
        error.contains("beyond the 207000-230000 mV the conductor is rated for"),
        "{error}"
    );
}

/// A malformed power mode is rejected when the file is read, and the error names the file, the
/// component and the field.
#[test]
fn a_power_range_error_names_the_file_the_component_and_the_field() {
    let mut case = board_case(("output", (855, 945)), ("input", (855, 945)), (855, 945));
    case.components[1]["modes"][0]["voltage_min_mv"] = json!(1000);
    let error = rejected(case);
    assert!(
        error.contains("devices.json")
            && error.contains("fx.src.v1")
            && error.contains("mode v: field voltage_min_mv 1000 exceeds voltage_max_mv 945"),
        "{error}"
    );
}

/// A specification file of another format is rejected with the common message, naming the file.
#[test]
fn a_specification_file_of_another_format_is_rejected_naming_the_file_and_the_accepted_format() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("devices.json"),
        json!({"format": "computwin.specifications.v2", "components": []}).to_string(),
    )
    .unwrap();
    fs::write(dir.path().join("design.v"), "module design; endmodule").unwrap();
    fs::write(
        dir.path().join("design.json"),
        json!({"format": "computwin.design.v1", "top": "design", "sources": ["design.v"],
               "include_dirs": [], "library_dirs": [], "defines": {},
               "specifications": ["devices.json"], "constraints": [],
               "parameters": {}, "parameter_domains": {}, "objectives": []})
        .to_string(),
    )
    .unwrap();
    let error = build_power_links_entry(&dir.path().join("design.v"))
        .err()
        .map(|error| format!("{error:#}"))
        .expect("a file of another format must be rejected");
    assert!(
        error.contains("devices.json")
            && error.contains(
                "format: found computwin.specifications.v2, accepted computwin.specifications.v1"
            ),
        "{error}"
    );
}
