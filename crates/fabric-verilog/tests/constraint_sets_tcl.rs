//! RT-ARCH-1009: the set handles of the root scope behave as lists of their matches. The host is a
//! stub (a table of patterns to paths), so this tests only the Tcl side of the contract.
use std::process::Command;

const SETS: &str = include_str!("../src/constraints_sets.tcl");

fn tclsh() -> std::path::PathBuf {
    let pinned = std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default())
        .join(".local/computwin-hdl/bin/tclsh");
    if pinned.exists() {
        pinned
    } else {
        "tclsh".into()
    }
}

const PREAMBLE: &str = r#"
set stub [dict create none {} one {a/b} many {p0 p1 p2 p3 p4 p5 p6}]
set huge {}
for {set i 0} {$i < 20000} {incr i} {lappend huge h$i}
dict set stub huge $huge
set stub_names [list]
proc host_query {kind mode pattern} {
 global stub stub_names
 lappend stub_names $pattern
 return [list [expr {[llength $stub_names] - 1}] [llength [dict get $stub $pattern]]]
}
proc host_chunk {id from n} {
 global stub stub_names
 return [lrange [dict get $stub [lindex $stub_names $id]] $from [expr {$from + $n - 1}]]
}
"#;

const BODY: &str = r#"
interp create -safe rt
sets_install rt
rt alias get_cells sets_result cell regexp
proc paths {handles} {
 global robj_info
 set out {}
 foreach h $handles { lappend out [lindex [dict get $robj_info $h] 1] }
 return $out
}
proc show {name value} { puts "$name=$value" }
show len [rt eval {llength [get_cells many]}]
show len0 [rt eval {llength [get_cells none]}]
show len1 [rt eval {llength [get_cells one]}]
show cat [rt eval {llength [concat [get_cells many] [get_cells one]]}]
show acc [rt eval {set acc {}; lappend acc {*}[get_cells many]; llength $acc}]
show idx [paths [rt eval {lindex [get_cells many] 3}]]
show end [paths [rt eval {lindex [get_cells many] end}]]
show endm [paths [rt eval {lindex [get_cells many] end-1}]]
show range [paths [rt eval {lrange [get_cells many] 2 4}]]
show mixed [paths [rt eval {lrange [concat [get_cells one] [get_cells many]] 0 2}]]
show past [rt eval {lindex [get_cells many] 9}]
show each [paths [rt eval {set seen {}; foreach c [get_cells many] {lappend seen $c}; set seen}]]
show brk [llength [rt eval {set seen {}; foreach c [get_cells many] {lappend seen $c; if {[llength $seen] == 3} break}; set seen}]]
show rev [paths [rt eval {lreverse [get_cells many]}]]
show find [rt eval {lsearch -exact [get_cells many] [lindex [get_cells many] 5]}]
set rt_command_limit [expr {[rt eval {info cmdcount}] + 1000}]
show budget [catch {rt eval {foreach c [get_cells huge] {}}} msg]
show message $msg
"#;

#[test]
fn a_set_is_seen_as_its_matches_by_the_list_commands() {
    let program = format!("{PREAMBLE}\n{SETS}\n{BODY}");
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("sets.tcl");
    std::fs::write(&script, program).unwrap();
    let out = Command::new(tclsh()).arg(&script).output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(out.status.success(), "{err}\n{text}");
    let get = |name: &str| -> String {
        text.lines()
            .find_map(|l| l.strip_prefix(&format!("{name}=")))
            .unwrap_or_else(|| panic!("no {name} in {text}"))
            .to_string()
    };
    assert_eq!(get("len"), "7");
    assert_eq!(get("len0"), "0");
    assert_eq!(get("len1"), "1");
    assert_eq!(get("cat"), "8");
    assert_eq!(get("acc"), "7");
    assert_eq!(get("idx"), "p3");
    assert_eq!(get("end"), "p6");
    assert_eq!(get("endm"), "p5");
    assert_eq!(get("range"), "p2 p3 p4");
    assert_eq!(get("mixed"), "a/b p0 p1");
    assert_eq!(get("past"), "");
    assert_eq!(get("each"), "p0 p1 p2 p3 p4 p5 p6");
    assert_eq!(get("brk"), "3");
    assert_eq!(get("rev"), "p6 p5 p4 p3 p2 p1 p0");
    assert_eq!(get("find"), "5");
    assert_eq!(get("budget"), "1");
    assert!(
        get("message").contains("20000 matches"),
        "{}",
        get("message")
    );
}
