#![cfg(feature = "verilog")]
//! RT-ARCH-387 / RT-ARCH-799: the load downstream of a power terminal or conductor fits its limit.
//!
//! One rule at every scale: a terminal's `current_limit_ma` and a conductor's `current_rating`
//! bound the current the load behind them draws, the power of what lies downstream over the
//! low bound of the mode's voltage range (where a constant-power load draws most), rounded up. A board is used here; the reference design applies
//! the same rule to a PDU and a regulator (`verilog_site_to_die`). The fixtures are illustrative
//! parts, not vendor facts.
#[path = "support/term_track.rs"]
mod term_track;

use serde_json::{json, Value};
use std::fs;

/// The chain `source -> bus -> regulator -> rail -> die` on a board.
#[derive(Clone)]
struct Chain {
    source_out: u64,
    bus_rating: u64,
    regulator_in: u64,
    regulator_out: u64,
    rail_rating: u64,
    die_in: u64,
    /// The die's `power` fact in milliwatts, or none.
    die_power: Option<u64>,
    /// A `power` fact on the regulator, which makes it a load that stops the descent.
    regulator_power: Option<u64>,
}

impl Default for Chain {
    fn default() -> Self {
        Self {
            source_out: 10_000,
            bus_rating: 20_000,
            regulator_in: 2_000,
            regulator_out: 20_000,
            rail_rating: 20_000,
            // 13.5 W at the 0.9 V low bound is exactly 15 A.
            die_in: 15_000,
            die_power: Some(13_500),
            regulator_power: None,
        }
    }
}

fn source() -> Value {
    json!({"title": "Illustrative power fixture", "reference": "fixture", "revision": "1"})
}

fn interface(direction: &str, terminal: &str) -> Value {
    json!({"direction": direction, "granularity": "link",
           "binding": {"kind": "fixed", "terminals": [terminal]}, "required": true})
}

fn mode(id: &str, min: u64, max: u64, limit: Option<u64>) -> Value {
    let mut mode = json!({"id": id, "protocol": "power", "voltage_min_mv": min,
                          "voltage_max_mv": max});
    if let Some(limit) = limit {
        mode["current_limit_ma"] = json!(limit);
    }
    mode
}

/// A part whose terminals are `(id, direction, (min, max), limit)`, one mode each.
fn part(
    id: &str,
    terminals: &[(&str, &str, (u64, u64), Option<u64>)],
    power: Option<u64>,
) -> Value {
    let mut facts = json!({});
    if let Some(power) = power {
        facts = json!({"power": {"value": {"literal": power}, "unit": "milliwatts"},
                       "power_basis": "configured"});
    }
    json!({"id": id, "revision": "1", "kind": "component", "source": source(),
           "interfaces": terminals.iter().map(|t| (t.0.to_string(), interface(t.1, t.0))).collect::<serde_json::Map<_, _>>(),
           "terminals": terminals.iter().map(|t| json!({"id": t.0, "modes": [format!("m_{}", t.0)]})).collect::<Vec<_>>(),
           "modes": terminals.iter().map(|t| mode(&format!("m_{}", t.0), (t.2).0, (t.2).1, t.3)).collect::<Vec<_>>(),
           "facts": facts})
}

fn link(id: &str, (min, max): (u64, u64), rating: Option<u64>) -> Value {
    let mut facts = json!({});
    if let Some(rating) = rating {
        facts = json!({"current_rating": {"value": {"literal": rating}, "unit": "milliamps"}});
    }
    json!({"id": id, "revision": "1", "kind": "internal_link", "source": source(),
           "interfaces": {"a": interface("inout", "a"), "b": interface("inout", "b")},
           "terminals": [{"id": "a", "modes": ["v"]}, {"id": "b", "modes": ["v"]}],
           "modes": [mode("v", min, max, None)], "facts": facts,
           "internal_link": {"protocol": "power", "mode": "v", "topology": "point_to_point",
                             "bidirectional": false}})
}

fn board() -> Value {
    json!({"id": "fx.board.v1", "revision": "1", "kind": "board", "source": source(),
           "interfaces": {}, "terminals": [], "modes": [], "facts": {}})
}

const V12: (u64, u64) = (11_400, 12_600);
const V09: (u64, u64) = (900, 945);

fn specifications(chain: &Chain) -> Vec<Value> {
    vec![
        board(),
        part(
            "fx.src.v1",
            &[("p", "output", V12, Some(chain.source_out))],
            None,
        ),
        part(
            "fx.regulator.v1",
            &[
                ("vin", "input", V12, Some(chain.regulator_in)),
                ("vout", "output", V09, Some(chain.regulator_out)),
            ],
            chain.regulator_power,
        ),
        part(
            "fx.die.v1",
            &[("vdd", "input", V09, Some(chain.die_in))],
            chain.die_power,
        ),
        link("fx.bus.v1", V12, Some(chain.bus_rating)),
        link("fx.rail.v1", V09, Some(chain.rail_rating)),
    ]
}

const CHAIN_HDL: &str = r#"
(* blackbox, rt_spec = "fx.src.v1" *) module src(output wire p); endmodule
(* blackbox, rt_spec = "fx.regulator.v1" *) module regulator(input wire vin, output wire vout); endmodule
(* blackbox, rt_spec = "fx.die.v1" *) module die(input wire vdd); endmodule
(* blackbox, rt_spec = "fx.bus.v1" *) module bus(inout wire a, b); endmodule
(* blackbox, rt_spec = "fx.rail.v1" *) module rail(inout wire a, b); endmodule
(* rt_spec = "fx.board.v1" *)
module board;
    wire w1, w2, w3, w4;
    src s(.p(w1));
    bus b1(.a(w1), .b(w2));
    regulator r(.vin(w2), .vout(w3));
    rail r2(.a(w3), .b(w4));
    die d(.vdd(w4));
endmodule
module design;
    board b();
endmodule
"#;

/// The project of `components` and `hdl` in a fresh directory.
fn project(components: Vec<Value>, hdl: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let specs = json!({"format": "computwin.specifications.v1", "components": components});
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    fs::write(dir.path().join("design.v"), hdl).unwrap();
    fs::write(
        dir.path().join("design.json"),
        json!({"format": "computwin.design.v1", "top": "design", "sources": ["design.v"],
               "include_dirs": [], "library_dirs": [], "defines": {},
               "specifications": ["devices.json"], "constraints": [],
               "parameters": {}, "parameter_domains": {}, "objectives": []})
        .to_string(),
    )
    .unwrap();
    dir
}

fn build_power_fabric(entry: &std::path::Path) -> anyhow::Result<fabric_model::FabricDef> {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;

    let archive = tempfile::tempdir()?;
    match physical::build_archive(entry, archive.path(), ConstraintMode::Strict, false) {
        Ok(_) => {
            let (_, db) = physical::open_archive(archive.path())?;
            let stored = physical::load_primary(&db)?;
            stored.fabric()
        }
        Err(err) => {
            if let Some(failed) = err.downcast_ref::<physical::FailedChecks>() {
                let only_downstream_power = failed
                    .checks
                    .report
                    .checks()
                    .iter()
                    .filter(|r| !r.passed && r.severity == fabric_validate::CheckSeverity::Error)
                    .all(|r| r.check_name() == "P1:DownstreamPowerBudget");
                if only_downstream_power {
                    if let Some(stored) = &failed.component_disclosures {
                        return stored.fabric();
                    }
                    return term_track::with_cx(entry, |cx| {
                        let model =
                            fabric_engine::build::term_lower(cx).map_err(|e| format!("{e:#}"))?;
                        fabric_engine::build::expand::expand_derived(&model, cx)
                            .map_err(|e| format!("{e:#}"))
                    })
                    .map_err(|e| anyhow::anyhow!(e));
                }
            }
            Err(err)
        }
    }
}

fn compile(components: Vec<Value>, hdl: &str) -> anyhow::Result<()> {
    let dir = project(components, hdl);
    let fabric = build_power_fabric(&dir.path().join("design.v"))?;
    // Both tracks (RT-ARCH-814 step 4b.5d): the power network the term track derives from its
    // power parts and the wiring equals the flat one, from the facts and from the rows.
    term_track::oracles(&dir.path().join("design.v"), &fabric)
        .unwrap_or_else(|error| panic!("term track: {error}"));
    // The rules over the built model are rows of `validate`: the first failed row is the
    // rejection, and the budget rule is the one that names its subject and the load behind it.
    let failed: Vec<_> = fabric_verify::conductor_checks::conductor_checks(&fabric)
        .into_iter()
        .filter(|row| !row.passed)
        .collect();
    match failed.first() {
        Some(row) => {
            assert_eq!(
                row.check_name(),
                "P1:DownstreamPowerBudget",
                "{}",
                row.message
            );
            Err(anyhow::anyhow!(row.message.clone()))
        }
        None => Ok(()),
    }
}

fn rejection(chain: &Chain) -> Option<String> {
    compile(specifications(chain), CHAIN_HDL)
        .err()
        .map(|error| format!("{error:#}"))
}

/// The message with its names and numbers taken out: what two scales must share.
fn template(message: &str) -> String {
    message
        .split_whitespace()
        .map(|word| {
            let word = word.trim_end_matches([':', ',']);
            if word.contains('/') {
                "<path>"
            } else if word.starts_with(|c: char| c.is_ascii_digit()) {
                "<number>"
            } else {
                word
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn a_chain_that_fits_every_limit_passes_including_a_load_exactly_at_its_limit() {
    // 13.5 W at the die's 900 mV low bound is exactly 15000 mA, its limit. 13.5 W at the
    // regulator's 11.4 V low bound is 1185 mA, under its 2000 mA.
    assert_eq!(rejection(&Chain::default()), None);
}

/// The current is taken at the low bound of the range, not the middle: 13.5 W over a rail of
/// 855-945 mV is 15790 mA at 855 mV but 15000 mA at the 900 mV middle, so a 15500 mA limit that
/// the middle would accept is exceeded (RT-ARCH-799 skeptic finding 6).
#[test]
fn the_current_is_taken_at_the_low_bound_of_the_range_not_its_middle() {
    let wide = |chain: &Chain| {
        let mut specs = specifications(chain);
        for spec in &mut specs {
            if spec["id"] == "fx.die.v1" {
                spec["modes"][0]["voltage_min_mv"] = json!(855);
            }
            if spec["id"] == "fx.regulator.v1" {
                spec["modes"][1]["voltage_min_mv"] = json!(855);
            }
            if spec["id"] == "fx.rail.v1" {
                spec["modes"][0]["voltage_min_mv"] = json!(855);
            }
        }
        compile(specs, CHAIN_HDL)
            .err()
            .map(|error| format!("{error:#}"))
    };
    let error = wide(&Chain {
        die_in: 15_500,
        ..Chain::default()
    })
    .expect("rejected");
    assert_eq!(
        error,
        "downstream power budget at b/d/vdd: the load behind it, 13500 mW, draws 15790 mA at \
         855 mV, over its 15500 mA limit"
    );
    assert_eq!(
        wide(&Chain {
            die_in: 15_790,
            ..Chain::default()
        }),
        None
    );
}

/// A `power` fact of 0 on a load would pass every budget in silence, so it is refused: a part
/// that draws power states a positive figure, or no fact when it passes on what its outputs
/// supply (RT-ARCH-799). The message names the part and says what the rule is.
#[test]
fn a_power_fact_of_zero_on_a_load_is_refused() {
    let error = rejection(&Chain {
        die_power: Some(0),
        ..Chain::default()
    })
    .expect("rejected");
    assert_eq!(
        error,
        "power fact at b/d is 0 mW, but the part is a load (it has a power input): state what \
         it draws, or state no power fact when it passes on what its outputs supply"
    );
    // The term track refuses it with the same words (RT-ARCH-814 step 4b.5d, mutation 7).
    let dir = project(
        specifications(&Chain {
            die_power: Some(0),
            ..Chain::default()
        }),
        CHAIN_HDL,
    );
    let term =
        term_track::term_error(&dir.path().join("design.v")).expect("the term track refuses");
    assert!(term.contains(&error), "{term}");
    // A regulator that states 0 is a load that stops the descent at nothing: refused the same way.
    let error = rejection(&Chain {
        regulator_power: Some(0),
        ..Chain::default()
    })
    .expect("rejected");
    assert!(error.starts_with("power fact at b/r is 0 mW"), "{error}");
    // No fact at all passes on what the outputs supply, as before.
    assert_eq!(
        rejection(&Chain {
            regulator_power: None,
            ..Chain::default()
        }),
        None
    );
}

/// A package that nothing encloses faces the edge of the design: its power terminal, and the
/// terminal of the die it exports, are boundary terminals, in the flat network and in the term
/// track's expansion alike; the same package on a board is not (RT-ARCH-814 step 4b.5d).
#[test]
fn a_package_that_no_part_encloses_is_on_the_boundary_in_both_tracks() {
    let hdl = |top: &str| {
        format!(
            r#"
(* blackbox, rt_spec = "fx.die.v1" *) module die(input wire vdd); endmodule
(* rt_spec = "fx.package.v1" *)
module package(input wire vdd);
    die k(.vdd(vdd));
endmodule
(* rt_spec = "fx.board.v1" *) module board(input wire vdd); package pkg(.vdd(vdd)); endmodule
{top}
"#
        )
    };
    let specs = || {
        let mut package = part("fx.package.v1", &[("vdd", "input", V09, Some(1_000))], None);
        package["kind"] = json!("cpu_package");
        package["terminals"][0]["export"] =
            json!({"instance": ["k"], "interface": "vdd", "bit": 0});
        let mut board = board();
        board["interfaces"] = json!({"vdd": interface("input", "vdd")});
        board["terminals"] = json!([{"id": "vdd", "modes": ["m_vdd"]}]);
        board["modes"] = json!([mode("m_vdd", V09.0, V09.1, Some(1_000))]);
        board["terminals"][0]["export"] =
            json!({"instance": ["pkg"], "interface": "vdd", "bit": 0});
        vec![
            board,
            package,
            part(
                "fx.die.v1",
                &[("vdd", "input", V09, Some(20_000))],
                Some(500),
            ),
        ]
    };
    // The package at the root of the design.
    let bare = project(
        specs(),
        &hdl("module design; wire w; package pkg(.vdd(w)); endmodule"),
    );
    let design = bare.path().join("design.v");
    let flat_fabric = build_power_fabric(&design).unwrap();
    let counts = term_track::oracles(&design, &flat_fabric).unwrap();
    assert_eq!((counts.terminals, counts.boundary), (2, 2));
    // The same package inside a board: a board is itself uncontained, and its terminal exports the
    // package's, which exports the die's: all three are the one leaf, a boundary terminal.
    let held = project(
        specs(),
        &hdl("module design; wire w; board b(.vdd(w)); endmodule"),
    );
    let design = held.path().join("design.v");
    let flat_fabric = build_power_fabric(&design).unwrap();
    let counts = term_track::oracles(&design, &flat_fabric).unwrap();
    assert_eq!((counts.terminals, counts.boundary), (3, 3));
}

#[test]
fn a_chain_that_states_no_power_fact_has_nothing_to_budget() {
    let chain = Chain {
        die_power: None,
        die_in: 1,
        source_out: 1,
        ..Chain::default()
    };
    assert_eq!(rejection(&chain), None);
}

/// A limit one milliamp under the load is over. The current is rounded up, so 13.5 W at 900 mV
/// is 15000 mA and a limit of 14999 mA is exceeded.
#[test]
fn a_limit_one_milliamp_short_is_over_and_the_message_names_what_it_measured() {
    let error = rejection(&Chain {
        die_in: 14_999,
        ..Chain::default()
    })
    .expect("rejected");
    assert_eq!(
        error,
        "downstream power budget at b/d/vdd: the load behind it, 13500 mW, draws 15000 mA at \
         900 mV, over its 14999 mA limit"
    );
}

/// The current rounds up: 1 mW at 900 mV is 2 mA, not 1.
#[test]
fn the_current_is_rounded_up() {
    let error = rejection(&Chain {
        die_power: Some(1),
        die_in: 1,
        ..Chain::default()
    })
    .expect("rejected");
    assert!(
        error.contains("draws 2 mA at 900 mV, over its 1 mA limit"),
        "{error}"
    );
}

/// Every place a current can be limited is one rule with one template: a source's output, a
/// conductor's rating, a regulator's input and output, a load's input, at two voltages and for
/// terminals and conductors alike.
#[test]
fn every_limit_in_the_chain_is_one_rule_with_one_message() {
    let cases: Vec<(&str, Chain)> = vec![
        (
            "b/s/p",
            Chain {
                source_out: 100,
                ..Chain::default()
            },
        ),
        (
            "b/b1",
            Chain {
                bus_rating: 100,
                ..Chain::default()
            },
        ),
        (
            "b/r/vin",
            Chain {
                regulator_in: 100,
                ..Chain::default()
            },
        ),
        (
            "b/r/vout",
            Chain {
                regulator_out: 100,
                ..Chain::default()
            },
        ),
        (
            "b/r2",
            Chain {
                rail_rating: 100,
                ..Chain::default()
            },
        ),
        (
            "b/d/vdd",
            Chain {
                die_in: 100,
                ..Chain::default()
            },
        ),
    ];
    let mut templates = std::collections::BTreeSet::new();
    for (subject, chain) in cases {
        let error = rejection(&chain).unwrap_or_else(|| panic!("{subject} must be rejected"));
        assert!(
            error.starts_with(&format!("downstream power budget at {subject}:")),
            "{subject}: {error}"
        );
        templates.insert(template(&error));
    }
    assert_eq!(templates.len(), 1, "{templates:?}");
}

/// A part that states a `power` fact is a load at its own figure: what is behind it is not added
/// again. The regulator's 1 W is what the bus and the source carry, so a source limit between 1 W
/// and 13.5 W at 11.4 V (88 mA to 1185 mA) fits the chain.
#[test]
fn a_part_that_states_its_power_stops_the_descent() {
    let chain = Chain {
        regulator_power: Some(1_000),
        source_out: 100,
        bus_rating: 100,
        ..Chain::default()
    };
    // 1000 mW at the 11400 mV low bound is 88 mA (rounded up), under 100 mA.
    assert_eq!(rejection(&chain), None);
    let over = Chain {
        regulator_power: Some(1_300),
        ..chain
    };
    let error = rejection(&over).expect("rejected");
    assert!(error.contains("the load behind it, 1300 mW"), "{error}");
}

/// A part that states no power fact passes on what its outputs supply, so a source behind a
/// splitter carries the sum of the loads behind the splitter's outputs.
#[test]
fn a_source_carries_the_sum_of_the_loads_behind_it() {
    let hdl = r#"
(* blackbox, rt_spec = "fx.src.v1" *) module src(output wire p); endmodule
(* blackbox, rt_spec = "fx.splitter.v1" *) module splitter(input wire i, output wire o0, o1); endmodule
(* blackbox, rt_spec = "fx.die.v1" *) module die(input wire vdd); endmodule
(* blackbox, rt_spec = "fx.rail.v1" *) module rail(inout wire a, b); endmodule
(* rt_spec = "fx.board.v1" *)
module board;
    wire w, i, o0, o1, x, y;
    src s(.p(w));
    rail r(.a(w), .b(i));
    splitter sp(.i(i), .o0(o0), .o1(o1));
    rail r0(.a(o0), .b(x));
    rail r1(.a(o1), .b(y));
    die d0(.vdd(x));
    die d1(.vdd(y));
endmodule
module design;
    board b();
endmodule
"#;
    let specs = |limit: u64| {
        vec![
            board(),
            part("fx.src.v1", &[("p", "output", V09, Some(limit))], None),
            part(
                "fx.splitter.v1",
                &[
                    ("i", "input", V09, Some(60_000)),
                    ("o0", "output", V09, Some(15_000)),
                    ("o1", "output", V09, Some(15_000)),
                ],
                None,
            ),
            part(
                "fx.die.v1",
                &[("vdd", "input", V09, Some(15_000))],
                Some(13_500),
            ),
            link("fx.rail.v1", V09, Some(60_000)),
        ]
    };
    // Each die draws 15000 mA at 900 mV; the source carries both: 30000 mA.
    compile(specs(30_000), hdl).expect("30000 mA carries both");
    let error = compile(specs(29_999), hdl).expect_err("29999 mA does not");
    assert!(
        format!("{error:#}").starts_with(
            "downstream power budget at b/s/p: the load behind it, 27000 mW, draws 30000 mA"
        ),
        "{error:#}"
    );
}

/// Loads on one shared bus add up: a source on a three-ended bus with two dies carries both.
#[test]
fn loads_on_one_bus_add_up() {
    let hdl = r#"
(* blackbox, rt_spec = "fx.src.v1" *) module src(output wire p); endmodule
(* blackbox, rt_spec = "fx.die.v1" *) module die(input wire vdd); endmodule
(* blackbox, rt_spec = "fx.bus3.v1" *) module bus3(inout wire a, b, c); endmodule
(* rt_spec = "fx.board.v1" *)
module board;
    wire w, x, y;
    src s(.p(w));
    die d0(.vdd(x));
    die d1(.vdd(y));
    bus3 bus(.a(w), .b(x), .c(y));
endmodule
module design;
    board b();
endmodule
"#;
    let mut bus = link("fx.bus3.v1", V09, Some(60_000));
    bus["interfaces"]["c"] = interface("inout", "c");
    bus["terminals"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "c", "modes": ["v"]}));
    bus["internal_link"]["topology"] = json!("shared_bus");
    let specs = |limit: u64| {
        vec![
            board(),
            part("fx.src.v1", &[("p", "output", V09, Some(limit))], None),
            part(
                "fx.die.v1",
                &[("vdd", "input", V09, Some(15_000))],
                Some(13_500),
            ),
            bus.clone(),
        ]
    };
    compile(specs(30_000), hdl).expect("30000 mA carries both");
    let error = compile(specs(29_999), hdl).expect_err("29999 mA does not");
    assert!(
        format!("{error:#}").contains("the load behind it, 27000 mW, draws 30000 mA"),
        "{error:#}"
    );
}

/// A wrapper that exports a terminal states a limit of its own, checked the same way and named by
/// the wrapper terminal.
#[test]
fn a_wrapper_terminal_is_checked_like_the_terminal_it_exports() {
    let hdl = r#"
(* blackbox, rt_spec = "fx.src.v1" *) module src(output wire p); endmodule
(* blackbox, rt_spec = "fx.die.v1" *) module die(input wire vdd); endmodule
(* blackbox, rt_spec = "fx.rail.v1" *) module rail(inout wire a, b); endmodule
(* rt_spec = "fx.package.v1" *)
module package(input wire vdd);
    die k(.vdd(vdd));
endmodule
(* rt_spec = "fx.board.v1" *)
module board;
    wire w, x;
    src s(.p(w));
    rail r(.a(w), .b(x));
    package pkg(.vdd(x));
endmodule
module design;
    board b();
endmodule
"#;
    let mut package = part("fx.package.v1", &[("vdd", "input", V09, Some(1_000))], None);
    package["kind"] = json!("cpu_package");
    package["terminals"][0]["export"] = json!({"instance": ["k"], "interface": "vdd", "bit": 0});
    let specs = vec![
        board(),
        part("fx.src.v1", &[("p", "output", V09, Some(20_000))], None),
        package,
        part(
            "fx.die.v1",
            &[("vdd", "input", V09, Some(20_000))],
            Some(13_500),
        ),
        link("fx.rail.v1", V09, Some(20_000)),
    ];
    let error = compile(specs, hdl).expect_err("the wrapper's 1000 mA limit is exceeded");
    let error = format!("{error:#}");
    assert!(
        error.starts_with("downstream power budget at b/pkg/vdd:"),
        "{error}"
    );
}

/// A required terminal that nothing meets: on a board that no part encloses it faces the edge of
/// the design and passes; the same board inside a component is refused with the flat words, by
/// both tracks (RT-ARCH-814 step 4b.5d-2, mutation 9).
#[test]
fn a_required_terminal_on_a_bare_board_passes_as_boundary_and_inside_a_part_is_refused() {
    let specs = || {
        let mut board = board();
        board["interfaces"] = json!({"u": interface("inout", "u")});
        board["terminals"] = json!([{"id": "u", "modes": ["usb"]}]);
        board["modes"] = json!([{"id": "usb", "protocol": "usb",
                                 "rate_bps": {"literal": 480_000_000u64}}]);
        let mut host = board.clone();
        host["id"] = json!("fx.host.v1");
        host["kind"] = json!("component");
        host["interfaces"] = json!({});
        host["terminals"] = json!([]);
        host["modes"] = json!([]);
        vec![board, host]
    };
    let hdl = |top: &str| {
        format!(
            r#"
(* rt_spec = "fx.board.v1" *) module board(inout wire u); endmodule
(* rt_spec = "fx.host.v1" *) module host; wire w; board b(.u(w)); endmodule
{top}
"#
        )
    };
    // A bare board at the root: both tracks build it, and the term track agrees with the flat
    // model on every oracle.
    let bare = project(
        specs(),
        &hdl("module design; wire w; board b(.u(w)); endmodule"),
    );
    let design = bare.path().join("design.v");
    let flat_fabric = build_power_fabric(&design).unwrap();
    term_track::oracles(&design, &flat_fabric).unwrap();
    assert_eq!(term_track::term_error(&design), None);
    // The same board inside a component: nothing is outside it, and the board is enclosed.
    let held = project(specs(), &hdl("module design; host h(); endmodule"));
    let design = held.path().join("design.v");
    let flat = build_power_fabric(&design)
        .err()
        .map(|e| format!("{e:#}"))
        .expect("the build refuses");
    assert!(
        flat.contains("required physical endpoint") && flat.contains("b/u is unconnected"),
        "{flat}"
    );
    let term = term_track::term_error(&design).expect("the term track refuses");
    assert!(
        term.contains("required physical endpoint") && term.contains("b/u is unconnected"),
        "{term}"
    );
}

/// RT-ARCH-1027 law 2: a load fed by two sources (A/B feeds). Each source's budget is taken over
/// the load PARTS behind it, each part once: the die draws 13.5 W whichever feed carries it, so
/// each feed alone is held to the whole draw, and a load reached over two conductors of one source
/// counts once, not twice. The board is placed twice (a minimal copy of a repeated rack): the
/// first failing source is the first placement's, `b0`, and both boards have the same verdict.
#[test]
fn a_load_fed_by_two_sources_counts_once_per_source_and_the_first_failure_is_the_first_placement() {
    let hdl = r#"
(* blackbox, rt_spec = "fx.src.v1" *) module src(output wire p); endmodule
(* blackbox, rt_spec = "fx.die2.v1" *) module die2(input wire va, vb); endmodule
(* blackbox, rt_spec = "fx.rail.v1" *) module rail(inout wire a, b); endmodule
(* rt_spec = "fx.board.v1" *)
module board;
    wire wa, xa, wb, xb;
    src sA(.p(wa));
    src sB(.p(wb));
    rail ra(.a(wa), .b(xa));
    rail rb(.a(wb), .b(xb));
    die2 d(.va(xa), .vb(xb));
endmodule
module design;
    board b0();
    board b1();
endmodule
"#;
    let specs = |limit_a: u64, limit_b: u64| {
        vec![
            board(),
            part("fx.src.v1", &[("p", "output", V09, Some(limit_a))], None),
            part(
                "fx.die2.v1",
                &[
                    ("va", "input", V09, Some(15_000)),
                    ("vb", "input", V09, Some(15_000)),
                ],
                Some(13_500),
            ),
            link("fx.rail.v1", V09, Some(60_000)),
        ]
        .into_iter()
        .map(|mut spec| {
            // The second source differs only by its limit: the same part type cannot, so give
            // both sources the one limit, `limit_b` being the tighter of the two.
            if spec["id"] == "fx.src.v1" {
                spec["modes"][0]["current_limit_ma"] = json!(limit_a.min(limit_b));
            }
            spec
        })
        .collect::<Vec<_>>()
    };
    // 13.5 W at 900 mV is exactly 15000 mA, carried by each feed alone.
    compile(specs(15_000, 15_000), hdl).expect("each feed carries the whole draw");
    let error = compile(specs(14_999, 14_999), hdl).expect_err("14999 mA does not");
    let error = format!("{error:#}");
    // Both feeds of the first board fail; the first in path order is named, once.
    assert!(
        error.starts_with(
            "downstream power budget at b0/sA/p: the load behind it, 13500 mW, draws 15000 mA"
        ),
        "{error}"
    );
}

/// RT-ARCH-1027 law 2: one conductor feeding several exports. A three-ended bus carries one
/// source to the two wrapper terminals of a package that exports a die each: the source carries
/// both dies, each wrapper terminal is checked against its own limit, and the first failing
/// terminal is named. Two boards, a minimal copy of the repeated structure.
#[test]
fn one_conductor_feeding_several_exports_is_checked_per_export_and_carries_the_sum() {
    let hdl = r#"
(* blackbox, rt_spec = "fx.src.v1" *) module src(output wire p); endmodule
(* blackbox, rt_spec = "fx.die.v1" *) module die(input wire vdd); endmodule
(* blackbox, rt_spec = "fx.bus3.v1" *) module bus3(inout wire a, b, c); endmodule
(* rt_spec = "fx.package2.v1" *)
module package2(input wire v0, v1);
    die k0(.vdd(v0));
    die k1(.vdd(v1));
endmodule
(* rt_spec = "fx.board.v1" *)
module board;
    wire w, x, y;
    src s(.p(w));
    bus3 bus(.a(w), .b(x), .c(y));
    package2 pkg(.v0(x), .v1(y));
endmodule
module design;
    board b0();
    board b1();
endmodule
"#;
    let mut bus = link("fx.bus3.v1", V09, Some(60_000));
    bus["interfaces"]["c"] = interface("inout", "c");
    bus["terminals"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "c", "modes": ["v"]}));
    bus["internal_link"]["topology"] = json!("shared_bus");
    let specs = |source: u64, wrapper: u64| {
        let mut package = part(
            "fx.package2.v1",
            &[
                ("v0", "input", V09, Some(wrapper)),
                ("v1", "input", V09, Some(wrapper)),
            ],
            None,
        );
        package["kind"] = json!("cpu_package");
        package["terminals"][0]["export"] =
            json!({"instance": ["k0"], "interface": "vdd", "bit": 0});
        package["terminals"][1]["export"] =
            json!({"instance": ["k1"], "interface": "vdd", "bit": 0});
        vec![
            board(),
            part("fx.src.v1", &[("p", "output", V09, Some(source))], None),
            package,
            part(
                "fx.die.v1",
                &[("vdd", "input", V09, Some(15_000))],
                Some(13_500),
            ),
            bus.clone(),
        ]
    };
    // The source carries both dies (30000 mA); each wrapper terminal carries one (15000 mA).
    compile(specs(30_000, 15_000), hdl).expect("limits at the draw pass");
    let error = format!(
        "{:#}",
        compile(specs(29_999, 15_000), hdl).expect_err("source short")
    );
    assert!(
        error.starts_with(
            "downstream power budget at b0/s/p: the load behind it, 27000 mW, draws 30000 mA"
        ),
        "{error}"
    );
    let error = format!(
        "{:#}",
        compile(specs(30_000, 14_999), hdl).expect_err("wrapper short")
    );
    assert!(
        error.starts_with("downstream power budget at b0/pkg/v0:"),
        "{error}"
    );
}

#[test]
fn power_boundary_skips_repeated_empty_subtrees_and_keeps_each_exposed_terminal() {
    use fabric_engine::build::{
        power::boundary_leaves, routes::ModelSource, wiring::Structure, LocalCell,
    };
    use fabric_model::normalized::{Model, TermKey};
    use std::{
        collections::BTreeSet,
        sync::atomic::{AtomicUsize, Ordering},
    };

    // Count visits at the tree access boundary used by the saved reader.
    struct Visits<'a> {
        model: &'a Model,
        children: AtomicUsize,
        interior: AtomicUsize,
    }
    impl Structure for Visits<'_> {
        fn root(&self) -> TermKey {
            self.model.root
        }
        fn child(&self, term: TermKey, cell: LocalCell) -> TermKey {
            self.children.fetch_add(1, Ordering::Relaxed);
            let row = &self.model.cells_of(term)[cell.index()];
            if matches!(row.original_module.as_str(), "rack" | "carrier") {
                self.interior.fetch_add(1, Ordering::Relaxed);
            }
            row.child
        }
        fn cell_count(&self, term: TermKey) -> usize {
            self.model.cell_count(term)
        }
        fn render_cell(&self, term: TermKey, cell: LocalCell) -> String {
            self.model.render_cell(term, cell)
        }
    }

    let hdl = r#"
(* blackbox, rt_spec = "fx.die.v1" *) module die(input wire vdd); endmodule
(* rt_spec = "fx.board.v1" *) module carrier(); endmodule
module rack;
    genvar k;
    for (k=0; k<8; k=k+1) begin: boards
        carrier unit();
    end
endmodule
module room;
    genvar k;
    for (k=0; k<8; k=k+1) begin: racks
        rack unit();
    end
endmodule
module wing; wire w; die load(.vdd(w)); endmodule
module design;
    wing north(); wing south();
    genvar k;
    for (k=0; k<8; k=k+1) begin: rooms
        room unit();
    end
endmodule"#;
    let dir = project(
        vec![
            board(),
            part(
                "fx.die.v1",
                &[("vdd", "input", V09, Some(20_000))],
                Some(500),
            ),
        ],
        hdl,
    );
    let path = dir.path().join("design.v");
    let saved = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::build_archive(
        &path,
        saved.path(),
        Default::default(),
        false,
    )
    .unwrap();
    dir.close().unwrap();
    let (_, db) = fabric_engine::model_store::physical::open_archive(saved.path()).unwrap();
    let reopened = fabric_engine::model_store::physical::load_primary(&db).unwrap();
    let expected: BTreeSet<_> = [
        ("north/load".to_owned(), "vdd".to_owned()),
        ("south/load".to_owned(), "vdd".to_owned()),
    ]
    .into_iter()
    .collect();
    let actual: BTreeSet<_> = reopened
        .fabric()
        .unwrap()
        .power_network
        .terminals()
        .filter(|(_, terminal)| terminal.boundary)
        .map(|(pin, _)| (pin.part, pin.terminal))
        .collect();
    assert_eq!(actual, expected);
    let model = &reopened.model;
    let visits = Visits {
        model,
        children: AtomicUsize::new(0),
        interior: AtomicUsize::new(0),
    };
    let source = ModelSource::new(model, &visits);
    assert_eq!(boundary_leaves(&source).unwrap(), expected);
    let count = visits.children.load(Ordering::Relaxed);
    let stored_edges: usize = model.terms.keys().map(|&term| model.cell_count(term)).sum();
    eprintln!("boundary: {count} child lookups, {stored_edges} stored child references");
    // The eight child references of each empty room and rack definition are read once.
    assert_eq!(visits.interior.load(Ordering::Relaxed), 8 + 8);
}
