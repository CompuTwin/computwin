//! `current_block` (RT-ARCH-814 step 4b.3a): the body runs once per term of a module, against that
//! term only, and its clauses come back relative to the block. Small hand-written block inventories.
use fabric_verilog::constraints::*;

fn limits() -> ConstraintLimits {
    ConstraintLimits {
        enabled_properties: ConstraintProperty::ALL.into_iter().collect(),
        ..ConstraintLimits::default()
    }
}

/// An object listed by its name alone (a width of 0 has no bits).
fn name_only(path: &str) -> BlockBus {
    BlockBus {
        path: path.to_owned(),
        width: 0,
        offset: 0,
        upto: false,
    }
}

fn term(
    label: &str,
    module: &str,
    cells: &[(&str, u32)],
    pins: &[&str],
    nets: &[&str],
) -> BlockTermObjects {
    BlockTermObjects {
        label: label.into(),
        module: module.into(),
        cells: cells
            .iter()
            .map(|(path, child)| ((*path).to_owned(), Some(*child)))
            .collect(),
        pins: pins.iter().map(|p| name_only(p)).collect(),
        nets: nets.iter().map(|n| name_only(n)).collect(),
        ports: Vec::new(),
    }
}

/// top (t0): two rows of two different row terms, one spare part.
///   t1 `row` with two racks, t4 `row` with three racks (a second term of module `row`).
///   t2 `rack` (placed many times, one term): two trays and a panel; t3 `part`: a leaf.
fn blocks() -> BlockInventory {
    BlockInventory {
        top: 0,
        declared: ["top", "row", "rack", "part", "unplaced"]
            .map(String::from)
            .to_vec(),
        terms: vec![
            term(
                "top",
                "top",
                &[("rows[0]/row", 1), ("rows[1]/row", 4), ("spare", 3)],
                &["spare/p", "rows[0]/row/up", "rows[1]/row/up"],
                &["bus"],
            ),
            term(
                "row_2",
                "row",
                &[("racks[0]/unit", 2), ("racks[1]/unit", 2), ("pad", 3)],
                &["pad/p", "racks[0]/unit/fabric", "racks[1]/unit/fabric"],
                &[],
            ),
            term(
                "rack",
                "rack",
                &[("trays[0]/unit", 3), ("trays[1]/unit", 3), ("panel", 3)],
                &[
                    "trays[0]/unit/p",
                    "trays[0]/unit/p[0]",
                    "trays[1]/unit/p",
                    "panel/p",
                ],
                &["bus"],
            ),
            term("part", "part", &[], &[], &[]),
            term(
                "row_3",
                "row",
                &[
                    ("racks[0]/unit", 2),
                    ("racks[1]/unit", 2),
                    ("racks[2]/unit", 2),
                    ("pad", 3),
                ],
                &["pad/p", "racks[0]/unit/fabric"],
                &[],
            ),
        ],
    }
}

fn run(source: &str) -> anyhow::Result<Evaluated> {
    let mut inventory = ObjectInventory::new();
    inventory.push(ObjectKind::Cell, "top/x");
    evaluate_inventory_with_blocks(
        &inventory,
        Some(&blocks()),
        &[ConstraintScript {
            path: "constraints.tcl".into(),
            source: source.into(),
        }],
        &limits(),
    )
}

fn error(source: &str) -> String {
    format!("{:#}", run(source).expect_err("expected a failure"))
}

#[test]
fn the_body_runs_once_per_term_of_the_module() {
    // Two terms of `row`, one term of `rack`: the number of bodies is the number of terms, never
    // the number of placements (the inventory does not even say how often a term is placed).
    let rows = run("current_block row { set_property RT_RACK_U 3 [get_cells pad] }").unwrap();
    assert_eq!(rows.bodies, 2);
    let racks = run("current_block rack { set_property RT_RACK_U 4 [get_cells panel] }").unwrap();
    assert_eq!(racks.bodies, 1);
    assert_eq!(racks.scoped.len(), 1);
    assert!(racks.root.obligations.is_empty());
    let clause = &racks.scoped[0];
    assert_eq!(clause.term, 2);
    assert_eq!(clause.obligation.target.name(), Some("panel"));
    assert_eq!(clause.obligation.value, ConstraintValue::Unsigned(4));
    // Commands counted are those of the script: a handful, not a function of placements.
    assert!(
        racks.commands > 0 && racks.commands < 100,
        "{}",
        racks.commands
    );
}

#[test]
fn a_deep_exact_path_resolves_and_a_missing_one_is_empty() {
    let result = run(r#"current_block top {
    set deep [get_cells {rows[0]/row/racks[1]/unit/trays[0]/unit}]
    if {[llength $deep] != 1} { error deep_path_not_found }
    set_property RT_RACK_U 7 $deep
    set pin [get_pins {rows[0]/row/racks[1]/unit/trays[0]/unit/p[0]}]
    if {[llength $pin] != 1} { error deep_pin_not_found }
    if {[get_cells {rows[0]/row/racks[1]/unit/trays[0]/missing}] ne {}} { error should_be_empty }
    if {[get_cells {rows[0]/row/racks[2]/unit}] ne {}} { error row_zero_has_two_racks }
    if {[get_cells {rows[1]/row/racks[2]/unit}] eq {}} { error row_one_has_three_racks }
    if {[get_nets {rows[0]/row/racks[0]/unit/bus}] eq {}} { error deep_net_not_found }
    if {[get_pins {rows[0]/row/up}] eq {}} { error own_pin_not_found }
}"#)
    .unwrap();
    assert_eq!(result.scoped.len(), 1);
    assert_eq!(
        result.scoped[0].obligation.target.name(),
        Some("rows[0]/row/racks[1]/unit/trays[0]/unit")
    );
}

#[test]
fn patterns_match_the_block_own_level_only() {
    run(r#"current_block top {
    set own [get_cells -glob *]
    if {[llength $own] != 3} { error "own level has [llength $own] cells" }
    if {[get_cells -glob {*racks*}] ne {}} { error grandchild_seen_by_glob }
    if {[get_cells -regexp {unit$}] ne {}} { error grandchild_seen_by_regexp }
    if {[llength [get_cells -regexp {^rows\[[0-9]\]/row$}]] != 2} { error generate_scope_path_not_matched }
    if {[llength [get_pins -glob *]] != 3} { error own_pins }
    if {[llength [get_nets -glob *]] != 1} { error own_nets }
}
current_block rack {
    if {[llength [get_pins -glob {trays*}]] != 3} { error rack_pins_with_bits }
    if {[llength [get_cells -glob {trays*}]] != 2} { error rack_cells }
}"#)
    .unwrap();
}

#[test]
fn the_block_itself_is_a_value_and_never_a_target() {
    let result = run(r#"current_block row {
    set_property RT_ROW [current_block] [get_cells {racks[0]/unit}]
}"#)
    .unwrap();
    assert_eq!(result.scoped.len(), 2);
    for clause in &result.scoped {
        assert_eq!(clause.obligation.property, ConstraintProperty::Row);
        assert_eq!(
            clause.obligation.value,
            ConstraintValue::CellReferences {
                cells: vec![String::new()]
            }
        );
    }
    let text = error("current_block row { set_property RT_RACK_U 1 [current_block] }");
    assert!(text.contains("the block itself"), "{text}");
    assert!(text.contains("constraints.tcl:1"), "{text}");
    let text = error("set x [current_block]");
    assert!(
        text.contains("valid only inside a current_block body"),
        "{text}"
    );
}

#[test]
fn structural_errors_report_the_author_line() {
    let text = error("\n\ncurrent_block nosuch {\n}");
    assert!(text.contains("constraints.tcl:3"), "{text}");
    assert!(text.contains("unknown module nosuch"), "{text}");
    let text = error("current_block part {\n}");
    assert!(text.contains("leaf part with no cells"), "{text}");
    let text = error("current_block top {\n current_block row {\n }\n}");
    assert!(text.contains("cannot be nested"), "{text}");
    assert!(text.contains("constraints.tcl:2"), "{text}");
    let text = error("current_block top {\n create_plane p\n}");
    assert!(
        text.contains("not supported inside current_block yet (isolation is step 7)"),
        "{text}"
    );
    for command in ["create_contract c", "create_wiring_rule w"] {
        let text = error(&format!("current_block top {{\n {command}\n}}"));
        assert!(text.contains("isolation is step 7"), "{command}: {text}");
    }
    // No block structure supplied: the replay and object-list entry points.
    let text = format!(
        "{:#}",
        evaluate_inventory_with_blocks(
            &ObjectInventory::new(),
            None,
            &[ConstraintScript {
                path: "constraints.tcl".into(),
                source: "current_block top {\n}".into()
            }],
            &limits()
        )
        .expect_err("no block structure")
    );
    assert!(text.contains("did not supply"), "{text}");
}

#[test]
fn an_obligation_inside_a_body_reports_the_line_of_its_command() {
    // The body starts on line 3; the failing command is on line 6, inside a foreach.
    let text = error(
        "# comment\n\ncurrent_block rack {\n    set ok 1\n    foreach t {0 1} {\n        set_property RT_RACK_U 0 [get_cells {trays[0]/unit}]\n    }\n}",
    );
    assert!(text.contains("constraints.tcl:6"), "{text}");
    // A clause that succeeds keeps the same line as its origin.
    let result =
        run("\n\ncurrent_block rack {\n    set_property RT_RACK_U 5 [get_cells panel]\n}").unwrap();
    assert_eq!(
        result.scoped[0].obligation.origins,
        vec![ConstraintOrigin {
            file: "constraints.tcl".into(),
            line: Some(4)
        }]
    );
    // A plain Tcl error in the body is reported at the failing command, not at current_block.
    let text = error("current_block rack {\n    set a 1\n    error boom\n}");
    assert!(text.contains("constraints.tcl:3"), "{text}");
    assert!(text.contains("boom"), "{text}");
}

#[test]
fn a_body_cannot_see_the_locals_of_the_previous_term_run() {
    // `row` has two terms. A global survives between runs; a local does not (`info` is not an
    // author command, so the probe is a variable read).
    let result = run(r#"set runs 0
current_block row {
    global runs
    if {[catch {set seen $leaked}] == 0} { error local_survived_between_runs }
    set leaked 1
    incr runs
    set_property RT_SIBLING_ORDER $runs [get_cells pad]
}"#)
    .unwrap();
    let orders: Vec<_> = result
        .scoped
        .iter()
        .map(|c| (c.term, c.obligation.value.clone()))
        .collect();
    assert_eq!(
        orders,
        vec![
            (1, ConstraintValue::Unsigned(1)),
            (4, ConstraintValue::Unsigned(2))
        ]
    );
}

#[test]
fn a_block_domain_is_invisible_at_root_and_in_another_block() {
    let result = run(r#"current_block rack {
    set d [create_network_domain plane0]
    set_property RT_REACHABILITY_TERMINALS [get_pins {trays[0]/unit/p}] $d
    if {[get_domains plane0] eq {}} { error own_domain_not_visible }
}
current_block row {
    if {[get_domains plane0] ne {}} { error another_block_sees_it }
    if {[get_domains {racks[0]/unit:plane0}] eq {}} { error child_scope_domain_not_found }
}
if {[get_domains plane0] ne {}} { error root_sees_it }
if {[get_domains {rack:plane0}] ne {}} { error root_sees_scoped_name }
"#)
    .unwrap();
    assert!(result.root.domains.is_empty());
    assert_eq!(result.scoped_domains.len(), 1);
    assert_eq!(result.scoped_domains[0].domain.name, "plane0");
    assert_eq!(result.scoped_domains[0].term, 2);
    let text = error("current_block rack {\n create_network_domain a\n create_network_domain a\n}");
    assert!(text.contains("duplicate network domain a"), "{text}");
    assert!(text.contains("constraints.tcl:3"), "{text}");
    let text = error("current_block rack {\n create_network_domain a:b\n}");
    assert!(text.contains("cannot contain ':'"), "{text}");
}

#[test]
fn handles_do_not_cross_the_block_boundary() {
    let text = error(
        "set leaked {}\ncurrent_block rack {\n global leaked\n set leaked [get_cells panel]\n}\nset_property RT_RACK_U 1 $leaked",
    );
    assert!(text.contains("cannot be used outside it"), "{text}");
    let text = error(
        "set root [get_cells top/x]\ncurrent_block rack {\n global root\n set_property RT_RACK_U 1 $root\n}",
    );
    assert!(text.contains("target of RT_RACK_U"), "{text}");
}

#[test]
fn a_domain_includes_domains_of_scopes_below_and_only_those() {
    let result = run(r#"current_block rack {
    set d [create_network_domain piece]
    set_property RT_REACHABILITY_TERMINALS [get_pins {trays[0]/unit/p}] $d
}
current_block row {
    set d [create_network_domain plane]
    set_property RT_REACHABILITY_TERMINALS [concat [get_pins pad/p] [get_domains {racks[0]/unit:piece}] [get_domains {racks[1]/unit:piece}]] $d
}"#)
    .unwrap();
    let plane: Vec<_> = result
        .scoped_domains
        .iter()
        .filter(|d| d.domain.name == "plane")
        .collect();
    assert_eq!(plane.len(), 2);
    assert_eq!(
        plane[0].includes,
        vec!["racks[0]/unit:piece", "racks[1]/unit:piece"]
    );
    let terminals: Vec<_> = result
        .scoped
        .iter()
        .filter(|c| c.obligation.target.name() == Some("plane"))
        .collect();
    assert_eq!(terminals.len(), 2);
    assert_eq!(
        terminals[0].obligation.value,
        ConstraintValue::PinReferences {
            pins: vec!["pad/p".into()]
        }
    );
    // A domain of the block itself cannot be included, and a domain is included once.
    let text = error(
        "current_block rack {\n set a [create_network_domain a]\n set b [create_network_domain b]\n set_property RT_REACHABILITY_TERMINALS [get_pins panel/p] $a\n set_property RT_REACHABILITY_TERMINALS [concat [get_pins panel/p] $a] $b\n}",
    );
    assert!(text.contains("the block's own domain"), "{text}");
    let text = error(
        "current_block rack {\n set d [create_network_domain d]\n set_property RT_REACHABILITY_TERMINALS [get_pins panel/p] $d\n}\ncurrent_block row {\n set a [create_network_domain a]\n set b [create_network_domain b]\n set p [get_domains {racks[0]/unit:d}]\n set_property RT_REACHABILITY_TERMINALS $p $a\n set_property RT_REACHABILITY_TERMINALS $p $b\n}",
    );
    assert!(text.contains("is already included by domain a"), "{text}");
    assert!(text.contains("constraints.tcl:10"), "{text}");
}

#[test]
fn clauses_conflict_per_term_and_object_not_across_terms() {
    // The same relative object in two terms of one module is two clauses, never a conflict.
    let result = run("current_block row { set_property RT_RACK_U 3 [get_cells pad] }").unwrap();
    assert_eq!(result.scoped.len(), 2);
    let text = error(
        "current_block rack {\n set_property RT_RACK_U 3 [get_cells panel]\n set_property RT_RACK_U 4 [get_cells panel]\n}",
    );
    assert!(text.contains("conflicting RT_RACK_U"), "{text}");
}

#[test]
fn a_declared_module_that_is_not_placed_runs_zero_times() {
    // `unplaced` is declared by the sources but has no term in this elaboration (a generate branch not
    // taken): its body does not run, and a module nobody declared is still an error.
    let result =
        run("current_block unplaced {\n set_property RT_RACK_U 1 [get_cells nothing]\n}").unwrap();
    assert_eq!(result.bodies, 0);
    assert!(result.scoped.is_empty());
    let text = error("current_block neverdeclared {\n}");
    assert!(text.contains("unknown module neverdeclared"), "{text}");
}

#[test]
fn the_command_budget_still_stops_a_body() {
    let mut bounded = limits();
    bounded.command_limit = 200;
    let error = evaluate_inventory_with_blocks(
        &ObjectInventory::new(),
        Some(&blocks()),
        &[ConstraintScript {
            path: "constraints.tcl".into(),
            source: "current_block rack {\n    while {1} {set x 1}\n}".into(),
        }],
        &bounded,
    )
    .expect_err("a body cannot run forever");
    let failure = error
        .downcast_ref::<fabric_verilog::constraint_diagnostics::ConstraintFailure>()
        .unwrap_or_else(|| panic!("not a typed failure: {error:#}"));
    assert_eq!(
        failure.class,
        fabric_verilog::constraint_diagnostics::ConstraintFailureClass::ResourceLimit
    );
}

#[test]
fn domain_references_do_not_depend_on_block_order() {
    let rack = "current_block rack {\n set d [create_network_domain piece]\n set_property RT_REACHABILITY_TERMINALS [get_pins {trays[0]/unit/p}] $d\n}\n";
    let row = "current_block row {\n set d [create_network_domain plane]\n set_property RT_REACHABILITY_TERMINALS [get_domains {racks[0]/unit:piece}] $d\n}\n";
    let bottom_up = run(&format!("{rack}{row}")).unwrap();
    let top_down = run(&format!("{row}{rack}")).unwrap();
    let names = |e: &Evaluated| {
        let mut domains: Vec<_> = e
            .scoped_domains
            .iter()
            .map(|d| (d.term, d.domain.name.clone(), d.includes.clone()))
            .collect();
        domains.sort();
        domains
    };
    assert_eq!(names(&bottom_up), names(&top_down));
    assert_eq!(bottom_up.scoped.len(), top_down.scoped.len());
}

#[test]
fn a_misspelled_or_missing_domain_reference_is_a_located_error() {
    let text = error(
        "current_block rack {\n set d [create_network_domain piece]\n set_property RT_REACHABILITY_TERMINALS [get_pins {trays[0]/unit/p}] $d\n}\ncurrent_block row {\n set d [create_network_domain plane]\n set_property RT_REACHABILITY_TERMINALS [get_domains {racks[0]/unit:peice}] $d\n}",
    );
    assert!(text.contains("constraints.tcl:7"), "{text}");
    assert!(
        text.contains("network domain peice is not declared"),
        "{text}"
    );
    assert!(text.contains("racks[0]/unit:peice"), "{text}");
    // A reference to a scope with no such cell stays an empty collection, and the existing error.
    let text = error(
        "current_block row {\n set d [create_network_domain plane]\n set_property RT_REACHABILITY_TERMINALS [get_domains {nothere/unit:piece}] $d\n}",
    );
    assert!(text.contains("nonempty"), "{text}");
}
