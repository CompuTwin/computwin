//! RT-ARCH-808 fourth trial, findings 4 to 6: failure answers are true at device level. The
//! design is two racks of `rt_computer_rack` (two top-of-rack switches each, every server
//! dual-homed to both) under two spines, built from the bundled libraries; the single point of
//! failure is the single-homed `minimal-leaf-spine` example.
use crate::common;
use std::{path::Path, process::Command};

const TWO_RACKS: &str = include_str!("fixtures/device_level_failure/design.v");

const MANIFEST: &str = include_str!("fixtures/device_level_failure/design.json");

fn computwin(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(args)
        .env_remove("RUST_LOG")
        .output()
        .unwrap()
}

fn stdout(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// The two-rack dual-homed design: its `design.v` and the graph built from it.
fn two_racks(dir: &Path) -> (String, String) {
    std::fs::write(dir.join("design.v"), TWO_RACKS).unwrap();
    std::fs::write(dir.join("design.json"), MANIFEST).unwrap();
    let design = dir.join("design.v").to_str().unwrap().to_owned();
    let graph = dir.join("racks.graph").to_str().unwrap().to_owned();
    let built = computwin(&["build", &design, "-o", &graph]);
    assert!(
        built.status.success(),
        "{}{}",
        stdout(&built),
        String::from_utf8_lossy(&built.stderr)
    );
    (design, graph)
}

/// The single-homed example: eight servers with one NIC each under two leaves.
fn single_homed(dir: &Path) -> (String, String) {
    let graph = common::build(dir, "minimal-leaf-spine")
        .to_str()
        .unwrap()
        .to_owned();
    let design = common::workspace_root()
        .join("examples/designs/minimal-leaf-spine/design.v")
        .to_str()
        .unwrap()
        .to_owned();
    (design, graph)
}

/// Finding 4: a switch failure in a dual-homed rack leads with the device answer: no server is
/// cut off, both servers of the rack lost the NIC on that switch and keep the other. The pair
/// counts follow, with their unit.
#[test]
fn a_dual_homed_server_that_loses_one_switch_is_degraded_not_cut_off() {
    let dir = tempfile::tempdir().unwrap();
    let (_, graph) = two_racks(dir.path());
    let text = stdout(&computwin(&[
        "simulate",
        &graph,
        "--fail-vertex",
        "rack0/tor_a_switch",
    ]));
    let at = |needle: &str| {
        text.find(needle)
            .unwrap_or_else(|| panic!("missing {needle:?} in:\n{text}"))
    };
    let result = at("  No device is cut off: 2 device(s) lost redundancy and stay connected.");
    let cut = at("  Devices that lost every member they depended on: 0 device(s)\n");
    let degraded = at("    rack0/servers[0]/host: lost nic0; still has nic1\n");
    at("    rack0/servers[1]/host: lost nic0; still has nic1\n");
    let pairs = at("  Lost required in-domain pairs (routing: any): ");
    let unit =
        at("a pair is two terminals of one reachability domain (two NICs, for a data domain)");
    assert!(
        result < cut && cut < degraded && degraded < unit && unit < pairs,
        "devices lead, the pair count is last and has its unit:\n{text}"
    );
    // The heading that suggested total loss is gone: a degraded device is not under it.
    assert!(!text.contains("depended on: 2 device(s)"), "{text}");

    // Both cables of one server cut it off, and nothing else.
    let both = stdout(&computwin(&[
        "simulate",
        &graph,
        "--fail-cable",
        "rack0/servers[0]/nic0_cable",
        "--fail-cable",
        "rack0/servers[0]/nic1_cable",
    ]));
    assert!(
        both.contains("  Result: 1 device(s) cut off, 0 device(s) lost some redundancy"),
        "{both}"
    );
    assert!(
        both.contains("    rack0/servers[0]/host: nic0, nic1\n"),
        "{both}"
    );
}

/// Finding 4, the real single point of failure: a single-homed server is cut off with its leaf.
#[test]
fn single_homed_servers_are_reported_cut_off_with_their_leaf() {
    let dir = tempfile::tempdir().unwrap();
    let (_, graph) = single_homed(dir.path());
    let text = stdout(&computwin(&["simulate", &graph, "--fail-vertex", "leaf_a"]));
    assert!(
        text.contains("  Result: 4 device(s) cut off, 0 device(s) lost some redundancy"),
        "{text}"
    );
    assert!(
        text.contains("  Devices that lost every member they depended on: 4 device(s)\n"),
        "{text}"
    );
    for server in 0..4 {
        assert!(
            text.contains(&format!("    hosts[{server}]/server: nic0\n")),
            "{text}"
        );
    }
}

/// Finding 5: `--find-critical` leads with what failing each device does to devices; the vertex
/// rows say what they count.
#[test]
fn find_critical_leads_with_the_device_answer_for_a_dual_homed_design() {
    let dir = tempfile::tempdir().unwrap();
    let (_, graph) = two_racks(dir.path());
    let text = stdout(&computwin(&["simulate", &graph, "--find-critical", "leaf"]));
    assert!(
        text.starts_with("Device-level answer, Leaf tier"),
        "the device answer comes first:\n{text}"
    );
    assert!(
        text.contains(
            "0 of them cut off another device, 4 only reduce redundancy, 0 lose nothing."
        ),
        "{text}"
    );
    assert!(
        text.contains("not devices; a vertex can lose pairs while every device stays connected"),
        "{text}"
    );

    let (_, single) = single_homed(dir.path());
    let text = stdout(&computwin(&[
        "simulate",
        &single,
        "--find-critical",
        "leaf",
    ]));
    assert!(
        text.contains("2 of them cut off another device, 0 only reduce redundancy"),
        "{text}"
    );
    assert!(
        text.contains("  leaf_a: 4 device(s) cut off, 0 lose redundancy"),
        "{text}"
    );
}

fn n_minus_1(design: &str, check: &str) -> (bool, String) {
    let output = computwin(&["validate", design, "--checks", check]);
    (
        output.status.success(),
        format!(
            "{}{}",
            stdout(&output),
            String::from_utf8_lossy(&output.stderr)
        ),
    )
}

/// Finding 5: N-1 resilience is judged per device. A dual-homed design passes; a single-homed
/// one fails; the strict per-NIC requirement has its own name, says it is per NIC and names the
/// device-level check.
#[test]
fn n_minus_1_is_per_device_and_the_per_nic_form_says_what_it_requires() {
    let dir = tempfile::tempdir().unwrap();
    let (design, _) = two_racks(dir.path());
    let (ok, text) = n_minus_1(&design, "graph.fabric_only_n_minus_1_resilience");
    assert!(ok, "{text}");
    assert!(
        text.contains(
            "all 6 typed switch removals keep every device connected through at least one NIC"
        ),
        "{text}"
    );

    let (ok, text) = n_minus_1(&design, "graph.fabric_only_n_minus_1_per_nic_resilience");
    assert!(!ok, "{text}");
    assert!(
        text.contains("4 of 6 typed switch removals break required NIC fabric-path reachability; this check is per NIC"),
        "{text}"
    );
    assert!(
        text.contains("use graph.fabric_only_n_minus_1_resilience"),
        "the weaker requirement is named:\n{text}"
    );

    let (single, _) = single_homed(dir.path());
    let (ok, text) = n_minus_1(&single, "graph.fabric_only_n_minus_1_resilience");
    assert!(
        !ok,
        "a single-homed server is a real single point of failure:\n{text}"
    );
    assert!(
        text.contains(
            "typed switch removals leave a device with no fabric path through any of its NICs"
        ),
        "{text}"
    );
    assert!(
        text.contains("use graph.fabric_only_n_minus_1_per_nic_resilience"),
        "{text}"
    );
}

/// Finding 6: articulation points and bridges say what they count and name the device commands.
#[test]
fn analyze_says_what_articulation_points_and_bridges_count() {
    let dir = tempfile::tempdir().unwrap();
    let (_, graph) = two_racks(dir.path());
    let text = stdout(&computwin(&[
        "analyze",
        &graph,
        "--articulation-points",
        "--bridges",
    ]));
    assert!(
        text.contains("These are graph vertices (ports, internal crossbars and terminals included), not devices"),
        "{text}"
    );
    assert!(text.contains("(graph edges, not devices)"), "{text}");
    assert_eq!(
        text.matches("simulate GRAPH --fail-vertex DEVICE").count(),
        2,
        "both sections point at the device-level command:\n{text}"
    );
}

/// RT-ARCH-814 step 4b.3c-units: the scope at a rack's path fails what failing each of its
/// devices fails, and the report counts them.
#[test]
fn failing_a_rack_scope_equals_failing_its_devices() {
    let dir = tempfile::tempdir().unwrap();
    let (_, graph_path) = two_racks(dir.path());
    let (graph, _index) = crate::common::graph_of_saved_model(Path::new(&graph_path));
    let mut by_devices = fabric_graph::FailureSet::new();
    let mut devices = 0;
    // A conductor inside a device is a connection: counted as a cable, as a cable between
    // devices is (RT-ARCH-799).
    let mut conductors = 0;
    for node in graph.hierarchy_nodes().unwrap() {
        let label = node.label();
        if label != "rack0" && !label.starts_with("rack0/") {
            continue;
        }
        let owned: Vec<_> = node.owned_vertices().map(|v| v.id()).collect();
        if owned.is_empty() {
            continue;
        }
        if fabric_model::internal_graph::is_conductor_kind_name(node.kind_name()) {
            conductors += 1;
        } else {
            devices += 1;
        }
        by_devices.merge(&graph.fail_vertices(node.subtree_vertices().iter().map(|v| v.id())));
    }
    assert!(devices > 2, "rack0 holds several devices");
    let unit = graph.fail_scope(None, "rack0").unwrap();
    assert_eq!(unit.devices, devices);
    assert_eq!(unit.failure.vertices, by_devices.vertices);
    let rack_cables = graph
        .cable_names()
        .into_iter()
        .filter(|name| name.starts_with("rack0/"))
        .count()
        + conductors;
    assert_eq!(unit.cables.len(), rack_cables);

    let text = stdout(&computwin(&[
        "simulate",
        &graph_path,
        "--fail-scope",
        "rack0",
    ]));
    assert!(
        text.contains(&format!(
            "Failing scope rack0: {devices} device(s), 0 passive part(s), {rack_cables} cable(s)"
        )),
        "{text}"
    );
}

const BY_DEVICE: &str = "graph.fabric_only_n_minus_1_resilience";
const BY_NIC: &str = "graph.fabric_only_n_minus_1_per_nic_resilience";

#[test]
fn detached_n_minus_1_matches_both_independent_graph_findings() {
    let expected = detached_switch_removals(TWO_RACKS, None, Some(Corruption::CableLane));
    assert_eq!(expected[0]["details"]["estimated_work"], 15_946);
    assert_eq!(expected[0]["passed"], true);
    assert_eq!(expected[0]["details"]["switches_tested"], 6);
    assert_eq!(expected[1]["passed"], false);
    assert_eq!(expected[1]["details"]["failed_switches"], 4);
    let samples = expected[1]["details"]["sample_failures"]
        .as_array()
        .unwrap();
    assert_eq!(
        samples
            .iter()
            .map(|row| row["switch"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "rack0/tor_b_switch",
            "rack1/tor_b_switch",
            "rack1/tor_a_switch",
            "rack0/tor_a_switch"
        ],
    );
}

#[test]
fn detached_n_minus_1_keeps_direct_and_switched_domains_distinct() {
    let routing = TWO_RACKS.strip_suffix("endmodule\n").unwrap();
    let source = format!(
        "{routing}
        wire direct_a, direct_b;
        rt_server direct_left(.uplink(direct_a));
        rt_server direct_right(.uplink(direct_b));
        rt_fiber #(.LENGTH_MM(5000)) direct_cable(.a(direct_a), .b(direct_b));
    endmodule"
    );
    let constraints = r#"
        create_network_domain direct
        set_property RT_REACHABILITY_TERMINALS [concat [get_pins direct_left/uplink] [get_pins direct_right/uplink]] [get_domains direct]
        set pins {}
        foreach rack {rack0 rack1} {
            foreach host {0 1} {
                foreach pin {0 1} {
                    lappend pins {*}[get_pins [format {%s/servers[%d]/host/uplink[%d]} $rack $host $pin]]
                }
            }
        }
        if {[llength $pins] != 8} {error "expected eight switched NIC terminals"}
        create_network_domain routed
        set_property RT_REACHABILITY_TERMINALS $pins [get_domains routed]
    "#;
    let expected = detached_switch_removals(&source, Some(constraints), Some(Corruption::Domains));
    assert_eq!(expected[0]["passed"], true);
    assert_eq!(expected[0]["details"]["required_domains"], 2);
    assert_eq!(expected[0]["details"]["estimated_work"], 15_981);
    assert_eq!(expected[0]["details"]["switches_tested"], 6);
    assert_eq!(expected[1]["passed"], false);
    assert_eq!(expected[1]["details"]["failed_switches"], 4);
    for failure in expected[1]["details"]["sample_failures"]
        .as_array()
        .unwrap()
    {
        for pair in failure["sample_unreachable"].as_array().unwrap() {
            assert_eq!(pair["domain"], 1);
            assert!(pair["source_path"].as_str().unwrap().starts_with("rack"));
            assert!(pair["unreachable_path"]
                .as_str()
                .unwrap()
                .starts_with("rack"));
        }
    }
}

#[test]
fn detached_n_minus_1_keeps_nonlexical_switch_and_ranked_nic_order() {
    let source = "module design;
        wire [15:0] s0, s1;
        rt_spine16 spine_a(.p(s0));
        rt_spine16 spine_b(.p(s1));
        genvar rack_idx, i;
        generate for (rack_idx=2; rack_idx<=10; rack_idx=rack_idx+8) begin : racks
            wire [7:0] up;
            localparam BASE = rack_idx == 2 ? 0 : 4;
            rt_computer_rack #(.SERVER_COUNT(2), .GPU_SERVER_COUNT(0)) rack(.uplinks(up));
            for (i=0; i<8; i=i+1) begin : links
                if (i%2 == 0) begin : to_a
                    rt_fiber #(.LENGTH_MM(8000)) cable(.a(up[i]),.b(s0[BASE+i/2]));
                end else begin : to_b
                    rt_fiber #(.LENGTH_MM(8000)) cable(.a(up[i]),.b(s1[BASE+i/2]));
                end
            end
        end endgenerate
    endmodule";
    let expected = detached_switch_removals(source, None, None);
    assert_eq!(expected[0]["passed"], true);
    assert_eq!(expected[1]["details"]["failed_switches"], 4);
    let samples = expected[1]["details"]["sample_failures"]
        .as_array()
        .unwrap();
    assert!(samples
        .iter()
        .any(|sample| sample["switch"].as_str().unwrap().starts_with("racks[2]/")));
    assert!(samples
        .iter()
        .any(|sample| sample["switch"].as_str().unwrap().starts_with("racks[10]/")));
}

#[test]
fn detached_n_minus_1_replays_declared_nic_domain_order() {
    // Each rack has two forwarding switches with one host port on each
    // switch. The spine for a rack is the only inter-switch path in that
    // rack. Explicit domain order puts rack1 before rack0.
    let prefix = TWO_RACKS.split_once("    genvar i;").unwrap().0;
    let source = format!(
        "{prefix}
        genvar i;
        generate for (i=0; i<8; i=i+1) begin : links
            rt_fiber #(.LENGTH_MM(8000)) r0(.a(up0[i]), .b(s0[i]));
            rt_fiber #(.LENGTH_MM(8000)) r1(.a(up1[i]), .b(s1[i]));
        end endgenerate
    endmodule"
    );
    let constraints = r#"
        foreach {rack domain} {rack0 zeta rack1 alpha} {
            set pins {}
            foreach host {0 1} {
                foreach pin {0 1} {
                    lappend pins {*}[get_pins [format {%s/servers[%d]/host/uplink[%d]} $rack $host $pin]]
                }
            }
            if {[llength $pins] != 4} {error "expected four NIC terminals in $rack"}
            create_network_domain $domain
            set_property RT_REACHABILITY_TERMINALS $pins [get_domains $domain]
        }
    "#;
    let expected = detached_switch_removals(&source, Some(constraints), Some(Corruption::Domains));
    assert_eq!(expected[0]["passed"], true);
    assert_eq!(expected[0]["details"]["required_domains"], 2);
    assert_eq!(expected[0]["details"]["estimated_work"], 15_834);
    assert_eq!(expected[1]["details"]["failed_switches"], 6);
    for failure in expected[1]["details"]["sample_failures"]
        .as_array()
        .unwrap()
    {
        for pair in failure["sample_unreachable"].as_array().unwrap() {
            let src = pair["source_path"].as_str().unwrap();
            let dst = pair["unreachable_path"].as_str().unwrap();
            let rack = if pair["domain"] == 0 {
                "rack1/"
            } else {
                "rack0/"
            };
            assert!(src.starts_with(rack) && dst.starts_with(rack), "{pair}");
        }
    }
}

#[test]
fn detached_n_minus_1_keeps_repeated_domain_ranks_and_natural_members() {
    let source = "module island;
        wire [15:0] ports;
        rt_leaf16 leaf(.p(ports));
        genvar host;
        generate for (host=2; host<=10; host=host+8) begin : hosts
            wire uplink;
            localparam AT = host == 2 ? 0 : 1;
            rt_server server(.uplink(uplink));
            rt_fiber #(.LENGTH_MM(2000)) cable(.a(uplink), .b(ports[AT]));
        end endgenerate
    endmodule
    module design;
        wire [15:0] ports;
        wire uplink;
        rt_leaf16 lone_leaf(.p(ports));
        rt_server lone_host(.uplink(uplink));
        rt_fiber #(.LENGTH_MM(2000)) lone_cable(.a(uplink), .b(ports[0]));
        genvar room;
        generate for (room=2; room<=10; room=room+8) begin : rooms
            island unit();
        end endgenerate
    endmodule";
    let constraints = r#"
        create_network_domain aaa
        set_property RT_REACHABILITY_TERMINALS [get_pins lone_host/uplink] [get_domains aaa]
        current_block island {
            create_network_domain fabric
            set members [concat [get_pins {hosts[10]/server/uplink}] [get_pins {hosts[2]/server/uplink}]]
            set_property RT_REACHABILITY_TERMINALS $members [get_domains fabric]
        }
    "#;
    let expected = detached_switch_removals(source, Some(constraints), None);
    for row in expected {
        assert_eq!(row["passed"], false);
        let details = &row["details"];
        assert_eq!(details["required_domains"], 3);
        assert_eq!(details["switches_tested"], 3);
        assert_eq!(details["failed_switches"], 2);
        assert_eq!(details["estimated_work"], 464);
        for failure in details["sample_failures"].as_array().unwrap() {
            let pair = &failure["sample_unreachable"][0];
            let (index, room) = if pair["domain"] == 1 { (1, 10) } else { (2, 2) };
            let scope = format!("rooms[{room}]/unit");
            assert_eq!(failure["switch"], format!("{scope}/leaf"));
            assert_eq!(pair["domain"], index);
            assert_eq!(pair["source_path"], format!("{scope}/hosts[2]/server/nic0"));
            assert_eq!(
                pair["unreachable_path"],
                format!("{scope}/hosts[10]/server/nic0")
            );
        }
    }
}

#[test]
fn detached_n_minus_1_holds_compound_panel_routes() {
    use serde_json::Value;
    use std::fs;

    let project = tempfile::tempdir().unwrap();
    let example = common::workspace_root().join("examples/designs/lane-shuffle-800g");
    for name in ["design.v", "components.v", "constraints.tcl"] {
        fs::copy(example.join(name), project.path().join(name)).unwrap();
    }
    fs::copy(
        example.join("../../../specifications/configured/lane-shuffle-800g.json"),
        project.path().join("parts.json"),
    )
    .unwrap();
    let mut fields: Value =
        serde_json::from_slice(&fs::read(example.join("design.json")).unwrap()).unwrap();
    fields["specifications"] = serde_json::json!(["parts.json"]);
    let expected = detached_project_removals(project, fields, Some(Corruption::ClosedRoutes));
    for row in expected {
        assert_eq!(row["passed"], false);
        assert_eq!(row["details"]["switches_tested"], 24);
        assert_eq!(row["details"]["failed_switches"], 8);
        assert_eq!(row["details"]["required_domains"], 1);
        assert_eq!(row["details"]["estimated_work"], 30_400);
    }
}

#[allow(dead_code)]
#[path = "../../fabric-engine/tests/support/designer_panel.rs"]
mod designer_panel_fixture;

#[test]
fn detached_n_minus_1_rederives_manufactured_harness_legs() {
    let project = designer_panel_fixture::designer_project(include_str!(
        "../../../examples/designs/designer-shuffle/design.v"
    ));
    let source = "examples/designs/designer-shuffle/design.v";
    let fields = serde_json::from_str(include_str!(
        "../../../examples/designs/designer-shuffle/design.json"
    ))
    .unwrap();
    let expected = detached_project_removals_at(project, source, fields, Some(Corruption::Harness));
    for row in expected {
        assert_eq!(row["passed"], false);
        assert_eq!(row["details"]["switches_tested"], 10);
        assert_eq!(row["details"]["failed_switches"], 4);
        assert_eq!(row["details"]["estimated_work"], 1584);
    }
}

#[test]
fn detached_n_minus_1_rederives_a_manufactured_harness_through_a_panel() {
    let project = designer_panel_fixture::designer_project(
        &designer_panel_fixture::declared_panel_hdl(1, false),
    );
    let source = "examples/designs/designer-shuffle/design.v";
    let fields = serde_json::from_str(include_str!(
        "../../../examples/designs/designer-shuffle/design.json"
    ))
    .unwrap();
    let expected =
        detached_project_removals_at(project, source, fields, Some(Corruption::HarnessPanel));
    assert!(
        expected.iter().all(|check| check["passed"] == false),
        "{expected:?}"
    );
}

#[test]
fn detached_n_minus_1_keeps_the_first_non_nic_domain_member_on_site_to_die() {
    use std::fs;

    fn copy_files(source: &Path, target: &Path) {
        fs::create_dir_all(target).unwrap();
        for entry in fs::read_dir(source).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_dir() {
                copy_files(&entry.path(), &target.join(entry.file_name()));
            } else {
                fs::copy(entry.path(), target.join(entry.file_name())).unwrap();
            }
        }
    }

    let examples = common::workspace_root().join("examples/designs");
    for (name, corruption) in [
        ("site-to-die", Some(Corruption::CableLane)),
        ("site-to-die-fursoy", None),
    ] {
        let project = tempfile::tempdir().unwrap();
        copy_files(
            &examples.join("site-to-die"),
            &project.path().join("site-to-die"),
        );
        let design = project.path().join(name);
        if name != "site-to-die" {
            copy_files(&examples.join(name), &design);
        }
        let fields =
            serde_json::from_slice(&fs::read(design.join("design.json")).unwrap()).unwrap();
        let expected =
            detached_project_removals_at(project, &format!("{name}/design.v"), fields, corruption);
        for row in expected {
            assert_eq!(row["passed"], false);
            assert_eq!(
                row["message"],
                "required compute NIC 564848cceb5db6ee must be directly owned by a Compute"
            );
        }
    }
}

#[test]
fn detached_n_minus_1_counts_nvlink_forwarding_without_removing_it() {
    use serde_json::{json, Value};
    use std::fs;

    let project = tempfile::tempdir().unwrap();
    let example = common::workspace_root().join("examples/designs/nvl72-greenfield-fill");
    for name in ["design.v", "constraints.tcl", "specifications.json"] {
        fs::copy(example.join(name), project.path().join(name)).unwrap();
    }
    let mut fields: Value =
        serde_json::from_slice(&fs::read(example.join("design.json")).unwrap()).unwrap();
    fields["library_dirs"] = json!(["bundled:libraries/devices", "bundled:libraries/topologies"]);
    let expected = detached_project_removals(project, fields, Some(Corruption::NvlinkForwarding));
    for row in &expected {
        assert_eq!(row["details"]["required_domains"], 4);
        assert_eq!(row["details"]["switches_tested"], 32);
        assert_eq!(row["details"]["estimated_work"], 7_746_024);
    }
    assert_eq!(expected[0]["passed"], true);
    assert_eq!(expected[1]["passed"], false);
    assert_eq!(expected[1]["details"]["failed_switches"], 20);
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Corruption {
    CableLane,
    Domains,
    ClosedRoutes,
    Harness,
    HarnessPanel,
    NvlinkForwarding,
}

fn detached_switch_removals(
    design: &str,
    constraints: Option<&str>,
    corrupt: Option<Corruption>,
) -> Vec<serde_json::Value> {
    use serde_json::{json, Value};
    use std::fs;

    let project = tempfile::tempdir().unwrap();
    fs::write(project.path().join("design.v"), design).unwrap();
    let mut fields: Value = serde_json::from_str(MANIFEST).unwrap();
    if let Some(constraints) = constraints {
        fs::write(project.path().join("constraints.tcl"), constraints).unwrap();
        fields["constraints"] = json!(["constraints.tcl"]);
    }
    detached_project_removals(project, fields, corrupt)
}

fn detached_project_removals(
    project: tempfile::TempDir,
    fields: serde_json::Value,
    corrupt: Option<Corruption>,
) -> Vec<serde_json::Value> {
    detached_project_removals_at(project, "design.v", fields, corrupt)
}

fn detached_project_removals_at(
    project: tempfile::TempDir,
    source: &str,
    fields: serde_json::Value,
    corrupt: Option<Corruption>,
) -> Vec<serde_json::Value> {
    use fabric_engine::model_store::{self, Seal};
    use serde_json::{json, Value};
    use std::fs;

    let source = project.path().join(source);
    let manifest = source.with_file_name("design.json");
    fs::write(&manifest, fields.to_string()).unwrap();
    let (_tmp_archive, _seal, stored) = crate::common::build_physical_archive(&source);
    let fabric = stored.fabric().unwrap();
    if corrupt == Some(Corruption::ClosedRoutes) {
        let mut geometry = std::collections::BTreeMap::new();
        for connection in &fabric.connections {
            *geometry
                .entry((connection.segment_cable_ids.len(), connection.positions))
                .or_insert(0) += 1;
        }
        assert_eq!(geometry, [((1, 16), 16), ((3, 2), 128)].into());
    }
    if corrupt == Some(Corruption::Harness) {
        let actual: std::collections::BTreeSet<_> = fabric
            .connections
            .iter()
            .filter(|connection| {
                connection
                    .segment_cable_ids
                    .iter()
                    .any(|id| id.ends_with("/harness"))
            })
            .map(|connection| {
                assert_eq!(connection.positions, 2);
                assert_eq!(connection.segment_cable_ids.len(), 1);
                (connection.src_path.clone(), connection.dst_path.clone())
            })
            .collect();
        let expected = (0..2)
            .flat_map(|group| {
                [1, 2, 0, 3]
                    .into_iter()
                    .enumerate()
                    .map(move |(lane, host)| {
                        let prefix = format!("rack/groups[{group}]");
                        (
                            format!("{prefix}/leaf/l{lane}"),
                            format!("{prefix}/hosts[{host}]/server/nic0"),
                        )
                    })
            })
            .collect();
        assert_eq!(actual, expected);
    }
    if corrupt == Some(Corruption::HarnessPanel) {
        let realized = fabric
            .connections
            .iter()
            .find(|connection| connection.src_path == "racks[2]/rack/leaf/l0")
            .expect("the manufactured assembly and panel have a complete route");
        assert_eq!(
            realized.dst_path,
            "racks[2]/rack/pairs[2]/edge_switch/panel"
        );
        assert_eq!(realized.positions, 2);
        assert_eq!(
            realized.segment_cable_ids,
            ["racks[2]/rack/harness", "racks[2]/rack/pairs[2]/patch"]
        );
    }
    let scope = fabric_engine::native_reachability_scope_contract(&fabric).unwrap();
    let (graph, _directory) =
        fabric_verify::generators::build_graph_from_def_with_scope(&fabric, scope).unwrap();
    let (expected, _) = fabric_verify::design_validation::with_design_validation(
        fabric_verify::design_validation::DesignCheckInputs {
            fabric: &fabric,
            producer: &Default::default(),
        },
        graph,
        fabric_verify::design_validation::DesignValidationOptions {
            fabric_only_n_minus_1: true,
            fabric_only_n_minus_1_per_nic: true,
        },
        |mut report| {
            let count = report.summary().total as usize;
            let checks = report
                .page(None, count)?
                .items
                .into_iter()
                .filter(|row| [BY_DEVICE, BY_NIC].contains(&row.check.check_name()))
                .map(|row| serde_json::to_value(row.check))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(checks)
        },
    )
    .unwrap();
    assert_eq!(expected.len(), 2);
    assert_eq!(expected[0]["check_name"], BY_DEVICE);
    assert_eq!(expected[1]["check_name"], BY_NIC);

    fs::write(&manifest, fields.to_string()).unwrap();
    let saved = tempfile::tempdir().unwrap();
    let archive = saved.path().join("racks.graph");
    let built = computwin(&[
        "build",
        source.to_str().unwrap(),
        "-o",
        archive.to_str().unwrap(),
    ]);
    assert!(
        built.status.success(),
        "{}{}",
        stdout(&built),
        String::from_utf8_lossy(&built.stderr)
    );
    let trust = "trust/model.sqlite.json";
    let seal = Seal::from_json(&fs::read(archive.join(trust)).unwrap()).unwrap();
    assert!(seal.graph.is_none());

    let source_report = computwin(&[
        "validate",
        source.to_str().unwrap(),
        "--format",
        "json",
        "--checks",
        &format!("{BY_NIC},{BY_DEVICE}"),
    ]);
    project.close().unwrap();
    assert!(!source.exists());
    let artifact_bytes = ["model.sqlite", trust, "trust/authority.json"]
        .map(|name| (name, fs::read(archive.join(name)).unwrap()));

    let validate = |path: &Path, checks: &str| {
        Command::new(env!("CARGO_BIN_EXE_computwin"))
            .args([
                "validate",
                path.to_str().unwrap(),
                "--format",
                "json",
                "--checks",
                checks,
            ])
            .env_remove("RUST_LOG")
            .env("COMPUTWIN_YOSYS", "/no-source-yosys")
            .output()
            .unwrap()
    };
    let checks = format!("{BY_NIC},{BY_DEVICE}");
    for input in [&archive, &archive.join("model.sqlite")] {
        let report = validate(input, &checks);
        assert_eq!(report.status.code(), Some(1), "{}", stdout(&report));
        let actual: Value = serde_json::from_slice(&report.stdout).unwrap_or_else(|error| {
            panic!(
                "{input:?}: {error}; {}",
                String::from_utf8_lossy(&report.stderr)
            )
        });
        assert_eq!(actual["checks"], json!(expected), "{input:?}");
        assert_eq!(actual["authority"]["evidence_level"], "diagnostic_only");

        let report = validate(input, &format!("graph.,verify.,{checks}"));
        let actual: Value = serde_json::from_slice(&report.stdout).unwrap();
        let names: Vec<_> = actual["checks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["check_name"].as_str().unwrap())
            .collect();
        let position = names.iter().position(|name| *name == BY_DEVICE).unwrap();
        assert_eq!(
            &names[position - 1..=position + 2],
            &[
                "graph.uniform_degree",
                BY_DEVICE,
                BY_NIC,
                "verify.CableLengthFeasibility"
            ]
        );
    }
    assert_eq!(source_report.status.code(), Some(1));
    let actual: Value = serde_json::from_slice(&source_report.stdout)
        .unwrap_or_else(|err| panic!("{err}: {}", String::from_utf8_lossy(&source_report.stderr)));
    assert_eq!(actual["checks"], json!(expected));
    for (name, before) in artifact_bytes {
        assert_eq!(fs::read(archive.join(name)).unwrap(), before, "{name}");
    }
    if corrupt
        .filter(|kind| *kind != Corruption::HarnessPanel)
        .is_none()
    {
        return expected;
    }

    let forged = saved.path().join("forged.graph");
    fs::create_dir_all(forged.join("trust")).unwrap();
    fs::copy(
        archive.join("trust/authority.json"),
        forged.join("trust/authority.json"),
    )
    .unwrap();
    let file = forged.join("model.sqlite");
    fs::copy(archive.join("model.sqlite"), &file).unwrap();
    let mut fabricated = expected[0].clone();
    fabricated["details"]["switches_tested"] = json!(999);
    let db = rusqlite::Connection::open(&file).unwrap();
    db.execute(
        "INSERT INTO validation SELECT coalesce(max(position), -1) + 1, ? FROM validation",
        [fabricated.to_string()],
    )
    .unwrap();
    drop(db);
    let altered = model_store::physical::seal(&file).unwrap();
    fs::write(forged.join(trust), altered.to_json().unwrap()).unwrap();
    let denied = validate(&forged, &checks);
    assert!(!denied.status.success());
    assert!(denied.stdout.is_empty());
    let error = String::from_utf8_lossy(&denied.stderr);
    assert!(
        error.contains(&format!(
            "the stored report contains the opt-in finding {BY_DEVICE}"
        )),
        "{error}"
    );
    expected
}
