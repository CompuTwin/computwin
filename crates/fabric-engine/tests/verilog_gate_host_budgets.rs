#![cfg(feature = "verilog")]
//! RT-ARCH-143: resource budgets on the canonical gate host.
//!
//! A budget stop inside candidate lowering (for example the Tcl constraint
//! memory, output or command budget) is a resource-limit result, not
//! a claim that the design has invalid physical semantics. It must still fail
//! closed: no model is published and the typed cause stays in the chain.
use fabric_engine::verilog_resolution::ResolutionFailure;
use fabric_verilog::constraint_diagnostics::{ConstraintFailure, ConstraintFailureClass};
use std::fs;

fn project(constraints: &str, budgets: Option<serde_json::Value>) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/direct");
    for name in ["design.v", "design.json", "devices.json"] {
        fs::copy(source.join(name), dir.path().join(name)).unwrap();
    }
    let hdl_path = dir.path().join("design.v");
    let hdl = fs::read_to_string(&hdl_path)
        .unwrap()
        .replace("module design;", "module design #(parameter EXTRA = 0);");
    fs::write(&hdl_path, hdl).unwrap();
    let path = dir.path().join("design.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    manifest["constraints"] = serde_json::json!(["constraints.tcl"]);
    manifest["parameter_domains"] = serde_json::json!({"EXTRA": [0]});
    if let Some(budgets) = budgets {
        manifest["resource_budgets"] = budgets;
    }
    fs::write(path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    fs::write(dir.path().join("constraints.tcl"), constraints).unwrap();
    dir
}

/// Ordinary Tcl work followed by a real, satisfiable obligation.
const BUSY: &str = "set n 0\nfor {set i 0} {$i < 200} {incr i} {incr n}\n\
set_property RT_MAX_LENGTH_MM 1500 [get_nets {left_end}]\n";

fn compile(dir: &tempfile::TempDir) -> anyhow::Result<()> {
    let archive = tempfile::tempdir()?;
    fabric_engine::model_store::physical::build_archive(
        &dir.path().join("design.v"),
        archive.path(),
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )?;
    Ok(())
}

#[test]
fn constraint_budget_stop_is_a_resolution_resource_limit() {
    // Positive control: the same project inside a sufficient budget compiles.
    let enough = project(
        BUSY,
        Some(serde_json::json!({"constraint_commands": 100000})),
    );
    compile(&enough).expect("a sufficient authored command budget must compile");

    // A budget smaller than the measured need still rejects, and says why.
    let tight = project(BUSY, Some(serde_json::json!({"constraint_commands": 10})));
    let error = compile(&tight).expect_err("a too-small budget must fail closed");
    assert!(
        matches!(
            error.downcast_ref::<ResolutionFailure>(),
            Some(ResolutionFailure::ResourceLimit(_))
        ),
        "a constraint budget stop must be a resolution resource limit: {error:#}"
    );
    let top = error.to_string();
    assert!(top.starts_with("resolution budget exceeded"), "{top}");
    assert!(top.contains("no final model published"), "{top}");
    let chain = format!("{error:#}");
    assert!(
        !chain.contains("not an infeasibility proof"),
        "a budget stop is not a semantic verdict: {chain}"
    );
    // The typed Tcl cause is retained beneath the classification.
    let cause = error
        .downcast_ref::<ConstraintFailure>()
        .expect("typed constraint failure retained");
    assert_eq!(cause.class, ConstraintFailureClass::ResourceLimit);
}

#[test]
fn constraint_authoring_errors_are_not_reclassified_as_budget_stops() {
    // Negative control: a non-budget constraint failure keeps its own class.
    let dir = project(
        "set_property RT_NOT_A_PROPERTY 1 [get_nets {left_end}]\n",
        Some(serde_json::json!({"constraint_commands": 100000})),
    );
    let error = compile(&dir).expect_err("an unknown property must reject");
    assert!(
        error.downcast_ref::<ResolutionFailure>().is_none(),
        "an authoring error is not a resource limit: {error:#}"
    );
    assert!(!error.to_string().contains("resolution budget exceeded"));
}

#[test]
fn author_code_cannot_forge_a_command_budget_stop() {
    // Tcl -errorcode is author-controlled; only the hidden command counter
    // reaching the configured limit classifies a stop as a resource limit.
    let dir = project(
        "error {command count limit exceeded} {} {TCL LIMIT COMMANDS}\n",
        Some(serde_json::json!({"constraint_commands": 100000})),
    );
    let error = compile(&dir).expect_err("an authored error must reject");
    assert!(
        error.downcast_ref::<ResolutionFailure>().is_none(),
        "a forged limit code is not a budget stop: {error:#}"
    );
    let cause = error
        .downcast_ref::<ConstraintFailure>()
        .expect("typed constraint failure retained");
    assert_eq!(cause.class, ConstraintFailureClass::InvalidConstraint);
}

/// RT-ARCH-2008: the embedded Tcl evaluator counts live allocator bytes and
/// checked-out Tcl objects. A limit crossing is a typed resource stop; the
/// positive control proves the same script compiles within a sufficient budget.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn constraint_address_space_exhaustion_is_a_resolution_resource_limit() {
    // Each list growth is below 64 MiB; cumulative live storage crosses it.
    const GROW: &str = "set items {}\nfor {set i 0} {$i < 4000000} {incr i} {lappend items $i}\n\
set_property RT_MAX_LENGTH_MM 1500 [get_nets {left_end}]\n";
    let enough = project(
        GROW,
        Some(
            serde_json::json!({"constraint_commands": 100000000, "constraint_seconds": 120, "constraint_memory_bytes": 2147483648u64}),
        ),
    );
    compile(&enough).expect("a sufficient memory budget must compile");
    let tight = project(
        GROW,
        Some(
            serde_json::json!({"constraint_commands": 100000000, "constraint_seconds": 120, "constraint_memory_bytes": 67108864}),
        ),
    );
    let error = compile(&tight).expect_err("an exhausted memory budget must fail closed");
    let chain = format!("{error:#}");
    assert!(
        matches!(
            error.downcast_ref::<ResolutionFailure>(),
            Some(ResolutionFailure::ResourceLimit(_))
        ),
        "address-space exhaustion must be a resolution resource limit: {chain}"
    );
    assert!(!chain.contains("not an infeasibility proof"), "{chain}");
    assert!(chain.contains("memory"), "{chain}");
    assert!(chain.contains("configured=67108864 bytes"), "{chain}");
    let observed = chain
        .split("observed=")
        .nth(1)
        .and_then(|tail| tail.split_whitespace().next())
        .and_then(|value| value.parse::<u64>().ok())
        .expect("resource diagnostic includes the measured live-memory peak");
    assert!(
        observed > 67_108_864,
        "observed peak was {observed}: {chain}"
    );
    let cause = error
        .downcast_ref::<ConstraintFailure>()
        .expect("typed constraint failure retained");
    assert_eq!(cause.class, ConstraintFailureClass::ResourceLimit);
}

/// An authored error that merely imitates Tcl's out-of-memory text, far below
/// the memory budget, keeps its authoring class.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn author_code_cannot_forge_a_memory_budget_stop() {
    let dir = project(
        "error {list construction failed: unable to alloc 952528 bytes} {} {TCL MEMORY}\n",
        Some(serde_json::json!({"constraint_commands": 100000})),
    );
    let error = compile(&dir).expect_err("an authored error must reject");
    assert!(
        error.downcast_ref::<ResolutionFailure>().is_none(),
        "a forged memory error is not a budget stop: {error:#}"
    );
}

#[test]
fn elaboration_budget_stop_is_a_resolution_resource_limit() {
    // Force Yosys fallback via a constant function so `elaboration_output_bytes` bounds
    // the elaboration working directory deterministically through `physical::build_archive`.
    let force_yosys = |dir: &tempfile::TempDir| {
        let hdl_path = dir.path().join("design.v");
        let hdl = fs::read_to_string(&hdl_path).unwrap().replace(
            "module design #(parameter EXTRA = 0);",
            "module design #(parameter EXTRA = 0);\n\
             function integer id_fn(input integer x); id_fn = x; endfunction\n\
             localparam integer FORCED_YOSYS = id_fn(1);",
        );
        fs::write(&hdl_path, hdl).unwrap();
    };
    let tight = project(
        BUSY,
        Some(serde_json::json!({"elaboration_output_bytes": 1})),
    );
    force_yosys(&tight);
    let error = compile(&tight).expect_err("an output budget below the design must fail closed");
    assert!(
        matches!(
            error.downcast_ref::<ResolutionFailure>(),
            Some(ResolutionFailure::ResourceLimit(_))
        ),
        "{error:#}"
    );
    assert!(error
        .downcast_ref::<fabric_verilog::elaborate::ElaborationBudgetExceeded>()
        .is_some());
    assert!(format!("{error:#}").contains("elaboration budget exceeded"));
    // Control: the default limits admit the same project.
    let control = project(BUSY, None);
    force_yosys(&control);
    compile(&control).unwrap();
}

// Each test target uses a different part of the shared budget fixtures.
#[allow(dead_code)]
#[path = "support/verilog_budget_shared.rs"]
mod budget_shared;
use budget_shared::{repository, MEASURED};

#[test]
fn full_scale_projects_author_their_measured_budgets() {
    for measured in &MEASURED {
        let name = measured.project;
        let project = repository().join("examples/designs").join(name);
        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(project.join("design.json")).unwrap()).unwrap();
        let budgets = manifest["resource_budgets"].as_object().unwrap();
        let expected: serde_json::Map<String, serde_json::Value> = measured
            .authored
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).into()))
            .collect();
        assert_eq!(*budgets, expected, "{name}");
        // The resolver caps each elaboration watchdog at remaining resolution time.
        let get =
            |key: &str, default: u64| budgets.get(key).map_or(default, |v| v.as_u64().unwrap());
        assert!(
            get("resolution_seconds", 300) >= get("elaboration_seconds", 300),
            "{name}"
        );
        // An authored budget states its measurement next to the project.
        let readme = fs::read_to_string(project.join("README.md")).unwrap();
        let section = readme
            .split("## Measured resource budgets")
            .nth(1)
            .unwrap_or_else(|| panic!("{name} README must state its budget measurement"));
        for (key, value) in budgets {
            assert!(
                section
                    .lines()
                    .any(|line| line.contains(&format!("`{key}`"))
                        && line.trim_end().ends_with(&format!("| {value} |"))),
                "{name} README must state the measurement for {key} = {value}"
            );
        }
    }
}

#[test]
fn elaboration_watchdog_is_not_a_resolution_budget_rejection() {
    compile(&project(BUSY, None)).unwrap();
    let slow = project(BUSY, Some(serde_json::json!({"elaboration_seconds": 1})));
    let hdl_path = slow.path().join("design.v");
    let hdl = fs::read_to_string(&hdl_path).unwrap().replace(
        "module design #(parameter EXTRA = 0);",
        "module design #(parameter EXTRA = 0);\n\
         function integer burn(input integer n);\n\
           integer k;\n\
           begin burn = 0; for (k = 0; k < n; k = k + 1) burn = burn ^ k; end\n\
         endfunction\n\
         localparam integer SLOW = burn(50000000);",
    );
    fs::write(&hdl_path, hdl).unwrap();
    let error = compile(&slow).unwrap_err();
    assert!(
        matches!(
            error.downcast_ref::<ResolutionFailure>(),
            Some(ResolutionFailure::Watchdog(_))
        ),
        "{error:#}"
    );
    assert!(
        error.is::<fabric_verilog::watchdog::WatchdogExpired>(),
        "{error:#}"
    );
    assert!(
        !format!("{error:#}").contains("budget exceeded"),
        "{error:#}"
    );
    let diagnostic = fabric_engine::verilog_diagnostics::authoring_error(&error);
    assert_eq!(diagnostic.class, "environment_error");
    assert_eq!(diagnostic.outcome, "failed");
}

#[test]
fn authored_constraint_seconds_is_only_a_watchdog() {
    let budgets =
        serde_json::json!({"constraint_seconds": 1, "constraint_commands": 1000000000000u64});
    compile(&project(BUSY, None)).unwrap();
    let error = compile(&project("while 1 {}", Some(budgets))).unwrap_err();
    assert!(
        matches!(
            error.downcast_ref::<ResolutionFailure>(),
            Some(ResolutionFailure::Watchdog(_))
        ),
        "{error:#}"
    );
    assert!(
        error.is::<fabric_verilog::watchdog::WatchdogExpired>(),
        "{error:#}"
    );
    assert!(
        !format!("{error:#}").contains("budget exceeded"),
        "{error:#}"
    );
    let diagnostic = fabric_engine::verilog_diagnostics::authoring_error(&error);
    assert_eq!(diagnostic.class, "environment_error");
    assert_eq!(diagnostic.outcome, "failed");
}
