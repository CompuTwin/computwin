//! Actual full-sized GB300 AI-factory and DGX H100 SuperPOD authoring, then
//! source-free saved-model inspection, validation and artifact workflows.
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

/// A term project's sealed `model.sqlite` (a term build writes no `system-model.json`) read
/// through the engine's own store: its flat fabric (the product's flat view) and its physical
/// cables by length in mm, counted from the model's cable rows (a term model has no
/// `link_configurations` table keyed by cable id).
fn term_project(dir: &Path) -> (Value, BTreeMap<u64, usize>) {
    assert!(!dir.join("system-model.json").exists());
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
        .filter(|(key, _)| key.table == fabric_model::normalized::Table::Cables)
    {
        let times = stored
            .model
            .placement_counts
            .get(&key.term)
            .copied()
            .unwrap_or(0) as usize;
        let child = stored.model.cells_of(key.term)[row["cell"].as_u64().unwrap() as usize].child;
        let cable_type = &stored.model.rows[&fabric_model::normalized::RowKey {
            term: child,
            table: fabric_model::normalized::Table::CableTypes,
            key: String::new(),
        }];
        let nm = cable_type["length_nm"].as_u64().unwrap();
        assert_eq!(nm % 1_000_000, 0, "{nm} nm is not whole mm");
        *lengths.entry(nm / 1_000_000).or_insert(0) += times;
    }
    (
        serde_json::to_value(&stored.flat_view().unwrap().fabric).unwrap(),
        lengths,
    )
}

/// The hierarchy and configured cable classes of the same authenticated archive.
fn saved_hierarchy_and_configurations(
    dir: &Path,
) -> (Value, Vec<fabric_engine::term_graph::ConfiguredClass>) {
    let seal = fabric_engine::model_store::Seal::from_json(
        &fs::read(dir.join("trust/model.sqlite.json")).unwrap(),
    )
    .unwrap();
    let stored = fabric_engine::model_store::read_sealed(&dir.join("model.sqlite"), &seal).unwrap();
    (
        fabric_engine::term_graph::producer_fact(&stored, "hierarchy_context")
            .unwrap()
            .unwrap(),
        fabric_engine::term_graph::link_configurations(&stored).unwrap(),
    )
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
    logical_links: usize,
    domains: usize,
    optics: &'static [(&'static str, u64)],
    lengths: &'static [(u64, usize)],
}

/// Logical Plane ordinals of every typed Plane, in hierarchy order.
fn plane_ordinals(model: &Value) -> Vec<Value> {
    model["fabric"]["graph_hierarchy"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|node| node["kind"] == "plane")
        .map(|node| node["logical_plane_ordinal"].clone())
        .collect()
}

/// Returns the source-free reopened model, already asserted equal to the build.
fn project_builds_and_reopens_without_sources(expected: Expected) -> Value {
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
        let name = format!(
            "{}_{}",
            path.parent()
                .unwrap()
                .file_name()
                .unwrap()
                .to_str()
                .unwrap(),
            path.file_name().unwrap().to_str().unwrap()
        );
        fs::copy(&path, source.join("lib").join(&name)).unwrap();
        sources.push(json!(format!("lib/{name}")));
    }
    manifest["sources"] = json!(sources);
    let mut specifications = Vec::new();
    for (i, spec) in manifest["specifications"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        let name = format!("specifications{i}.json");
        fs::copy(original.join(spec.as_str().unwrap()), source.join(&name)).unwrap();
        specifications.push(json!(name));
    }
    manifest["specifications"] = json!(specifications);
    fs::write(
        source.join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    let design = source.join("design.v");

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
    let built = json!({"fabric": term_project(&graph).0});
    let inspected = ok(cli().arg("inspect").arg(&graph).output().unwrap());
    let source_inspection = ok(cli().arg("inspect").arg(&design).output().unwrap());
    assert!(source_inspection == inspected, "{}", expected.project);
    let f = &built["fabric"];
    for (field, count) in expected.counts {
        assert_eq!(f[field].as_array().unwrap().len(), count, "{field}");
    }
    assert_eq!(
        f["internal_topology"]["logical_links"]
            .as_array()
            .unwrap()
            .len(),
        expected.logical_links
    );
    assert_eq!(
        f["required_reachability_domains"]
            .as_object()
            .unwrap()
            .len(),
        expected.domains
    );
    let mut optics = BTreeMap::<String, u64>::new();
    for optic in f["transceivers"].as_array().unwrap() {
        assert_eq!(optic["form_factor"], "OSFP");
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
        assert_eq!(computer["num_nics"], 8);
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
    let anchored_seal = fabric_engine::model_store::Seal::from_json(
        &fs::read(graph.join("trust/model.sqlite.json")).unwrap(),
    )
    .unwrap();
    let rebuild_scratch = tempfile::tempdir().unwrap();
    let rebuilt = fabric_engine::model_store::physical::rebuild_matching(
        &design,
        rebuild_scratch.path(),
        Default::default(),
        &anchored_seal,
    )
    .unwrap();
    assert_eq!(rebuilt.model_id, anchored_seal.model_id);
    let desired = fs::read(workspace.join("desired/model.sqlite")).unwrap();
    assert_eq!(term_project(&workspace.join("desired")).0, built["fabric"]);
    fs::remove_dir_all(&source).unwrap();
    assert!(!source.exists());
    let detached = ok(cli()
        .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
        .arg("inspect")
        .arg(&graph)
        .output()
        .unwrap());
    assert_eq!(detached, inspected);
    let detached_sqlite = ok(cli()
        .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
        .arg("inspect")
        .arg(graph.join("model.sqlite"))
        .output()
        .unwrap());
    assert_eq!(detached_sqlite, detached);
    let detached: Value = serde_json::from_slice(&detached).unwrap();
    let published = detached["producer_facts"].as_object().unwrap();
    let unavailable = detached["producer_facts_unavailable"].as_object().unwrap();
    for &key in fabric_trust::NATIVE_PRODUCER_FACT_KEYS {
        assert!(
            !(published.contains_key(key) && unavailable.contains_key(key)),
            "producer fact {key} cannot be both published and unavailable"
        );
    }
    let reopened = json!({"fabric": term_project(&graph).0});
    assert_eq!(reopened, built);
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
    for connection in reopened["fabric"]["connections"].as_array().unwrap() {
        for segment in connection["segment_cable_ids"].as_array().unwrap() {
            segments.insert(segment.as_str().unwrap().to_owned());
        }
    }

    // RT-ARCH-138: NVLink PortDef indices are bank-local ordinals, so the
    // source-free saved model reaches artifact egress without mutation.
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
    // The schedule and connection segments name the same cable inventory.
    assert_eq!(ids, segments);
    let by_length: BTreeMap<u64, usize> = expected.lengths.iter().copied().collect();
    assert_eq!(scheduled, by_length);
    // The stock lengths of the saved model itself, from its cable rows.
    assert_eq!(term_project(&graph).1, by_length);
    // The configured mode and rate of each cable class (RT-ARCH-1046), stored per class of closed
    // path: the cables of each (mode, rate, length) add up to the schedule and to the stock.
    assert_eq!(published["hierarchy_context"], json!({"$ref": "#/terms"}));
    let (hierarchy, configured) = saved_hierarchy_and_configurations(&graph);
    assert_eq!(hierarchy["format"], "computwin.native-hierarchy-context.v1");
    assert!(!hierarchy["modeled_scopes"].as_array().unwrap().is_empty());
    let stored_configurations = configured
        .iter()
        .map(|class| {
            (
                (class.mode.clone(), class.rate_bps, class.length_nm),
                class.cables,
            )
        })
        .collect::<BTreeMap<_, _>>();
    assert_eq!(stored_configurations.len(), configured.len());
    let mut by_configured_length = BTreeMap::<u64, usize>::new();
    for class in &configured {
        assert!(!class.mode.is_empty(), "{class:?}");
        assert!(class.rate_bps.is_some_and(|rate| rate > 0), "{class:?}");
        *by_configured_length
            .entry(class.length_nm.unwrap() / 1_000_000)
            .or_insert(0) += class.cables as usize;
    }
    assert_eq!(by_configured_length, by_length);
    assert_eq!(
        configured.iter().map(|c| c.cables as usize).sum::<usize>(),
        ids.len()
    );
    reopened
}

#[test]
fn gb300_2su_full_project_builds_and_reopens_without_sources() {
    project_builds_and_reopens_without_sources(Expected {
        project: "nvidia-gb300-ai-factory-2su",
        counts: [
            ("computes", 36),
            ("switches", 30),
            ("racks", 6),
            ("panels", 0),
            ("connections", 576),
            ("transceivers", 576),
            ("connectors", 1152),
        ],
        logical_links: 2592,
        domains: 2,
        optics: &[("NVIDIA-MMA4Z00-NS", 432), ("NVIDIA-MMA4Z00-NS-FLT", 144)],
        lengths: &[(1000, 288), (15000, 288)],
    });
}

#[test]
fn gb300_4su_full_project_builds_and_reopens_without_sources() {
    project_builds_and_reopens_without_sources(Expected {
        project: "nvidia-gb300-ai-factory-4su",
        counts: [
            ("computes", 72),
            ("switches", 60),
            ("racks", 8),
            ("panels", 0),
            ("connections", 1152),
            ("transceivers", 1152),
            ("connectors", 2304),
        ],
        logical_links: 5184,
        domains: 2,
        optics: &[("NVIDIA-MMA4Z00-NS", 864), ("NVIDIA-MMA4Z00-NS-FLT", 288)],
        lengths: &[(1000, 576), (18000, 576)],
    });
}

#[test]
fn gb300_8su_full_project_builds_and_reopens_without_sources() {
    project_builds_and_reopens_without_sources(Expected {
        project: "nvidia-gb300-ai-factory-8su",
        counts: [
            ("computes", 144),
            ("switches", 116),
            ("racks", 12),
            ("panels", 0),
            ("connections", 2304),
            ("transceivers", 2304),
            ("connectors", 4608),
        ],
        logical_links: 10368,
        domains: 2,
        optics: &[("NVIDIA-MMA4Z00-NS", 1728), ("NVIDIA-MMA4Z00-NS-FLT", 576)],
        lengths: &[(1000, 1152), (24000, 1152)],
    });
}

#[test]
fn dgx_h100_superpod_full_project_builds_and_reopens_without_sources() {
    let reopened = project_builds_and_reopens_without_sources(Expected {
        project: "nvidia-dgx-h100-superpod",
        counts: [
            ("computes", 32),
            ("switches", 152),
            ("racks", 18),
            ("panels", 10),
            ("connections", 512),
            ("transceivers", 1792),
            ("connectors", 2048),
        ],
        logical_links: 4096,
        domains: 8,
        optics: &[("osfp_400g_mpo12", 1792)],
        lengths: &[(1000, 512), (8000, 256), (30000, 256)],
    });
    // The original intent configures logical planes 0..7.
    assert_eq!(
        plane_ordinals(&reopened),
        (0..8).map(Value::from).collect::<Vec<_>>()
    );
}

/// RT-ARCH-178: the distinct structure counterpart is an independently
/// buildable native project. Its pinned original
/// (`dgx_superpod_h100.structure.yaml`, sha256 `7fd97eb2…`) expands to the
/// same 32 computes, 152 switches, 18 racks, 10 panels and 1792 optics, but
/// authors no logical plane ordinal: all eight Planes stay unknown after
/// source-free reopen instead of inheriting the intent's ordinals.
#[test]
fn dgx_h100_superpod_structure_project_builds_and_reopens_without_sources() {
    let reopened = project_builds_and_reopens_without_sources(Expected {
        project: "nvidia-dgx-h100-superpod-structure",
        counts: [
            ("computes", 32),
            ("switches", 152),
            ("racks", 18),
            ("panels", 10),
            ("connections", 512),
            ("transceivers", 1792),
            ("connectors", 2048),
        ],
        logical_links: 4096,
        domains: 8,
        optics: &[("osfp_400g_mpo12", 1792)],
        lengths: &[(1000, 512), (8000, 256), (30000, 256)],
    });
    assert_eq!(plane_ordinals(&reopened), vec![Value::Null; 8]);
}
