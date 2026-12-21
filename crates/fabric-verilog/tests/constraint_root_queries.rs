//! RT-ARCH-1009: a script of the root scope queries the whole design over the query channel and
//! the evaluator never lists placements; a clause that names a set comes back as an `SS` record.
use fabric_verilog::constraints::*;

fn limits() -> ConstraintLimits {
    ConstraintLimits {
        enabled_properties: ConstraintProperty::ALL.into_iter().collect(),
        ..ConstraintLimits::default()
    }
}

/// top: cells a, b of `leaf`; leaf: cell u of `end`, pins `u/d` [7:0]. Pins: a/u/d[i], b/u/d[i].
fn blocks() -> BlockInventory {
    let term =
        |module: &str, cells: Vec<(String, Option<u32>)>, pins: Vec<BlockBus>| BlockTermObjects {
            label: module.into(),
            module: module.into(),
            cells,
            pins,
            nets: vec![],
            ports: vec![],
        };
    BlockInventory {
        top: 0,
        declared: vec!["top".into(), "leaf".into(), "end".into()],
        terms: vec![
            term(
                "top",
                vec![("a".into(), Some(1)), ("b".into(), Some(1))],
                vec![],
            ),
            term(
                "leaf",
                vec![("u".into(), Some(2))],
                vec![BlockBus {
                    path: "u/d".into(),
                    width: 8,
                    offset: 0,
                    upto: false,
                }],
            ),
            term("end", vec![], vec![]),
        ],
    }
}

fn run(source: &str) -> anyhow::Result<Evaluated> {
    evaluate_blocks_only(
        &blocks(),
        &[ConstraintScript {
            path: "constraints.tcl".into(),
            source: source.into(),
        }],
        &limits(),
    )
}

#[test]
fn a_root_pattern_query_is_a_set_and_an_exact_one_is_a_single_object() {
    let evaluated = run(r#"
set s [get_pins -regexp {u/d\[3\]$}]
if {[llength $s] != 2} { error "count [llength $s]" }
set first [lindex $s 0]
if {$first ne [get_pins {a/u/d[3]}]} { error "first is not a/u/d[3]" }
if {[lindex $s end] ne [get_pins {b/u/d[3]}]} { error "last is not b/u/d[3]" }
if {[get_pins {a/u/d[8]}] ne {}} { error beyond }
if {[llength [get_pins -glob {*/u/d*}]] != 18} { error all }
set n 0
foreach p $s { incr n }
if {$n != 2} { error foreach }
set_property RT_PREFERRED_PORT {x} $s
set_property RT_PREFERRED_PORT {y} $first
set_property RT_BANDWIDTH_DOWNLINKS [get_pins -glob {a/u/d*}] [get_cells a]
"#)
    .unwrap();
    // The exact clause is an ordinary root clause on the flat path.
    let roots: Vec<_> = evaluated
        .root
        .obligations
        .iter()
        .filter(|o| o.property == ConstraintProperty::PreferredPort)
        .collect();
    assert_eq!(roots.len(), 1);
    assert_eq!(roots[0].target, "a/u/d[3]");
    // The two clauses that name a set are `SS` records of the top term.
    assert_eq!(evaluated.scoped.len(), 2, "{:?}", evaluated.scoped);
    assert!(evaluated.scoped.iter().all(|c| c.term == 0 && c.has_set()));
    let target = evaluated
        .scoped
        .iter()
        .find(|c| matches!(c.obligation.target, ClauseTarget::Set(_)))
        .unwrap();
    let ClauseTarget::Set(set) = &target.obligation.target else {
        unreachable!("found by its set target")
    };
    assert_eq!(set.kind, ObjectKind::Pin);
    assert_eq!(target.obligation.target.text(), set.marker());
    let value = evaluated
        .scoped
        .iter()
        .find(|c| !c.value_sets.is_empty())
        .unwrap();
    assert_eq!(value.obligation.target.name(), Some("a"));
    assert_eq!(value.value_sets.len(), 1);
}

#[test]
fn a_bad_root_pattern_is_a_located_script_error() {
    let error = run("get_cells -regexp {(}").unwrap_err().to_string();
    assert!(error.contains("constraints.tcl"), "{error}");
}

#[test]
fn foreach_same_clause_collapses_to_one_context() {
    // The loop runs per element, as the script asks, and every pass writes the same fact: one
    // clause per object, all with the same property and value, none per pass of a variant.
    let evaluated = run(r#"
foreach p [get_pins -regexp {u/d\[3\]$}] { set_property RT_PREFERRED_PORT {x} $p }
foreach p [get_pins -regexp {u/d\[3\]$}] { set_property RT_PREFERRED_PORT {x} $p }
"#)
    .unwrap();
    let targets: Vec<_> = evaluated
        .root
        .obligations
        .iter()
        .map(|o| o.target.as_str())
        .collect();
    assert_eq!(targets, ["a/u/d[3]", "b/u/d[3]"]);
    assert!(evaluated.scoped.is_empty());
    // The same clause written once on the set is one clause for the set.
    let once = run(r#"set_property RT_PREFERRED_PORT {x} [get_pins -regexp {u/d\[3\]$}]"#).unwrap();
    let twice = run(r#"
set_property RT_PREFERRED_PORT {x} [get_pins -regexp {u/d\[3\]$}]
set_property RT_PREFERRED_PORT {x} [get_pins -regexp {u/d\[3\]$}]
"#)
    .unwrap();
    assert_eq!(once.scoped.len(), 1);
    assert_eq!(twice.scoped.len(), 1);
    assert_eq!(once.scoped[0].identity(), twice.scoped[0].identity());
}

#[test]
fn current_block_scripts_unchanged() {
    // A script that queries only inside bodies gives the same records and bodies with the query
    // channel on (`evaluate_blocks_only`) as without it (`evaluate_inventory_with_blocks`), and the
    // command count to within one per wrapped list command in a body (Tcl inlines the native one; a loop
    // body runs as the argument of the wrapped foreach, whose commands Tcl does not count one by one).
    let run_both = |script: &str| {
        let source = [ConstraintScript {
            path: "constraints.tcl".into(),
            source: script.into(),
        }];
        let blocks = blocks();
        let with = evaluate_blocks_only(&blocks, &source, &limits()).unwrap();
        let without = evaluate_inventory_with_blocks(
            &ObjectInventory::new(),
            Some(&blocks),
            &source,
            &limits(),
        )
        .unwrap();
        (with, without)
    };
    let (with, without) = run_both(
        r#"current_block leaf {
    set n [llength [get_pins -glob {u/d*}]]
    if {$n != 9} { error "n $n" }
    set_property RT_PREFERRED_PORT [list a$n] [get_pins {u/d[3]}]
}"#,
    );
    assert_eq!(with.root, without.root);
    assert_eq!(with.scoped, without.scoped);
    assert_eq!(with.bodies, without.bodies);
    // A wrapper call in a body is one command more than Tcl's inlined native (the one llength here).
    assert!(
        with.commands.abs_diff(without.commands) <= 1,
        "command counter {} against {}",
        with.commands,
        without.commands
    );
    assert!(!with.scoped.is_empty());
    let (with, without) = run_both(
        r#"current_block leaf {
    foreach p [get_pins -glob {u/d*}] { set_property RT_PREFERRED_PORT {x} $p }
}"#,
    );
    assert_eq!(with.root, without.root);
    assert_eq!(with.scoped, without.scoped);
    assert_eq!(with.bodies, without.bodies);
    assert_eq!(with.scoped.len(), 9);
}

/// The same script on the flat evaluator, over the objects the block structure above lists.
fn run_flat(source: &str) -> anyhow::Result<ConstraintSet> {
    let mut inventory = ObjectInventory::new();
    for cell in ["a", "b"] {
        inventory.push(ObjectKind::Cell, cell);
        inventory.push(ObjectKind::Cell, &format!("{cell}/u"));
        inventory.push(ObjectKind::Pin, &format!("{cell}/u/d"));
        for bit in 0..8 {
            inventory.push(ObjectKind::Pin, &format!("{cell}/u/d[{bit}]"));
        }
    }
    evaluate_inventory(
        &inventory,
        &[ConstraintScript {
            path: "constraints.tcl".into(),
            source: source.into(),
        }],
        &limits(),
    )
}

#[test]
fn a_conflicting_restatement_through_two_handles_of_one_set_is_the_flat_conflict() {
    let pattern = r"{u/d\[3\]$}";
    // Equal sets by one pattern and by two, different values: flat's conflict words, byte for byte
    // (the first member of the set in flat order is the object named, file:line as flat prints it).
    for second in [pattern, r"{^[ab]/u/d\[3\]$}"] {
        let script = format!(
            "set a [get_pins -regexp {pattern}]\nset b [get_pins -regexp {second}]\n\
             set_property RT_PREFERRED_PORT {{x}} $a\nset_property RT_PREFERRED_PORT {{y}} $b\n"
        );
        let scoped = run(&script).unwrap_err().to_string();
        let flat = run_flat(&script).unwrap_err().to_string();
        assert!(
            scoped.contains("conflicting RT_PREFERRED_PORT on a/u/d[3]"),
            "{scoped}"
        );
        assert_eq!(scoped, flat);
    }
    // The same value through both handles merges silently, as flat does.
    let script = format!(
        "set a [get_pins -regexp {pattern}]\nset b [get_pins -regexp {pattern}]\n\
         set_property RT_PREFERRED_PORT {{x}} $a\nset_property RT_PREFERRED_PORT {{x}} $b\n"
    );
    run_flat(&script).unwrap();
    let merged = run(&script).unwrap();
    assert_eq!(merged.scoped.len(), 1);
}

#[test]
fn exact_queries_make_no_round_trip_per_item() {
    // Thousands of exact queries (as showcase-fugaku asks) never reach the host; one pattern
    // query is one request.
    let before = channel_requests();
    let evaluated = run(r#"
for {set i 0} {$i < 3000} {incr i} {
    foreach cell {a b} {
        if {[llength [get_pins "$cell/u/d\[[expr {$i % 8}]\]"]] != 1} { error missing }
        if {[get_cells "$cell/u"] eq {}} { error cell }
    }
    if {[get_cells {nope}] ne {}} { error absent }
}
"#)
    .unwrap();
    assert!(evaluated.commands > 3000);
    assert_eq!(channel_requests() - before, 0);
    let before = channel_requests();
    run(r#"set s [get_pins -regexp {u/d\[3\]$}]; if {[llength $s] != 2} { error count }"#).unwrap();
    assert_eq!(channel_requests() - before, 1);
}

/// Run `script` on the flat and the scoped evaluator; the script ends in `error $result`, so the
/// result is compared as the message of the two errors (handle names differ, so a script may only
/// report counts and equalities).
fn same_on_both(script: &str) -> String {
    let scoped = run(script).unwrap_err().to_string();
    let flat = run_flat(script).unwrap_err().to_string();
    assert_eq!(scoped, flat);
    scoped
}

#[test]
fn every_list_command_sees_a_handle_in_a_list_as_its_members() {
    // m holds the members of two sets spliced: a/u/d[3] b/u/d[3] (first query), a/u/d[7] b/u/d[7].
    let message = same_on_both(
        r#"
set m {}
lappend m {*}[get_pins -regexp {u/d\[3\]$}]
lappend m {*}[get_pins -regexp {u/d\[7\]$}]
set a3 [get_pins {a/u/d[3]}]; set b3 [get_pins {b/u/d[3]}]
set a7 [get_pins {a/u/d[7]}]; set b7 [get_pins {b/u/d[7]}]
set r {}
lappend r [llength $m]
lappend r [expr {[lindex $m 0] eq $a3}] [expr {[lindex $m 3] eq $b7}] [expr {[lindex $m end] eq $b7}] [expr {[lindex $m end-1] eq $a7}]
lappend r [llength [lrange $m 1 2]] [expr {[lindex [lrange $m 1 2] 0] eq $b3}] [expr {[lindex [lrange $m 2 end] 0] eq $a7}]
lappend r [expr {[lindex [lreverse $m] 0] eq $b7}] [llength [lreverse $m]]
lappend r [llength [lsort -unique $m]] [lsearch -exact $m $a7] [lsearch -exact $m $b3]
lappend r [llength [join [list $m $m] { }]]
lassign $m p q
lappend r [expr {$p eq $a3}] [expr {$q eq $b3}]
lassign $m p q s t u
lappend r [expr {$t eq $b7}] [string length $u]
lappend r [llength [lreplace $m 1 2]] [expr {[lindex [lreplace $m 1 2] 1] eq $b7}]
lappend r [llength [linsert $m 1 X]] [lindex [linsert $m 1 X] 1]
set seen {}
foreach h $m { lappend seen [expr {$h eq $a3 ? 0 : $h eq $b3 ? 1 : $h eq $a7 ? 2 : 3}] }
lappend r $seen
set pairs {}
foreach {x y} $m { lappend pairs [expr {$x eq $a3}] [expr {$y eq $b3}] }
lappend r $pairs
set n 0
foreach h $m { incr n; if {$n == 3} break }
lappend r $n
lappend r [llength [get_pins -regexp {u/d\[[0-9]\]$}]] [llength [get_pins -regexp {nothing}]]
error $r
"#,
    );
    assert!(message.contains("4 1 1 1 1 2 1 1"), "{message}");
}

#[test]
fn a_wrapper_counts_as_the_command_it_replaces() {
    // The same script on plain lists, with the list commands aliased (blocks only) and native
    // (inventory with blocks): the evaluator reports the same command count.
    let script = r#"
set l {c a b}
set n [llength $l]
set x [lindex $l 1]
set y [lrange $l 0 1]
set z [lsort $l]
set w [lsearch -exact $l b]
set v [lreverse $l]
set j [join $l ,]
lassign $l p q
set r [lreplace $l 1 1 X]
set i [linsert $l 1 Y]
foreach e $l { set last $e }
foreach {k1 k2} $l { set last $k1 }
foreach e $l { if {$e eq {a}} break }
foreach e $l { if {$e eq {a}} continue; set last $e }
set_property RT_PREFERRED_PORT [list $n $j] [get_pins {a/u/d[3]}]
"#;
    let source = [ConstraintScript {
        path: "constraints.tcl".into(),
        source: script.into(),
    }];
    let blocks = blocks();
    let with = evaluate_blocks_only(&blocks, &source, &limits()).unwrap();
    let mut inventory = ObjectInventory::new();
    inventory.push(ObjectKind::Pin, "a/u/d[3]");
    let without =
        evaluate_inventory_with_blocks(&inventory, Some(&blocks), &source, &limits()).unwrap();
    assert_eq!(with.commands, without.commands);
}

#[test]
fn a_clause_inside_a_loop_reports_the_line_of_the_file() {
    // The wrapper of foreach must not move the evaluator's line numbers: flat and scoped agree.
    let message = same_on_both(
        "set s [get_pins -regexp {u/d\\[3\\]$}]\nforeach p $s {\n  set_property RT_PREFERRED_PORT x $p\n  set_property RT_PREFERRED_PORT y $p\n}\n",
    );
    assert!(
        message.starts_with("constraints.tcl:4: conflicting"),
        "{message}"
    );
    let message = same_on_both(
        "foreach {p q} [get_pins -regexp {u/d\\[3\\]$}] {\n  foreach r [list 1 2] {\n    set_property RT_PREFERRED_PORT x $p\n    set_property RT_PREFERRED_PORT y $p\n  }\n}\n",
    );
    assert!(
        message.starts_with("constraints.tcl:4: conflicting"),
        "{message}"
    );
}

/// `n` cells `c0..` in one top term, for the wrapper-cost law.
fn many(n: usize) -> (BlockInventory, ObjectInventory) {
    let blocks = BlockInventory {
        declared: vec!["top".into()],
        top: 0,
        terms: vec![BlockTermObjects {
            label: "top".into(),
            module: "top".into(),
            cells: (0..n).map(|i| (format!("c{i}"), None)).collect(),
            pins: vec![],
            nets: vec![],
            ports: vec![],
        }],
    };
    let mut inventory = ObjectInventory::new();
    for i in 0..n {
        inventory.push(ObjectKind::Cell, &format!("c{i}"));
    }
    (blocks, inventory)
}

/// Commands the evaluator counts for `script` on the scoped and on the flat evaluator, for `n` cells.
fn counts(script: &str, n: usize) -> (u64, u64) {
    let (blocks, inventory) = many(n);
    let source = [ConstraintScript {
        path: "constraints.tcl".into(),
        source: script.into(),
    }];
    let mut limits = limits();
    limits.command_limit = 10_000_000;
    let with = evaluate_blocks_only(&blocks, &source, &limits).unwrap();
    let without =
        evaluate_inventory_with_blocks(&inventory, Some(&blocks), &source, &limits).unwrap();
    (with.commands, without.commands)
}

/// The most commands one wrapped call may add (or save) against the native command, at the root:
/// a constant, never a function of the members of the set.
const WRAPPER_COMMANDS_PER_CALL: i64 = 3;

#[test]
fn a_wrapper_costs_a_constant_whatever_the_size_of_the_set() {
    let script = r#"
set s [get_cells -regexp {^c[0-9]+$}]
set a [llength $s]
set b [lindex $s 3]
set c [lrange $s 1 2]
set d [lsearch -exact $s $b]
set e [lindex [lreverse $s] 0]
lassign $s f g
set h [llength [lsort -unique $s]]
"#;
    let calls = 7;
    let diff = |n| {
        let (with, without) = counts(script, n);
        with as i64 - without as i64
    };
    let (small, large) = (diff(10), diff(10_000));
    assert_eq!(small, large, "the difference must not depend on the set");
    assert!(
        small.abs() <= calls * WRAPPER_COMMANDS_PER_CALL,
        "{small} commands over {calls} wrapped calls"
    );
}

#[test]
fn a_loop_over_a_set_costs_a_constant_besides_its_body() {
    let script = "set n 0\nforeach c [get_cells -regexp {^c[0-9]+$}] { incr n }\n";
    let diff = |n| {
        let (with, without) = counts(script, n);
        with as i64 - without as i64
    };
    let (small, large) = (diff(10), diff(10_000));
    assert_eq!(
        small, large,
        "the body is counted alike for any number of members"
    );
    assert!(small.abs() <= 2 * WRAPPER_COMMANDS_PER_CALL, "{small}");
}

#[test]
fn lanes_and_crossbars_of_a_set_are_made_of_its_members() {
    // striped-planes: the lanes of a set of cells are one lane per member, in flat order, not a lane
    // named after the set (constraints-contract.tcl).
    let script = r#"
set p [create_plane stripe0]
set_property RT_PLANE_ELEMENTS [get_lanes -regexp {^[ab]/u$} -index 0] $p
set q [create_plane stripe1]
set_property RT_PLANE_ELEMENTS [get_crossbars -regexp {^[ab]/u$}] $q
"#;
    let scoped = run(script).unwrap();
    let flat = run_flat(script).unwrap();
    assert_eq!(scoped.root.obligations, flat.obligations);
    assert!(scoped.scoped.is_empty());
    let text = format!("{:?}", scoped.root.obligations);
    assert!(
        text.contains("lane:a/u#0") && text.contains("lane:b/u#0"),
        "{text}"
    );
    assert!(!text.contains("set:"), "{text}");
}

#[test]
fn every_element_kind_of_a_set_is_made_of_its_members() {
    // A set written as an element of a plane, a contract or a pair list is its members, never the
    // text of its handle: cell, lane, crossbar and assembly elements equal the flat ones.
    for script in [
        "set p [create_plane x]\nset_property RT_PLANE_ELEMENTS [get_cells -regexp {^[ab]/u$}] $p\n",
        "set p [create_plane x]\nset_property RT_PLANE_ELEMENTS [get_lanes -regexp {^[ab]/u$} -index 1] $p\n",
        "set p [create_plane x]\nset_property RT_PLANE_ELEMENTS [get_crossbars -regexp {^[ab]/u$}] $p\n",
        "set p [create_plane x]\nset_property RT_PLANE_ELEMENTS [get_cables -assembly -regexp {^[ab]/u$}] $p\n",
        "set c [create_contract k]\nset_property RT_CONTRACT_ALLOW_SHARED [get_cells -regexp {^[ab]$}] $c\n",
        "set c [create_contract k]\nset_property RT_CONTRACT_ENDPOINTS [concat [get_cells -regexp {^[ab]$}] [get_cells {a/u}]] $c\n",
    ] {
        let scoped = run(script).unwrap();
        let flat = run_flat(script).unwrap();
        assert_eq!(scoped.root.obligations, flat.obligations, "{script}");
        assert!(scoped.scoped.is_empty(), "{script}");
        let text = format!("{:?}", scoped.root.obligations);
        assert!(!text.contains("set#") && !text.contains("set:"), "{text}");
    }
}

#[test]
fn a_set_in_a_pair_list_is_counted_by_its_members() {
    let script = "set w [create_wiring_rule w]\nset_property RT_WIRING_PAIRS [list [get_pins -regexp {u/d\\[3\\]$}] [get_pins {a/u/d[1]}]] $w\n";
    let scoped = run(script);
    let flat = run_flat(script);
    match (scoped, flat) {
        (Err(a), Err(b)) => assert_eq!(a.to_string(), b.to_string()),
        (a, b) => panic!("both must refuse: {:?} {:?}", a.is_ok(), b.is_ok()),
    }
}

#[test]
fn the_text_of_a_handle_cannot_reach_a_value_or_a_selector() {
    for script in [
        "set s [get_cells -regexp {^[ab]$}]\nset_property RT_ROUTE_POLICY \"x$s\" [get_cells a]\n",
        "set s [get_cells -regexp {^[ab]$}]\nset_property RT_ALLOWED_DEVICES [list $s] [get_cells a]\n",
        "set s [get_cells -regexp {^[ab]$}]\nget_cells $s\n",
        "set s [get_cells -regexp {^[ab]$}]\nget_pins \"$s/u/d\"\n",
    ] {
        let error = run(script).unwrap_err().to_string();
        assert!(
            error.contains("set handle"),
            "{script}: {error}"
        );
    }
}

#[test]
fn exact_queries_cost_the_same_per_item_whatever_the_size_of_the_design() {
    // The shape of gb200-single-hall-leaf: one exact get_cells per item. No request reaches the
    // host and the commands per item are equal at two sizes of the design.
    let script = "for {set i 0} {$i < 50} {incr i} { set_property RT_RACK_U [expr {48 - $i % 40}] [get_cells c$i] }\n";
    let mut per_item = Vec::new();
    for n in [100, 20_000] {
        let (blocks, _) = many(n);
        let before = channel_requests();
        let source = [ConstraintScript {
            path: "constraints.tcl".into(),
            source: script.into(),
        }];
        let evaluated = evaluate_blocks_only(&blocks, &source, &limits()).unwrap();
        assert_eq!(channel_requests() - before, 0, "n={n}");
        per_item.push(evaluated.commands);
    }
    assert_eq!(per_item[0], per_item[1]);
}

#[test]
fn a_top_block_cell_selector_adds_the_same_plane_members_as_flat() {
    let source = "set p [create_plane rail]\ncurrent_block top {\n  set_property RT_PLANE_ELEMENTS [get_cells -glob ?] [get_planes rail]\n}";
    let flat = "set p [create_plane rail]\n\n  set_property RT_PLANE_ELEMENTS [get_cells -glob ?] [get_planes rail]\n";
    let term = run(source).unwrap();
    assert_eq!(term.root.obligations, run_flat(flat).unwrap().obligations);
    assert!(term.scoped.is_empty());

    let nested = source.replace("current_block top", "current_block leaf");
    let nested = run(&nested).unwrap();
    assert!(nested.root.obligations.is_empty());
    let [scoped] = nested.scoped.as_slice() else {
        panic!("the repeated term owns one clause");
    };
    assert_eq!(scoped.obligation.path().unwrap(), "rail");
    assert_eq!(
        scoped.obligation.value,
        ConstraintValue::Alternatives(vec!["cell:u".to_owned()])
    );

    let leaked = "set p [create_plane rail]\ncurrent_block leaf { global foreign; set foreign [get_cells u] }\ncurrent_block top { global foreign; set_property RT_PLANE_ELEMENTS $foreign [get_planes rail] }";
    let error = run(leaked).unwrap_err().to_string();
    assert!(
        error.contains("a member of RT_PLANE_ELEMENTS belongs to another current_block body"),
        "{error}"
    );
}
