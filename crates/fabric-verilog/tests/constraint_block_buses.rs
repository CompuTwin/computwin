//! A pin, net or port of a block is one inventory object with a width and a range (RT-ARCH-814
//! step 4b.3d); its bits are resolved by name and index and are never listed.
use fabric_verilog::constraints::*;

fn limits() -> ConstraintLimits {
    ConstraintLimits {
        enabled_properties: ConstraintProperty::ALL.into_iter().collect(),
        ..ConstraintLimits::default()
    }
}

fn bus(path: &str, width: u32, offset: i64, upto: bool) -> BlockBus {
    BlockBus {
        path: path.into(),
        width,
        offset,
        upto,
    }
}

/// A top with one cell `u` of a leaf term. The cell's pins are buses: `u/d` descending [7:0], `u/a`
/// ascending [0:7], `u/o` [11:4] (an offset range), `u/neg` [1:-2], `u/one` of width 1, and `u/x`
/// and `u/xy` two buses that share a prefix. The top's net `n` and ports `p`, `q` are buses too.
fn blocks() -> BlockInventory {
    let pins = vec![
        bus("u/a", 8, 0, true),
        bus("u/d", 8, 0, false),
        bus("u/neg", 4, -2, false),
        bus("u/o", 8, 4, false),
        bus("u/one", 1, 0, false),
        bus("u/x", 3, 0, false),
        bus("u/xy", 3, 10, true),
    ];
    BlockInventory {
        top: 0,
        declared: vec!["top".into(), "leaf".into()],
        terms: vec![
            BlockTermObjects {
                label: "top".into(),
                module: "top".into(),
                cells: vec![("u".into(), Some(1))],
                pins,
                nets: vec![bus("n", 4, 0, false)],
                ports: vec![bus("p", 2, 0, false), bus("q", 1, 0, false)],
            },
            BlockTermObjects {
                label: "leaf".into(),
                module: "leaf".into(),
                cells: vec![],
                pins: vec![],
                nets: vec![],
                ports: vec![],
            },
        ],
    }
}

fn run_with(source: &str, limits: &ConstraintLimits) -> anyhow::Result<Evaluated> {
    evaluate_blocks_only(
        &blocks(),
        &[ConstraintScript {
            path: "constraints.tcl".into(),
            source: source.into(),
        }],
        limits,
    )
}

fn run(source: &str) -> anyhow::Result<Evaluated> {
    run_with(source, &limits())
}

/// A Tcl line that fails unless the exact selector returns `expected` objects.
fn count_is(kind: &str, selector: &str, expected: usize) -> String {
    format!(
        "if {{[llength [get_{kind} {{{selector}}}]] != {expected}}} {{ error \"{selector}: expected {expected}\" }}\n"
    )
}

#[test]
fn a_bit_inside_the_range_is_an_object_and_outside_it_is_empty() {
    let mut body = String::new();
    // Descending [7:0], ascending [0:7], offset [11:4] and a negative range: indices low..=high.
    for (bus, low, high) in [
        ("u/d", 0, 7),
        ("u/a", 0, 7),
        ("u/o", 4, 11),
        ("u/neg", -2, 1),
    ] {
        for index in low..=high {
            body.push_str(&count_is("pins", &format!("{bus}[{index}]"), 1));
        }
        body.push_str(&count_is("pins", &format!("{bus}[{}]", low - 1), 0));
        body.push_str(&count_is("pins", &format!("{bus}[{}]", high + 1), 0));
        body.push_str(&count_is("pins", bus, 1));
    }
    // An index not written the way the inventory writes it, or no such bus.
    for selector in [
        "u/d[07]",
        "u/d[+1]",
        "u/d[-0]",
        "u/d[]",
        "u/d[1x]",
        "u/d[1",
        "u/nope[0]",
        "u/d[1][1]",
        "[1]",
    ] {
        body.push_str(&count_is("pins", selector, 0));
    }
    // Kinds do not mix.
    body.push_str(&count_is("nets", "u/d[1]", 0));
    body.push_str(&count_is("nets", "n[3]", 1));
    body.push_str(&count_is("nets", "n[4]", 0));
    body.push_str(&count_is("ports", "p[1]", 1));
    body.push_str(&count_is("ports", "p[2]", 0));
    run(&format!("current_block top {{\n{body}}}")).unwrap();
}

#[test]
fn a_width_one_port_is_selected_by_name_and_by_index_zero() {
    run(r#"current_block top {
    set by_name [get_pins {u/one}]
    set by_index [get_pins {u/one[0]}]
    if {[llength $by_name] != 1 || [llength $by_index] != 1} { error missing }
    if {$by_name eq $by_index} { error name_and_bit_are_two_objects }
    if {[get_pins {u/one[1]}] ne {}} { error beyond_width_one }
    if {[get_ports {q}] eq {} || [get_ports {q[0]}] eq {}} { error port_q }
}"#)
    .unwrap();
}

#[test]
fn a_bit_handle_is_the_same_object_each_time() {
    run(r#"current_block top {
    set first [get_pins {u/d[3]}]
    if {$first ne [get_pins {u/d[3]}]} { error bit_not_interned }
    if {[get_pins {u/d[4]}] eq $first} { error two_bits_one_handle }
}"#)
    .unwrap();
}

#[test]
fn a_deep_exact_path_ending_in_a_bit_resolves_through_the_cells() {
    // `u` is a cell of the top; its child is the leaf term, which has no pins of its own, so the
    // pins of `u` are the top's: a path that continues below `u` finds nothing.
    run(r#"current_block top {
    if {[llength [get_pins {u/d[7]}]] != 1} { error own_bit }
    if {[get_pins {u/u/d[7]}] ne {}} { error nothing_below }
}"#)
    .unwrap();
}

#[test]
fn patterns_match_bus_names_and_the_bits_of_the_buses_they_can_match() {
    run(r#"current_block top {
    # one bus: the glob `u/o\[1*` is the bits 10 and 11 of u/o and no other object
    if {[llength [get_pins -glob {u/o\[1*}]] != 2} { error glob_one_bus_bits }
    # a regexp that matches bits of one bus
    if {[llength [get_pins -regexp {^u/d\[[0-3]\]$}]] != 4} { error regexp_one_bus }
    # two buses: the names u/x and u/xy and their 3 + 3 bits
    if {[llength [get_pins -glob {u/x*}]] != 2 + 3 + 3} { error glob_two_buses }
    # bits of two buses, no names
    if {[llength [get_pins -regexp {^u/xy?\[[0-9]+\]$}]] != 3 + 3} { error regexp_two_buses }
    if {[llength [get_pins -glob {u/dx}]] != 0} { error no_such_bus }
    if {[llength [get_pins -glob {u/one}]] != 1} { error bus_name }
    if {[llength [get_nets -glob {n\[*}]] != 4} { error net_bits }
    if {[llength [get_nets -glob {*}]] != 1 + 4} { error net_everything }
    if {[llength [get_ports -glob {*}]] != 2 + 2 + 1} { error ports }
    # an unanchored regexp sees the bits of every bus
    if {[llength [get_pins -regexp {neg\[-1\]}]] != 1} { error unanchored }
}"#)
    .unwrap();
}

#[test]
fn pattern_results_come_in_sorted_order() {
    let evaluated = run(r#"current_block top {
    set_property RT_BANDWIDTH_DOWNLINKS [get_pins -glob {u/x*}] [get_cells u]
}"#)
    .unwrap();
    match &evaluated.scoped[0].obligation.value {
        ConstraintValue::PinReferences { pins } => assert_eq!(
            pins,
            &["u/x", "u/x[0]", "u/x[1]", "u/x[2]", "u/xy", "u/xy[10]", "u/xy[11]", "u/xy[12]"]
        ),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_pattern_over_the_budget_names_the_bus_and_the_way_out() {
    let tight = ConstraintLimits {
        pattern_bits: 7,
        ..limits()
    };
    // The 8 bits of u/d against a budget of 7.
    let text = format!(
        "{:#}",
        run_with("current_block top { get_pins -glob {u/d*} }", &tight)
            .expect_err("over the pattern budget")
    );
    assert!(
        text.contains("the pattern u/d* would enumerate the 8 bits of u/d, over the budget of 7 bits for one query (resource budget constraint_pattern_bits); select by exact name and index, for example u/d[0]"),
        "{text}"
    );
    // Within a larger budget the same pattern is fine, and a pattern no bus can match is cheap.
    run_with("current_block top { get_pins -glob {u/d*} }", &limits()).unwrap();
    run_with("current_block top { get_pins -glob {u/one*} }", &tight).unwrap();
    // The budget is per query: a second query starts again.
    let eight = ConstraintLimits {
        pattern_bits: 8,
        ..limits()
    };
    run_with(
        "current_block top { get_pins -glob {u/a*}; get_pins -glob {u/a*} }",
        &eight,
    )
    .unwrap();
    // Exact selectors never enumerate.
    run_with("current_block top { get_pins {u/d[7]} }", &tight).unwrap();
}

#[test]
fn the_budget_comes_from_the_manifest_field() {
    let budgets: fabric_design::project::ResourceBudgets =
        serde_json::from_str(r#"{"constraint_pattern_bits": 12}"#).unwrap();
    assert_eq!(
        ConstraintLimits::default()
            .with_budgets(&budgets)
            .pattern_bits,
        12
    );
    assert_eq!(ConstraintLimits::default().pattern_bits, 1_000_000);
    assert!(
        serde_json::from_str::<fabric_design::project::ResourceBudgets>(
            r#"{"constraint_pattern_bits": 0}"#
        )
        .unwrap()
        .validate()
        .is_err()
    );
}
