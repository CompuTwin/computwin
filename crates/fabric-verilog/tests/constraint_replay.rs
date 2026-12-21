use fabric_design::{
    capture::{CapturedInput, CapturedProject},
    constraints::{ConstraintProperty, ConstraintValue, ObjectKind},
    project::{InputDigest, Manifest},
    root::{StructuralRoot, ROOT_FORMAT},
};
use fabric_verilog::{
    constraint_replay::{query_inventory, replay_limits, replay_sibling_order},
    constraints::{evaluate_constraints, ConstraintLimits},
    tcl_tool::{evaluator_sha256, TclTool},
};
use serde_json::json;
use sha2::{Digest, Sha256};

fn fixture() -> (StructuralRoot, Manifest, CapturedProject) {
    fixture_with(
        json!({"format":"computwin.design.v1","top":"design","sources":["design.v"],"constraints":["order.tcl"]}),
        b"set_property RT_SIBLING_ORDER 0 [get_cells device]\n",
    )
}

fn fixture_with(
    manifest: serde_json::Value,
    script: &[u8],
) -> (StructuralRoot, Manifest, CapturedProject) {
    let manifest: Manifest = serde_json::from_value(manifest).unwrap();
    let capture = CapturedProject {
        format: "computwin.captured-project.v1".into(),
        manifest_identity: "/removed/design.json".into(),
        inputs: vec![
            CapturedInput {
                identity: "/removed/design.json".into(),
                bytes: serde_json::to_vec(&manifest).unwrap(),
            },
            CapturedInput {
                identity: "/removed/design.v".into(),
                bytes: b"captured HDL is not authenticated by this fixture".to_vec(),
            },
            CapturedInput {
                identity: "/removed/order.tcl".into(),
                bytes: script.to_vec(),
            },
        ],
    };
    let inputs: Vec<InputDigest> = capture
        .inputs
        .iter()
        .map(|i| InputDigest {
            path: i.identity.clone().into(),
            sha256: format!("{:x}", Sha256::digest(&i.bytes)),
        })
        .collect();
    let root = StructuralRoot::decode(&serde_json::to_vec(&json!({"format":ROOT_FORMAT,"design":{
        "top":"design",
        "modules":{
            "design":{"ports":{"a/b":{"direction":"inout","bits":[1,2],"offset":4,"upto":1}},"netnames":{"wire":{"bits":[1,2],"offset":-2},"constant":{"bits":["0"]},"observer":{"bits":["1"],"attributes":{"parameter":"1"}}},"cells":{"device":{"type":"device","attributes":{"src":"design.v:3"},"connections":{"p":[1,2]}}}},
            "device":{"attributes":{"rt_spec":"device.v1"},"ports":{"p":{"direction":"inout","bits":[1,2]}}}
        },
        "declarations":{
            "design":{"name":"design","blackbox":false,"source":"design.v:1","parameters":[],"cells":[{"name":"device","source":"design.v:3","scopes":[]}]},
            "device":{"name":"device","blackbox":true,"source":"design.v:2","parameters":[],"cells":[]}
        },
        "instances":[{"path":[{"kind":"instance","name":"device"}],"parent":[],"local_name":"device","module_type":"device","original_module":"device","specification":"device.v1","source":"design.v:3"}],
        "evidence":{"profile":"test.structural.v1","tool_version":"fixture, not authenticated HDL","inputs":inputs,"parameters":{}}
    }})).unwrap()).unwrap();
    (root, manifest, capture)
}

#[test]
fn exact_captured_paths_and_closure_survive_source_absence_and_reject_swaps() {
    let (root, manifest, capture) = fixture();
    assert!(!std::path::Path::new("/removed/design.json").exists());
    assert_eq!(
        capture.scripts(&root, &manifest).unwrap()[0].path,
        "order.tcl"
    );
    for mutation in 0..7 {
        let mut changed = capture.clone();
        match mutation {
            0 => {
                changed.inputs.pop();
            }
            1 => changed.inputs.push(changed.inputs[0].clone()),
            2 => changed.inputs[2].bytes.push(b' '),
            3 => {
                let id = changed.inputs[1].identity.clone();
                changed.inputs[1].identity = changed.inputs[2].identity.clone();
                changed.inputs[2].identity = id;
            }
            4 => changed.manifest_identity = "/other/design.json".into(),
            5 => changed.inputs.push(CapturedInput {
                identity: "/removed/extra.v".into(),
                bytes: vec![],
            }),
            6 => changed.inputs[2].identity = "/removed/../removed/order.tcl".into(),
            _ => unreachable!(),
        }
        assert!(
            changed.scripts(&root, &manifest).is_err(),
            "accepted capture mutation {mutation}"
        );
    }
    let mut wrong = manifest.clone();
    wrong.constraints[0] = "design.v".into();
    assert!(capture.scripts(&root, &wrong).is_err());
}

#[test]
fn independent_selector_inventory_has_literal_ranges_and_excludes_parameter_observers() {
    let (root, _, _) = fixture();
    let actual: std::collections::BTreeSet<_> = query_inventory(&root)
        .unwrap()
        .into_iter()
        .map(|o| {
            assert!(o.facts.is_empty() && o.defaults.is_empty() && o.configurable.is_empty());
            (o.kind, o.path)
        })
        .collect();
    let expected = [
        (ObjectKind::Cell, "device"),
        (ObjectKind::Port, "a%2Fb"),
        (ObjectKind::Port, "a%2Fb[4]"),
        (ObjectKind::Port, "a%2Fb[5]"),
        (ObjectKind::Pin, "device/p"),
        (ObjectKind::Pin, "device/p[0]"),
        (ObjectKind::Pin, "device/p[1]"),
        (ObjectKind::Net, "wire"),
        (ObjectKind::Net, "wire[-2]"),
        (ObjectKind::Net, "wire[-1]"),
        (ObjectKind::Net, "constant"),
        (ObjectKind::Net, "constant[0]"),
    ]
    .into_iter()
    .map(|(k, p)| (k, p.to_string()))
    .collect();
    assert_eq!(actual, expected);
    let mut corrupt = root.clone();
    corrupt.design.instances[0].parent = corrupt.design.instances[0].path.clone();
    assert!(query_inventory(&corrupt).is_err());
    let mut corrupt = root;
    corrupt
        .design
        .modules
        .get_mut("design")
        .unwrap()
        .netnames
        .get_mut("observer")
        .unwrap()
        .attributes
        .insert("parameter".into(), json!(true));
    assert!(query_inventory(&corrupt).is_err());
}

#[test]
fn ambient_evaluation_cannot_grant_replay_and_wrong_trusted_pins_reject() {
    let (root, manifest, capture) = fixture();
    let claims = evaluate_constraints(
        &query_inventory(&root).unwrap(),
        &capture.scripts(&root, &manifest).unwrap(),
        &ConstraintLimits {
            enabled_properties: [ConstraintProperty::SiblingOrder].into_iter().collect(),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(
        replay_sibling_order(&root, &manifest, &capture, &claims, &TclTool::ambient())
            .unwrap_err()
            .to_string()
            .contains("unpinned")
    );
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("SHA256SUMS"), b"invalid").unwrap();
    assert!(TclTool::pinned(dir.path(), &"0".repeat(64), &evaluator_sha256()).is_err());
    assert!(
        TclTool::pinned(dir.path(), &"0".repeat(64), &"0".repeat(64))
            .unwrap_err()
            .to_string()
            .contains("evaluator")
    );
}

#[test]
fn changed_installed_artifact_is_rejected_before_any_interpreter_executes() {
    let (root, manifest, capture) = fixture();
    let claims = evaluate_constraints(
        &query_inventory(&root).unwrap(),
        &capture.scripts(&root, &manifest).unwrap(),
        &ConstraintLimits {
            enabled_properties: [ConstraintProperty::SiblingOrder].into_iter().collect(),
            ..Default::default()
        },
    )
    .unwrap();
    for mutation in 0..5 {
        let dir = tempfile::tempdir().unwrap();
        let files = [
            ("bin/tclsh", b"must never execute".as_slice()),
            ("run_tcl.py", b"must never execute".as_slice()),
            ("python/bin/python3", b"must never execute".as_slice()),
            (
                "toolchain.json",
                br#"{"format":"computwin.installed-verilog.v1","tcl":"9.0.4","python":"3.13.16"}"#
                    .as_slice(),
            ),
        ];
        let mut sums = String::new();
        for (name, bytes) in files {
            let path = dir.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, bytes).unwrap();
            sums.push_str(&format!("{:x}  {name}\n", Sha256::digest(bytes)));
        }
        std::fs::write(dir.path().join("SHA256SUMS"), &sums).unwrap();
        // This deliberately trusted, inert test artifact is never executed or
        // used as a positive replay. It isolates mutation checks before launch.
        let pin = format!("{:x}", Sha256::digest(sums.as_bytes()));
        let tool = TclTool::pinned(dir.path(), &pin, &evaluator_sha256()).unwrap();
        let changed = if mutation < 4 {
            files[mutation].0
        } else {
            "unexpected.py"
        };
        std::fs::write(dir.path().join(changed), b"changed").unwrap();
        let error = replay_sibling_order(&root, &manifest, &capture, &claims, &tool).unwrap_err();
        assert!(
            error.to_string().contains("closure differs"),
            "mutation {mutation}: {error:#}"
        );
    }
}

/// The installed-toolchain lane must supply trusted pins independently of these inputs.
#[test]
#[ignore = "requires installed Tcl artifact and trusted deployment pins; run explicitly in installed-toolchain gate"]
fn pinned_captured_tcl_replay_rejects_coherent_clause_forgery() {
    let root_dir =
        std::env::var_os("COMPUTWIN_TEST_TCL_ROOT").expect("installed Tcl root required");
    let pin =
        std::env::var("COMPUTWIN_TEST_TCL_MANIFEST_SHA256").expect("trusted artifact pin required");
    let evaluator = std::env::var("COMPUTWIN_TEST_TCL_EVALUATOR_SHA256")
        .expect("trusted evaluator pin required");
    let tool = TclTool::pinned(std::path::Path::new(&root_dir), &pin, &evaluator).unwrap();
    let (root, manifest, capture) = fixture();
    let claims = evaluate_constraints(
        &query_inventory(&root).unwrap(),
        &capture.scripts(&root, &manifest).unwrap(),
        &ConstraintLimits {
            enabled_properties: [ConstraintProperty::SiblingOrder].into_iter().collect(),
            ..Default::default()
        },
    )
    .unwrap();
    let proof = replay_sibling_order(&root, &manifest, &capture, &claims, &tool).unwrap();
    assert_eq!(
        proof.scope(),
        "captured_tcl_sibling_order_relative_to_structural_root"
    );
    assert_eq!(proof.interpreter().installation_manifest_sha256, pin);
    assert_eq!(proof.binding_sha256().len(), 64);
    for mutation in 0..5 {
        let mut forged = claims.clone();
        match mutation {
            0 => forged.obligations[0].value = ConstraintValue::Unsigned(1),
            1 => forged.obligations[0].origins[0].line = Some(2),
            2 => forged.obligations[0].is_default = true,
            3 => forged.source_documents.clear(),
            4 => forged.obligations[0].property = ConstraintProperty::RackU,
            _ => unreachable!(),
        }
        assert!(
            replay_sibling_order(&root, &manifest, &capture, &forged, &tool).is_err(),
            "accepted replay mutation {mutation}"
        );
    }
}

/// RT-ARCH-143: about 180,000 interpreter commands, above the 100,000 default
/// and inside the authored budget below.
const BUSY_ORDER: &[u8] = b"set n 0\nfor {set i 0} {$i < 60000} {incr i} {incr n}\n\
set_property RT_SIBLING_ORDER 0 [get_cells device]\n";

fn budgeted_manifest(budgets: Option<serde_json::Value>) -> serde_json::Value {
    let mut manifest = json!({"format":"computwin.design.v1","top":"design","sources":["design.v"],"constraints":["order.tcl"]});
    if let Some(budgets) = budgets {
        manifest["resource_budgets"] = budgets;
    }
    manifest
}

/// The limits of the original constraint run: defaults plus the project's
/// authored budgets, exactly as the engine applies them.
fn original_limits(manifest: &Manifest) -> ConstraintLimits {
    ConstraintLimits {
        enabled_properties: [ConstraintProperty::SiblingOrder].into_iter().collect(),
        ..Default::default()
    }
    .with_budgets(&manifest.resource_budgets)
}

#[test]
fn replay_applies_the_projects_authored_tcl_budgets() {
    let (_, manifest, _) = fixture_with(
        budgeted_manifest(Some(json!({
            "constraint_seconds": 30,
            "constraint_commands": 2000000,
            "constraint_memory_bytes": 1073741824u64,
            "constraint_output_bytes": 33554432
        }))),
        BUSY_ORDER,
    );
    let limits = replay_limits(&manifest);
    assert_eq!(limits.wall_time, std::time::Duration::from_secs(30));
    assert_eq!(limits.command_limit, 2_000_000);
    assert_eq!(limits.max_memory_bytes, 1_073_741_824);
    assert_eq!(limits.max_output_bytes, 33_554_432);
    assert_eq!(
        limits.enabled_properties,
        [ConstraintProperty::SiblingOrder].into_iter().collect()
    );
    let original = original_limits(&manifest);
    assert_eq!(
        (
            limits.wall_time,
            limits.command_limit,
            limits.max_memory_bytes,
            limits.max_output_bytes,
            limits.max_script_bytes
        ),
        (
            original.wall_time,
            original.command_limit,
            original.max_memory_bytes,
            original.max_output_bytes,
            original.max_script_bytes
        )
    );
    // Control: without authored budgets replay keeps the defaults.
    let (_, plain, _) = fixture();
    let defaults = ConstraintLimits::default();
    let limits = replay_limits(&plain);
    assert_eq!(limits.wall_time, defaults.wall_time);
    assert_eq!(limits.command_limit, defaults.command_limit);
    assert_eq!(limits.max_memory_bytes, defaults.max_memory_bytes);
    assert_eq!(limits.max_output_bytes, defaults.max_output_bytes);
}

#[test]
fn original_run_admits_authored_work_that_the_default_budget_rejects() {
    // The replay below must admit exactly this: the default budget rejects the
    // script, while the project's authored budget evaluates it.
    let (root, manifest, capture) = fixture_with(
        budgeted_manifest(Some(json!({"constraint_commands": 1000000}))),
        BUSY_ORDER,
    );
    let scripts = capture.scripts(&root, &manifest).unwrap();
    let objects = query_inventory(&root).unwrap();
    let claims = evaluate_constraints(&objects, &scripts, &original_limits(&manifest)).unwrap();
    assert_eq!(claims.obligations.len(), 1);
    let error = evaluate_constraints(
        &objects,
        &scripts,
        &ConstraintLimits {
            enabled_properties: [ConstraintProperty::SiblingOrder].into_iter().collect(),
            ..Default::default()
        },
    )
    .unwrap_err();
    assert_budget_stop(&error);
}

/// Installed-toolchain lane: the trusted replay of a project with authored
/// budgets succeeds, and the same work without authored budgets fails closed.
#[test]
#[ignore = "requires installed Tcl artifact and trusted deployment pins; run explicitly in installed-toolchain gate"]
fn pinned_replay_uses_the_projects_authored_budgets() {
    let root_dir =
        std::env::var_os("COMPUTWIN_TEST_TCL_ROOT").expect("installed Tcl root required");
    let pin =
        std::env::var("COMPUTWIN_TEST_TCL_MANIFEST_SHA256").expect("trusted artifact pin required");
    let evaluator = std::env::var("COMPUTWIN_TEST_TCL_EVALUATOR_SHA256")
        .expect("trusted evaluator pin required");
    let tool = TclTool::pinned(std::path::Path::new(&root_dir), &pin, &evaluator).unwrap();
    let (root, manifest, capture) = fixture_with(
        budgeted_manifest(Some(json!({"constraint_commands": 1000000}))),
        BUSY_ORDER,
    );
    let claims = evaluate_constraints(
        &query_inventory(&root).unwrap(),
        &capture.scripts(&root, &manifest).unwrap(),
        &original_limits(&manifest),
    )
    .unwrap();
    replay_sibling_order(&root, &manifest, &capture, &claims, &tool)
        .expect("replay must apply the project's authored budget");
    // Fail closed: the same captured work under default budgets is rejected.
    let (root, manifest, capture) = fixture_with(budgeted_manifest(None), BUSY_ORDER);
    let error = replay_sibling_order(&root, &manifest, &capture, &claims, &tool).unwrap_err();
    assert_budget_stop(&error);
}

fn assert_budget_stop(error: &anyhow::Error) {
    use fabric_verilog::constraint_diagnostics::{ConstraintFailure, ConstraintFailureClass};
    assert!(
        error
            .chain()
            .filter_map(|cause| cause.downcast_ref::<ConstraintFailure>())
            .any(|failure| failure.class == ConstraintFailureClass::ResourceLimit),
        "expected a Tcl resource-limit stop: {error:#}"
    );
}

#[test]
fn compiled_evaluator_matches_reviewed_deployment_policy() {
    let policy: serde_json::Value = serde_json::from_str(include_str!(
        "../../../deploy/diag/installed-verilog-policy.json"
    ))
    .unwrap();
    assert_eq!(
        policy["evaluator_sha256"].as_str(),
        Some(evaluator_sha256().as_str())
    );
}

#[test]
fn a_different_evaluator_pin_rejects_before_any_runtime_lookup() {
    let different = "1".repeat(64);
    assert_ne!(different, evaluator_sha256());
    let missing = std::path::Path::new("/missing/runtime");
    let error = TclTool::pinned(missing, &"0".repeat(64), &different).unwrap_err();
    assert_eq!(
        error.to_string(),
        "Tcl evaluator differs from trusted profile pin"
    );
}
