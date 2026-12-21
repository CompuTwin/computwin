//! Shared source-free grouped-showcase journey.
#[path = "parallel_reopen.rs"]
mod parallel_reopen;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    process::{Command, Output},
};

/// The flat fabric of a term project: its sealed `model.sqlite` (a term build writes no
/// `system-model.json`) read through the engine's own store, as the product's flat view.
fn flat_fabric(dir: &std::path::Path) -> Value {
    let seal = fabric_engine::model_store::Seal::from_json(
        &fs::read(dir.join("trust/model.sqlite.json")).unwrap(),
    )
    .unwrap();
    let stored = fabric_engine::model_store::read_sealed(&dir.join("model.sqlite"), &seal).unwrap();
    serde_json::to_value(&stored.flat_view().unwrap().fabric).unwrap()
}

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}
fn ok(output: Output) -> Vec<u8> {
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

pub(crate) struct Project {
    pub(crate) name: &'static str,
    pub(crate) libraries: &'static [&'static str],
    /// computes, switches, racks, panels, connections, transceivers, connectors
    pub(crate) inventory: [usize; 7],
    pub(crate) connector: &'static str,
    pub(crate) strands: &'static str,
    /// Physical cable count per source-authored length in millimetres.
    pub(crate) lengths: &'static [(u64, usize)],
}

pub(crate) const DRAGONFLY: &[&str] = &[
    "devices/showcase_dragonfly_devices.v",
    "topologies/showcase_dragonfly.v",
];
pub(crate) const CLOS: &[&str] = &[
    "devices/showcase_clos_devices.v",
    "topologies/showcase_clos.v",
    "topologies/rotating_tier.v",
];

pub(crate) fn run(project: &Project) {
    run_inner(project, false);
}

pub(crate) fn run_parallel_reopens(project: &Project) {
    run_inner(project, true);
}

fn run_inner(project: &Project, parallel: bool) {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source");
    fs::create_dir_all(source.join("lib")).unwrap();
    let original = root.join("examples/designs").join(project.name);
    for file in ["design.v", "constraints.tcl"] {
        fs::copy(original.join(file), source.join(file)).unwrap();
    }
    for file in project.libraries {
        // Device and topology libraries may share basenames; keep both.
        fs::copy(
            root.join("libraries").join(file),
            source.join("lib").join(file.replace('/', "_")),
        )
        .unwrap();
    }
    fs::copy(
        root.join(format!("specifications/configured/{}.json", project.name)),
        source.join("specifications.json"),
    )
    .unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();
    manifest["library_dirs"] = json!(["lib"]);
    manifest["specifications"] = json!(["specifications.json"]);
    fs::write(
        source.join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    let name = project.name;
    // Build is the only source-consuming step in this journey (RT-ARCH-403).
    // Validation below reads this saved model; source command coverage lives
    // in the small verilog_authoring and native_workflow tests.
    let graph = directory.path().join("showcase.graph");
    ok(cli()
        .arg("build")
        .arg(source.join("design.v"))
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap());
    let expected = json!({"fabric": flat_fabric(&graph)});
    let inspected: Value =
        serde_json::from_slice(&ok(cli().arg("inspect").arg(&graph).output().unwrap())).unwrap();
    let f = &expected["fabric"];
    for (field, count) in [
        "computes",
        "switches",
        "racks",
        "panels",
        "connections",
        "transceivers",
        "connectors",
    ]
    .into_iter()
    .zip(project.inventory)
    {
        assert_eq!(f[field].as_array().unwrap().len(), count, "{name} {field}");
    }
    fs::remove_dir_all(&source).unwrap();
    assert!(!source.exists());
    // Workspace creation consumes the same sealed graph as inspect/validate.
    let workspace = directory.path().join("workspace");
    let design = || {
        let mut command = cli();
        command
            .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
            .arg("design")
            .arg(&graph)
            .arg("-w")
            .arg(&workspace);
        command
    };
    let inspect = || {
        let mut command = cli();
        command
            .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
            .arg("inspect")
            .arg(&graph);
        command
    };
    let validate = || {
        let mut command = cli();
        command
            .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
            .arg("validate")
            .arg(&graph);
        command
    };
    let (inspection, validation) = if parallel {
        let [design, inspect, validate] =
            parallel_reopen::run_commands([design(), inspect(), validate()]);
        ok(design.unwrap());
        (inspect, Some(validate))
    } else {
        ok(design().output().unwrap());
        (inspect().output(), None)
    };
    // Parse only after all concurrent children have exited: the second large
    // Value must not overlap the CLI working sets. Keep the original equality.
    let reopened: Value = serde_json::from_slice(&ok(inspection.unwrap())).unwrap();
    assert_eq!(reopened, inspected, "{name} reopened model");
    assert_eq!(
        json!({"fabric": flat_fabric(&graph)}),
        expected,
        "{name} reopened model"
    );
    ok(validation.unwrap_or_else(|| validate().output()).unwrap());
    let artifacts = directory.path().join("artifacts");
    ok(cli()
        .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
        .arg("artifacts")
        .arg("-w")
        .arg(&workspace)
        .arg("-o")
        .arg(&artifacts)
        .output()
        .unwrap());
    // One schedule row per physical cable, with source-authored lengths.
    let schedule = fs::read_to_string(artifacts.join("cable_schedule.csv")).unwrap();
    let mut rows = BTreeMap::new();
    for row in schedule.lines().skip(1) {
        let cells: Vec<_> = row.split(',').collect();
        assert_eq!(
            (cells[5], cells[7]),
            (project.connector, project.strands),
            "{name}"
        );
        let length = (cells[8].parse::<f64>().unwrap() * 1000.).round() as u64;
        *rows.entry(length).or_insert(0usize) += 1;
    }
    assert_eq!(
        rows,
        project.lengths.iter().copied().collect::<BTreeMap<_, _>>(),
        "{name} cable schedule"
    );
}
