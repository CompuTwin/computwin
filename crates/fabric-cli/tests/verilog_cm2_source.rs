//! The full CM-2 showcase project validates, builds, reopens, validates and
//! reaches artifact egress without source or elaborator access.
#[path = "support/term_journey.rs"]
mod term_journey;

use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};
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

fn length_mm(nm: u64) -> u64 {
    assert_eq!(nm % 1_000_000, 0, "{nm} nm is not whole mm");
    nm / 1_000_000
}

struct SavedModel {
    fabric: Value,
    legacy: Option<Value>,
    configured_lengths: BTreeMap<u64, usize>,
    files: [(&'static str, Vec<u8>); 2],
}

impl SavedModel {
    fn read(dir: &Path) -> Self {
        let term = dir.join("model.sqlite").try_exists().unwrap();
        let names = if term {
            ["model.sqlite", "trust/model.sqlite.json"]
        } else {
            ["system-model.json", "trust/system-model.json"]
        };
        let files = names.map(|name| (name, fs::read(dir.join(name)).unwrap()));
        let mut configured_lengths = BTreeMap::new();
        let (fabric, legacy) = if term {
            let seal = fabric_engine::model_store::Seal::from_json(&files[1].1).unwrap();
            use fabric_engine::model_store::physical;
            let db = physical::open_sealed(&dir.join(names[0]), &seal).unwrap();
            let stored = physical::load_primary(&db).unwrap();
            configured_lengths = term_journey::cables_by_class(&stored.model)
                .into_iter()
                .map(|(mm, n)| (mm, usize::try_from(n).unwrap()))
                .collect();
            let view = stored.flat_view().unwrap();
            (serde_json::to_value(view.fabric).unwrap(), None)
        } else {
            let model: Value = serde_json::from_slice(&files[0].1).unwrap();
            for cable in model["link_configurations"].as_object().unwrap().values() {
                let length = length_mm(cable["length_nm"].as_u64().unwrap());
                *configured_lengths.entry(length).or_insert(0) += 1;
            }
            (model["fabric"].clone(), Some(model))
        };
        Self {
            fabric,
            legacy,
            configured_lengths,
            files,
        }
    }

    fn assert_files_unchanged(&self, dir: &Path) {
        for (name, bytes) in &self.files {
            assert_eq!(&fs::read(dir.join(name)).unwrap(), bytes, "{name}");
        }
    }
}

/// Every connection in CM-2 has one physical cable. Read its exact identity and
/// stock length from the model separately from the configured cable counts.
fn physical_cables(fabric: &Value) -> BTreeMap<String, u64> {
    let mut cables = BTreeMap::new();
    for connection in fabric["connections"].as_array().unwrap() {
        let [segment] = connection["segment_cable_ids"]
            .as_array()
            .unwrap()
            .as_slice()
        else {
            panic!("CM-2 connection must have one physical cable: {connection}");
        };
        let name = segment.as_str().unwrap();
        let length = length_mm(connection["length_nm"].as_u64().unwrap());
        assert!(cables.insert(name.to_owned(), length).is_none(), "{name}");
    }
    cables
}

#[test]
fn cm2_validates_builds_reopens_and_emits_artifacts_without_sources() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source");
    fs::create_dir(&source).unwrap();
    let original = root.join("examples/designs/showcase-cm-2");
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();
    for key in ["sources", "specifications", "constraints"] {
        for input in manifest[key].as_array_mut().unwrap() {
            let file = original
                .join(input.as_str().unwrap())
                .canonicalize()
                .unwrap();
            let name = file.file_name().unwrap();
            assert!(!source.join(name).exists());
            fs::copy(&file, source.join(name)).unwrap();
            *input = json!(name.to_str().unwrap());
        }
    }
    let lib = source.join("lib");
    fs::create_dir(&lib).unwrap();
    for path in [
        "libraries/devices/cm2_source.v",
        "libraries/topologies/hypercube_ports.v",
    ] {
        let path = root.join(path);
        fs::copy(&path, lib.join(path.file_name().unwrap())).unwrap();
    }
    manifest["library_dirs"] = json!(["lib"]);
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
    assert_eq!(report["passed"], true, "{report}");
    assert_eq!(report["authority"]["evidence_level"], "diagnostic_only");
    let graph = dir.path().join("cm2.graph");
    ok(cli()
        .arg("build")
        .arg(source.join("design.v"))
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap());
    let built = SavedModel::read(&graph);
    let inspected: Value =
        serde_json::from_slice(&ok(cli().arg("inspect").arg(&graph).output().unwrap())).unwrap();
    let f = &built.fabric;
    for (field, count) in [
        ("computes", 4096),
        ("switches", 4096),
        ("racks", 4096),
        ("panels", 0),
        ("transceivers", 61440),
        ("connections", 28672),
    ] {
        assert_eq!(f[field].as_array().map_or(0, Vec::len), count, "{field}");
    }
    assert_eq!(f["device_rack_placements"].as_object().unwrap().len(), 8192);
    for device in f["computes"]
        .as_array()
        .unwrap()
        .iter()
        .chain(f["switches"].as_array().unwrap())
    {
        assert!(device["part"].is_null() && device["position_3d"].is_null());
    }
    assert!(f["switches"]
        .as_array()
        .unwrap()
        .iter()
        .all(|d| d["tier"] == "processor"));
    assert!(f["transceivers"]
        .as_array()
        .unwrap()
        .iter()
        .all(|t| t["catalog_ref"] == "sfp_1g_lc" && t["form_factor"] == "SFP"));

    let workspace = dir.path().join("workspace");
    ok(cli()
        .arg("design")
        .arg(source.join("design.v"))
        .arg("-w")
        .arg(&workspace)
        .output()
        .unwrap());
    let desired = workspace.join("desired");
    let saved = SavedModel::read(&desired);
    assert_eq!(saved.fabric, built.fabric);
    assert_eq!(saved.configured_lengths, built.configured_lengths);
    fs::remove_dir_all(&source).unwrap();
    assert!(!source.exists());
    let reopened: Value = serde_json::from_slice(&ok(cli()
        .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
        .arg("inspect")
        .arg(&graph)
        .output()
        .unwrap()))
    .unwrap();
    assert_eq!(reopened, inspected);
    if let Some(legacy) = built.legacy.as_ref() {
        assert_eq!(&reopened, legacy);
    }
    let offline = SavedModel::read(&graph);
    assert_eq!(offline.fabric, built.fabric);
    assert_eq!(offline.configured_lengths, built.configured_lengths);
    let report: Value = serde_json::from_slice(&ok(cli()
        .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
        .arg("validate")
        .arg(&graph)
        .args(["--format", "json"])
        .output()
        .unwrap()))
    .unwrap();
    assert_eq!(report["passed"], true, "{report}");
    assert_eq!(report["authority"]["evidence_level"], "diagnostic_only");

    let physical = physical_cables(&offline.fabric);
    let mut lengths = BTreeMap::new();
    for length in physical.values() {
        *lengths.entry(*length).or_insert(0usize) += 1;
    }
    assert_eq!(lengths, BTreeMap::from([(1000, 4096), (2000, 24576)]));
    assert_eq!(offline.configured_lengths, lengths);
    let artifacts = dir.path().join("artifacts");
    ok(cli()
        .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
        .arg("artifacts")
        .arg("-w")
        .arg(&workspace)
        .arg("-o")
        .arg(&artifacts)
        .output()
        .unwrap());
    saved.assert_files_unchanged(&desired);
    built.assert_files_unchanged(&graph);
    let mut schedule = csv::Reader::from_path(artifacts.join("cable_schedule.csv")).unwrap();
    let mut scheduled = BTreeMap::new();
    for row in schedule.records() {
        let row = row.unwrap();
        assert_eq!(row.len(), 18, "{row:?}");
        let mm = row[8].parse::<f64>().unwrap() * 1000.;
        assert!(mm.is_finite() && mm >= 0. && mm.fract() == 0., "{row:?}");
        assert!(
            scheduled.insert(row[0].to_owned(), mm as u64).is_none(),
            "{row:?}"
        );
    }
    assert_eq!(scheduled, physical);
}
