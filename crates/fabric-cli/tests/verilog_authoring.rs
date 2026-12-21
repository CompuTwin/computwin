//! Production authoring journeys through real HDL elaboration and native validation.
use fabric_engine::model_store::{self, Seal, StoredModel, MODEL_FILE, SEAL_FILE};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct/design.v")
}
fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}

fn source_inspect_error(design: &Path) -> String {
    let output = cli()
        .env_remove("RUST_LOG")
        .arg("inspect")
        .arg(design)
        .output()
        .unwrap();
    assert!(!output.status.success() && output.stdout.is_empty());
    String::from_utf8(output.stderr).unwrap()
}

fn stored(graph: &Path) -> (StoredModel, Seal) {
    let seal = Seal::from_json(&fs::read(graph.join(SEAL_FILE)).unwrap()).unwrap();
    let model = model_store::read_sealed(&graph.join(MODEL_FILE), &seal).unwrap();
    (model, seal)
}

fn copy_fixture(project: &Path) -> PathBuf {
    let source = fixture();
    fs::create_dir(project).unwrap();
    for name in ["design.v", "design.json", "devices.json"] {
        fs::copy(source.with_file_name(name), project.join(name)).unwrap();
    }
    project.join("design.v")
}

#[test]
#[cfg(unix)]
fn no_constraint_scripts_compile_without_tcl_or_claimed_tcl_execution() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("system.graph");
    let marker = dir.path().join("tcl-was-invoked");
    let sentinel = dir.path().join("tclsh");
    fs::write(
        &sentinel,
        "#!/bin/sh\nprintf invoked > \"$COMPUTWIN_TEST_TCL_MARKER\"\nexit 99\n",
    )
    .unwrap();
    fs::set_permissions(&sentinel, fs::Permissions::from_mode(0o755)).unwrap();
    // Retain ordinary launcher utilities while making Tcl unavailable only in
    // this child. A marker proves the unused interpreter was never invoked.
    let original_path = std::env::var_os("PATH").unwrap_or_default();
    let path = std::env::join_paths(
        std::iter::once(dir.path().to_path_buf()).chain(std::env::split_paths(&original_path)),
    )
    .unwrap();
    let built = cli()
        .env("PATH", &path)
        .env("COMPUTWIN_TEST_TCL_MARKER", &marker)
        .arg("build")
        .arg(fixture())
        .arg("-o")
        .arg(&output)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    assert!(
        !marker.exists(),
        "a project without constraints invoked Tcl"
    );
    let (model, _) = stored(&output);
    assert!(model
        .sources
        .iter()
        .all(|source| !source.path.ends_with(".tcl")));
    let inspection = cli()
        .env("PATH", &path)
        .env("COMPUTWIN_TEST_TCL_MARKER", &marker)
        .arg("inspect")
        .arg(fixture())
        .output()
        .unwrap();
    assert!(inspection.status.success(), "{inspection:?}");
    assert!(!marker.exists());
    let source: serde_json::Value = serde_json::from_slice(&inspection.stdout).unwrap();
    assert!(source["sources"]
        .as_array()
        .unwrap()
        .iter()
        .all(|input| input["kind"] != "constraint"));
    let archive = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::build_archive(
        &fixture(),
        archive.path(),
        Default::default(),
        false,
    )
    .unwrap();
    let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    let projected = fabric_engine::model_store::physical::load_primary(&db).unwrap();
    assert!(!projected.has_constraint_declarations());
    assert!(projected.sources.iter().all(|s| s.kind != "constraint"));
}
#[test]
fn build_verilog_publishes_graph_and_language_independent_system_model() {
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("system.graph");
    let built = cli()
        .arg("build")
        .arg(fixture())
        .arg("-o")
        .arg(&output)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let (model, seal) = stored(&output);
    assert!(seal.graph.is_none());
    assert!(model
        .component_tables()
        .unwrap()
        .components
        .contains_key("left"));
    assert_eq!(
        model.fabric().unwrap().connections[0].cable_name.as_deref(),
        Some("cable")
    );
    assert_eq!(model.sources.len(), 3);
    let info = cli().arg("info").arg(&output).output().unwrap();
    assert!(info.status.success(), "{info:?}");
    assert!(String::from_utf8_lossy(&info.stdout).contains("Switch tiers:\n  none"));
}

#[test]
fn validate_json_and_inspect_persisted_model_do_not_require_client_hdl() {
    let checked = cli()
        .arg("validate")
        .arg(fixture())
        .args(["--format", "json"])
        .output()
        .unwrap();
    assert!(
        checked.status.success(),
        "{}",
        String::from_utf8_lossy(&checked.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&checked.stdout).unwrap();
    assert_eq!(report["passed"], true);
    assert_eq!(report["authority"]["evidence_level"], "diagnostic_only");
    let dir = tempfile::tempdir().unwrap();
    let graph = dir.path().join("system.graph");
    let built = cli()
        .arg("build")
        .arg(fixture().with_file_name("design.json"))
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let inspected = cli()
        .env("COMPUTWIN_YOSYS", "/does/not/exist")
        .arg("inspect")
        .arg(&graph)
        .output()
        .unwrap();
    assert!(
        inspected.status.success(),
        "{}",
        String::from_utf8_lossy(&inspected.stderr)
    );
    let model: serde_json::Value = serde_json::from_slice(&inspected.stdout).unwrap();
    let (stored, seal) = stored(&graph);
    assert_eq!(model["format"], "computwin.model.v1");
    assert_eq!(model["model_id"], seal.model_id);
    assert!(seal.graph.is_none());
    assert!(model["graph"].is_null());
    assert_eq!(
        stored.fabric().unwrap().connections[0]
            .length_nm
            .unwrap()
            .nm(),
        1_000_000_000
    );
    fs::write(graph.join(MODEL_FILE), b"{}").unwrap();
    let tampered = cli().arg("inspect").arg(&graph).output().unwrap();
    assert!(!tampered.status.success());
    assert!(String::from_utf8_lossy(&tampered.stderr).contains("integrity mismatch"));
}

#[test]
fn inspect_explicit_sealed_system_model_is_source_free_and_fail_closed() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project");
    let design = copy_fixture(&project);
    let graph = dir.path().join("system.graph");
    let built = cli()
        .arg("build")
        .arg(&design)
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );

    fs::remove_dir_all(project).unwrap();
    let model_path = graph.join(MODEL_FILE);
    let seal_path = graph.join(SEAL_FILE);
    let model_bytes = fs::read(&model_path).unwrap();
    let seal_bytes = fs::read(&seal_path).unwrap();
    let directory = cli().arg("inspect").arg(&graph).output().unwrap();
    assert!(
        directory.status.success(),
        "{}",
        String::from_utf8_lossy(&directory.stderr)
    );

    let explicit = cli()
        .env("COMPUTWIN_YOSYS", "/does/not/exist")
        .arg("inspect")
        .arg(&model_path)
        .output()
        .unwrap();
    assert!(
        explicit.status.success(),
        "explicit sealed model must not enter authoring dispatch\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&explicit.stdout),
        String::from_utf8_lossy(&explicit.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&explicit.stdout).unwrap(),
        serde_json::from_slice::<serde_json::Value>(&directory.stdout).unwrap()
    );

    fs::write(&model_path, b"{}").unwrap();
    let corrupt_model = cli().arg("inspect").arg(&model_path).output().unwrap();
    assert!(!corrupt_model.status.success());
    assert!(String::from_utf8_lossy(&corrupt_model.stderr).contains("integrity mismatch"));

    fs::write(&model_path, &model_bytes).unwrap();
    fs::write(&seal_path, b"{}").unwrap();
    let corrupt_seal = cli().arg("inspect").arg(&model_path).output().unwrap();
    assert!(!corrupt_seal.status.success());
    assert!(String::from_utf8_lossy(&corrupt_seal.stderr).contains("read the model seal"));

    fs::write(&seal_path, &seal_bytes).unwrap();
    fs::remove_file(&seal_path).unwrap();
    let missing_seal = cli().arg("inspect").arg(&model_path).output().unwrap();
    assert!(!missing_seal.status.success());
    assert!(String::from_utf8_lossy(&missing_seal.stderr)
        .contains("inspect input has no model integrity seal"));
    fs::write(&seal_path, &seal_bytes).unwrap();
    let restored = cli()
        .env("COMPUTWIN_YOSYS", "/does/not/exist")
        .arg("inspect")
        .arg(&model_path)
        .output()
        .unwrap();
    assert!(restored.status.success(), "{restored:?}");
    assert_eq!(restored.stdout, explicit.stdout);
}

#[test]
fn invalid_source_and_unsupported_flags_cannot_publish_a_model() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["design.v", "design.json", "devices.json"] {
        fs::copy(fixture().with_file_name(name), dir.path().join(name)).unwrap();
    }
    let output = dir.path().join("invalid.graph");
    fs::write(
        dir.path().join("design.v"),
        "module design; missing_component broken(); endmodule",
    )
    .unwrap();
    let invalid = cli()
        .arg("build")
        .arg(dir.path().join("design.v"))
        .arg("-o")
        .arg(&output)
        .output()
        .unwrap();
    assert!(!invalid.status.success());
    assert!(!output.exists());
    // RT-ARCH-379: `--require-checked` is supported for native builds (see
    // native_checked_certificate.rs); only the unchecked escape hatches stay refused.
    for flag in ["--skip-validation", "--debug-mate-keys"] {
        let result = cli()
            .arg("build")
            .arg(fixture())
            .arg("-o")
            .arg(&output)
            .arg(flag)
            .output()
            .unwrap();
        assert!(
            !result.status.success(),
            "unsupported flag {flag} silently accepted"
        );
        assert!(!output.exists());
    }
}

#[test]
fn rebuilding_an_owned_verilog_output_replaces_the_entire_artifact() {
    let dir = tempfile::tempdir().unwrap();
    let graph = dir.path().join("system.graph");
    for _ in 0..2 {
        let result = cli()
            .arg("build")
            .arg(fixture())
            .arg("-o")
            .arg(&graph)
            .arg("--emit-evidence")
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
    assert!(graph.join("elaboration-evidence.json").is_file());
    let value: serde_json::Value =
        serde_json::from_slice(&fs::read(graph.join("trust/authority.json")).unwrap()).unwrap();
    assert_eq!(value["evidence_level"], "diagnostic_only");
}

#[test]
fn rebuilding_checked_graph_preserves_foreign_files_and_replaces_only_owned_graph() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let design = root.join("examples/designs/minimal-leaf-spine/design.v");
    let dir = tempfile::tempdir().unwrap();
    let graph = dir.path().join("checked.graph");
    let build = |emit_evidence| {
        let mut command = cli();
        command
            .arg("build")
            .arg(&design)
            .arg("-o")
            .arg(&graph)
            .arg("--require-checked");
        if emit_evidence {
            command.arg("--emit-evidence");
        }
        command.output().unwrap()
    };
    let first = build(true);
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let evidence = graph.join("elaboration-evidence.json");
    assert!(evidence.is_file());
    let certificate = graph.join("trust/native-design.json");
    assert!(certificate.is_file());

    let second = build(false);
    assert!(
        second.status.success(),
        "{}",
        String::from_utf8_lossy(&second.stderr)
    );
    assert!(
        !evidence.exists(),
        "the rebuild left stale elaboration evidence"
    );
    assert!(certificate.is_file());
    let model_path = graph.join(MODEL_FILE);
    let (model, seal) = stored(&graph);
    let inspect = |input: &Path| {
        let output = cli()
            .env("COMPUTWIN_YOSYS", "/does/not/exist")
            .arg("inspect")
            .arg(input)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()
    };
    let explicit = inspect(&model_path);
    assert_eq!(explicit, inspect(&graph));
    assert_eq!(explicit["model_id"], seal.model_id);
    assert_eq!(explicit["evidence_level"], model.evidence_level);
    let validated = cli()
        .env("COMPUTWIN_YOSYS", "/does/not/exist")
        .arg("validate")
        .arg(&graph)
        .args(["--require-checked", "--format", "json"])
        .output()
        .unwrap();
    assert!(validated.status.success(), "{validated:?}");
    let verdict: serde_json::Value = serde_json::from_slice(&validated.stdout).unwrap();
    assert_eq!(verdict["authority"]["evidence_level"], "checked");
    assert_eq!(verdict["authority"]["policy_satisfied"], true);

    let foreign = graph.join("trust/foreign.txt");
    fs::write(&foreign, b"keep foreign bytes").unwrap();
    let protected = [
        model_path,
        graph.join(SEAL_FILE),
        certificate,
        graph.join("trust/authority.json"),
        foreign,
    ];
    let before = protected.each_ref().map(|path| fs::read(path).unwrap());
    let rejected = build(false);
    assert!(!rejected.status.success());
    let error = String::from_utf8_lossy(&rejected.stderr);
    assert!(
        error.contains("unrecognized entry") && error.contains("trust/foreign.txt"),
        "{error}"
    );
    for (path, bytes) in protected.iter().zip(before) {
        assert_eq!(fs::read(path).unwrap(), bytes, "{}", path.display());
    }
}

/// RT-ARCH-771: live inspection and the sealed model agree on evidence and bound facts.
#[test]
fn inspect_source_and_built_graph_agree_on_the_bound_facts() {
    let dir = tempfile::tempdir().unwrap();
    let graph = dir.path().join("system.graph");
    let built = cli()
        .arg("build")
        .arg(fixture())
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap();
    assert!(built.status.success(), "{built:?}");
    let inspect = |input: &std::path::Path| {
        let output = cli().arg("inspect").arg(input).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()
    };
    let canonical_source = inspect(&fixture());
    let persisted = inspect(&graph);
    assert_eq!(canonical_source, persisted);
    let flat_expected = flat_source_document(&fixture());
    let loaded = assert_source_matches_flat(&fixture(), &flat_expected);
    let (model, seal) = stored(&graph);
    assert_eq!(persisted["model_id"], seal.model_id);
    assert!(persisted["graph"].is_null());
    assert!(seal.graph.is_none());
    assert_eq!(persisted["evidence_level"], "diagnostic_only");
    let bindings = model.component_tables().unwrap();
    assert_eq!(
        loaded.component_tables().unwrap().components,
        bindings.components
    );
    assert_eq!(
        loaded.component_tables().unwrap().component_bindings,
        bindings.component_bindings
    );
    let source_evidence = fabric_engine::term_graph::producer_fact(&model, "evidence")
        .unwrap()
        .unwrap();
    let source_inputs = source_evidence["inputs"].as_array().unwrap();
    let model_inputs = persisted["sources"].as_array().unwrap();
    assert_eq!(source_inputs.len(), model_inputs.len());
    for (source, model) in source_inputs.iter().zip(model_inputs) {
        assert_eq!(source["path"], model["path"]);
        assert_eq!(source["sha256"], model["sha256"]);
    }
    assert_eq!(
        flat_expected["fabric"]["connections"],
        serde_json::to_value(model.fabric().unwrap().connections).unwrap()
    );
}

fn physical_source_document_of(
    path: &Path,
) -> (
    fabric_engine::model_store::Seal,
    fabric_engine::model_store::StoredModel,
    serde_json::Value,
) {
    use fabric_engine::term_graph::producer_fact;
    use serde_json::json;

    let (_archive, seal, stored) = crate::common::build_physical_archive(path);
    let project = fabric_verilog::project::Project::load(path).unwrap();
    let constraints = match fabric_verilog::elaborate::Elaborator::default()
        .elaborate(&project, &Default::default())
    {
        Ok(elaborated) => serde_json::to_value(
            fabric_engine::verilog_constraints::prepare(&project, &elaborated, &Default::default())
                .unwrap(),
        )
        .unwrap(),
        Err(_) => producer_fact(&stored, "constraints")
            .ok()
            .flatten()
            .unwrap_or_else(|| json!({})),
    };
    let mut doc = crate::common::physical_archive_document(&stored);
    doc["format"] = json!(fabric_engine::model_store::physical::FORMAT);
    doc["constraints"] = constraints;
    doc["link_configurations"] = producer_fact(&stored, "link_configurations")
        .ok()
        .flatten()
        .unwrap_or_else(|| json!([]));
    doc["hop_constraints"] = producer_fact(&stored, "hop_constraints")
        .ok()
        .flatten()
        .unwrap_or_else(|| json!({}));
    (seal, stored, doc)
}

fn assert_source_matches_flat(
    path: &Path,
    expected: &serde_json::Value,
) -> fabric_engine::model_store::StoredModel {
    let (seal, stored, actual) = physical_source_document_of(path);
    crate::common::assert_source_anchor_rebuilds(path, &seal);
    assert_eq!(actual, *expected, "{}", path.display());
    stored
}

fn flat_source_document(path: &Path) -> serde_json::Value {
    physical_source_document_of(path).2
}

fn copy_inspection_inputs(source: &Path, project: &Path, document: &serde_json::Value) {
    fs::create_dir_all(project).unwrap();
    for input in document["evidence"]["inputs"].as_array().unwrap() {
        let relative = input["path"].as_str().unwrap();
        let destination = project.join(relative);
        fs::create_dir_all(destination.parent().unwrap()).unwrap();
        fs::copy(source.join(relative), destination).unwrap();
    }
}

#[test]
fn source_rejects_an_overlapping_plane_terminal_before_isolation() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs/onboarding-rack-elevation");
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("examples/designs/overlapping-planes");
    let baseline = flat_source_document(&source.join("design.v"));
    copy_inspection_inputs(&source, &project, &baseline);
    let tcl = project.join("constraints.tcl");
    let text = fs::read_to_string(&tcl).unwrap();
    let membership = "set_property RT_REACHABILITY_TERMINALS $members $domain";
    assert_eq!(text.matches(membership).count(), 1);
    let overlap=format!("if {{$p == 0}} {{set first_members $members}}\n    if {{$p == 1}} {{set members $first_members}}\n    {membership}");
    fs::write(&tcl, text.replace(membership, &overlap)).unwrap();
    let manifest = project.join("design.json");
    let message = "Builder error: invalid or overlapping reachability terminal DC/HALL/rows[0]/row/racks[0]/rack/nodes[0]/node/nic0 in domain:plane1";
    let expected = format!("Error: {message}\n");
    assert_eq!(source_inspect_error(&manifest), expected);
    let input: serde_json::Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    fs::write(&manifest, serde_json::to_vec(&input).unwrap()).unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let terms = fabric_engine::model_store::physical::build_archive(
        &manifest,
        scratch.path(),
        Default::default(),
        false,
    )
    .err()
    .expect("the physical archive compiler must reject overlapping domains");
    assert!(matches!(
        terms.downcast_ref::<fabric_graph::GraphError>(),
        Some(fabric_graph::GraphError::BuilderError(_))
    ));
    assert_eq!(terms.to_string(), message);
    assert_eq!(source_inspect_error(&manifest), expected);
}

#[test]
fn source_inspect_preserves_authored_facility_pathways_and_trunk_weights() {
    let name = "facility-evolution-05_segment_limited_split";
    let stock = crate::common::workspace_root()
        .join("examples/designs")
        .join(name);
    let stage = tempfile::tempdir().unwrap();
    let project = stage.path().join("examples/designs").join(name);
    let expected = flat_source_document(&stock.join("design.json"));
    copy_inspection_inputs(&stock, &project, &expected);
    let manifest = project.join("design.json");
    let design = project.join("design.v");
    let fabric = &expected["fabric"];
    assert!(!fabric["facility"]["obstacles"]
        .as_array()
        .unwrap()
        .is_empty());
    assert_eq!(fabric["pathways"].as_array().unwrap().len(), 2);
    assert_eq!(fabric["route_policies"].as_array().unwrap().len(), 1);
    assert_eq!(fabric["trunk_overrides"][0]["weight_kg_per_m"], 3.2);
    for entry in [&manifest, &design] {
        assert_source_matches_flat(entry, &expected);
    }
}

#[test]
fn source_inspect_preserves_the_four_plane_rack_elevation_contract() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs/onboarding-rack-elevation");
    let expected = flat_source_document(&root.join("design.v"));
    let dir = tempfile::tempdir().unwrap();
    let project = dir
        .path()
        .join("examples/designs/onboarding-rack-elevation");
    copy_inspection_inputs(&root, &project, &expected);
    let design = project.join("design.v");
    let manifest = project.join("design.json");
    let topology = &expected["fabric"]["internal_topology"];
    assert_eq!(topology["device_forwarding"].as_array().unwrap().len(), 8);
    assert_eq!(topology["logical_links"].as_array().unwrap().len(), 256);
    assert_eq!(
        topology["required_nvlink_ports"].as_array().unwrap().len(),
        512
    );
    assert_eq!(
        expected["hierarchy_context"]["modeled_scopes"]
            .as_array()
            .unwrap()
            .len(),
        364
    );
    let contracts = &expected["isolation_constraints"]["contracts"];
    assert_eq!(contracts[0]["contract"], "independent_planes");
    assert_eq!(
        expected["constraints"]["planes"].as_object().unwrap().len(),
        4
    );
    let loaded = assert_source_matches_flat(&design, &expected);
    assert!(loaded.instances > 1);
    assert_source_matches_flat(&manifest, &expected);
}

#[test]
fn source_inspect_preserves_device_owned_numa_topology_from_the_normalized_model() {
    let dir = tempfile::tempdir().unwrap();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let designs = repo.join("examples/designs");
    let projects = dir.path().join("examples/designs");
    fs::create_dir_all(&projects).unwrap();
    for input in [
        "libraries/devices/machine_templates.v",
        "specifications/configured/machine-templates.json",
    ] {
        let destination = dir.path().join(input);
        fs::create_dir_all(destination.parent().unwrap()).unwrap();
        fs::copy(repo.join(input), destination).unwrap();
    }
    for (name, owner, template) in [
        ("numa", "host", "configured.numa.contiguous.v1"),
        ("numa-interleaved", "host", "configured.numa.interleaved.v1"),
        (
            "fill-in-cpu-node",
            "Lab/FillIn/machine/host",
            "configured.fill-in.cpu-node.v1",
        ),
    ] {
        let project = projects.join(name);
        fs::create_dir(&project).unwrap();
        for file in ["design.v", "design.json"] {
            fs::copy(designs.join(name).join(file), project.join(file)).unwrap();
        }
        if name == "numa" {
            for file in ["components.v", "specifications.json"] {
                fs::copy(designs.join(name).join(file), project.join(file)).unwrap();
            }
        }
        let design = project.join("design.v");
        let manifest = project.join("design.json");
        let expected = flat_source_document(&design);
        let topo = &expected["fabric"]["internal_topology"]["instances"][0];
        assert_eq!(topo["owner_path"], owner);
        assert_eq!(topo["template"], template);
        assert_eq!(topo["topology"]["components"].as_array().unwrap().len(), 17);
        assert_eq!(
            topo["bindings"][0]["fabric_port_path"],
            format!("{owner}/nic0")
        );
        assert_eq!(expected["components"].as_object().unwrap().len(), 18);
        let loaded = assert_source_matches_flat(&design, &expected);
        assert!(loaded.instances > 1);
        assert_source_matches_flat(&manifest, &expected);
    }
}

fn build_saved_inspection_archive(source: &Path, archive: &Path) {
    let output = cli()
        .arg("build")
        .arg(source)
        .arg("-o")
        .arg(archive)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let seal = Seal::from_json(&fs::read(archive.join(SEAL_FILE)).unwrap()).unwrap();
    assert!(seal.graph.is_none());
    assert!(!archive.join("meta.json").exists());
}

fn verify_saved_inspection_replay(source: &Path, archive: &Path) {
    let output = cli()
        .arg("validate")
        .arg(archive)
        .arg("--sources")
        .arg(source)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn saved_inspection_without_authoring(operand: &Path) -> serde_json::Value {
    read_public_inspection(
        cli().env("COMPUTWIN_YOSYS", "/nonexistent/source-retired"),
        operand,
    )
}

/// Change only the selected evidence and give the resulting physical snapshot a valid seal.
fn reseal_physical(archive: &Path, altered: &Path, change: impl FnOnce(&rusqlite::Connection)) {
    let file = altered.join(MODEL_FILE);
    let seal_path = altered.join(SEAL_FILE);
    fs::create_dir_all(seal_path.parent().unwrap()).unwrap();
    fs::copy(archive.join(MODEL_FILE), &file).unwrap();
    let db = rusqlite::Connection::open(&file).unwrap();
    change(&db);
    drop(db);
    let seal = model_store::physical::seal(&file).unwrap();
    fs::write(seal_path, seal.to_json().unwrap()).unwrap();
}

fn reseal_selector_change(archive: &Path, altered: &Path, query: &str, member: &str) {
    reseal_physical(archive, altered, |db| {
        assert!(db.execute(query, [member]).unwrap() > 0);
    });
}

fn change_evaluation(db: &rusqlite::Connection, edit: impl FnOnce(&mut serde_json::Value)) {
    let text: String = db
        .query_row(
            "select result from assessment where name='constraint_evaluation'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let mut value = serde_json::from_str(&text).unwrap();
    edit(&mut value);
    assert_eq!(
        db.execute(
            "update assessment set result=? where name='constraint_evaluation'",
            [value.to_string()]
        )
        .unwrap(),
        1
    );
}

const REMOVE_SELECTED_WIRE: &str = "update definition_assessment
    set result=json_remove(result, ?1)
    where name='constrained_net_bindings' and json_type(result, ?1) is not null";

fn assert_resealed_inspection_rejected(archive: &Path, diagnostic: &str) {
    for operand in [archive, &archive.join(MODEL_FILE)] {
        let output = cli()
            .env("COMPUTWIN_YOSYS", "/nonexistent/source-retired")
            .arg("inspect")
            .arg(operand)
            .output()
            .unwrap();
        assert!(
            !output.status.success() && output.stdout.is_empty(),
            "{}",
            operand.display()
        );
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(error.contains(diagnostic), "{error}");
    }
}

fn read_public_inspection(command: &mut Command, operand: &Path) -> serde_json::Value {
    let output = command.arg("inspect").arg(operand).output().unwrap();
    assert!(
        output.status.success(),
        "inspect {}: {}",
        operand.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn assert_saved_ranked_hierarchy(report: &serde_json::Value, flat: &serde_json::Value) {
    use fabric_model::normalized::{absolutize_str, Table};
    use fabric_verilog::identity::{cell_segments, elaborated_local_name, HierarchyPath};
    use serde_json::{json, Value};
    use std::collections::BTreeMap;

    assert_eq!(
        report["producer_facts"]["hierarchy_context"],
        json!({"$ref":"#/terms"})
    );
    assert!(report["producer_facts_unavailable"]["hierarchy_context"].is_null());
    let terms = &report["terms"];
    let definitions = terms["definitions"].as_object().unwrap();
    let mut pending = vec![(
        terms["root_term"].as_u64().unwrap(),
        HierarchyPath::default(),
    )];
    let mut paths = BTreeMap::new();
    let mut rows = Vec::new();
    while let Some((term, path)) = pending.pop() {
        let definition = &definitions[&term.to_string()];
        let owner = path.canonical();
        assert!(paths.insert(owner.clone(), path.clone()).is_none());
        assert!(definition["variant_of"].is_null());
        for cell in definition["cells"].as_array().unwrap() {
            let child = cell_segments(cell["name"].as_str().unwrap()).unwrap();
            pending.push((cell["term"].as_u64().unwrap(), path.joined(&child)));
        }
        if let Some(local) = definition["rows"][Table::GraphHierarchy.name()].as_object() {
            for row in local.values() {
                let kind = row["kind"].clone();
                let path = absolutize_str(row["path"].as_str().unwrap(), &owner);
                let parent = row["parent_path"]
                    .as_str()
                    .map(|parent| absolutize_str(parent, &owner));
                rows.push((path, parent, kind, row["local_id"].clone()));
            }
        }
    }
    let expected = &flat["hierarchy_context"];
    assert_eq!(expected["row_scopes"], json!({}));
    assert_eq!(expected["hierarchy"], json!({}));
    let modeled = rows
        .iter()
        .map(|(name, _, _, id)| {
            let path = &paths[name];
            let local_id = elaborated_local_name(&path.0).unwrap();
            assert_eq!(id, &json!(local_id));
            (name.clone(), json!({"path": path, "local_id": local_id}))
        })
        .collect::<BTreeMap<_, _>>();
    let expected_modeled = expected["modeled_scopes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|scope| {
            let path: HierarchyPath = serde_json::from_value(scope["path"].clone()).unwrap();
            (path.canonical(), scope.clone())
        })
        .collect::<BTreeMap<_, _>>();
    assert_eq!(modeled, expected_modeled);

    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for (name, parent, _, _) in &rows {
        groups.entry(parent).or_default().push(name);
    }
    let mut order = BTreeMap::new();
    for siblings in groups.values_mut() {
        siblings.sort_by_key(|name| &paths[*name]);
        for (sibling_order, name) in siblings.iter().enumerate() {
            order.insert(
                (*name).clone(),
                json!({"sibling_order": sibling_order, "provenance":{"kind":"selected"}}),
            );
        }
    }
    assert_eq!(json!(order), expected["sibling_order"]);

    let expected_rows = flat["fabric"]["graph_hierarchy"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["path"].as_str().unwrap().to_owned(),
                row["parent_path"].as_str().map(str::to_owned),
                row["kind"].clone(),
                row["local_id"].clone(),
            )
        })
        .collect::<Vec<_>>();
    let by_path = |values: Vec<(String, Option<String>, Value, Value)>| {
        values
            .into_iter()
            .map(|(path, parent, kind, id)| (path, (parent, kind, id)))
            .collect::<BTreeMap<_, _>>()
    };
    assert_eq!(by_path(rows), by_path(expected_rows));
}

#[test]
fn saved_inspect_rt1046_keeps_ranked_device_and_hierarchy_facts() {
    let project_root = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let relative = Path::new("examples/designs/rack-to-chip-ranked");
    let original = repo.join(relative);
    let project = project_root.path().join(relative);
    let source = project.join("design.v");
    let original_document = flat_source_document(&original.join("design.v"));
    copy_inspection_inputs(&original, &project, &original_document);
    let expected = flat_source_document(&source);
    assert_eq!(
        expected["device_preference_assessments"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        expected["resolution"]["candidates"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(!expected["hierarchy_context"]["modeled_scopes"]
        .as_array()
        .unwrap()
        .is_empty());

    let archive = workspace.path().join("ranked.graph");
    build_saved_inspection_archive(&source, &archive);
    project_root.close().unwrap();
    for operand in [&archive, &archive.join(MODEL_FILE)] {
        let report = saved_inspection_without_authoring(operand);
        assert_saved_ranked_hierarchy(&report, &expected);
        for fact in ["device_preference_assessments", "resolution"] {
            assert!(report["producer_facts_unavailable"][fact].is_null());
            assert_eq!(
                report["producer_facts"][fact], expected[fact],
                "{fact} on {operand:?}: {}",
                report["producer_facts_unavailable"][fact]
            );
        }
    }
}

#[test]
fn saved_inspect_rt1046_keeps_root_and_block_local_constrained_cables() {
    use serde_json::json;
    let source_root = tempfile::tempdir().unwrap();
    let outputs = tempfile::tempdir().unwrap();
    let source = copy_fixture(&source_root.path().join("source"));
    let manifest = source.with_file_name("design.json");
    let mut project: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    project["constraints"] = json!(["constraints.tcl"]);
    fs::write(&manifest, serde_json::to_vec(&project).unwrap()).unwrap();
    let pair = fs::read_to_string(&source).unwrap().replace("module design;", "module pair;").replace(
        "wire left_end, right_end;",
        "wire left_end, right_end; wire [9:8] bus; assign bus[9] = left_end; assign bus[8] = right_end;",
    );
    fs::write(
        &source,
        format!("{pair}\nmodule design; pair a(); pair b(); endmodule\n"),
    )
    .unwrap();
    let constraint_text = "\
create_network_domain a
set_property RT_REACHABILITY_TERMINALS [concat [get_pins a/left/uplink] [get_pins a/right/uplink]] [get_domains a]
create_network_domain b
set_property RT_REACHABILITY_TERMINALS [concat [get_pins b/left/uplink] [get_pins b/right/uplink]] [get_domains b]
set_property RT_MAX_LENGTH_MM 100000 [get_nets b/right_end]
current_block pair {
    set_property RT_MAX_LENGTH_MM 100000 [get_nets left_end]
    set_property RT_MAX_LENGTH_MM 100000 [get_nets {bus[9]}]
}";
    let constraints = source.with_file_name("constraints.tcl");
    fs::write(&constraints, constraint_text).unwrap();
    let expected = flat_source_document(&source);
    assert_eq!(
        expected["constrained_net_cables"]["root"],
        json!({"b/right_end":["b/cable"]})
    );
    assert_eq!(
        expected["constrained_net_cables"]["blocks"]
            .as_object()
            .unwrap()
            .values()
            .next()
            .unwrap(),
        &json!({"bus[9]":["cable"], "left_end":["cable"]})
    );

    let archive = outputs.path().join("nets.graph");
    build_saved_inspection_archive(&source, &archive);
    verify_saved_inspection_replay(&source, &archive);
    fs::write(
        &constraints,
        constraint_text.split("current_block").next().unwrap(),
    )
    .unwrap();
    let root_only = outputs.path().join("root.graph");
    build_saved_inspection_archive(&source, &root_only);
    verify_saved_inspection_replay(&source, &root_only);
    source_root.close().unwrap();
    let mut checked_term = None;
    for input in [&archive, &archive.join(MODEL_FILE)] {
        let report = saved_inspection_without_authoring(input);
        let fact = &report["producer_facts"]["constrained_net_cables"];
        assert!(
            fact.is_object(),
            "{}",
            report["producer_facts_unavailable"]["constrained_net_cables"]
        );
        let blocks = fact["blocks"].as_object().unwrap();
        assert_eq!(blocks.len(), 1);
        let (term, relative) = blocks.iter().next().unwrap();
        checked_term = Some(term.clone());
        let terms = &report["terms"];
        let definitions = terms["definitions"].as_object().unwrap();
        assert_eq!(definitions[term]["label"], "pair");
        assert_eq!(definitions[term]["placements"], "2");
        assert_eq!(relative, &json!({"bus[9]":["cable"], "left_end":["cable"]}));
        assert_eq!(fact["root"], json!({"b/right_end":["b/cable"]}));
        let mut expanded = fact["root"].as_object().unwrap().clone();
        let root = &definitions[&terms["root_term"].to_string()];
        for cell in root["cells"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|cell| cell["term"].to_string() == *term)
        {
            let owner = cell["name"].as_str().unwrap();
            for (selector, cables) in relative.as_object().unwrap() {
                let placed = cables
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|cable| format!("{owner}/{}", cable.as_str().unwrap()))
                    .collect::<Vec<_>>();
                assert!(expanded
                    .insert(format!("{owner}/{selector}"), json!(placed))
                    .is_none());
            }
        }
        assert_eq!(fact, &expected["constrained_net_cables"]);
        assert_eq!(
            json!(expanded),
            json!({
                "a/left_end":["a/cable"], "a/bus[9]":["a/cable"],
                "b/left_end":["b/cable"], "b/bus[9]":["b/cable"], "b/right_end":["b/cable"]
            })
        );
    }
    for input in [&root_only, &root_only.join(MODEL_FILE)] {
        assert_eq!(
            saved_inspection_without_authoring(input)["producer_facts"]["constrained_net_cables"],
            json!({"b/right_end":["b/cable"]})
        );
    }

    let term = checked_term.unwrap();
    let bad_clause = outputs.path().join("bad-clause.graph");
    reseal_physical(&archive, &bad_clause, |db| {
        change_evaluation(db, |capture| {
            capture["blocks"][&term]["definition"] = json!("design");
        });
    });
    assert_resealed_inspection_rejected(
        &bad_clause,
        "authored clause differs from installation evidence",
    );

    let bad = outputs.path().join("bad.graph");
    reseal_physical(&archive, &bad, |db| {
        let mut previous_def = String::new();
        change_evaluation(db, |capture| {
            previous_def = capture["blocks"][&term]["definition"]
                .as_str()
                .unwrap()
                .to_owned();
            capture["blocks"][&term]["definition"] = json!("design");
        });
        db.execute(
            "update authored_clause set owner='design' where owner=?1",
            [previous_def],
        )
        .unwrap();
    });
    for input in [&bad, &bad.join(MODEL_FILE)] {
        let report = saved_inspection_without_authoring(input);
        assert!(report["producer_facts"]["constrained_net_cables"].is_null());
        let unavailable = report["producer_facts_unavailable"]["constrained_net_cables"]
            .as_str()
            .unwrap();
        assert!(
            unavailable.contains("saved net binding has a different declaring term for design"),
            "{unavailable}"
        );
    }
}

#[test]
fn source_inspect_preserves_the_ranked_device_and_every_candidate() {
    let dir = tempfile::tempdir().unwrap();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let relative = Path::new("examples/designs/rack-to-chip-ranked");
    let original = repo.join(relative);
    let project = dir.path().join(relative);
    let original_document = flat_source_document(&original.join("design.v"));
    copy_inspection_inputs(&original, &project, &original_document);
    let manifest = project.join("design.json");
    let design = project.join("design.v");
    let tcl = project.join("constraints.tcl");
    let default_manifest = fs::read(&manifest).unwrap();
    let original_tcl = fs::read_to_string(&tcl).unwrap();
    for (profile, chosen) in [
        (1, "illustrative.tor32.roomy.v1"),
        (0, "illustrative.tor32.v1"),
    ] {
        fs::write(&manifest, &default_manifest).unwrap();
        if profile == 0 {
            fs::write(
                &tcl,
                original_tcl.replace(
                    "RT_PREFERRED_DEVICE {illustrative.tor32.roomy.v1 illustrative.tor32.v1}",
                    "RT_PREFERRED_DEVICE {illustrative.tor32.v1 illustrative.tor32.roomy.v1}",
                ),
            )
            .unwrap();
        }
        let expected = flat_source_document(&design);
        let devices = expected["device_preference_assessments"]
            .as_array()
            .unwrap();
        assert_eq!(devices.len(), 2);
        assert!(devices
            .iter()
            .all(|device| device["specification"] == chosen && device["rank"] == 0));
        assert_eq!(expected["resolution"]["selected"]["TOR_PROFILE"], profile);
        assert_eq!(
            expected["resolution"]["candidates"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        let loaded = assert_source_matches_flat(&design, &expected);
        assert!(loaded.instances > 1);
        assert_source_matches_flat(&manifest, &expected);
    }
}

#[test]
fn source_inspect_preserves_service_paths_parameters_and_relations() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (name, paths, relations, parameterized) in [
        ("c-layout-machine", 24, 7, false),
        ("hdd-stream", 52, 27, false),
        ("c-layout-machine", 24, 7, true),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("examples/designs").join(name);
        fs::create_dir_all(&project).unwrap();
        for file in [
            "design.v",
            "design.json",
            "specifications.json",
            "constraints.tcl",
        ] {
            fs::copy(
                repo.join("examples/designs").join(name).join(file),
                project.join(file),
            )
            .unwrap();
        }
        let library = dir.path().join("libraries/devices");
        fs::create_dir_all(&library).unwrap();
        fs::copy(
            repo.join("libraries/devices/service_machines.v"),
            library.join("service_machines.v"),
        )
        .unwrap();
        let design = project.join("design.v");
        let library_source = library.join("service_machines.v");
        if parameterized {
            let text = fs::read_to_string(&library_source).unwrap();
            fs::write(
                &library_source,
                text.replace(
                    "module rt_service_c_datacenter();",
                    "module rt_service_c_datacenter #(parameter REGION=1)();",
                ),
            )
            .unwrap();
            let top = fs::read_to_string(&design).unwrap();
            fs::write(
                &design,
                top.replace(
                    "rt_service_c_datacenter Lab",
                    "rt_service_c_datacenter #(.REGION(7)) Lab",
                ),
            )
            .unwrap();
        }
        let manifest = project.join("design.json");
        let expected = flat_source_document(&design);
        let fabric_links = expected["fabric"]["internal_topology"]["fabric_links"]
            .as_array()
            .unwrap();
        assert_eq!(fabric_links.len(), 2);
        let resource = if name == "c-layout-machine" {
            "shared_fabric"
        } else {
            "fabric_shared"
        };
        assert!(fabric_links
            .iter()
            .all(|link| link["resources"] == serde_json::json!([resource])));
        let service_project = fabric_verilog::project::Project::load(&design).unwrap();
        let elaborated = fabric_verilog::elaborate::Elaborator::default()
            .elaborate(&service_project, &Default::default())
            .unwrap();
        assert_eq!(elaborated.instances.len(), paths);
        if parameterized {
            let lab = elaborated
                .instances
                .iter()
                .find(|instance| instance.local_name == "Lab")
                .unwrap();
            assert_eq!(
                serde_json::to_value(&elaborated.modules[&lab.module_type].typed_parameters)
                    .unwrap()["REGION"],
                7
            );
        }
        let topology = &expected["fabric"]["internal_topology"];
        let resource_owners = topology["instances"].as_array().unwrap().len()
            + usize::from(
                !topology["fabric"]["resources"]
                    .as_array()
                    .unwrap()
                    .is_empty(),
            );
        assert_eq!(resource_owners, 3);
        let total_relations = topology["instances"]
            .as_array()
            .unwrap()
            .iter()
            .map(|instance| instance["topology"]["links"].as_array().unwrap().len())
            .sum::<usize>()
            + topology["fabric"]["transits"].as_array().unwrap().len();
        assert_eq!(total_relations, relations);
        let loaded = assert_source_matches_flat(&design, &expected);
        assert!(loaded.instances > 1);
        assert_source_matches_flat(&manifest, &expected);
    }
}

#[test]
fn source_inspect_places_a_board_clause_on_specialized_and_ordinary_nodes() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/designs/site-to-die");
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("site-to-die");
    let baseline = flat_source_document(&source.join("design.v"));
    copy_inspection_inputs(&source, &project, &baseline);
    let tcl = project.join("constraints.tcl");
    let mut authored = fs::read_to_string(&tcl).unwrap();
    authored.push_str("\ncurrent_block st_node {\n  set_property RT_REFERENCE_DESIGNATOR REG1 [get_cells board/buck]\n}\n");
    fs::write(&tcl, authored).unwrap();
    let design = project.join("design.v");
    let manifest = project.join("design.json");
    let expected = flat_source_document(&design);
    let clauses = expected["constraints"]["obligations"].as_array().unwrap();
    let regulators: std::collections::BTreeSet<_> = clauses
        .iter()
        .filter(|c| c["property"] == "ReferenceDesignator" && c["value"] == "REG1")
        .map(|c| c["target"].as_str().unwrap())
        .collect();
    assert_eq!(regulators.len(), 4);

    let loaded = assert_source_matches_flat(&manifest, &expected);
    assert!(!loaded.model.variant_contexts.is_empty());
}

fn check_reference_source(name: &str, cables: usize, faces: usize, power_parts: usize) {
    let dir = tempfile::tempdir().unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs")
        .join(name);
    let expected = flat_source_document(&source.join("design.v"));
    let project = dir.path().join(name);
    copy_inspection_inputs(&source, &project, &expected);
    let fabric = &expected["fabric"];
    assert_eq!(fabric["connections"].as_array().unwrap().len(), cables);
    assert_eq!(fabric["end_faces"].as_array().unwrap().len(), faces);
    assert_eq!(
        fabric["power_network"]
            .as_object()
            .map_or(0, |parts| parts.len()),
        power_parts
    );
    assert_eq!(
        fabric["required_reachability_domains"]
            .as_object()
            .unwrap()
            .len(),
        3
    );
    let design = project.join("design.v");
    let manifest = project.join("design.json");
    let default_manifest = fs::read(&manifest).unwrap();
    let loaded = assert_source_matches_flat(&design, &expected);
    assert!(loaded.instances > 1);
    assert_source_matches_flat(&manifest, &expected);
    if name == "nanodc-mixed-media" {
        let mut broken: serde_json::Value = serde_json::from_slice(&default_manifest).unwrap();
        broken["parameters"]["OPEN_USB"] = serde_json::json!(1);
        fs::write(&manifest, serde_json::to_vec(&broken).unwrap()).unwrap();
        let ordinary = source_inspect_error(&design);
        assert!(
            ordinary.contains(
                "lab/bench/east_station/usb -> lab/bench/operator_station/usb0 are unreachable"
            ),
            "{ordinary}"
        );

        fs::write(&manifest, serde_json::to_vec(&broken).unwrap()).unwrap();
        assert_eq!(source_inspect_error(&manifest), ordinary);
    }
}
#[test]
fn source_inspect_preserves_reference_media_nanodc() {
    check_reference_source("nanodc-mixed-media", 8, 16, 0);
}
#[test]
fn source_inspect_preserves_reference_media_from_site_to_die() {
    check_reference_source("site-to-die", 18, 26, 47);
    check_reference_source("site-to-die-fursoy", 18, 26, 55);
}

#[test]
fn source_inspect_preserves_authored_row_placement_and_cable_paths() {
    let dir = tempfile::tempdir().unwrap();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for input in [
        "libraries/devices/minimal_structured_cabling.v",
        "libraries/devices/wiring_patterns.v",
        "libraries/devices/fabric.v",
        "libraries/devices/rack_components.v",
        "libraries/devices/illustrative_gpu_components.v",
        "libraries/topologies/edge_enterprise.v",
        "libraries/topologies/rack.v",
        "libraries/topologies/leaf_spine.v",
        "specifications/illustrative.json",
        "specifications/configured/minimal-structured-cabling.json",
        "specifications/configured/mpo8-direct.json",
    ] {
        let dest = dir.path().join(input);
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        fs::copy(repo.join(input), dest).unwrap();
    }
    for (name, rows, scopes, cables) in [
        ("minimal-structured-cabling", 2, 20, 8),
        ("mpo8-direct", 2, 36, 32),
        ("rack-to-chip", 0, 13, 24),
    ] {
        let relative = Path::new("examples/designs").join(name);
        let project = dir.path().join(&relative);
        fs::create_dir_all(&project).unwrap();
        for file in ["design.v", "design.json", "constraints.tcl"] {
            fs::copy(repo.join(&relative).join(file), project.join(file)).unwrap();
        }
        let design = project.join("design.v");
        let manifest = project.join("design.json");
        let expected = flat_source_document(&design);
        let hierarchy = &expected["hierarchy_context"];
        assert_eq!(hierarchy["row_scopes"].as_object().unwrap().len(), rows);
        assert_eq!(
            hierarchy["modeled_scopes"].as_array().unwrap().len(),
            scopes
        );
        assert_eq!(
            expected["fabric"]["connections"].as_array().unwrap().len(),
            cables
        );
        if name == "rack-to-chip" {
            assert_eq!(
                expected["fabric"]["internal_topology"]["fabric_links"]
                    .as_array()
                    .unwrap()
                    .len(),
                24
            );
        }
        let loaded = assert_source_matches_flat(&design, &expected);
        assert!(loaded.instances > 1);
        assert_source_matches_flat(&manifest, &expected);
    }
}

#[test]
fn saved_inspect_keeps_hierarchy_provenance_for_a_rack_selector_set() {
    use fabric_model::normalized::{absolutize_str, join, Table};
    use fabric_verilog::constraints::{ConstraintObligation, ConstraintValue};
    use serde_json::json;
    use std::collections::BTreeMap;

    let authoring = tempfile::tempdir().unwrap();
    let outputs = tempfile::tempdir().unwrap();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let relative = Path::new("examples/designs/minimal-structured-cabling");
    let stock = repo.join(relative);
    let project = authoring.path().join(relative);
    let original = flat_source_document(&stock.join("design.v"));
    copy_inspection_inputs(&stock, &project, &original);
    let script = project.join("constraints.tcl");
    // Compare one absolute root selector with the same four individually named racks.
    // The fifth row uses a local clause in both archives.
    let scoped_spine = "current_block rt_minimal_structured_spine_row {\n    set_property RT_ROW [current_block] [get_cells rack]\n}\n";
    let row = "set row {DC/HALL/rows[0]/row}\n";
    let named = format!(
        "{row}foreach rack {{racks[0]/rack racks[1]/rack leaves[0]/rack leaves[1]/rack}} {{\n    set_property RT_ROW [get_cells $row] [get_cells $row/$rack]\n}}\n{scoped_spine}"
    );
    fs::write(&script, &named).unwrap();
    let design = project.join("design.v");
    let flat = flat_source_document(&design);
    let expected: BTreeMap<_, ConstraintObligation> = flat["constraints"]["obligations"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|clause| clause["property"] == "Row")
        .map(|clause| {
            (
                clause["target"].as_str().unwrap().to_owned(),
                serde_json::from_value(clause.clone()).unwrap(),
            )
        })
        .collect();
    assert_eq!(expected.len(), 5);
    assert_eq!(
        expected["DC/HALL/spine_row/rack"].scope.as_deref(),
        Some("DC/HALL/spine_row")
    );

    let named_archive = outputs.path().join("named.graph");
    build_saved_inspection_archive(&design, &named_archive);
    verify_saved_inspection_replay(&design, &named_archive);
    let selected = format!(
        "{row}set_property RT_ROW [get_cells $row] [get_cells -regexp {{^DC/HALL/rows\\[0\\]/row/(racks|leaves)\\[[0-9]+\\]/rack$}}]\n{scoped_spine}"
    );
    fs::write(&script, &selected).unwrap();
    let set_archive = outputs.path().join("set.graph");
    build_saved_inspection_archive(&design, &set_archive);
    verify_saved_inspection_replay(&design, &set_archive);
    authoring.close().unwrap();

    for (archive, text) in [(&named_archive, &named), (&set_archive, &selected)] {
        let (saved, _) = stored(archive);
        let expected_context = &flat["hierarchy_context"];
        for input in [archive, &archive.join(MODEL_FILE)] {
            let report = saved_inspection_without_authoring(input);
            assert_eq!(
                report["producer_facts"]["hierarchy_context"],
                json!({"$ref":"#/terms"}),
                "{}",
                report["producer_facts_unavailable"]["hierarchy_context"]
            );
            let terms = &report["terms"];
            let definitions = terms["definitions"].as_object().unwrap();
            let mut pending = vec![(terms["root_term"].to_string(), String::new())];
            let mut actual = BTreeMap::new();
            let mut physical_rows = BTreeMap::new();
            while let Some((term, owner)) = pending.pop() {
                let definition = &definitions[&term];
                assert!(definition["variant_of"].is_null());
                for cell in definition["cells"].as_array().unwrap() {
                    pending.push((
                        cell["term"].to_string(),
                        join(&owner, cell["name"].as_str().unwrap()),
                    ));
                }
                if let Some(entries) = definition["authored_hierarchy_clauses"].as_array() {
                    for entry in entries {
                        let mut clause: ConstraintObligation =
                            serde_json::from_value(entry["clause"].clone()).unwrap();
                        if clause.scope.is_some() {
                            clause.target = join(&owner, &clause.target);
                            clause.scope = Some(owner.clone());
                            let ConstraintValue::CellReferences { cells } = &mut clause.value
                            else {
                                panic!("expected row references")
                            };
                            for cell in cells {
                                *cell = join(&owner, cell);
                            }
                        }
                        assert!(actual.insert(clause.target.clone(), clause).is_none());
                    }
                }
                if let Some(rows) = definition["rows"][Table::Racks.name()].as_object() {
                    for row in rows.values() {
                        let path = absolutize_str(row["id"].as_str().unwrap(), &owner);
                        let parent = absolutize_str(row["row"].as_str().unwrap(), &owner);
                        assert!(physical_rows.insert(path, parent).is_none());
                    }
                }
            }
            assert_eq!(actual.len(), expected.len());
            assert_eq!(physical_rows.len(), expected.len());
            for (target, independent) in &expected {
                let actual = &actual[target];
                assert_eq!(actual.id(), independent.id());
                let ConstraintValue::CellReferences { cells } = &independent.value else {
                    panic!("expected row references")
                };
                assert_eq!(physical_rows[target], cells[0]);
                if archive == &named_archive {
                    assert_eq!(actual.origins, independent.origins);
                } else {
                    let authored = if independent.scope.is_some() {
                        "set_property RT_ROW [current_block]"
                    } else {
                        "set_property RT_ROW [get_cells $row] [get_cells -regexp"
                    };
                    let line = text
                        .lines()
                        .position(|line| line.contains(authored))
                        .unwrap()
                        + 1;
                    assert_eq!(
                        json!(actual.origins),
                        json!([{"file":"constraints.tcl", "line":line}])
                    );
                }
            }
        }
        let actual = fabric_engine::term_graph::producer_fact(&saved, "hierarchy_context")
            .unwrap()
            .unwrap();
        assert_eq!(&actual, expected_context);
    }

    let reject = |path: &Path, diagnostic: &str| {
        let report = saved_inspection_without_authoring(path);
        assert!(report["producer_facts"]["hierarchy_context"].is_null());
        let failure = report["producer_facts_unavailable"]["hierarchy_context"]
            .as_str()
            .unwrap();
        assert!(failure.contains(diagnostic), "{failure}");
    };
    let altered = outputs.path().join("wrong-selector");
    reseal_physical(&set_archive, &altered, |db| {
        change_evaluation(db, |evaluation| {
            let entry = evaluation["blocks"]
                .as_object_mut()
                .unwrap()
                .values_mut()
                .flat_map(|block| block["obligations"].as_array_mut().unwrap())
                .find(|entry| {
                    entry["target_set"].is_object() && entry["obligation"]["property"] == "Row"
                })
                .unwrap();
            let digest = "0".repeat(64);
            let mut obligation: ConstraintObligation =
                serde_json::from_value(entry["obligation"].clone()).unwrap();
            let original = obligation.target.clone();
            obligation.target = format!("set:cell:{digest}");
            assert_eq!(
                db.execute(
                    "update authored_clause set target=? where target=? and rule='RT_ROW'",
                    [&obligation.target, &original]
                )
                .unwrap(),
                1
            );
            entry["target_set"]["digest"] = json!(digest);
            entry["obligation"] = json!(obligation);
        });
    });
    reject(&altered, "selector digest differs");

    let altered = outputs.path().join("wrong-rack-row");
    reseal_physical(&set_archive, &altered, |db| {
        assert_eq!(
            db.execute(
                "update physical_fact set value=json_set(value, '$.row', 'DC/HALL/spine_row')
             where collection=? and json_extract(value,'$.id') like '%racks[1]/rack'",
                [Table::Racks.name()]
            )
            .unwrap(),
            1
        );
    });
    reject(&altered, "disagrees with the rack rows");
}

#[test]
fn saved_inspect_preserves_effective_board_constraints() {
    use fabric_model::normalized::{absolutize_str, join, Table};
    use serde_json::{json, Value};
    use std::collections::BTreeMap;

    let source = tempfile::tempdir().unwrap();
    let outputs = tempfile::tempdir().unwrap();
    let stock = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/designs/board-pads");
    let project = source.path().join("board-pads");
    copy_inspection_inputs(
        &stock,
        &project,
        &flat_source_document(&stock.join("design.v")),
    );
    let script = project.join("constraints.tcl");
    let mut authored = fs::read_to_string(&script).unwrap();
    authored.push_str("\nset_property RT_REFERENCE_DESIGNATOR IC1 [get_cells board/U1]\n");
    fs::write(&script, authored).unwrap();
    let design = project.join("design.v");
    let flat = flat_source_document(&design);
    let mut expected = BTreeMap::new();
    for board in flat["fabric"]["internal_topology"]["instances"]
        .as_array()
        .unwrap()
    {
        let owner = board["owner_path"].as_str().unwrap();
        for component in board["topology"]["components"].as_array().unwrap() {
            if component.get("placement").is_some() || component.get("no_connect").is_some() {
                let key = (
                    owner.to_owned(),
                    component["id"].as_str().unwrap().to_owned(),
                );
                assert!(expected
                    .insert(
                        key,
                        (
                            component["placement"].clone(),
                            component["no_connect"].clone()
                        )
                    )
                    .is_none());
            }
        }
    }
    assert_eq!(expected.len(), 5);
    assert_eq!(
        expected
            .values()
            .filter(|(_, pads)| !pads.is_null())
            .map(|(_, pads)| pads)
            .collect::<Vec<_>>(),
        vec![&json!(["3", "4"])]
    );
    assert_eq!(
        expected[&("board".to_owned(), "C2".to_owned())].0["side"],
        "bottom"
    );
    let is_board_clause = |clause: &Value| {
        matches!(
            clause["property"].as_str(),
            Some("Placement" | "NoConnect" | "ReferenceDesignator")
        )
    };
    let canonical = |mut rows: Vec<Value>| {
        rows.sort_by(|a, b| a["id"].as_str().unwrap().cmp(b["id"].as_str().unwrap()));
        rows
    };
    let expected_clauses = canonical(
        flat["constraints"]["obligations"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| is_board_clause(c))
            .cloned()
            .collect(),
    );
    assert_eq!(expected_clauses.len(), 8);

    let archive = outputs.path().join("board.graph");
    build_saved_inspection_archive(&design, &archive);
    let database = fs::read(archive.join(MODEL_FILE)).unwrap();
    let seal = fs::read(archive.join(SEAL_FILE)).unwrap();
    source.close().unwrap();
    for input in [&archive, &archive.join(MODEL_FILE)] {
        let report = saved_inspection_without_authoring(input);
        let evaluation = &report["producer_facts"]["constraint_evaluation"];
        let mut saved_clauses: Vec<_> = evaluation["root"]["obligations"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| is_board_clause(c))
            .cloned()
            .collect();
        let terms = &report["terms"];
        let definitions = terms["definitions"].as_object().unwrap();
        let mut pending = vec![(terms["root_term"].to_string(), String::new())];
        let mut actual = BTreeMap::new();
        let mut designators = BTreeMap::new();
        while let Some((term, owner)) = pending.pop() {
            let definition = &definitions[&term];
            assert!(definition["variant_of"].is_null());
            if let Some(block) = evaluation["blocks"].get(&term) {
                assert_eq!(definition["label"], block["definition"]);
                for entry in block["obligations"].as_array().unwrap() {
                    let record = &entry["obligation"];
                    if is_board_clause(record) {
                        let mut placed: fabric_verilog::constraints::ConstraintObligation =
                            serde_json::from_value(record.clone()).unwrap();
                        placed.target = join(&owner, &placed.target);
                        placed.scope = Some(owner.clone());
                        saved_clauses.push(serde_json::to_value(placed).unwrap());
                    }
                }
            }
            for cell in definition["cells"].as_array().unwrap() {
                pending.push((
                    cell["term"].to_string(),
                    join(&owner, cell["name"].as_str().unwrap()),
                ));
            }
            if let Some(rows) = definition["rows"][Table::TopoInstances.name()].as_object() {
                for board in rows.values() {
                    let board_path = absolutize_str(board["owner_path"].as_str().unwrap(), &owner);
                    for component in board["topology"]["components"].as_array().unwrap() {
                        let id = component["id"].as_str().unwrap().to_owned();
                        assert!(actual
                            .insert(
                                (board_path.clone(), id),
                                (
                                    component["placement"].clone(),
                                    component["no_connect"].clone()
                                )
                            )
                            .is_none());
                    }
                }
            }
            if let Some(rows) = definition["rows"][Table::ReferenceDesignators.name()].as_object() {
                for (part, row) in rows {
                    let board = row["board"].as_str().map(|path| join(&owner, path));
                    assert!(designators
                        .insert(join(&owner, part), (board, row["designator"].clone()))
                        .is_none());
                }
            }
        }
        assert_eq!(canonical(saved_clauses), expected_clauses);
        assert_eq!(actual, expected, "board facts on {input:?}");
        assert_eq!(
            designators,
            // `bp.board.v1` is a Computer. Its name does not make it a typed
            // board that scopes reference designators.
            BTreeMap::from([("board/U1".to_owned(), (None, json!("IC1")))])
        );
    }
    assert_eq!(fs::read(archive.join(MODEL_FILE)).unwrap(), database);
    assert_eq!(fs::read(archive.join(SEAL_FILE)).unwrap(), seal);
}

#[test]
fn board_no_connect_pin_sets_retain_their_part_and_pad() {
    use fabric_model::normalized::Table;
    use serde_json::{json, Value};

    let source = tempfile::tempdir().unwrap();
    let outputs = tempfile::tempdir().unwrap();
    let stock = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/designs/board-pads");
    let stock_document = flat_source_document(&stock.join("design.v"));
    let part = |doc: &Value| {
        doc["fabric"]["internal_topology"]["instances"][0]["topology"]["components"]
            .as_array()
            .unwrap()
            .iter()
            .find(|part| part["id"] == "U1")
            .unwrap()
            .clone()
    };
    assert_eq!(part(&stock_document)["no_connect"], json!(["3", "4"]));

    let mut source_reports = Vec::new();
    let named = "set_property RT_NO_CONNECT true [concat [get_pins {U1/p3}] [get_pins {U1/p4}]]";
    for (name, pattern) in [("root", "^board/U1/p[34]$"), ("local", "^U1/p[34]$")] {
        let project = source.path().join(name);
        copy_inspection_inputs(&stock, &project, &stock_document);
        let script = project.join("constraints.tcl");
        let original = fs::read_to_string(&script).unwrap();
        assert_eq!(original.matches(named).count(), 1);
        let query = format!("set_property RT_NO_CONNECT true [get_pins -regexp {{{pattern}}}]");
        let selected = if name == "root" {
            format!("{}\n{query}\n", original.replace(named, ""))
        } else {
            original.replace(named, &query)
        };
        fs::write(&script, &selected).unwrap();
        let design = project.join("design.v");
        let independent = flat_source_document(&design);
        let targets: Vec<_> = independent["constraints"]["obligations"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|clause| clause["property"] == "NoConnect")
            .map(|clause| clause["target"].as_str().unwrap())
            .collect();
        assert_eq!(targets, ["board/U1/p3", "board/U1/p4"]);
        assert_eq!(part(&independent), part(&stock_document));
        fs::write(&script, selected.replace("[34]", "[234]")).unwrap();
        let scratch = tempfile::tempdir().unwrap();
        let flat = fabric_engine::model_store::physical::build_archive(
            &design,
            scratch.path(),
            Default::default(),
            false,
        )
        .err()
        .expect("a connected pin cannot be declared no-connect");
        let finding =
            "terminal 2 of board/U1 (pin board/U1/p2) is declared no-connect (RT_NO_CONNECT) but is";
        assert!(format!("{flat:#}").contains(finding), "{flat:#}");
        fs::write(&script, &selected).unwrap();

        let archive = outputs.path().join(format!("{name}.graph"));
        build_saved_inspection_archive(&design, &archive);
        verify_saved_inspection_replay(&design, &archive);
        let source_report = read_public_inspection(&mut cli(), &design);
        let evaluation = &source_report["producer_facts"]["constraint_evaluation"];
        let claims: Vec<_> = evaluation["blocks"]
            .as_object()
            .unwrap()
            .values()
            .flat_map(|block| block["obligations"].as_array().unwrap())
            .filter(|entry| entry["obligation"]["property"] == "NoConnect")
            .collect();
        if name == "root" {
            assert_eq!(claims.len(), 1);
            assert_eq!(claims[0]["target_set"]["pattern"], pattern);
            assert_eq!(claims[0]["target_set"]["kind"], "pin");
        } else {
            assert_eq!(claims.len(), 2);
            assert_eq!(claims[0]["obligation"]["target"], "U1/p3");
            assert_eq!(claims[1]["obligation"]["target"], "U1/p4");
            assert!(claims.iter().all(|entry| entry["target_set"].is_null()));
        }
        for clause in independent["constraints"]["obligations"]
            .as_array()
            .unwrap()
        {
            if clause["property"] == "NoConnect" {
                for entry in &claims {
                    assert_eq!(entry["obligation"]["origins"], clause["origins"]);
                    assert_eq!(entry["obligation"]["value"], clause["value"]);
                }
            }
        }
        source_reports.push((name, source_report));

        fs::write(&script, selected.replace("[34]", "[234]")).unwrap();
        let native = source_inspect_error(&design);
        assert!(native.contains(finding), "{native}");
        assert_eq!(native.trim_end(), format!("Error: {flat:#}"));
    }
    source.close().unwrap();
    for (name, source_report) in source_reports {
        let archive = outputs.path().join(format!("{name}.graph"));
        let database = fs::read(archive.join(MODEL_FILE)).unwrap();
        let seal = fs::read(archive.join(SEAL_FILE)).unwrap();
        let report = saved_inspection_without_authoring(&archive);
        assert_eq!(
            report,
            saved_inspection_without_authoring(&archive.join(MODEL_FILE))
        );
        assert_eq!(report, source_report);
        let boards: Vec<_> = report["terms"]["definitions"]
            .as_object()
            .unwrap()
            .values()
            .filter_map(|term| term["rows"][Table::TopoInstances.name()].as_object())
            .flat_map(|rows| rows.values())
            .filter_map(|board| board["topology"]["components"].as_array())
            .flatten()
            .filter(|part| part["id"] == "U1")
            .collect();
        assert_eq!(boards.len(), 1);
        assert_eq!(boards[0]["no_connect"], json!(["3", "4"]));
        assert_eq!(boards[0]["placement"], part(&stock_document)["placement"]);
        assert_eq!(fs::read(archive.join(MODEL_FILE)).unwrap(), database);
        assert_eq!(fs::read(archive.join(SEAL_FILE)).unwrap(), seal);
    }
}

#[test]
fn source_inspect_preserves_board_pads_and_no_connect_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/designs/board-pads");
    for file in [
        "design.v",
        "design.json",
        "constraints.tcl",
        "specifications.json",
    ] {
        fs::copy(fixture.join(file), dir.path().join(file)).unwrap();
    }
    let design = dir.path().join("design.v");
    let manifest = dir.path().join("design.json");
    let constraints = dir.path().join("constraints.tcl");
    let default_manifest = fs::read(&manifest).unwrap();
    let expected = flat_source_document(&design);
    let parts = expected["fabric"]["internal_topology"]["instances"][0]["topology"]["components"]
        .as_array()
        .unwrap();
    let c2 = parts.iter().find(|part| part["id"] == "C2").unwrap();
    assert_eq!(c2["placement"]["side"], "bottom");
    assert_eq!(c2["placement"]["x_nm"], 9150000);
    assert_eq!(
        expected["fabric"]["domain_terminal_protocols"]
            .as_object()
            .unwrap()
            .len(),
        10
    );
    let loaded = assert_source_matches_flat(&design, &expected);

    let low_manifest = fs::read(&manifest).unwrap();
    assert!(loaded.instances > 1);
    assert_source_matches_flat(&manifest, &expected);

    let tcl = fs::read_to_string(&constraints).unwrap();
    fs::write(
        &constraints,
        tcl.replace("get_pins {U1/p3}", "get_pins {U1/p1}"),
    )
    .unwrap();
    fs::write(&manifest, default_manifest).unwrap();
    let ordinary = source_inspect_error(&design);
    assert!(
        ordinary.contains("board no-connect check failed, 2 finding(s)"),
        "{ordinary}"
    );
    fs::write(&manifest, low_manifest).unwrap();
    assert_eq!(source_inspect_error(&design), ordinary);
}

/// Independently bind the changed manifest bytes to the flat oracle's document.

#[test]
fn source_inspect_preserves_the_anchored_document_from_the_normalized_model() {
    let dir = tempfile::tempdir().unwrap();
    let design = copy_fixture(&dir.path().join("project"));
    let manifest = design.with_file_name("design.json");
    let expected = flat_source_document(&design);
    assert_source_matches_flat(&design, &expected);
    assert_eq!(expected["format"], "computwin.physical-snapshot.v1");
    assert!(!expected["sources"].as_array().unwrap().is_empty());
    assert_eq!(expected["components"].as_object().unwrap().len(), 3);
    assert_eq!(
        expected["fabric"]["connections"].as_array().unwrap().len(),
        1
    );
    let original_manifest = fs::read(&manifest).unwrap();

    let bounded_manifest = fs::read(&manifest).unwrap();
    assert_source_matches_flat(&design, &expected);
    assert_source_matches_flat(&manifest, &expected);

    let source = fs::read_to_string(&design).unwrap();
    let missing = "unknown specification example.unbound-inspection.v1";
    assert!(source.contains("example.server.v1"));
    fs::write(
        &design,
        source.replace("example.server.v1", "example.unbound-inspection.v1"),
    )
    .unwrap();
    fs::write(&manifest, original_manifest).unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let flat_error = fabric_engine::model_store::physical::build_archive(
        &design,
        scratch.path(),
        Default::default(),
        false,
    )
    .err()
    .expect("the physical compiler rejects the unknown binding");
    assert!(format!("{flat_error:#}").contains(missing));
    fs::write(&manifest, bounded_manifest).unwrap();
    let output = cli().arg("inspect").arg(&design).output().unwrap();
    assert!(!output.status.success() && output.stdout.is_empty());
    let diagnostic = String::from_utf8_lossy(&output.stderr);
    assert!(diagnostic.contains(missing), "{diagnostic}");
}

fn copy_switch_source(project: &Path) -> PathBuf {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let fixture = repo.join("tests/fixtures/verilog/checked-switch-report");
    let design = project.join("design.v");
    fs::copy(fixture.join("design.v"), &design).unwrap();
    fs::copy(
        repo.join("libraries/devices/fabric.v"),
        project.join("devices.v"),
    )
    .unwrap();
    fs::copy(
        repo.join("specifications/illustrative.json"),
        project.join("devices.json"),
    )
    .unwrap();
    fs::write(
        project.join("design.json"),
        serde_json::json!({
            "format": "computwin.design.v1",
            "top": "design",
            "sources": ["design.v", "devices.v"],
            "specifications": ["devices.json"]
        })
        .to_string(),
    )
    .unwrap();
    design
}

#[test]
fn source_inspect_preserves_switch_ports_and_configured_links_from_the_normalized_model() {
    let dir = tempfile::tempdir().unwrap();
    let design = copy_switch_source(dir.path());
    let manifest = design.with_file_name("design.json");
    let expected = flat_source_document(&design);
    assert_source_matches_flat(&design, &expected);
    assert_eq!(expected["fabric"]["switches"][0]["num_ports"], 16);
    assert_eq!(
        expected["fabric"]["connections"].as_array().unwrap().len(),
        2
    );
    assert_eq!(
        expected["link_configurations"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["count"].as_str().unwrap().parse::<u64>().unwrap())
            .sum::<u64>(),
        2
    );

    assert_source_matches_flat(&design, &expected);
    assert_source_matches_flat(&manifest, &expected);
}

#[test]
fn source_inspect_preserves_configured_hardware_ports_and_optics_from_the_normalized_model() {
    let dir = tempfile::tempdir().unwrap();
    let design = dir.path().join("design.v");
    let manifest = dir.path().join("design.json");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (source, local) in [
        ("libraries/devices/hardware_reference.v", "devices.v"),
        (
            "specifications/configured/hardware-reference.json",
            "devices.json",
        ),
    ] {
        fs::copy(root.join(source), dir.path().join(local)).unwrap();
    }
    fs::write(
        &design,
        r#"module design;
    wire [1:0] host_a, host_b;
    wire [63:0] ports;
    rt_hardware_host_infiniband left(.p(host_a));
    rt_hardware_host_infiniband right(.p(host_b));
    rt_nvidia_qm9700_leaf leaf(.p(ports));
    genvar lane;
    for (lane = 0; lane < 2; lane = lane + 1) begin: links
        rt_hardware_fiber_infiniband a(.a(host_a[lane]), .b(ports[lane]));
        rt_hardware_fiber_infiniband b(.a(host_b[lane]), .b(ports[lane+2]));
    end
endmodule
"#,
    )
    .unwrap();
    fs::write(
        &manifest,
        serde_json::json!({
            "format": "computwin.design.v1",
            "top": "design",
            "sources": ["design.v", "devices.v"],
            "specifications": ["devices.json"]
        })
        .to_string(),
    )
    .unwrap();

    let expected = flat_source_document(&design);
    let fabric = &expected["fabric"];
    let labels = fabric["port_faceplate_labels"].as_object().unwrap();
    assert_eq!(labels.len(), 64);
    assert_eq!(labels["leaf/p0"], "1/1/1");
    assert_eq!(labels["leaf/p63"], "1/32/2");
    let optics = fabric["transceivers"].as_array().unwrap();
    assert_eq!(optics.len(), 4);
    assert_eq!(optics[1]["id"], "leaf/xcvr1");
    assert_eq!(
        optics[1]["connector_ids"],
        serde_json::json!(["leaf/p2", "leaf/p3"])
    );
    assert_eq!(fabric["connections"].as_array().unwrap().len(), 4);
    let links = expected["link_configurations"].as_array().unwrap();
    assert_eq!(
        links
            .iter()
            .map(|link| link["count"].as_str().unwrap().parse::<u64>().unwrap())
            .sum::<u64>(),
        4
    );
    assert!(links
        .iter()
        .all(|link| link["mode"] == "configured400" && link["rate_bps"] == 400_000_000_000u64));
    assert_source_matches_flat(&design, &expected);

    for input in [&design, &manifest] {
        let loaded = assert_source_matches_flat(input, &expected);
        assert_eq!(
            serde_json::to_value(loaded.fabric().unwrap().transceivers).unwrap(),
            expected["fabric"]["transceivers"]
        );
    }
}

fn copy_rack_source(dir: &Path) -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let design = dir.join("design.v");
    let manifest = dir.join("design.json");
    fs::copy(
        root.join("libraries/devices/fat_tree.v"),
        dir.join("devices.v"),
    )
    .unwrap();
    fs::copy(
        root.join("specifications/configured/fat-tree.json"),
        dir.join("devices.json"),
    )
    .unwrap();
    fs::write(
        &design,
        r#"(* rt_spec="configured.fat_tree.datacenter.v1" *) module site;
    wire [3:0] nodes, ports;
    rt_ft_computer_rack left(.p(nodes[1:0]));
    rt_ft_computer_rack right(.p(nodes[3:2]));
    rt_ft_leaf_rack network(.p(ports));
    genvar n;
    for (n = 0; n < 4; n = n + 1) begin: links
        rt_ft_fiber cable(.a(nodes[n]), .b(ports[n]));
    end
endmodule

module design; site campus(); endmodule
"#,
    )
    .unwrap();
    fs::write(
        &manifest,
        serde_json::json!({
            "format":"computwin.design.v1",
            "top":"design",
            "sources":["design.v", "devices.v"],
            "specifications":["devices.json"]
        })
        .to_string(),
    )
    .unwrap();

    design
}

#[test]
fn source_inspect_preserves_racks_and_their_physical_parents_from_the_normalized_model() {
    let dir = tempfile::tempdir().unwrap();
    let design = copy_rack_source(dir.path());
    let manifest = design.with_file_name("design.json");
    let expected = flat_source_document(&design);
    let fabric = &expected["fabric"];
    assert_eq!(fabric["racks"].as_array().unwrap().len(), 3);
    assert_eq!(fabric["computes"].as_array().unwrap().len(), 4);
    assert_eq!(fabric["transceivers"].as_array().unwrap().len(), 8);
    assert_eq!(
        fabric["connections"][0]["src_path"],
        "campus/left/nodes[0]/node/nic0"
    );
    assert_eq!(
        fabric["connections"][0]["dst_path"],
        "campus/network/leaf/p0"
    );
    let hierarchy = fabric["graph_hierarchy"].as_array().unwrap();
    assert_eq!(hierarchy.len(), 9);
    let parent = |path: &str| {
        hierarchy.iter().find(|n| n["path"] == path).unwrap()["parent_path"]
            .as_str()
            .unwrap()
    };
    assert_eq!(parent("campus/network"), "campus");
    assert_eq!(parent("campus/network/leaf"), "campus/network");
    assert_eq!(parent("campus/right/nodes[1]/node"), "campus/right");
    assert_source_matches_flat(&design, &expected);

    for input in [&design, &manifest] {
        let loaded = assert_source_matches_flat(input, &expected);
        let fabric = loaded.fabric().unwrap();
        assert_eq!(
            serde_json::to_value(&fabric.graph_hierarchy).unwrap(),
            expected["fabric"]["graph_hierarchy"]
        );
        assert_eq!(
            serde_json::to_value(&fabric.connections).unwrap(),
            expected["fabric"]["connections"]
        );
    }
}

#[test]
fn source_inspect_preserves_authored_rack_frames_from_the_normalized_model() {
    let dir = tempfile::tempdir().unwrap();
    let design = copy_rack_source(dir.path());
    let manifest = design.with_file_name("design.json");
    let script = design.with_file_name("constraints.tcl");
    let mut config: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    config["constraints"] = serde_json::json!(["constraints.tcl"]);
    let ordinary = serde_json::to_vec(&config).unwrap();
    fs::write(&manifest, &ordinary).unwrap();
    let frame = concat!(
        "set_property RT_POSITION_MM {1000 25 0} [get_cells campus]\n",
        "set_property RT_ROTATION_DEG 90 [get_cells campus]\n",
        "set_property RT_POSITION_MM {100 50 0} [get_cells campus/network]\n",
        "set_property RT_ROTATION_DEG 90 [get_cells campus/network]\n",
    );
    fs::write(&script, frame).unwrap();
    let expected = flat_source_document(&design);
    let rack = expected["fabric"]["racks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == "campus/network")
        .unwrap();
    assert_eq!(
        rack["position_3d"],
        serde_json::json!({"x":0.1,"y":0.05,"z":0.0})
    );
    assert_eq!(rack["rotation_udeg"], 90_000_000);
    let hierarchy = expected["hierarchy_context"]["hierarchy"]
        .as_object()
        .unwrap();
    assert_eq!(hierarchy.len(), 1);
    assert_eq!(
        hierarchy["campus/network"],
        serde_json::json!([{"kind":"instance","name":"campus"},{"kind":"instance","name":"network"}])
    );
    assert_source_matches_flat(&design, &expected);

    for input in [&design, &manifest] {
        let loaded = assert_source_matches_flat(input, &expected);
        assert_eq!(
            fabric_engine::term_graph::producer_fact(&loaded, "hierarchy_context")
                .unwrap()
                .unwrap(),
            expected["hierarchy_context"]
        );
        assert_eq!(
            serde_json::to_value(loaded.fabric().unwrap().racks).unwrap(),
            expected["fabric"]["racks"]
        );
    }

    fs::write(&manifest, &ordinary).unwrap();
    let axes = frame.replace(
        "RT_ROTATION_DEG 90 [get_cells campus/network]",
        "RT_ORIENTATION_AXES {x {1 0 0} y {0 1 {0 1}}} [get_cells campus/network]",
    );
    fs::write(&script, axes).unwrap();
    let expected_axes = flat_source_document(&design);

    assert_source_matches_flat(&design, &expected_axes);

    fs::write(
        &script,
        format!("{frame}set_property RT_POSITION_MM {{300 100 0}} [get_cells campus/network]\n"),
    )
    .unwrap();
    let bounded = source_inspect_error(&design);
    fs::write(&manifest, ordinary).unwrap();
    assert_eq!(source_inspect_error(&design), bounded);
    assert!(
        bounded.contains("campus/network") && bounded.contains("RT_POSITION_MM"),
        "{bounded}"
    );
}

#[test]
fn source_inspect_composes_frames_of_repeated_rack_wrappers() {
    let dir = tempfile::tempdir().unwrap();
    let design = copy_rack_source(dir.path());
    let manifest = design.with_file_name("design.json");
    let script = design.with_file_name("constraints.tcl");
    let source = fs::read_to_string(&design)
        .unwrap()
        .replace("rt_ft_computer_rack ", "pair ");
    fs::write(
        &design,
        format!(
            "module pair(inout [1:0] p); rt_ft_computer_rack equipment(.p(p)); endmodule\n{source}"
        ),
    )
    .unwrap();
    let mut project: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    project["constraints"] = serde_json::json!(["constraints.tcl"]);
    let ordinary = serde_json::to_vec(&project).unwrap();
    fs::write(&manifest, &ordinary).unwrap();
    let frames = concat!(
        "set_property RT_POSITION_MM {1000 0 0} [get_cells campus/left]\n",
        "set_property RT_ROTATION_DEG 90 [get_cells campus/left]\n",
        "set_property RT_POSITION_MM {0 2000 0} [get_cells campus/right]\n",
        "current_block pair {\n",
        "    set_property RT_POSITION_MM {100 50 0} [get_cells equipment]\n",
        "    set_property RT_ROTATION_DEG 90 [get_cells equipment]\n",
        "}\n",
    );
    fs::write(&script, frames).unwrap();
    let expected = flat_source_document(&design);
    for (scope, pos, turn) in [
        ("campus/left", [1.0, 0.05, -0.1], 180_000_000),
        ("campus/right", [0.1, 2.05, 0.0], 90_000_000),
    ] {
        let installed = format!("{scope}/equipment");
        let rack = expected["fabric"]["racks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == installed)
            .unwrap();
        assert_eq!(
            rack["position_3d"],
            serde_json::json!({"x":pos[0],"y":pos[1],"z":pos[2]})
        );
        assert_eq!(rack["rotation_udeg"], turn);
        let clauses: Vec<_> = expected["constraints"]["obligations"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["target"] == installed)
            .collect();
        assert_eq!(clauses.len(), 2);
        for (clause, line) in clauses.into_iter().zip([5, 6]) {
            assert_eq!(clause["scope"], scope);
            assert_eq!(
                clause["origins"],
                serde_json::json!([{"file":"constraints.tcl","line":line}])
            );
        }
    }
    assert_source_matches_flat(&design, &expected);

    for input in [&design, &manifest] {
        assert_source_matches_flat(input, &expected);
    }
    fs::write(&manifest, &ordinary).unwrap();
    fs::write(
        &script,
        format!("{frames}current_block rt_ft_leaf_rack {{\n    set_property RT_SWITCH_TIER spine [get_cells leaf]\n}}\ncurrent_block site {{\n    set_property RT_SIBLING_ORDER 0 [get_cells network]\n}}\n"),
    ).unwrap();
    let ranked = flat_source_document(&design);
    assert_eq!(ranked["fabric"]["switches"][0]["tier"], "spine");
    let order = &ranked["hierarchy_context"]["sibling_order"]["campus/network"];
    assert_eq!(order["sibling_order"], 0);
    assert_eq!(order["provenance"]["kind"], "authored");

    for input in [&design, &manifest] {
        assert_source_matches_flat(input, &ranked);
    }
    fs::write(
        &script,
        format!(
            "{frames}set_property RT_POSITION_MM {{100 50 0}} [get_cells campus/left/equipment]\n"
        ),
    )
    .unwrap();
    let bounded = source_inspect_error(&design);
    fs::write(&manifest, ordinary).unwrap();
    assert_eq!(source_inspect_error(&design), bounded);
    assert!(
        bounded.contains("RT_POSITION_MM") && bounded.contains("campus/left/equipment"),
        "{bounded}"
    );
}

#[test]
fn source_inspect_preserves_authored_switch_tier_from_the_normalized_model() {
    let dir = tempfile::tempdir().unwrap();
    let design = copy_switch_source(dir.path());
    let manifest = design.with_file_name("design.json");
    let script = design.with_file_name("constraints.tcl");
    let tier = "set_property RT_SWITCH_TIER spine [get_cells leaf]\n";
    fs::write(&script, tier).unwrap();
    let mut document: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    document["constraints"] = serde_json::json!(["constraints.tcl"]);
    let ordinary_manifest = serde_json::to_vec(&document).unwrap();
    fs::write(&manifest, &ordinary_manifest).unwrap();

    let expected = flat_source_document(&design);
    assert_source_matches_flat(&design, &expected);
    assert_eq!(expected["fabric"]["switches"][0]["tier"], "spine");
    let clause = &expected["constraints"]["obligations"][0];
    assert_eq!(clause["property"], "SwitchTier");
    assert_eq!(clause["target"], "leaf");
    assert_eq!(
        clause["origins"],
        serde_json::json!([{"file":"constraints.tcl","line":1}])
    );

    assert_source_matches_flat(&design, &expected);
    assert_source_matches_flat(&manifest, &expected);

    fs::write(
        &script,
        "set_property RT_SWITCH_TIER spine [get_cells left]\n",
    )
    .unwrap();
    let bounded_error = source_inspect_error(&design);
    fs::write(&manifest, &ordinary_manifest).unwrap();
    assert_eq!(source_inspect_error(&design), bounded_error);
    assert!(bounded_error.contains("RT_SWITCH_TIER requires a fabric switch: left is not one"));
}

#[test]
fn saved_inspect_keeps_the_selected_switch_tier_on_each_placement() {
    use fabric_model::normalized::{absolutize_str, join, Table};
    use fabric_verilog::constraints::ConstraintObligation;
    use serde_json::{json, Value};
    use std::collections::BTreeMap;

    let outputs = tempfile::tempdir().unwrap();
    for (case, tier_declarations, first_tier, second_tier) in [
        (
            "root",
            "set_property RT_SWITCH_TIER spine [get_cells overridden/leaf]\n",
            "leaf",
            "spine",
        ),
        (
            "scoped",
            "current_block branch {\n    set_property RT_SWITCH_TIER spine [get_cells leaf]\n}\n",
            "spine",
            "spine",
        ),
    ] {
        let source = tempfile::tempdir().unwrap();
        let design = copy_switch_source(source.path());
        let body = fs::read_to_string(&design)
            .unwrap()
            .replace("module design;", "module branch;");
        fs::write(
            &design,
            format!("{body}\nmodule design; branch ordinary(); branch overridden(); endmodule\n"),
        )
        .unwrap();
        let manifest = design.with_file_name("design.json");
        let mut contents: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        contents["constraints"] = json!(["constraints.tcl"]);
        fs::write(&manifest, serde_json::to_vec(&contents).unwrap()).unwrap();
        let script = design.with_file_name("constraints.tcl");
        fs::write(&script, format!("\
create_network_domain ordinary
set_property RT_REACHABILITY_TERMINALS [concat [get_pins ordinary/left/uplink] [get_pins ordinary/right/uplink]] [get_domains ordinary]
create_network_domain overridden
set_property RT_REACHABILITY_TERMINALS [concat [get_pins overridden/left/uplink] [get_pins overridden/right/uplink]] [get_domains overridden]
{tier_declarations}")).unwrap();
        let flat = flat_source_document(&design);
        let expected_tiers = flat["fabric"]["switches"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                (
                    row["path"].as_str().unwrap().to_owned(),
                    row["tier"].as_str().unwrap().to_owned(),
                )
            })
            .collect::<BTreeMap<_, _>>();
        assert_eq!(
            expected_tiers,
            BTreeMap::from([
                ("ordinary/leaf".to_owned(), first_tier.to_owned()),
                ("overridden/leaf".to_owned(), second_tier.to_owned()),
            ])
        );

        let archive = outputs.path().join(format!("{case}.graph"));
        build_saved_inspection_archive(&design, &archive);
        let fresh = read_public_inspection(&mut cli(), &design);
        let original_database = fs::read(archive.join(MODEL_FILE)).unwrap();
        let original_seal = fs::read(archive.join(SEAL_FILE)).unwrap();
        source.close().unwrap();

        for input in [&archive, &archive.join(MODEL_FILE)] {
            let report = saved_inspection_without_authoring(input);
            assert_eq!(report["terms"], fresh["terms"]);
            let evaluation = &report["producer_facts"]["constraint_evaluation"];
            assert_eq!(
                evaluation,
                &fresh["producer_facts"]["constraint_evaluation"]
            );
            let definitions = report["terms"]["definitions"].as_object().unwrap();
            let mut pending = vec![(report["terms"]["root_term"].to_string(), String::new())];
            let mut actual = BTreeMap::new();
            while let Some((term, path)) = pending.pop() {
                let definition = &definitions[&term];
                assert!(definition["variant_of"].is_null());
                for cell in definition["cells"].as_array().unwrap() {
                    pending.push((
                        cell["term"].to_string(),
                        join(&path, cell["name"].as_str().unwrap()),
                    ));
                }
                if let Some(rows) = definition["rows"][Table::Switches.name()].as_object() {
                    for row in rows.values() {
                        let name = absolutize_str(row["path"].as_str().unwrap(), &path);
                        let tier = row["tier"].as_str().unwrap().to_owned();
                        assert!(actual.insert(name, tier).is_none());
                    }
                }
            }
            assert_eq!(actual, expected_tiers, "{case} on {input:?}");

            let tier_clauses = |clauses: &Value| {
                clauses
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|clause| clause["property"] == "SwitchTier")
                    .map(|clause| {
                        (
                            clause["target"].as_str().unwrap().to_owned(),
                            clause.clone(),
                        )
                    })
                    .collect::<BTreeMap<_, _>>()
            };
            let expected_clauses = tier_clauses(&flat["constraints"]["obligations"]);
            let mut clauses = tier_clauses(&evaluation["root"]["obligations"]);
            for block in evaluation["blocks"].as_object().unwrap().values() {
                for entry in block["obligations"].as_array().unwrap() {
                    let declaration = &entry["obligation"];
                    if declaration["property"] != "SwitchTier" {
                        continue;
                    }
                    assert!(entry["target_set"].is_null());
                    assert_eq!(block["definition"], "branch");
                    assert_eq!(block["placements"], "2");
                    let declaration: ConstraintObligation =
                        serde_json::from_value(declaration.clone()).unwrap();
                    for owner in ["ordinary", "overridden"] {
                        let mut placed = declaration.clone();
                        placed.target = join(owner, &declaration.target);
                        placed.scope = Some(owner.to_owned());
                        assert!(clauses
                            .insert(placed.target.clone(), json!(placed))
                            .is_none());
                    }
                }
            }
            assert_eq!(clauses, expected_clauses, "{case} on {input:?}");
        }
        assert_eq!(
            fs::read(archive.join(MODEL_FILE)).unwrap(),
            original_database
        );
        assert_eq!(fs::read(archive.join(SEAL_FILE)).unwrap(), original_seal);
    }
}

#[test]
fn source_inspect_preserves_authored_sibling_order_from_the_normalized_model() {
    let dir = tempfile::tempdir().unwrap();
    let design = copy_switch_source(dir.path());
    let manifest = design.with_file_name("design.json");
    let script = design.with_file_name("constraints.tcl");
    let order = "set_property RT_SIBLING_ORDER 0 [get_cells right]\n";
    let tier = "set_property RT_SWITCH_TIER spine [get_cells leaf]\n";
    let mut document: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    document["constraints"] = serde_json::json!(["constraints.tcl"]);
    let ordinary_manifest = serde_json::to_vec(&document).unwrap();
    for prefix in ["", tier] {
        fs::write(&manifest, &ordinary_manifest).unwrap();
        fs::write(&script, format!("{prefix}{order}")).unwrap();
        let expected = flat_source_document(&design);
        assert_source_matches_flat(&design, &expected);
        assert_eq!(expected["fabric"]["graph_hierarchy"][0]["path"], "right");
        assert_eq!(
            expected["hierarchy_context"]["sibling_order"]["right"]["provenance"]["kind"],
            "authored"
        );

        assert_source_matches_flat(&design, &expected);
        assert_source_matches_flat(&manifest, &expected);
    }

    fs::write(
        &script,
        format!("{order}set_property RT_SIBLING_ORDER 0 [get_cells left]\n"),
    )
    .unwrap();
    let bounded_error = source_inspect_error(&design);
    fs::write(&manifest, &ordinary_manifest).unwrap();
    assert_eq!(source_inspect_error(&design), bounded_error);
    assert!(bounded_error.contains("RT_SIBLING_ORDER duplicate pin under the same parent"));
    assert!(bounded_error.contains("constraints.tcl:1: RT_SIBLING_ORDER on right"));
}

#[test]
fn source_inspect_preserves_named_domain_members_and_their_anchored_bindings() {
    use fabric_engine::model_store::physical;
    let dir = tempfile::tempdir().unwrap();
    let design = copy_switch_source(dir.path());
    let manifest = design.with_file_name("design.json");
    let script = design.with_file_name("constraints.tcl");
    let mut document: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    document["constraints"] = serde_json::json!(["constraints.tcl"]);
    let ordinary_manifest = serde_json::to_vec(&document).unwrap();
    let domain = "create_network_domain pair\nset_property RT_REACHABILITY_TERMINALS [concat [get_pins left/uplink] [get_pins right/uplink]] [get_domains pair]\n";
    for (name, tcl) in [
        ("pair", domain.to_owned()),
        ("pair", format!("set_property RT_SIBLING_ORDER 0 [get_cells right]\n{domain}set_property RT_MAX_HOP_COUNT 12 [get_domains pair]\n")),
        ("pair", format!("{domain}set_property RT_MAX_LATENCY_PS 1000000000 [get_domains pair]\n")),
        (":pair", format!("current_block design {{\n{domain}}}\n")),
    ] {
        fs::write(&manifest, &ordinary_manifest).unwrap();
        fs::write(&script, &tcl).unwrap();
        let (seal, stored, expected) = physical_source_document_of(&design);
        assert_source_matches_flat(&design, &expected);
        let key = format!("domain:{}", fabric_verilog::identity::escape(name));
        assert_eq!(
            expected["fabric"]["required_reachability_domains"][&key],
            serde_json::json!(["left/nic0", "right/nic0"])
        );
        let evaluation = fabric_engine::term_graph::producer_fact(&stored, "constraint_evaluation")
            .unwrap()
            .unwrap();
        let has_domain_clause = if name == ":pair" {
            evaluation["blocks"]
                .as_object()
                .unwrap()
                .values()
                .any(|block| {
                    block["definition"] == "design"
                        && block["obligations"].as_array().unwrap().iter().any(|entry| {
                            entry["obligation"]["property"] == "ReachabilityTerminals"
                                && entry["obligation"]["target"] == "pair"
                        })
                })
        } else {
            evaluation["root"]["obligations"]
                .as_array()
                .unwrap()
                .iter()
                .any(|clause| {
                    clause["property"] == "ReachabilityTerminals" && clause["target"] == "pair"
                })
        };
        assert!(has_domain_clause, "{evaluation}");
        let right_binding = &expected["components"]["right"];
        assert_eq!(
            expected["component_bindings"][right_binding.as_str().unwrap()]["specification_id"],
            "illustrative.server.v1"
        );

        assert_source_matches_flat(&design, &expected);
        assert_source_matches_flat(&manifest, &expected);
        fs::write(&script, format!("# changed source\n{tcl}")).unwrap();
        let scratch = tempfile::tempdir().unwrap();
        let mismatch =
            physical::rebuild_matching(&manifest, scratch.path(), Default::default(), &seal)
                .unwrap_err();
        assert!(
            mismatch.to_string().contains("not built from these sources"),
            "{mismatch:#}"
        );
    }
}

#[test]
fn source_inspect_places_repeated_domains_and_unions_included_pins() {
    let dir = tempfile::tempdir().unwrap();
    let design = copy_switch_source(dir.path());
    let manifest = design.with_file_name("design.json");
    let script = design.with_file_name("constraints.tcl");
    let mut document: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    document["constraints"] = serde_json::json!(["constraints.tcl"]);
    let ordinary_manifest = serde_json::to_vec(&document).unwrap();
    let base = fs::read_to_string(&design)
        .unwrap()
        .replace("module design;", "module rack;");
    let domain = "current_block rack {\ncreate_network_domain pair\nset_property RT_REACHABILITY_TERMINALS [concat [get_pins left/uplink] [get_pins right/uplink]] [get_domains pair]\n}\n";
    let repeated = format!("{base}\nmodule design; rack second(); rack first(); endmodule\n");
    let exposed = base
        .replace("module rack;", "module rack(inout wire [15:0] ports);")
        .replace("wire [15:0] ports;", "");
    let included = format!(
        "{exposed}\nmodule design; wire [15:0] ports; wire c;
        rack unit(.ports(ports)); rt_server spare(.uplink(c));
        rt_fiber #(.LENGTH_MM(1000)) cable_c(.a(c), .b(ports[2])); endmodule\n"
    );
    let union = format!("{domain}current_block design {{\ncreate_network_domain whole\nset_property RT_REACHABILITY_TERMINALS [concat [get_domains unit:pair] [get_pins spare/uplink]] [get_domains whole]\n}}\n");
    for (source, tcl, domains) in [
        (
            &repeated,
            domain.to_owned(),
            serde_json::json!({
                "domain:first%3Apair": ["first/left/nic0","first/right/nic0"],
                "domain:second%3Apair": ["second/left/nic0","second/right/nic0"]
            }),
        ),
        (
            &repeated,
            domain.replace(
                "}\n",
                "set_property RT_MAX_HOP_COUNT 12 [get_domains pair]\n}\n",
            ),
            serde_json::json!({
                "domain:first%3Apair": ["first/left/nic0","first/right/nic0"],
                "domain:second%3Apair": ["second/left/nic0","second/right/nic0"]
            }),
        ),
        (
            &included,
            union,
            serde_json::json!({
                "domain:%3Awhole": ["spare/nic0","unit/left/nic0","unit/right/nic0"]
            }),
        ),
    ] {
        fs::write(&manifest, &ordinary_manifest).unwrap();
        fs::write(&design, source).unwrap();
        fs::write(&script, tcl).unwrap();
        let expected = flat_source_document(&design);
        assert_eq!(expected["fabric"]["required_reachability_domains"], domains);

        assert_source_matches_flat(&design, &expected);
        assert_source_matches_flat(&manifest, &expected);
    }
}

#[test]
fn anchored_source_inspection_replays_from_the_normalized_model() {
    use fabric_engine::model_store::{self, physical};

    let dir = tempfile::tempdir().unwrap();
    let design = copy_fixture(&dir.path().join("project"));
    let manifest = design.with_file_name("design.json");
    let (archive, seal, stored) = crate::common::build_physical_archive(&design);
    let expected = flat_source_document(&design);
    assert_source_matches_flat(&design, &expected);
    crate::common::assert_source_anchor_rebuilds(&manifest, &seal);

    let specs = design.with_file_name("devices.json");
    let original = fs::read(&specs).unwrap();
    let mut alternative: serde_json::Value = serde_json::from_slice(&original).unwrap();
    let authored_height =
        &mut alternative["components"][0]["facts"]["rack_units"]["value"]["literal"];
    assert_eq!(*authored_height, 2);
    *authored_height = serde_json::json!(3);
    fs::write(&specs, alternative.to_string()).unwrap();
    let (altered_archive, altered_seal, _altered_stored) =
        crate::common::build_physical_archive(&design);
    assert_ne!(altered_seal.model_id, seal.model_id);
    let altered_document = flat_source_document(&design);
    assert_source_matches_flat(&design, &altered_document);

    let scratch = tempfile::tempdir().unwrap();
    let mismatch = physical::rebuild_matching(&manifest, scratch.path(), Default::default(), &seal)
        .unwrap_err();
    assert!(
        mismatch
            .to_string()
            .contains("not built from these sources"),
        "{mismatch:#}"
    );

    // Tamper the installed component binding inside a copy of the original archive while keeping
    // the original source digest rows, reseal it, and verify both binding verification and source
    // rebuild reject the forged binding.
    let forged_dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(forged_dir.path().join("trust")).unwrap();
    let forged_db = forged_dir.path().join(model_store::MODEL_FILE);
    fs::copy(archive.path().join(model_store::MODEL_FILE), &forged_db).unwrap();
    let altered_db =
        rusqlite::Connection::open(altered_archive.path().join(model_store::MODEL_FILE)).unwrap();
    let (altered_binding_id, altered_binding_val): (String, String) = altered_db
        .query_row("select id, value from component_binding limit 1", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    drop(altered_db);
    let db = rusqlite::Connection::open(&forged_db).unwrap();
    let changed = db
        .execute(
            "update component_binding set value = ? where id != ?",
            rusqlite::params![altered_binding_val, altered_binding_id],
        )
        .unwrap();
    assert!(changed > 0);
    drop(db);
    let forged_seal = physical::seal(&forged_db).unwrap();
    fs::write(
        forged_dir.path().join(model_store::SEAL_FILE),
        forged_seal.to_json().unwrap(),
    )
    .unwrap();
    let (_, opened_forged) = physical::open_archive(forged_dir.path()).unwrap();
    assert!(physical::load_for_graph(&opened_forged).is_err());

    fs::write(&specs, original).unwrap();
    let scratch2 = tempfile::tempdir().unwrap();
    let binding_err =
        physical::rebuild_matching(&manifest, scratch2.path(), Default::default(), &forged_seal)
            .unwrap_err();
    assert!(
        binding_err
            .to_string()
            .contains("not built from these sources"),
        "{binding_err:#}"
    );
    assert!(stored.instances > 1);

    fs::remove_file(specs).unwrap();
    let scratch3 = tempfile::tempdir().unwrap();
    let missing_err =
        physical::rebuild_matching(&manifest, scratch3.path(), Default::default(), &seal)
            .unwrap_err();
    assert!(
        format!("{missing_err:#}").contains("devices.json"),
        "{missing_err:#}"
    );
}

#[test]
fn source_inspect_preserves_transparent_hierarchy_from_the_normalized_model() {
    let dir = tempfile::tempdir().unwrap();
    let design = copy_fixture(&dir.path().join("project"));
    let manifest = design.with_file_name("design.json");
    let mut source = fs::read_to_string(&design)
        .unwrap()
        .replace("module design;", "module pair;");
    source.push_str(
        "\nmodule cage; pair payload(); endmodule\nmodule design; cage bay(); endmodule\n",
    );
    fs::write(&design, source).unwrap();
    let expected = flat_source_document(&design);
    assert_source_matches_flat(&design, &expected);
    assert!(expected["components"]["bay/payload/left"].is_string());
    assert_eq!(
        expected["fabric"]["connections"][0]["segment_cable_ids"],
        serde_json::json!(["bay/payload/cable"])
    );

    assert_source_matches_flat(&design, &expected);
    assert_source_matches_flat(&manifest, &expected);
}

#[test]
fn source_inspect_preserves_cross_owner_routes_from_the_normalized_model() {
    for wrap_left in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let design = copy_fixture(&dir.path().join("project"));
        let manifest = design.with_file_name("design.json");
        let mut source = fs::read_to_string(&design)
            .unwrap()
            .replace(
                "module design;",
                "module bay(inout wire uplink); server inside(.uplink(uplink)); endmodule\nmodule design;",
            )
            .replace("server right(.uplink(right_end));", "bay right(.uplink(right_end));");
        let source_port = if wrap_left {
            source = source.replace(
                "server left(.uplink(left_end));",
                "bay left(.uplink(left_end));",
            );
            "left/inside/nic0"
        } else {
            "left/nic0"
        };
        fs::write(&design, source).unwrap();
        let expected = flat_source_document(&design);
        assert_source_matches_flat(&design, &expected);
        let connection = &expected["fabric"]["connections"][0];
        assert_eq!(connection["src_path"], source_port);
        assert_eq!(connection["dst_path"], "right/inside/nic0");

        assert_source_matches_flat(&design, &expected);
        assert_source_matches_flat(&manifest, &expected);
    }
}

fn copy_panel_fixture(name: &str, destination: &Path) -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog");
    fs::create_dir(destination).unwrap();
    for entry in fs::read_dir(root.join(name)).unwrap() {
        let entry = entry.unwrap();
        fs::copy(entry.path(), destination.join(entry.file_name())).unwrap();
    }
    destination.join("design.v")
}

#[test]
fn source_inspect_preserves_an_authored_physical_pin_binding() {
    let dir = tempfile::tempdir().unwrap();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for input in [
        "examples/designs/minimal-leaf-spine/design.v",
        "examples/designs/minimal-leaf-spine/design.json",
        "examples/designs/minimal-leaf-spine/constraints.tcl",
        "libraries/devices/fabric.v",
        "libraries/topologies/leaf_spine.v",
        "specifications/illustrative.json",
    ] {
        let destination = dir.path().join(input);
        fs::create_dir_all(destination.parent().unwrap()).unwrap();
        fs::copy(repo.join(input), destination).unwrap();
    }
    let project = dir.path().join("examples/designs/minimal-leaf-spine");
    let design = project.join("design.v");
    let manifest = project.join("design.json");
    let constraints = project.join("constraints.tcl");
    let original_manifest = fs::read(&manifest).unwrap();
    let expected = flat_source_document(&design);
    let pin = &expected["constraints"]["obligations"][0];
    assert_eq!(pin["property"], "PhysicalPort");
    assert_eq!(pin["target"], "hosts[0]/server/uplink");
    assert_eq!(pin["value"], "nic0");
    let loaded = assert_source_matches_flat(&design, &expected);

    let low_manifest = fs::read(&manifest).unwrap();
    assert!(loaded.instances > 1);
    assert_source_matches_flat(&manifest, &expected);

    let source = fs::read_to_string(&constraints).unwrap();
    fs::write(
        &constraints,
        source.replace("RT_PHYSICAL_PORT nic0", "RT_PHYSICAL_PORT other"),
    )
    .unwrap();
    fs::write(&manifest, original_manifest).unwrap();
    let ordinary_error = source_inspect_error(&design);
    assert!(
        ordinary_error.contains("binds to nic0, not other"),
        "{ordinary_error}"
    );
    fs::write(&manifest, low_manifest).unwrap();
    assert_eq!(source_inspect_error(&design), ordinary_error);
}

#[test]
fn saved_inspect_explains_fixed_hdl_pin_aliases() {
    use fabric_engine::term_graph::Val;
    use fabric_engine::verilog_hops::TerminalBindingEvidence;
    use fabric_verilog::constraints::ConstraintObligation;
    use serde_json::json;
    use std::collections::BTreeMap;

    let authoring = tempfile::tempdir().unwrap();
    let outputs = tempfile::tempdir().unwrap();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut cases = Vec::new();
    for (name, case, index) in [
        ("minimal-leaf-spine", "root", None),
        ("minimal-leaf-spine", "scalar", None),
        ("rack-to-chip", "indexed", Some(0)),
        ("rack-to-chip", "ascending", Some(5)),
    ] {
        let relative = Path::new("examples/designs").join(name);
        let source = repo.join(&relative);
        let project = authoring.path().join(case).join(&relative);
        copy_inspection_inputs(
            &source,
            &project,
            &flat_source_document(&source.join("design.v")),
        );
        let design = project.join("design.v");
        if case == "root" {
            fs::write(
                project.join("constraints.tcl"),
                "set_property RT_PHYSICAL_PORT nic0 [get_pins {hosts[0]/server/uplink}]\n",
            )
            .unwrap();
        }
        if case == "ascending" {
            let library = authoring
                .path()
                .join(case)
                .join("libraries/devices/rack_components.v");
            let mut text = fs::read_to_string(&library).unwrap();
            let declaration =
                "module rt_computer #(parameter GPU_COUNT=0)(inout wire [1:0] uplink);";
            assert_eq!(text.matches(declaration).count(), 1);
            text = text.replace(declaration, &declaration.replace("[1:0]", "[4:5]"));
            fs::write(library, text).unwrap();
            let tcl = project.join("constraints.tcl");
            let mut text = fs::read_to_string(&tcl)
                .unwrap()
                .replace("host/uplink[0]", "host/uplink[5]");
            text.push_str("\ncurrent_block rt_computer_rack {\n    set_property RT_PHYSICAL_PORT nic1 [get_pins {servers[1]/host/uplink[4]}]\n}\n");
            fs::write(tcl, text).unwrap();
        }
        let flat = flat_source_document(&design);
        let expected: BTreeMap<_, ConstraintObligation> = flat["constraints"]["obligations"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|clause| clause["property"] == "PhysicalPort")
            .map(|clause| {
                (
                    clause["target"].as_str().unwrap().to_owned(),
                    serde_json::from_value(clause.clone()).unwrap(),
                )
            })
            .collect();
        assert_eq!(expected.len(), if case == "ascending" { 2 } else { 1 });
        assert!(flat["resolution"]["selected_ports"]
            .as_array()
            .is_none_or(Vec::is_empty));

        let archive = outputs.path().join(format!("{case}.graph"));
        build_saved_inspection_archive(&design, &archive);
        verify_saved_inspection_replay(&design, &archive);
        cases.push((case, archive, expected, index));
    }
    authoring.close().unwrap();

    for (case, archive, expected, index) in cases {
        for input in [&archive, &archive.join(MODEL_FILE)] {
            let report = saved_inspection_without_authoring(input);
            let classes = report["producer_facts"]["fixed_port_aliases"]
                .as_array()
                .unwrap_or_else(|| {
                    panic!(
                        "{input:?}: {}",
                        report["producer_facts_unavailable"]["fixed_port_aliases"]
                    )
                });
            let mut found = BTreeMap::new();
            for class in classes {
                assert_eq!(class["instances"], "1");
                for row in class["bindings"].as_array().unwrap() {
                    let mut clause: ConstraintObligation =
                        serde_json::from_value(row["clause"].clone()).unwrap();
                    let binding: TerminalBindingEvidence =
                        serde_json::from_value(row["binding"].clone()).unwrap();
                    let mut owner = binding.owner.canonical();
                    if let Some(first_index) = index {
                        assert_eq!(clause.scope.as_deref(), Some(""));
                        if clause.target == format!("servers[0]/host/uplink[{first_index}]") {
                            assert_eq!(binding.position, 0);
                            assert_eq!(binding.hdl_index, Some(first_index));
                            assert_eq!(binding.terminal, "nic0");
                        } else {
                            assert_eq!(case, "ascending");
                            assert_eq!(clause.target, "servers[1]/host/uplink[4]");
                            assert_eq!(binding.position, 1);
                            assert_eq!(binding.hdl_index, Some(4));
                            assert_eq!(binding.terminal, "nic1");
                        }
                        clause.scope = Some("rack".into());
                        clause.target = format!("rack/{}", clause.target);
                        owner = format!("rack/{owner}");
                    } else {
                        assert_eq!(clause.scope.as_deref(), (case == "scalar").then_some(""));
                        assert_eq!(clause.target, "hosts[0]/server/uplink");
                        assert_eq!(binding.position, 0);
                        assert_eq!(binding.hdl_index, None);
                        assert_eq!(binding.terminal, "nic0");
                    }
                    assert_eq!(owner, clause.target.rsplit_once('/').unwrap().0);
                    assert_eq!(binding.interface, "uplink");
                    assert!(found.insert(clause.target.clone(), clause).is_none());
                }
            }
            assert_eq!(found, expected);
        }
    }

    let (original, _) = stored(&outputs.path().join("ascending.graph"));
    let declared: Vec<_> = original
        .graph
        .rows("term_fact")
        .iter()
        .filter_map(|row| match row.as_slice() {
            [Val::Int(term), name, _] if *name == Val::text("fixed_port_alias_ranges") => {
                Some(*term)
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        declared.len(),
        1,
        "both named pins share one HDL interface declaration"
    );
    let reject = |path: &Path, diagnostic: &str| {
        for operand in [path.to_owned(), path.join(MODEL_FILE)] {
            let report = saved_inspection_without_authoring(&operand);
            assert!(report["producer_facts"]["fixed_port_aliases"].is_null());
            let error = report["producer_facts_unavailable"]["fixed_port_aliases"]
                .as_str()
                .unwrap();
            assert!(error.contains(diagnostic), "{error}");
        }
    };
    let ascending = outputs.path().join("ascending.graph");
    for (name, first, step, diagnostic) in [
        ("direction", 4, 1, "binds to nic1, not nic0"),
        ("offset", 7, -1, "outside its saved HDL range"),
    ] {
        let changed = outputs.path().join(name);
        reseal_physical(&ascending, &changed, |db| {
            assert_eq!(
                db.execute(
                    "update wire_binding set first=?,step=?
                where cell='' and pin='uplink' and first=5 and step=-1
                  and owner=(select definition from physical_term where id=?)",
                    rusqlite::params![first, step, declared[0]]
                )
                .unwrap(),
                1
            );
        });
        reject(&changed, diagnostic);
    }
    for (case, target) in [
        ("root", "hosts[0]/server/uplink"),
        ("ascending", "servers[0]/host/uplink[5]"),
    ] {
        let archive = outputs.path().join(format!("{case}.graph"));
        let changed = outputs.path().join(format!("{case}-terminal"));
        reseal_physical(&archive, &changed, |db| {
            change_evaluation(db, |evaluation| {
                let clause = if case == "root" {
                    evaluation["root"]["obligations"]
                        .as_array_mut()
                        .unwrap()
                        .iter_mut()
                        .find(|clause| clause["target"] == target)
                        .unwrap()
                } else {
                    evaluation["blocks"]
                        .as_object_mut()
                        .unwrap()
                        .values_mut()
                        .flat_map(|block| block["obligations"].as_array_mut().unwrap())
                        .map(|entry| &mut entry["obligation"])
                        .find(|clause| clause["target"] == target)
                        .unwrap()
                };
                let mut forged: ConstraintObligation =
                    serde_json::from_value(clause.clone()).unwrap();
                forged.value =
                    fabric_verilog::constraints::ConstraintValue::Text("nic1".to_owned());
                assert_eq!(db.execute("update authored_clause set value=? where target=? and rule='RT_PHYSICAL_PORT'",
                    rusqlite::params![serde_json::to_string(&forged.value).unwrap(),target]).unwrap(), 1);
                *clause = json!(forged);
            });
        });
        reject(&changed, "binds to nic0, not nic1");
    }
}

#[test]
fn source_inspect_preserves_authored_panel_routes_from_the_normalized_model() {
    for (name, panels, links, segments) in [
        ("lane-trace-panels", 2, 8, 3),
        ("panel-breakout", 2, 16, 3),
        ("spine-lead-panel", 1, 2, 2),
        ("single-panel-route", 2, 1, 3),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let design = copy_panel_fixture(name, &dir.path().join("source"));
        let manifest = design.with_file_name("design.json");
        let expected = flat_source_document(&design);
        let connections = expected["fabric"]["connections"].as_array().unwrap();
        assert_eq!(connections.len(), links, "{name}");
        assert!(connections.iter().all(|connection| {
            connection["segment_cable_ids"].as_array().unwrap().len() == segments
        }));
        assert_eq!(
            expected["fabric"]["panels"].as_array().unwrap().len(),
            panels
        );

        let graph = dir.path().join("panel.graph");
        let output = cli()
            .arg("build")
            .arg(&manifest)
            .arg("-o")
            .arg(&graph)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(graph.join(MODEL_FILE).is_file() && !graph.join("system-model.json").exists());
        let (_, seal) = stored(&graph);

        assert_source_matches_flat(&design, &expected);
        assert_source_matches_flat(&manifest, &expected);

        fs::rename(design.parent().unwrap(), dir.path().join("retired")).unwrap();
        assert!(!manifest.exists());
        let output = cli()
            .env("COMPUTWIN_YOSYS", dir.path().join("unavailable"))
            .arg("inspect")
            .arg(&graph)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let saved: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(saved["model_id"], seal.model_id, "{name}");
    }
}

#[test]
fn source_inspect_keeps_the_broken_panel_path_diagnostic() {
    let dir = tempfile::tempdir().unwrap();
    let design = copy_panel_fixture("lane-trace-panels", &dir.path().join("source"));
    let manifest = design.with_file_name("design.json");
    let contents = fs::read_to_string(&design).unwrap();
    let trunks = "for (i = 0; i < 8; i = i + 1) begin: trunks";
    assert!(contents.contains(trunks));
    fs::write(
        &design,
        contents.replace(trunks, "for (i = 0; i < 7; i = i + 1) begin: trunks"),
    )
    .unwrap();
    let original = source_inspect_error(&design);
    assert!(
        original.contains("dangling passive cable path"),
        "{original}"
    );

    assert_eq!(source_inspect_error(&manifest), original);
}

#[test]
fn source_inspect_preserves_generated_and_escaped_scopes_from_the_normalized_model() {
    use serde_json::json;

    let declaration = "server right(.uplink(right_end));";
    for (replacement, endpoint, local_id, path) in [
        (
            format!("generate if (1) begin : branch\n    {declaration}\nend endgenerate"),
            "branch/right/nic0",
            "branch.right",
            json!([
                {"kind": "generate", "name": "branch", "index": null},
                {"kind": "instance", "name": "right"}
            ]),
        ),
        (
            "genvar i; generate for (i = -2; i < -1; i = i+1) begin : slot\n\
                if (1) begin : lane\n\
                    port_owner right(.uplink(right_end));\n\
                end\n\
            end endgenerate"
                .into(),
            "slot[-2]/lane/right/inside/nic0",
            "inside",
            json!([
                {"kind": "generate", "name": "slot", "index": -2},
                {"kind": "generate", "name": "lane", "index": null},
                {"kind": "instance", "name": "right"},
                {"kind": "instance", "name": "inside"}
            ]),
        ),
        (
            r"server \right[5]/fiber (.uplink(right_end));".into(),
            "right%5B5%5D%2Ffiber/nic0",
            "right[5]/fiber",
            json!([{"kind": "instance", "name": "right[5]/fiber"}]),
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let design = copy_fixture(&dir.path().join("project"));
        let manifest = design.with_file_name("design.json");
        let source = fs::read_to_string(&design)
            .unwrap()
            .replace(
                "module design;",
                "module port_owner(inout wire uplink); server inside(.uplink(uplink)); endmodule\nmodule design;",
            )
            .replace(declaration, &replacement);
        fs::write(&design, source).unwrap();
        let expected = flat_source_document(&design);
        assert_source_matches_flat(&design, &expected);
        assert_eq!(expected["fabric"]["connections"][0]["dst_path"], endpoint);
        assert!(expected["hierarchy_context"]["modeled_scopes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|scope| scope["local_id"] == local_id && scope["path"] == path));

        assert_source_matches_flat(&design, &expected);
        assert_source_matches_flat(&manifest, &expected);
    }
}

#[test]
fn source_inspect_reports_named_disconnected_pairs_from_the_normalized_model() {
    let dir = tempfile::tempdir().unwrap();
    let design = copy_fixture(&dir.path().join("project"));

    let source = fs::read_to_string(&design).unwrap();
    let direct = "    fiber cable(.a(left_end), .b(right_end));";
    assert!(source.contains(direct));
    fs::write(
        &design,
        source.replace(
            direct,
            &format!(
                "{direct}\n    wire a_net, b_net;\n    server a_host(.uplink(a_net));\n    \
                 server b_host(.uplink(b_net));\n    fiber disjoint(.a(a_net), .b(b_net));"
            ),
        ),
    )
    .unwrap();
    let ordinary = source_inspect_error(&design);
    assert!(ordinary.contains("graph.full_mesh_reachability: 4 required pair(s)"));
    assert!(ordinary.contains("graph.fabric_only_reachability: at least 4 compute NIC pair(s)"));

    assert_eq!(source_inspect_error(&design), ordinary);
}

/// The finite parameter search is inspectable after retiring the project.
#[test]
fn inspect_reopens_nanodc_parameter_resolution_without_sources() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project");
    fs::create_dir(&project).unwrap();
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/designs/nanodc-mixed-media");
    for name in [
        "design.v",
        "design.json",
        "specifications.json",
        "constraints.tcl",
    ] {
        fs::copy(fixture.join(name), project.join(name)).unwrap();
    }
    let manifest = project.join("design.json");
    let mut authoring: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    authoring["parameters"] = serde_json::json!({});
    authoring["parameter_domains"] = serde_json::json!({"OPEN_USB": [0, 1]});
    fs::write(&manifest, serde_json::to_vec(&authoring).unwrap()).unwrap();
    let design = project.join("design.v");
    let flat = cli().arg("inspect").arg(&design).output().unwrap();
    assert!(flat.status.success(), "{flat:?}");
    let flat: serde_json::Value = serde_json::from_slice(&flat.stdout).unwrap();
    let expected = &flat["producer_facts"]["resolution"];
    assert_eq!(expected["selected"]["OPEN_USB"], 0);
    let choices = expected["candidates"].as_array().unwrap();
    assert_eq!(choices.len(), 2);
    assert_eq!(choices[0]["parameters"]["OPEN_USB"], 0);
    assert_eq!(choices[0]["feasible"], true);
    assert_eq!(choices[1]["parameters"]["OPEN_USB"], 1);
    assert_eq!(choices[1]["feasible"], false);
    assert!(choices[1]["rejection"]
        .as_str()
        .unwrap()
        .contains("management_usb"));

    fs::write(&manifest, serde_json::to_vec(&authoring).unwrap()).unwrap();
    let graph = dir.path().join("model.graph");
    let build = cli()
        .arg("build")
        .arg(&design)
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap();
    assert!(build.status.success(), "{build:?}");
    assert!(graph.join(MODEL_FILE).is_file());
    assert!(!graph.join("meta.json").exists());
    fs::rename(&project, dir.path().join("retired-source")).unwrap();
    let reopened = cli()
        .env("COMPUTWIN_YOSYS", "/does/not/exist")
        .arg("inspect")
        .arg(&graph)
        .output()
        .unwrap();
    assert!(reopened.status.success(), "{reopened:?}");
    let reopened: serde_json::Value = serde_json::from_slice(&reopened.stdout).unwrap();
    assert_eq!(&reopened["producer_facts"]["resolution"], expected);
    assert_eq!(
        reopened["producer_facts"]["evidence"]["parameters"],
        flat["producer_facts"]["evidence"]["parameters"]
    );
    assert_eq!(
        reopened["producer_facts"]["evidence"]["parameters"]["OPEN_USB"],
        0
    );
}

/// RT-ARCH-794: an explicitly unknown cable length builds, persists in the
/// unknown-length formats with its reason, and reopens through validation.
#[test]
fn unknown_cable_length_builds_persists_and_reopens() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project");
    let design = copy_fixture(&project);
    let path = project.join("devices.json");
    let mut specifications: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    specifications["components"][1]["facts"]["length"]["value"] =
        serde_json::json!({"unknown":"stock length not supplied"});
    fs::write(&path, serde_json::to_vec(&specifications).unwrap()).unwrap();
    let output = dir.path().join("system.graph");
    let built = cli()
        .arg("build")
        .arg(design)
        .arg("-o")
        .arg(&output)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let (model, seal) = stored(&output);
    assert!(seal.graph.is_none());
    let fabric = model.fabric().unwrap();
    let connection = &fabric.connections[0];
    assert_eq!(connection.length_nm, None);
    assert_eq!(
        connection.length_unknown.as_deref(),
        Some("stock length not supplied")
    );
    fs::remove_dir_all(project).unwrap();
    assert!(!output.join("meta.json").exists());
    assert!(!output.join("lower.receipt.json").exists());
    for command in ["validate", "info"] {
        let reopened = cli()
            .env("COMPUTWIN_YOSYS", "/does/not/exist")
            .arg(command)
            .arg(&output)
            .output()
            .unwrap();
        assert!(
            reopened.status.success(),
            "{command}: {}{}",
            String::from_utf8_lossy(&reopened.stdout),
            String::from_utf8_lossy(&reopened.stderr)
        );
    }
    let trace = cli()
        .env("COMPUTWIN_YOSYS", "/does/not/exist")
        .args(["trace", "--from", "left/nic0", "--to", "right/nic0"])
        .arg(&output)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&trace.stdout);
    assert!(
        trace.status.success(),
        "{text}{}",
        String::from_utf8_lossy(&trace.stderr)
    );
    assert!(
        text.contains("length=unknown (stock length not supplied)"),
        "{text}"
    );
    let workspace = dir.path().join("workspace");
    let saved = cli()
        .env("COMPUTWIN_YOSYS", "/does/not/exist")
        .arg("design")
        .arg("-w")
        .arg(&workspace)
        .arg(&output)
        .output()
        .unwrap();
    assert!(
        saved.status.success(),
        "{}",
        String::from_utf8_lossy(&saved.stderr)
    );
    let artifacts = dir.path().join("artifacts");
    let exported = cli()
        .env("COMPUTWIN_YOSYS", "/does/not/exist")
        .arg("artifacts")
        .arg("-w")
        .arg(&workspace)
        .arg("-o")
        .arg(&artifacts)
        .arg("--cable-schedule")
        .output()
        .unwrap();
    assert!(
        exported.status.success(),
        "{}",
        String::from_utf8_lossy(&exported.stderr)
    );
    let schedule = fs::read_to_string(artifacts.join("cable_schedule.csv")).unwrap();
    assert!(
        schedule.contains(",2,unknown (stock length not supplied),fiber,"),
        "{schedule}"
    );
}

#[test]
fn source_inspect_places_weighted_latency_witnesses_at_each_rack() {
    let dir = tempfile::tempdir().unwrap();
    let design = copy_switch_source(dir.path());
    let manifest = design.with_file_name("design.json");
    let script = design.with_file_name("constraints.tcl");
    let mut project: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    project["constraints"] = serde_json::json!(["constraints.tcl"]);
    fs::write(&manifest, serde_json::to_vec(&project).unwrap()).unwrap();
    let rack = fs::read_to_string(&design)
        .unwrap()
        .replace("module design;", "module rack;");
    fs::write(
        &design,
        format!("{rack}\nmodule design; rack second(); rack first(); endmodule\n"),
    )
    .unwrap();
    fs::write(
        &script,
        "current_block rack {
create_network_domain pair
set_property RT_REACHABILITY_TERMINALS [concat [get_pins left/uplink] [get_pins right/uplink]] [get_domains pair]
set_property RT_MAX_LATENCY_PS 1000000000 [get_domains pair]
}\n",
    )
    .unwrap();
    let expected = flat_source_document(&design);
    let expected_domains = expected["latency_bounds"]["domains"].as_array().unwrap();
    assert_eq!(expected_domains.len(), 1);
    let domain = &expected_domains[0];
    assert_eq!(domain["domain"], "domain:first%3Apair");
    assert_eq!(domain["instances"], 2);
    assert_eq!(domain["furthest"][0], "first/left/nic0");
    assert_eq!(
        domain["classes"][0]["contributions"][0]["instance"],
        "first/leaf"
    );
    assert_eq!(
        domain["unstated"][0]["example"],
        "first/left/nic0 -> first/leaf/p0"
    );
    let loaded = assert_source_matches_flat(&design, &expected);
    let compact = loaded.latency_bounds().unwrap().unwrap();
    assert_eq!(compact.domains.len(), 1);
    assert_eq!(compact.domains[0].instances, 2);
    assert_source_matches_flat(&manifest, &expected);
}

#[test]
fn source_inspect_places_latency_paths_from_the_enclosing_island() {
    let dir = tempfile::tempdir().unwrap();
    let design = copy_switch_source(dir.path());
    let manifest = design.with_file_name("design.json");
    let mut project: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    project["constraints"] = serde_json::json!(["constraints.tcl"]);
    fs::write(&manifest, serde_json::to_vec(&project).unwrap()).unwrap();
    fs::write(
        &design,
        "module pod(inout wire [1:0] up);
    wire na, nb;
    rt_server a(.uplink(na));
    rt_server b(.uplink(nb));
    rt_fiber #(.LENGTH_MM(1000)) ca(.a(na),.b(up[0]));
    rt_fiber #(.LENGTH_MM(1500)) cb(.a(nb),.b(up[1]));
endmodule
module mid;
    genvar j;
    for (j = 0; j < 2; j = j+1) begin : pods
        wire [15:0] lp;
        rt_leaf16 leaf(.p(lp));
        pod p(.up(lp[1:0]));
    end
endmodule
module design;
    mid second();
    mid first();
endmodule\n",
    )
    .unwrap();
    fs::write(
        design.with_file_name("constraints.tcl"),
        "current_block pod {
create_network_domain pair
set_property RT_REACHABILITY_TERMINALS [concat [get_pins a/uplink] [get_pins b/uplink]] [get_domains pair]
set_property RT_MAX_LATENCY_PS 1000000000 [get_domains pair]
}\n",
    )
    .unwrap();

    let expected = flat_source_document(&design);
    let loaded = assert_source_matches_flat(&design, &expected);
    let compact = loaded.latency_bounds().unwrap().unwrap();
    assert_eq!(compact.domains.len(), 2);
    assert!(compact.domains.iter().all(|result| result.instances == 2));
    let domains = expected["latency_bounds"]["domains"].as_array().unwrap();
    assert_eq!(domains.len(), 2);
    for (pod, domain) in domains.iter().enumerate() {
        assert_eq!(domain["instances"], 2);
        let instance = domain["classes"][0]["contributions"][0]["instance"]
            .as_str()
            .unwrap();
        assert!(
            instance == format!("first/pods[{pod}]/leaf")
                || instance == format!("second/pods[{pod}]/leaf"),
            "{instance}"
        );
    }

    assert_source_matches_flat(&manifest, &expected);
}
#[test]
fn saved_net_sets_resolve_only_the_selected_cables_inside_each_block() {
    use serde_json::{json, Value};
    let sources = tempfile::tempdir().unwrap();
    let outputs = tempfile::tempdir().unwrap();
    let source = copy_fixture(&sources.path().join("nets"));
    let pair = fs::read_to_string(&source)
        .unwrap()
        .replace("module design;", "module pair;");
    fs::write(&source, format!("{pair}\nmodule bank; genvar i; generate for (i=0;i<12;i=i+1) begin:g pair u(); end endgenerate endmodule\nmodule design; bank a(); bank b(); endmodule\n")).unwrap();
    let manifest = source.with_file_name("design.json");
    let mut design: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    design["constraints"] = json!(["constraints.tcl"]);
    fs::write(&manifest, design.to_string()).unwrap();
    fs::write(source.with_file_name("constraints.tcl"), r#"current_block pair {
  create_network_domain link
  set_property RT_REACHABILITY_TERMINALS [concat [get_pins left/uplink] [get_pins right/uplink]] [get_domains link]
}
set_property RT_REQUIRE_MODE eth100 [get_nets -regexp {^(a|b)/g\[(2|3|10)\]/u/left_end$}]
set_property RT_MIN_RATE_BPS 100000000000 [get_nets {a/g[0]/u/right_end}]
"#).unwrap();
    let mut exact = json!({
        "a/g[0]/u/right_end": ["a/g[0]/u/cable"],
    });
    for bank in ["a", "b"] {
        for index in [2, 3, 10] {
            exact[format!("{bank}/g[{index}]/u/left_end")] =
                json!([format!("{bank}/g[{index}]/u/cable")]);
        }
    }
    assert_eq!(exact.as_object().unwrap().len(), 7, "{exact}");

    let archive = outputs.path().join("nets.graph");
    build_saved_inspection_archive(&source, &archive);
    verify_saved_inspection_replay(&source, &archive);
    sources.close().unwrap();
    for operand in [&archive, &archive.join(MODEL_FILE)] {
        let report = saved_inspection_without_authoring(operand);
        let fact = &report["producer_facts"]["constrained_net_cables"];
        assert!(
            fact.is_object(),
            "{}",
            report["producer_facts_unavailable"]["constrained_net_cables"]
        );
        let definitions = report["terms"]["definitions"].as_object().unwrap();
        let scopes = fact["sets"].as_object().unwrap();
        assert_eq!(scopes.len(), 1);
        let (root, refs) = scopes.iter().next().unwrap();
        assert_eq!(*root, report["terms"]["root_term"].to_string());
        let refs = refs.as_object().unwrap();
        assert_eq!(refs.len(), 1);
        let root_node = &fact["nodes"][refs.values().next().unwrap().as_str().unwrap()];
        assert_eq!(root_node["term"].to_string(), *root);
        let root_runs = root_node["runs"].as_array().unwrap();
        assert_eq!(root_runs.len(), 1);
        assert_eq!(root_runs[0][0], json!([0, 2]));
        let node = &fact["nodes"][root_runs[0][1].as_str().unwrap()];
        let bank = node["term"].to_string();
        assert_eq!(definitions[&bank]["label"], "bank");
        assert_eq!(definitions[&bank]["placements"], "2");
        let runs = node["runs"].as_array().unwrap();
        assert_eq!(
            runs.len(),
            2,
            "cells 2 and 3 share one run; cell 10 is separate"
        );
        assert_eq!(fact["nodes"].as_object().unwrap().len(), 3);
        let mut projected = fact["root"].as_object().unwrap().clone();
        for owner in ["a", "b"] {
            for run in runs {
                let leaf = &fact["nodes"][run[1].as_str().unwrap()];
                for i in run[0][0].as_u64().unwrap()..run[0][1].as_u64().unwrap() {
                    let cell = &definitions[&bank]["cells"][i as usize];
                    assert_eq!(cell["term"], leaf["term"]);
                    let path = format!("{owner}/{}", cell["name"].as_str().unwrap());
                    for (net, cables) in leaf["cables"].as_object().unwrap() {
                        let actual: Vec<_> = cables
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|c| format!("{path}/{}", c.as_str().unwrap()))
                            .collect();
                        assert!(projected
                            .insert(format!("{path}/{net}"), json!(actual))
                            .is_none());
                    }
                }
            }
        }
        assert_eq!(json!(projected), exact);
    }

    // A valid new seal over a missing selected wire must not turn a three-cell range into
    // an apparently complete report for the remaining selected cells.
    let bad = outputs.path().join("missing-wire.graph");
    reseal_selector_change(&archive, &bad, REMOVE_SELECTED_WIRE, "$.left_end");
    assert_resealed_inspection_rejected(&bad, "does not rebuild from its pattern");
}

#[test]
fn saved_net_sets_resolve_exported_aliases_in_the_enclosing_wiring() {
    use serde_json::{json, Value};

    fn project_members(
        fact: &Value,
        definitions: &serde_json::Map<String, Value>,
        node: &str,
        prefix: &str,
        cables: &Value,
        selected: &mut serde_json::Map<String, Value>,
    ) {
        let node = &fact["members"][node];
        for alias in node["aliases"].as_array().unwrap() {
            assert!(selected
                .insert(
                    format!("{prefix}{}", alias.as_str().unwrap()),
                    cables.clone()
                )
                .is_none());
        }
        let term = node["term"].to_string();
        for run in node["runs"].as_array().unwrap() {
            let below = run[1].as_str().unwrap();
            for index in run[0][0].as_u64().unwrap()..run[0][1].as_u64().unwrap() {
                let child = &definitions[&term]["cells"][index as usize];
                assert_eq!(child["term"], fact["members"][below]["term"]);
                project_members(
                    fact,
                    definitions,
                    below,
                    &format!("{prefix}{}/", child["name"].as_str().unwrap()),
                    cables,
                    selected,
                );
            }
        }
    }

    fn project_node(
        fact: &Value,
        definitions: &serde_json::Map<String, Value>,
        node: &str,
        prefix: &str,
        cables: &mut serde_json::Map<String, Value>,
    ) {
        let node = &fact["nodes"][node];
        for (net, found) in node["cables"].as_object().unwrap() {
            let qualified = found
                .as_array()
                .unwrap()
                .iter()
                .map(|path| format!("{prefix}{}", path.as_str().unwrap()))
                .collect::<Vec<_>>();
            assert!(cables
                .insert(format!("{prefix}{net}"), json!(qualified))
                .is_none());
        }
        if let Some(groups) = node["groups"].as_array() {
            for group in groups {
                let cables_at_closure = json!(group["cables"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|path| format!("{prefix}{}", path.as_str().unwrap()))
                    .collect::<Vec<_>>());
                let members = group["members"].as_str().unwrap();
                assert_eq!(node["term"], fact["members"][members]["term"]);
                project_members(
                    fact,
                    definitions,
                    members,
                    prefix,
                    &cables_at_closure,
                    cables,
                );
            }
        }
        let term = node["term"].to_string();
        for run in node["runs"].as_array().unwrap() {
            let below = run[1].as_str().unwrap();
            for index in run[0][0].as_u64().unwrap()..run[0][1].as_u64().unwrap() {
                let child = &definitions[&term]["cells"][index as usize];
                assert_eq!(child["term"], fact["nodes"][below]["term"]);
                project_node(
                    fact,
                    definitions,
                    below,
                    &format!("{prefix}{}/", child["name"].as_str().unwrap()),
                    cables,
                );
            }
        }
    }

    #[derive(Clone, Copy)]
    enum Export {
        One,
        Aliased,
        RepeatedCells,
        NestedCells,
    }

    for (export, width, wanted) in [
        (Export::One, 6, [1, 2, 5]),
        (Export::One, 12, [2, 3, 10]),
        (Export::Aliased, 6, [1, 2, 5]),
        (Export::Aliased, 12, [2, 3, 10]),
        (Export::RepeatedCells, 6, [1, 2, 5]),
        (Export::RepeatedCells, 12, [2, 3, 10]),
        (Export::NestedCells, 6, [1, 2, 5]),
        (Export::NestedCells, 12, [2, 3, 10]),
    ] {
        let sources = tempfile::tempdir().unwrap();
        let outputs = tempfile::tempdir().unwrap();
        let source = copy_fixture(&sources.path().join("nets"));
        let raw = fs::read_to_string(&source).unwrap();
        let (endpoint, pattern, aliases): (_, _, &[&str]) = match export {
            Export::One => (
                "module endpoint(inout wire p); server left(.uplink(p)); endmodule",
                "p",
                &["p"],
            ),
            Export::Aliased => (
                "module endpoint(inout wire p); wire q; assign q = p; server left(.uplink(q)); endmodule",
                "(p|q)",
                &["p", "q"],
            ),
            Export::RepeatedCells => (
                r#"(* blackbox, rt_spec = "example.alias-tray.v1" *)
module placeholder(); endmodule
module passive_alias(input wire p);
    placeholder tray();
endmodule
module endpoint(inout wire p);
    server left(.uplink(p));
    (* keep *) passive_alias tap0(.p(p));
    (* keep *) passive_alias tap1(.p(p));
endmodule"#,
                "tap[01]/p",
                &["tap0/p", "tap1/p"],
            ),
            Export::NestedCells => (
                r#"(* blackbox, rt_spec = "example.alias-tray.v1" *)
module placeholder(); endmodule
module passive_alias(input wire p);
    placeholder tray();
endmodule
module alias_bank(input wire p);
    (* keep *) passive_alias tap0(.p(p));
    (* keep *) passive_alias tap1(.p(p));
endmodule
module endpoint(inout wire p);
    server left(.uplink(p));
    (* keep *) alias_bank branch0(.p(p));
    (* keep *) alias_bank branch1(.p(p));
endmodule"#,
                "branch[01]/tap[01]/p",
                &["branch0/tap0/p", "branch0/tap1/p", "branch1/tap0/p", "branch1/tap1/p"],
            ),
        };
        if matches!(export, Export::RepeatedCells | Export::NestedCells) {
            let facts = source.with_file_name("devices.json");
            let mut specs: Value = serde_json::from_slice(&fs::read(&facts).unwrap()).unwrap();
            specs["components"].as_array_mut().unwrap().push(json!({
                "id":"example.alias-tray.v1",
                "revision":"1",
                "kind":"tray",
                "source":{"title":"Terminal-free tray in the alias test","reference":"fixture","revision":"1"}
            }));
            fs::write(facts, specs.to_string()).unwrap();
        }
        let pair = raw
            .replace("module design;", &format!("{endpoint}\nmodule pair;"))
            .replace(
                "server left(.uplink(left_end));",
                "endpoint u(.p(left_end));",
            );
        assert!(pair.contains("endpoint u(.p(left_end));"));
        fs::write(
            &source,
            format!(
                "{pair}\nmodule bank; genvar i; generate for (i=0;i<{width};i=i+1) begin:g pair u(); end endgenerate endmodule\nmodule design; bank a(); bank b(); endmodule\n"
            ),
        )
        .unwrap();
        let manifest = source.with_file_name("design.json");
        let mut design: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        design["constraints"] = json!(["constraints.tcl"]);
        fs::write(&manifest, design.to_string()).unwrap();
        let [i, j, k] = wanted;
        fs::write(
            source.with_file_name("constraints.tcl"),
            format!(
                r#"current_block pair {{
create_network_domain link
set_property RT_REACHABILITY_TERMINALS [concat [get_pins u/left/uplink] [get_pins right/uplink]] [get_domains link]
}}
set_property RT_REQUIRE_MODE eth100 [get_nets -regexp {{^(a|b)/g\[({i}|{j}|{k})\]/u/u/{pattern}$}}]
set_property RT_MIN_RATE_BPS 100000000000 [get_nets {{a/g[{i}]/u/right_end}}]
"#
            ),
        )
        .unwrap();
        let mut exact = json!({});
        exact[format!("a/g[{i}]/u/right_end")] = json!([format!("a/g[{i}]/u/cable")]);
        for bank in ["a", "b"] {
            for index in wanted {
                for alias in aliases {
                    exact[format!("{bank}/g[{index}]/u/u/{alias}")] =
                        json!([format!("{bank}/g[{index}]/u/cable")]);
                }
            }
        }

        let archive = outputs.path().join("nets.graph");
        build_saved_inspection_archive(&source, &archive);
        verify_saved_inspection_replay(&source, &archive);
        if width == 6 {
            let saved_manifest = fs::read(&manifest).unwrap();
            let correct = fs::read_to_string(&source).unwrap();
            let miswired =
                correct.replace("endpoint u(.p(left_end));", "endpoint u(.p(right_end));");
            assert_ne!(miswired, correct);
            fs::write(&source, miswired).unwrap();
            fs::write(&manifest, design.to_string()).unwrap();
            let scratch = tempfile::tempdir().unwrap();
            let expected = fabric_engine::model_store::physical::build_archive(
                &source,
                scratch.path(),
                Default::default(),
                false,
            )
            .err()
            .expect("the physical compiler must reject the miswired cable");
            let missing = "cable/a requires exactly one physical endpoint, got 0";
            assert!(format!("{expected:#}").contains(missing), "{expected:#}");
            fs::write(&manifest, saved_manifest).unwrap();
            let actual = cli()
                .arg("build")
                .arg(&source)
                .arg("-o")
                .arg(outputs.path().join("miswired.graph"))
                .output()
                .unwrap();
            let message = String::from_utf8(actual.stderr).unwrap();
            assert!(
                !actual.status.success() && message.contains(missing),
                "{message}"
            );
        }
        if matches!(export, Export::NestedCells) && width == 12 {
            let rules = source.with_file_name("constraints.tcl");
            let valid = fs::read_to_string(&rules).unwrap();
            fs::write(
                &rules,
                valid.replace("RT_REQUIRE_MODE eth100", "RT_REQUIRE_MODE invalid_mode"),
            )
            .unwrap();
            let chosen_budget = fs::read(&manifest).unwrap();
            fs::write(&manifest, design.to_string()).unwrap();
            let scratch1 = tempfile::tempdir().unwrap();
            let expected = fabric_engine::model_store::physical::build_archive(
                &source,
                scratch1.path(),
                Default::default(),
                false,
            )
            .err()
            .expect("the physical compiler must reject the incompatible cable");
            fs::write(&manifest, chosen_budget).unwrap();
            let scratch2 = tempfile::tempdir().unwrap();
            let actual = fabric_engine::model_store::physical::build_archive(
                &source,
                scratch2.path(),
                Default::default(),
                false,
            )
            .err()
            .expect("the native build must reject the incompatible cable");
            assert_eq!(format!("{actual:#}"), format!("{expected:#}"));
            let typed = fabric_engine::verilog_diagnostics::authoring_error;
            assert_eq!(json!(typed(&actual)), json!(typed(&expected)));
        }
        sources.close().unwrap();
        for input in [&archive, &archive.join(MODEL_FILE)] {
            let report = saved_inspection_without_authoring(input);
            let fact = &report["producer_facts"]["constrained_net_cables"];
            assert!(
                fact.is_object(),
                "{}",
                report["producer_facts_unavailable"]["constrained_net_cables"]
            );
            assert_eq!(fact["nodes"].as_object().unwrap().len(), 3);
            let definitions = report["terms"]["definitions"].as_object().unwrap();
            let refs = fact["sets"][report["terms"]["root_term"].to_string()]
                .as_object()
                .unwrap();
            assert_eq!(refs.len(), 1);
            let root = refs.values().next().unwrap().as_str().unwrap();
            assert_eq!(fact["nodes"][root]["runs"][0][0], json!([0, 2]));
            let pairs = fact["nodes"].as_object().unwrap().values();
            if matches!(export, Export::NestedCells) {
                let pair = pairs
                    .clone()
                    .find(|node| node["groups"].is_array())
                    .unwrap();
                assert_eq!(definitions[&pair["term"].to_string()]["label"], "pair");
                assert_eq!(pair["groups"][0]["cables"], json!(["cable"]));
                assert_eq!(fact["members"].as_object().unwrap().len(), 4);
            } else {
                let pair = pairs
                    .clone()
                    .find(|node| node["cables"][format!("u/{}", aliases[0])] == json!(["cable"]))
                    .unwrap();
                assert_eq!(definitions[&pair["term"].to_string()]["label"], "pair");
                assert!(fact["members"].is_null());
            }
            let mut cables = fact["root"].as_object().unwrap().clone();
            project_node(fact, definitions, root, "", &mut cables);
            assert_eq!(json!(cables), exact);
        }

        if width == 6 {
            let altered = outputs.path().join("missing-export.graph");
            reseal_selector_change(&archive, &altered, REMOVE_SELECTED_WIRE, "$.p");
            assert_resealed_inspection_rejected(&altered, "does not rebuild from its pattern");

            if matches!(export, Export::RepeatedCells) {
                let altered = outputs.path().join("missing-crossing.graph");
                reseal_selector_change(
                    &archive,
                    &altered,
                    "update definition_assessment set result=json_remove(result, ?1)
                     where name='constrained_net_ancestry' and term=(
                         select min(term) from definition_assessment where
                         name='constrained_net_ancestry' and json_type(result, ?1) is not null
                     )",
                    "$.parents[0]",
                );
                assert_resealed_inspection_rejected(
                    &altered,
                    "saved named wire has no crossing at term",
                );
            }
        }
    }
}
