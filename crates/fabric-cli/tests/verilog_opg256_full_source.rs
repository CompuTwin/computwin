//! Actual full OCP OPG256 dual-plane native authoring (896 backend and frontend
//! pairs), then source-free saved-model inspection, validation and artifacts.
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    process::{Command, Output},
};

#[path = "support/fresh_model.rs"]
mod fresh_model;

fn term_doc(dir: &std::path::Path) -> Value {
    let (_, stored) = fresh_model::load(dir);
    let view = stored.flat_view().unwrap();
    serde_json::json!({
        "fabric": view.fabric,
        "component_bindings": view.component_bindings,
        "power_budgets": {"assessments": stored.disclosures().unwrap().power_budgets},
    })
}

/// The physical cables of a term project by stock length in mm, counted from the cable rows of
/// the saved model.
fn cable_lengths_mm(dir: &std::path::Path) -> BTreeMap<u64, usize> {
    use fabric_model::normalized::{RowKey, Table};
    let seal = fabric_engine::model_store::Seal::from_json(
        &fs::read(dir.join("trust/model.sqlite.json")).unwrap(),
    )
    .unwrap();
    let stored = fabric_engine::model_store::read_sealed(&dir.join("model.sqlite"), &seal).unwrap();
    let mut lengths = BTreeMap::new();
    for (key, row) in stored
        .model
        .rows
        .iter()
        .filter(|(key, _)| key.table == Table::Cables)
    {
        let times = stored
            .model
            .placement_counts
            .get(&key.term)
            .copied()
            .unwrap_or(0) as usize;
        let child = stored.model.cells_of(key.term)[row["cell"].as_u64().unwrap() as usize].child;
        let cable_type = &stored.model.rows[&RowKey {
            term: child,
            table: Table::CableTypes,
            key: String::new(),
        }];
        let nm = cable_type["length_nm"].as_u64().unwrap();
        assert_eq!(nm % 1_000_000, 0, "{nm} nm is not whole mm");
        *lengths.entry(nm / 1_000_000).or_insert(0) += times;
    }
    lengths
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

struct Expected {
    project: &'static str,
    counts: [(&'static str, usize); 7],
    domains: usize,
    optics: &'static [(&'static str, u64)],
    lengths: &'static [(u64, usize)],
}

fn project_builds_and_reopens_without_sources(expected: Expected) {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source");
    fs::create_dir_all(source.join("lib")).unwrap();
    let original = root.join("examples/designs").join(expected.project);
    for file in ["design.v", "constraints.tcl"] {
        fs::copy(original.join(file), source.join(file)).unwrap();
    }
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();
    let mut sources = vec![json!("design.v")];
    for library in manifest["sources"].as_array().unwrap().iter().skip(1) {
        let path = original.join(library.as_str().unwrap());
        // Device and topology directories are flattened with their directory name.
        let name = path.file_name().unwrap().to_str().unwrap().to_owned();
        fs::copy(&path, source.join("lib").join(&name)).unwrap();
        sources.push(json!(format!("lib/{name}")));
    }
    manifest["sources"] = json!(sources);
    fs::copy(
        original.join(manifest["specifications"][0].as_str().unwrap()),
        source.join("specifications.json"),
    )
    .unwrap();
    manifest["specifications"] = json!(["specifications.json"]);
    fs::write(
        source.join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();

    let report: Value = serde_json::from_slice(&ok(cli()
        .arg("validate")
        .arg(source.join("design.v"))
        .args(["--format", "json"])
        .output()
        .unwrap()))
    .unwrap();
    assert_eq!(report["passed"], true);
    assert_eq!(report["authority"]["evidence_level"], "diagnostic_only");
    let graph = directory.path().join("model.graph");
    ok(cli()
        .arg("build")
        .arg(source.join("design.v"))
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap());
    let built = term_doc(&graph);
    let model_bytes = fs::read(graph.join("model.sqlite")).unwrap();
    let before: Value =
        serde_json::from_slice(&ok(cli().arg("inspect").arg(&graph).output().unwrap())).unwrap();
    let f = &built["fabric"];
    for (field, count) in expected.counts {
        assert_eq!(f[field].as_array().unwrap().len(), count, "{field}");
    }
    assert!(f["internal_topology"]
        .get("logical_links")
        .and_then(Value::as_array)
        .is_none_or(Vec::is_empty));
    assert_eq!(
        f["required_reachability_domains"]
            .as_object()
            .unwrap()
            .len(),
        expected.domains
    );
    let mut optics = BTreeMap::<String, u64>::new();
    for optic in f["transceivers"].as_array().unwrap() {
        assert!(optic["part"].is_null());
        *optics
            .entry(optic["catalog_ref"].as_str().unwrap().into())
            .or_default() += 1;
    }
    assert_eq!(
        optics,
        expected
            .optics
            .iter()
            .map(|(k, v)| (k.to_string(), *v))
            .collect()
    );
    for computer in f["computes"].as_array().unwrap() {
        assert!(computer["part"].is_null() && computer["position_3d"].is_null());
    }

    let workspace = directory.path().join("workspace");
    ok(cli()
        .arg("design")
        .arg(source.join("design.v"))
        .arg("-w")
        .arg(&workspace)
        .output()
        .unwrap());
    let desired = fs::read(workspace.join("desired/model.sqlite")).unwrap();
    assert_eq!(
        term_doc(&workspace.join("desired"))["fabric"],
        built["fabric"]
    );
    fs::remove_dir_all(&source).unwrap();
    assert!(!source.exists());
    let reopened: Value = serde_json::from_slice(&ok(cli()
        .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
        .arg("inspect")
        .arg(&graph)
        .output()
        .unwrap()))
    .unwrap();
    assert_eq!(reopened, before);
    assert_eq!(term_doc(&graph), built);
    assert_eq!(fs::read(graph.join("model.sqlite")).unwrap(), model_bytes);
    let report: Value = serde_json::from_slice(&ok(cli()
        .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
        .arg("validate")
        .arg(&graph)
        .args(["--format", "json"])
        .output()
        .unwrap()))
    .unwrap();
    assert_eq!(report["passed"], true);
    assert_eq!(report["authority"]["evidence_level"], "diagnostic_only");
    // The saved physical cable inventory and stock lengths survive without the
    // sources: every connection segment is a configured cable and vice versa.
    let mut segments = std::collections::BTreeSet::new();
    for connection in built["fabric"]["connections"].as_array().unwrap() {
        for segment in connection["segment_cable_ids"].as_array().unwrap() {
            segments.insert(segment.as_str().unwrap().to_owned());
        }
    }
    // A term model has no configured-cable table keyed by cable id (RT-ARCH-1046): the stock
    // lengths come from the saved model's own cable rows.
    let lengths = cable_lengths_mm(&graph);
    assert_eq!(lengths, expected.lengths.iter().copied().collect());

    // Construction artifacts are produced from the saved model alone.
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
    assert_eq!(
        fs::read(workspace.join("desired/model.sqlite")).unwrap(),
        desired
    );
    // The schedule is exactly the saved configured cable inventory: one row
    // per configured cable, with its saved stock length.
    let schedule = fs::read_to_string(artifacts.join("cable_schedule.csv")).unwrap();
    let mut scheduled = BTreeMap::new();
    let mut ids = std::collections::BTreeSet::new();
    for row in schedule.lines().skip(1) {
        let cells: Vec<_> = row.split(',').collect();
        assert_eq!(cells.len(), 18, "{row}");
        assert!(ids.insert(cells[0].to_owned()), "duplicate cable {row}");
        let length = (cells[8].parse::<f64>().unwrap() * 1000.).round() as u64;
        *scheduled.entry(length).or_insert(0usize) += 1;
    }
    assert_eq!(ids, segments);
    assert_eq!(scheduled, lengths);
}

#[test]
fn opg256_full_project_builds_and_reopens_without_sources() {
    project_builds_and_reopens_without_sources(Expected {
        project: "opg256-full",
        counts: [
            ("computes", 32),
            ("switches", 15),
            ("racks", 23),
            ("panels", 0),
            ("connections", 896),
            ("transceivers", 1248),
            ("connectors", 1792),
        ],
        domains: 3,
        optics: &[
            ("bf3_2x200g", 32),
            ("cx8_2x400g", 512),
            ("fe_4x200g", 64),
            ("ocp_1x800g", 640),
        ],
        lengths: &[(30000, 896)],
    });
}
