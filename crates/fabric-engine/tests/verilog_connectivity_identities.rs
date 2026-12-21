#![cfg(feature = "verilog")]
//! RT-ARCH-122: cross-module connections, generated instances, explicit port maps,
//! constant slice aliases and exported wrapper terminals resolve to typed native
//! identities. Dangling required ends, duplicate occupancy, incompatible modes,
//! wrong-width bindings and cross-owned exports are rejected by name.
use serde_json::Value;
use std::{collections::BTreeSet, fs, path::Path};

const FIXTURE: &str = "../../tests/fixtures/verilog/connectivity-identities";

fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join(FIXTURE);
    for name in ["design.v", "design.json", "devices.json"] {
        fs::copy(source.join(name), dir.path().join(name)).unwrap();
    }
    dir
}

fn edit_source(dir: &tempfile::TempDir, from: &str, to: &str) {
    let path = dir.path().join("design.v");
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains(from), "fixture lost {from:?}");
    fs::write(path, text.replace(from, to)).unwrap();
}

fn edit_specs(dir: &tempfile::TempDir, id: &str, edit: impl FnOnce(&mut Value)) {
    let path = dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let component = specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|c| c["id"] == id)
        .unwrap();
    edit(component);
    fs::write(path, serde_json::to_vec(&specs).unwrap()).unwrap();
}

fn compile(dir: &tempfile::TempDir) -> anyhow::Result<crate::phys::PhysicalTestBuild> {
    crate::phys::build(&dir.path().join("design.v"))
}

fn rejected(dir: &tempfile::TempDir, expected: &[&str]) -> String {
    let error = match compile(dir) {
        Ok(_) => panic!("accepted a design that must reject with one of {expected:?}"),
        Err(error) => format!("{error:#}"),
    };
    assert!(
        expected.iter().any(|needle| error.contains(needle)),
        "expected one of {expected:?}, got {error}"
    );
    error
}

fn endpoints(fabric: &fabric_model::FabricDef) -> BTreeSet<(String, [String; 2])> {
    fabric
        .connections
        .iter()
        .map(|c| {
            let mut ends = [c.src_path.clone(), c.dst_path.clone()];
            ends.sort();
            (c.cable_name.clone().expect("authored cable identity"), ends)
        })
        .collect()
}

#[test]
fn generated_exported_and_sliced_attachments_resolve_to_typed_identities() {
    let dir = project();
    let compiled = compile(&dir).unwrap_or_else(|e| panic!("fixture must lower: {e:#}"));
    let fabric = &compiled.fabric;
    // The two generated servers are distinct typed computers inside the rack.
    let computers: Vec<_> = fabric
        .computes
        .iter()
        .map(|c| {
            (
                c.path.clone(),
                c.ports.iter().map(|p| p.path.clone()).collect::<Vec<_>>(),
            )
        })
        .collect();
    assert_eq!(
        computers,
        [
            (
                "r/hosts[0]/server".to_owned(),
                vec!["r/hosts[0]/server/nic0".to_owned()]
            ),
            (
                "r/hosts[1]/server".to_owned(),
                vec!["r/hosts[1]/server/nic0".to_owned()]
            ),
        ]
    );
    assert_eq!(fabric.switches.len(), 1);
    assert_eq!(fabric.switches[0].path, "sw");
    assert_eq!(
        fabric.switches[0]
            .ports
            .iter()
            .map(|p| (p.index, p.path.as_str()))
            .collect::<Vec<_>>(),
        [(0, "sw/p0"), (1, "sw/p1"), (2, "sw/p2"), (3, "sw/p3")]
    );
    // The rack's exported terminals and the slice alias add no endpoints: each
    // cable joins the generated server NIC to the exact upper leaf port.
    assert_eq!(
        endpoints(fabric),
        BTreeSet::from([
            (
                "c0".to_owned(),
                ["r/hosts[0]/server/nic0".to_owned(), "sw/p2".to_owned()]
            ),
            (
                "c1".to_owned(),
                ["r/hosts[1]/server/nic0".to_owned(), "sw/p3".to_owned()]
            ),
        ])
    );
    for connection in &fabric.connections {
        assert_eq!(connection.positions, 2);
        assert_eq!(connection.length_nm.unwrap().nm(), 2000000000);
        assert_eq!(
            serde_json::to_value(&connection.medium).unwrap(),
            serde_json::json!("fiber")
        );
    }
    // Exactly two connector records per cable, bound to device ports, never to
    // the rack terminal or the alias wire.
    let mut bound: Vec<_> = fabric
        .connectors
        .iter()
        .map(|c| {
            c.bind_port
                .clone()
                .expect("mated connector binds a device port")
        })
        .collect();
    bound.sort();
    assert_eq!(
        bound,
        [
            "r/hosts[0]/server/nic0",
            "r/hosts[1]/server/nic0",
            "sw/p2",
            "sw/p3"
        ]
    );
    // Unused optional leaf ports stay unconnected without any invented cable.
    assert_eq!(fabric.connections.len(), 2);
    // The authored hierarchy keeps the rack as the servers' physical parent.
    let parent = |path: &str| {
        fabric
            .graph_hierarchy
            .iter()
            .find(|n| n.path == path)
            .unwrap_or_else(|| panic!("missing hierarchy node {path}"))
            .parent_path
            .clone()
    };
    assert_eq!(parent("r/hosts[0]/server"), Some("r".to_owned()));
    assert_eq!(parent("r/hosts[1]/server"), Some("r".to_owned()));
    assert_eq!(parent("r"), None);
    assert_eq!(parent("sw"), None);
    assert!(fabric.racks.iter().any(|rack| rack.id == "r"));
}

#[test]
fn dangling_required_end_rejects_by_instance() {
    let dir = project();
    edit_source(&dir, "    fiber c1(.a(r_up[1]), .b(sw_hi[1]));\n", "");
    let error = rejected(&dir, &["required physical endpoint"]);
    assert!(
        error.contains("r/hosts[1]/server/nic0") && error.contains("unconnected"),
        "{error}"
    );
    // Dropping the obligation passes HDL/spec lowering and reaches whole-network NIC coverage.
    edit_specs(&dir, "fixture.server.v1", |c| {
        c["interfaces"]["uplink"]["required"] = Value::Bool(false);
    });
    let compiled = compile(&dir).expect("optional spare NIC must pass HDL/spec lowering");
    assert!(
        compiled
            .checks
            .report
            .checks()
            .iter()
            .any(|c| c.check_name() == "E2:NicCoverage" && !c.passed),
        "uncabled NIC in a switched network must be flagged by E2:NicCoverage: {:?}",
        compiled.checks.report.checks()
    );
}

#[test]
fn duplicate_port_occupancy_rejects() {
    let dir = project();
    edit_source(
        &dir,
        "    fiber c1(.a(r_up[1]), .b(sw_hi[1]));\n",
        "    fiber c1(.a(r_up[1]), .b(sw_hi[1]));\n    fiber c2(.a(r_up[0]), .b(sw_p[0]));\n",
    );
    let error = rejected(
        &dir,
        &[
            "duplicate physical port use",
            "exactly one physical endpoint",
        ],
    );
    assert!(error.contains("c0") || error.contains("c2"), "{error}");
    // The alias form is normalized first: a second cable on an alias of the same
    // exported terminal is the same occupancy, not a new endpoint.
    let dir = project();
    edit_source(
        &dir,
        "    fiber c1(.a(r_up[1]), .b(sw_hi[1]));\n",
        "    fiber c1(.a(r_up[1]), .b(sw_hi[1]));\n    wire again;\n    assign again = r_up[0];\n    fiber c2(.a(again), .b(sw_p[0]));\n",
    );
    rejected(
        &dir,
        &[
            "duplicate physical port use",
            "exactly one physical endpoint",
        ],
    );
}

/// The only input that reaches the per-terminal occupancy check: one cable whose
/// two ends land on the same net. Each end's peer filter excludes the cable itself,
/// so both ends see exactly one device and the single-endpoint guard passes; only
/// the occupancy set can reject the second mating of the same physical port. This
/// holds for a direct net and for an exported wrapper terminal aliasing the leaf.
#[test]
fn self_looped_cable_reaches_the_occupancy_check() {
    for (from, to) in [
        (
            "fiber c1(.a(r_up[1]), .b(sw_hi[1]));",
            "fiber c1(.a(r_up[1]), .b(r_up[1]));",
        ),
        (
            "fiber c1(.a(r_up[1]), .b(sw_hi[1]));",
            "fiber c1(.a(sw_p[0]), .b(sw_p[0]));",
        ),
    ] {
        let dir = project();
        // Cable lowering precedes the required-endpoint check, so the message
        // identifies which guard rejected.
        edit_source(&dir, from, to);
        let error = match compile(&dir) {
            Ok(_) => panic!("a cable mated both ends to one physical port: {to}"),
            Err(error) => format!("{error:#}"),
        };
        assert!(
            error.contains("duplicate physical port use at"),
            "occupancy, not another guard, must reject {to}: {error}"
        );
        assert!(
            error.contains("r/hosts[1]/server/nic0") || error.contains("sw/p0"),
            "{error}"
        );
    }
}

#[test]
fn incompatible_modes_reject_without_guessing_a_rate() {
    let dir = project();
    edit_specs(&dir, "fixture.fiber.v1", |c| {
        c["modes"][0]["rate_bps"]["literal"] = serde_json::json!(400000000000u64);
    });
    let error = rejected(&dir, &["no compatible physical protocol mode"]);
    assert!(
        error.contains("cable c0") || error.contains("cable c1"),
        "{error}"
    );
    // The same fault on the device's own terminal: a NIC narrower than the cable rejects, naming it.
    let dir = project();
    edit_specs(&dir, "fixture.server.v1", |c| {
        c["modes"][0]["rate_bps"]["literal"] = serde_json::json!(25000000000u64);
    });
    let error = rejected(&dir, &["no compatible physical protocol mode"]);
    assert!(
        error.contains("cable c0") || error.contains("cable c1"),
        "{error}"
    );
    // A rack is a transparent container: its modes are inert, so narrowing them changes nothing.
    let dir = project();
    edit_specs(&dir, "fixture.rack.v1", |c| {
        c["modes"][0]["rate_bps"]["literal"] = serde_json::json!(25000000000u64);
    });
    compile(&dir).unwrap_or_else(|error| panic!("rack modes are inert: {error:#}"));
}

#[test]
fn wrong_width_binding_rejects_instead_of_truncating() {
    let dir = project();
    edit_source(
        &dir,
        "fiber c0(.a(r_up[0]), .b(sw_hi[0]));",
        "fiber c0(.a(r_up), .b(sw_hi[0]));",
    );
    rejected(&dir, &["width mismatch", "wrong-width binding"]);
    let dir = project();
    edit_source(&dir, "leaf4 sw(.p(sw_p));", "leaf4 sw(.p(sw_p[2:0]));");
    rejected(&dir, &["width mismatch", "wrong-width binding"]);
}

/// A rack no longer exports terminals: an export that names another owner's component, or one that
/// disagrees with the HDL wiring, cannot be written at all. Any terminal, interface or export on
/// a rack specification is refused, and the connections come from the wiring alone.
#[test]
fn a_rack_that_declares_terminals_is_rejected() {
    for edit in [
        (|c: &mut Value| {
            c["terminals"] = serde_json::json!([{"id":"up0","modes":["eth100"],
                "export":{"instance":["hosts[1]"],"interface":"uplink","bit":0}}]);
        }) as fn(&mut Value),
        |c| {
            c["terminals"] = serde_json::json!([{"id":"up0","modes":["eth100"],
                "export":{"instance":["sw"],"interface":"uplink","bit":0}}]);
        },
        |c| {
            c["interfaces"] = serde_json::json!({"up":{"direction":"inout","granularity":"link",
                "binding":{"kind":"fixed","terminals":["up0"]}}});
        },
    ] {
        let dir = project();
        edit_specs(&dir, "fixture.rack.v1", edit);
        let error = rejected(&dir, &["a rack declares no terminals"]);
        assert!(error.contains("fixture.rack.v1"), "{error}");
    }
}

/// A net joining two device interfaces is a logical connection only; without a
/// typed realization (cable, assembly, internal link or bus) it must fail rather
/// than become a purchased cable or a switch forwarding edge.
#[test]
fn bare_device_nets_require_a_typed_realization() {
    for (label, to) in [
        ("direct", "assign sw_hi[0] = r_up[0];"),
        (
            "alias chain",
            "wire hop; assign hop = r_up[0]; assign sw_hi[0] = hop;",
        ),
        // Two ports of one switch aliased together are not a forwarding edge.
        (
            "same switch",
            "fiber c0(.a(r_up[0]), .b(sw_hi[0])); assign sw_p[0] = sw_p[1];",
        ),
    ] {
        let dir = project();
        edit_source(&dir, "fiber c0(.a(r_up[0]), .b(sw_hi[0]));", to);
        let error = match compile(&dir) {
            Ok(compiled) => panic!(
                "{label}: bare net accepted with {} connections",
                compiled.fabric.connections.len()
            ),
            Err(error) => format!("{error:#}"),
        };
        assert!(
            error.contains(
                "bare device-interface net requires an explicit physical realization policy"
            ),
            "{label}: {error}"
        );
    }
}
