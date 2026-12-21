//! RT-ARCH-799: a reachability domain is a set of terminals, through the CLI.
//!
//! A domain of terminals that are no NIC (here the debug terminals of two parts, cabled to each
//! other) is checked by the same checks as a NIC domain, over the one adjacency: the persisted
//! scope, the partition and bridge rules (an endpoint is a member of a domain) and the failure
//! simulator's required pairs follow from membership alone. The parts are illustrative.
use serde_json::{json, Value};
use std::{fs, path::Path, process::Command};

fn source() -> Value {
    json!({"title": "Illustrative fixture", "reference": "fixture", "revision": "1"})
}

fn device(id: &str) -> Value {
    json!({"id": id, "revision": "1", "kind": "component", "source": source(),
           "interfaces": {"t": {"direction": "inout", "granularity": "link",
               "binding": {"kind": "fixed", "terminals": ["t"]}, "required": false}},
           "terminals": [{"id": "t", "modes": ["jtag"], "connector": "Smd0402"}],
           "modes": [{"id": "jtag", "protocol": "jtag"}], "facts": {}})
}

fn cable(id: &str) -> Value {
    json!({"id": id, "revision": "1", "kind": "cable", "source": source(),
           "interfaces": {
               "a": {"direction": "inout", "granularity": "link",
                     "binding": {"kind": "fixed", "terminals": ["a"]}, "required": true},
               "b": {"direction": "inout", "granularity": "link",
                     "binding": {"kind": "fixed", "terminals": ["b"]}, "required": true}},
           "terminals": [{"id": "a", "modes": ["jtag"], "connector": "Smd0402"},
                         {"id": "b", "modes": ["jtag"], "connector": "Smd0402"}],
           "modes": [{"id": "jtag", "protocol": "jtag"}],
           "cable": {"medium": "copper", "positions": {"literal": 2}},
           "facts": {"length": {"value": {"literal": 300}, "unit": "millimeters"}}})
}

/// Four devices, cabled in pairs `a`-`b` and `c`-`d`. `domains` names the pairs that are
/// domains: `rec` is `a` and `b`, `aux` is `c` and `d`.
fn write_design(dir: &Path, domains: &[&str]) {
    let specs = json!({"format": "computwin.specifications.v1",
        "connectors": [{"id": "Smd0402", "kind": "electrical", "positions": 2}],
        "components": [device("fx.dev.v1"), cable("fx.link.v1")]});
    fs::write(dir.join("devices.json"), specs.to_string()).unwrap();
    fs::write(
        dir.join("design.v"),
        r#"
(* blackbox, rt_spec = "fx.dev.v1" *) module dev(inout wire t); endmodule
(* blackbox, rt_spec = "fx.link.v1" *) module link(inout wire a, b); endmodule
module design;
    wire ta, tb, tc, td;
    dev a(.t(ta)); dev b(.t(tb)); dev c(.t(tc)); dev d(.t(td));
    link ab(.a(ta), .b(tb));
    link cd(.a(tc), .b(td));
endmodule
"#,
    )
    .unwrap();
    let mut constraints = String::new();
    for (name, pins) in [("rec", ["a/t", "b/t"]), ("aux", ["c/t", "d/t"])] {
        if domains.contains(&name) {
            constraints.push_str(&format!(
                "create_network_domain {name}\n\
                 set_property RT_REACHABILITY_TERMINALS [concat [get_pins {{{}}}] [get_pins {{{}}}]] \
                 [get_domains {name}]\n",
                pins[0], pins[1]
            ));
        }
    }
    fs::write(dir.join("constraints.tcl"), &constraints).unwrap();
    fs::write(
        dir.join("design.json"),
        json!({"format": "computwin.design.v1", "top": "design", "sources": ["design.v"],
               "include_dirs": [], "library_dirs": [], "defines": {},
               "specifications": ["devices.json"], "constraints": ["constraints.tcl"],
               "parameters": {}, "parameter_domains": {}, "objectives": []})
        .to_string(),
    )
    .unwrap();
}

fn run(args: &[&std::ffi::OsStr]) -> (i32, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(args)
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (output.status.code().expect("exited by signal"), text)
}

/// The `computwin.validate-json/v1` report of a design.
fn checks(design: &Path) -> (i32, Value) {
    let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(["validate".as_ref(), design.as_os_str()])
        .args(["--format", "json"])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let report: Value = serde_json::from_str(&stdout).unwrap_or_else(|e| panic!("{e}: {stdout}"));
    (output.status.code().expect("exited by signal"), report)
}

fn check<'a>(report: &'a Value, name: &str) -> &'a Value {
    report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["check_name"] == name)
        .unwrap_or_else(|| panic!("no check {name} in {report}"))
}

fn build(design: &Path, graph: &Path) {
    let (code, text) = run(&[
        "build".as_ref(),
        design.as_os_str(),
        "-o".as_ref(),
        graph.as_os_str(),
    ]);
    assert_eq!(code, 0, "{text}");
}

/// Required in-domain pairs lost when `cable` fails, as `simulate` reports them.
fn lost_required_pairs(graph: &Path, cable: &str) -> u64 {
    let (code, text) = run(&[
        "simulate".as_ref(),
        graph.as_os_str(),
        "--fail-cable".as_ref(),
        cable.as_ref(),
    ]);
    assert_eq!(code, 0, "{text}");
    let line = text
        .lines()
        .find(|line| line.contains("Lost required in-domain pairs"))
        .unwrap_or_else(|| panic!("{text}"));
    line.rsplit(": ").next().unwrap().trim().parse().unwrap()
}

/// With a domain of two terminals that are no NIC, the one adjacency answers every question the
/// checks ask, by membership alone: the contract is met, the cabled pair outside the domain is
/// an island that holds no endpoint (not a partition, not a bridge), the cable inside the domain
/// is a bridge and costs one required pair, and the cable outside costs none.
#[test]
fn endpoints_of_a_domain_of_terminals_drive_the_checks() {
    let dir = tempfile::tempdir().unwrap();
    write_design(dir.path(), &["rec"]);
    let design = dir.path().join("design.json");
    let (code, report) = checks(&design);
    assert_eq!(code, 0, "{report}");

    let mesh = check(&report, "graph.full_mesh_reachability");
    assert_eq!(mesh["passed"], true, "{mesh}");
    assert_eq!(
        mesh["message"],
        "all members reach each other within 1 declared domain(s): rec: 2 JTAG endpoints"
    );

    let partitions = check(&report, "graph.no_partitions");
    assert_eq!(partitions["passed"], true, "{partitions}");
    assert_eq!(
        partitions["message"],
        "graph has 1 connected component(s) with 2 vertices"
    );
    assert_eq!(
        partitions["details"]["components_without_endpoints_or_switches"], 1,
        "the other cabled pair holds no endpoint: {partitions}"
    );

    let bridges = check(&report, "graph.no_bridges");
    assert_eq!(
        bridges["details"]["endpoint_attachment_cable_bridges"], 1,
        "{bridges}"
    );
    assert_eq!(
        bridges["details"]["sample_attachment_bridges"],
        json!(["ab"]),
        "{bridges}"
    );

    let graph = dir.path().join("rec.graph");
    build(&design, &graph);
    assert_eq!(lost_required_pairs(&graph, "ab"), 1);
    assert_eq!(lost_required_pairs(&graph, "cd"), 0);
}

/// The same design with no domain has no endpoint: the pairs in it are nobody's obligation, so
/// no cable costs a required pair and nothing is a partition or a bridge. Membership alone
/// made the difference above.
#[test]
fn without_a_domain_the_same_terminals_are_nobodys_obligation() {
    let dir = tempfile::tempdir().unwrap();
    write_design(dir.path(), &[]);
    let design = dir.path().join("design.json");
    let (code, report) = checks(&design);
    assert_eq!(code, 0, "{report}");
    assert_eq!(
        check(&report, "graph.no_partitions")["message"],
        "graph has 0 connected component(s) with 0 vertices"
    );
    assert_eq!(check(&report, "graph.no_bridges")["passed"], true);
    let graph = dir.path().join("none.graph");
    build(&design, &graph);
    assert_eq!(lost_required_pairs(&graph, "ab"), 0);
}

/// A domain over terminals that are no NIC leaves the NIC-only check without a subject, and
/// says so, instead of failing on a member that is no NIC.
#[test]
fn the_fabric_only_check_does_not_take_a_member_that_is_no_nic() {
    let dir = tempfile::tempdir().unwrap();
    write_design(dir.path(), &["rec"]);
    let (_, report) = checks(&dir.path().join("design.json"));
    let fabric_only = check(&report, "graph.fabric_only_reachability");
    assert_eq!(fabric_only["severity"], "info", "{fabric_only}");
    assert!(
        fabric_only["message"]
            .as_str()
            .unwrap()
            .contains("no compute NIC endpoints"),
        "{fabric_only}"
    );
}

/// Two domains of terminals, each in a component of its own, align with the components: the
/// partition check names the domains, not the NICs, which are none here.
#[test]
fn components_align_with_domains_of_terminals() {
    let dir = tempfile::tempdir().unwrap();
    write_design(dir.path(), &["rec", "aux"]);
    let (code, report) = checks(&dir.path().join("design.json"));
    assert_eq!(code, 0, "{report}");
    let partitions = check(&report, "graph.no_partitions");
    assert_eq!(partitions["passed"], true, "{partitions}");
    assert_eq!(
        partitions["message"],
        "2 connected components align with 2 declared reachability domains: aux, rec"
    );
    assert_eq!(
        check(&report, "graph.full_mesh_reachability")["message"],
        "all members reach each other within 2 declared domain(s): aux: 2 JTAG endpoints, rec: 2 JTAG endpoints"
    );
}
