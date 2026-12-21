use fabric_engine::model_store::physical;
use fabric_engine::verilog_resolution::{ResolutionEvidence, ResolutionFailure};
use serde_json::{json, Value};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn fixture(directory: &Path, pool_size: usize, clauses: &str) {
    let stock =
        crate::common::workspace_root().join("tests/fixtures/verilog/connectivity-identities");
    let design = fs::read_to_string(stock.join("design.v"))
        .unwrap()
        .replace("[3:0]", "[1:0]")
        .replace("[3:2]", "[1:0]");
    fs::write(directory.join("design.v"), design).unwrap();
    let mut specifications: Value =
        serde_json::from_slice(&fs::read(stock.join("devices.json")).unwrap()).unwrap();
    let switch = specifications["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|component| component["kind"] == "switch")
        .unwrap();
    let terminals = switch["terminals"].as_array_mut().unwrap();
    terminals.truncate(pool_size);
    let allowed: Vec<_> = terminals
        .iter()
        .map(|terminal| terminal["id"].clone())
        .collect();
    switch["interfaces"]["p"]["binding"] = json!({"kind": "pool", "width": 2, "allowed": allowed});
    fs::write(directory.join("devices.json"), specifications.to_string()).unwrap();
    fs::write(directory.join("constraints.tcl"), clauses).unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(stock.join("design.json")).unwrap()).unwrap();
    manifest["constraints"] = json!(["constraints.tcl"]);
    fs::write(directory.join("design.json"), manifest.to_string()).unwrap();
}

fn bound(_directory: &Path) {}

fn run(root: &Path, arguments: &[&str], detached: bool) -> Output {
    let mut cli = Command::new(env!("CARGO_BIN_EXE_computwin"));
    cli.current_dir(root)
        .env_remove("RUST_LOG")
        .env("COMPUTWIN_STAGE_TIMING", "1")
        .args(arguments);
    if detached {
        cli.env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys");
    }
    cli.output().unwrap()
}

fn without_flattening(output: Output) -> Vec<u8> {
    let stages = String::from_utf8_lossy(&output.stderr);
    for boundary in [
        "flat_hdl_expand",
        "flat_fabric_construct",
        "flat_fabric_expand_full",
        "flat_fabric_expand_stored",
        "flat_fabric_view",
        "flat_model_list_placements",
    ] {
        assert!(!stages.contains(boundary), "{boundary}: {stages}");
    }
    success(output)
}

fn success(output: Output) -> Vec<u8> {
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

#[test]
fn explicit_pool_pin_rolls_over_earlier_slot_in_source_and_saved_terms() {
    let stage = tempfile::tempdir().unwrap();
    let root = stage.path();
    fixture(
        root,
        2,
        "set_property RT_PHYSICAL_PORT p0 [get_pins {sw/p[1]}]\n",
    );
    let manifest = root.join("design.json");
    let design = root.join("design.v");
    let (_archive, _seal, stored) = crate::common::build_physical_archive(&manifest);
    let resolution_val = fabric_engine::term_graph::producer_fact(&stored, "resolution")
        .unwrap()
        .unwrap();
    let resolution_ev: ResolutionEvidence = serde_json::from_value(resolution_val.clone()).unwrap();
    let choices = &resolution_ev.selected_ports;
    assert_eq!(resolution_ev.candidates.len(), 1);
    assert_eq!(resolution_ev.candidates[0].ports, *choices);
    assert_eq!(
        choices
            .iter()
            .map(|choice| (choice.position, choice.terminal.as_str(), choice.pinned))
            .collect::<Vec<_>>(),
        [(0, "p1", false), (1, "p0", true)]
    );
    let view = stored.flat_view().unwrap();
    assert_eq!(view.fabric.connections[0].dst_path.as_str(), "sw/p1");
    assert_eq!(view.fabric.connections[1].dst_path.as_str(), "sw/p0");
    let resolution = resolution_val;

    bound(root);
    let built = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .current_dir(root)
        .env("COMPUTWIN_STAGE_TIMING", "1")
        .args(["build", "design.json", "-o", "saved.graph"])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&built.stderr).contains("lower_term_track"));
    without_flattening(built);
    let graph = root.join("saved.graph/model.sqlite");
    assert!(graph.is_file(), "the build must seal terms");

    let expected_doc = crate::common::physical_archive_document(&stored);
    crate::common::assert_physical_archive_matches_document(&design, &expected_doc);
    let canonical = without_flattening(run(root, &["inspect", "design.json"], false));

    for input in ["design.v", "design.json", "devices.json", "constraints.tcl"] {
        fs::remove_file(root.join(input)).unwrap();
    }
    let saved = without_flattening(run(root, &["inspect", "saved.graph"], true));
    assert_eq!(saved, canonical);
    let detached: Value = serde_json::from_slice(&saved).unwrap();
    assert!(detached.get("expansion_budget").is_none());
    assert!(detached["instances"].as_u64().unwrap() > 1);
    assert_eq!(detached["producer_facts"]["resolution"], resolution);
    for (from, to, attached, other) in [
        ("r/hosts[0]/server/nic0", "sw/p1", "c0", "c1"),
        ("r/hosts[1]/server/nic0", "sw/p0", "c1", "c0"),
    ] {
        let trace = String::from_utf8(success(run(
            root,
            &["trace", "saved.graph", "--from", from, "--to", to],
            true,
        )))
        .unwrap();
        assert!(
            trace.contains("Logical hops: 1 (1 cable segments, 0 internal hops)")
                && trace.contains(&format!("{from} -> {to}  cable={attached}"))
                && !trace.contains(&format!("cable={other}")),
            "{trace}"
        );
    }
}

#[test]
fn invalid_authored_pool_pins_keep_flat_rejection_evidence() {
    for (clauses, diagnostic) in [
        (
            "set_property RT_PHYSICAL_PORT outside [get_pins {sw/p[1]}]\n",
            "constraints.tcl:1: RT_PHYSICAL_PORT on sw/p[1]: terminal outside is outside the declared port pool on sw/p[1]",
        ),
        (
            "set_property RT_PHYSICAL_PORT p0 [get_pins {sw/p[0]}]\n\
             set_property RT_PHYSICAL_PORT p0 [get_pins {sw/p[1]}]\n",
            "duplicate physical port use at sw/p0",
        ),
    ] {
        let stage = tempfile::tempdir().unwrap();
        let root = stage.path();
        fixture(root, 2, clauses);
        let manifest = root.join("design.json");
        bound(root);
        let scratch = tempfile::tempdir().unwrap();
        let actual =
            physical::build_archive(&manifest, scratch.path(), Default::default(), false)
                .err()
                .expect("invalid authored pool pin must fail");
        assert!(actual.to_string().ends_with(diagnostic), "{actual:#}");
        let Some(ResolutionFailure::Infeasible(candidates)) =
            actual.downcast_ref::<ResolutionFailure>()
        else {
            panic!("physical archive compiler did not establish infeasibility: {actual:#}");
        };
        assert!(!candidates.is_empty());
        let output = run(root, &["build", "design.json", "-o", "invalid.graph"], false);
        assert_eq!(output.status.code(), Some(1));
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.trim_end().ends_with(diagnostic), "{stderr}");
        assert!(!root.join("invalid.graph").exists());
    }
}

#[test]
fn authored_pin_with_two_complete_matchings_selects_the_first_feasible_assignment() {
    let pin = "set_property RT_PHYSICAL_PORT p0 [get_pins {sw/p[1]}]\n";
    let alternative = "set_property RT_PHYSICAL_PORT p2 [get_pins {sw/p[0]}]\n";
    for (clauses, expected) in [
        (pin.to_owned(), "p1"),
        (format!("{pin}{alternative}"), "p2"),
    ] {
        let stage = tempfile::tempdir().unwrap();
        let root = stage.path();
        fixture(root, 3, &clauses);
        let manifest = root.join("design.json");
        let (_archive, _seal, stored) = crate::common::build_physical_archive(&manifest);
        let resolution_val = fabric_engine::term_graph::producer_fact(&stored, "resolution")
            .unwrap()
            .unwrap();
        let resolution_ev: ResolutionEvidence =
            serde_json::from_value(resolution_val.clone()).unwrap();
        assert_eq!(resolution_ev.selected_ports[0].terminal, expected);
        assert_eq!(resolution_ev.selected_ports[1].terminal, "p0");
        let view = stored.flat_view().unwrap();
        assert_eq!(
            view.fabric.connections[0].dst_path.as_str(),
            format!("sw/{expected}")
        );
        assert_eq!(view.fabric.connections[1].dst_path.as_str(), "sw/p0");

        bound(root);
        without_flattening(run(
            root,
            &["build", "design.json", "-o", "saved.graph"],
            false,
        ));
        for input in ["design.v", "design.json", "devices.json", "constraints.tcl"] {
            fs::remove_file(root.join(input)).unwrap();
        }
        let saved = without_flattening(run(root, &["inspect", "saved.graph/model.sqlite"], true));
        let saved: Value = serde_json::from_slice(&saved).unwrap();
        assert_eq!(saved["producer_facts"]["resolution"], resolution_val);

        for (host, port, cable) in [(0, expected, "c0"), (1, "p0", "c1")] {
            let from = format!("r/hosts[{host}]/server/nic0");
            let to = format!("sw/{port}");
            let trace = String::from_utf8(without_flattening(run(
                root,
                &["trace", "saved.graph", "--from", &from, "--to", &to],
                true,
            )))
            .unwrap();
            assert!(
                trace.contains("Logical hops: 1 (1 cable segments, 0 internal hops)"),
                "{trace}"
            );
            assert!(
                trace.contains(&format!("{from} -> {to}  cable={cable}")),
                "{trace}"
            );
        }
    }
}
