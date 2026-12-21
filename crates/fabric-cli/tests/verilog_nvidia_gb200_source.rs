//! Full-sized GB200 NVL72 reference projects: authoring and source-free saved-model workflow.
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

const CLOS: &[&str] = &[
    "devices/nvidia_gb200_reference.v",
    "devices/nvidia_nvl72.v",
    "topologies/nvidia_gb200_clos.v",
    "topologies/rotating_tier.v",
    "topologies/gb200_panel_order.vh",
    "topologies/gb200_leaf_order.vh",
    "topologies/gb200_decimal_order.vh",
];
const LIQUID: &[&str] = &[
    "devices/nvidia_gb200_liquid.v",
    "topologies/nvidia_gb200_liquid_pod.v",
];

struct Project {
    name: &'static str,
    libraries: &'static [&'static str],
    /// computes, switches, racks, panels, connections, transceivers, connectors
    counts: [usize; 7],
    domains: usize,
    /// Physical cable count by length in millimetres.
    lengths: &'static [(u64, usize)],
}

#[path = "support/fresh_model.rs"]
mod fresh_model;

fn flat_fabric(dir: &Path) -> Value {
    let (_, stored) = fresh_model::load(dir);
    serde_json::to_value(&stored.flat_view().unwrap().fabric).unwrap()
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
fn builds_and_reopens_without_sources(p: Project) -> Value {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source");
    fs::create_dir_all(source.join("lib")).unwrap();
    let original = root.join("examples/designs").join(p.name);
    for file in ["design.v", "constraints.tcl"] {
        fs::copy(original.join(file), source.join(file)).unwrap();
    }
    for file in p.libraries {
        // Includes keep their basename; modules are prefixed by library kind.
        let name = if file.ends_with(".vh") {
            file.rsplit('/').next().unwrap().to_owned()
        } else {
            file.replace('/', "_")
        };
        fs::copy(
            root.join("libraries").join(file),
            source.join("lib").join(name),
        )
        .unwrap();
    }
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();
    manifest["library_dirs"] = json!(["lib"]);
    manifest["include_dirs"] = json!(["lib"]);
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
    let report: Value = serde_json::from_slice(&ok(cli()
        .arg("validate")
        .arg(source.join("design.v"))
        .args(["--format", "json"])
        .output()
        .unwrap()))
    .unwrap();
    assert_eq!(report["passed"], true, "{}", p.name);
    assert_eq!(report["authority"]["evidence_level"], "diagnostic_only");
    let graph = directory.path().join("gb200.graph");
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
    if matches!(p.name, "gb200-aria-800g" | "gb200-aria-800g-structure") {
        for plane in 0..4 {
            let id = format!("DC/HALL/rows[0]/row/leaf_planes[{plane}]/plane/rack");
            let rack = f["racks"]
                .as_array()
                .unwrap()
                .iter()
                .find(|rack| rack["id"] == id)
                .unwrap();
            let position = &rack["position_3d"];
            let x = position["x"]
                .as_f64()
                .unwrap_or_else(|| panic!("missing position for {id}"));
            assert!(
                (x - 0.6 * f64::from(8 + plane)).abs() < 1e-9,
                "{id}: {position}"
            );
            assert_eq!(position["y"], 0.0, "{id}");
            assert_eq!(position["z"], 0.0, "{id}");
        }
    }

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
    .zip(p.counts)
    {
        assert_eq!(
            f[field].as_array().unwrap().len(),
            count,
            "{} {field}",
            p.name
        );
    }
    assert_eq!(
        f["required_reachability_domains"]
            .as_object()
            .unwrap()
            .len(),
        p.domains
    );
    let workspace = directory.path().join("workspace");
    ok(cli()
        .arg("design")
        .arg(source.join("design.v"))
        .arg("-w")
        .arg(&workspace)
        .output()
        .unwrap());
    let desired = fs::read(workspace.join("desired/model.sqlite")).unwrap();
    assert_eq!(flat_fabric(&workspace.join("desired")), expected["fabric"]);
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
    assert_eq!(json!({"fabric": flat_fabric(&graph)}), expected);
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
    let mut segments = BTreeMap::<String, Vec<u64>>::new();
    for connector in f["connectors"].as_array().unwrap() {
        segments
            .entry(connector["mate_key"].as_str().unwrap().to_owned())
            .or_default()
            .push((connector["length_m"].as_f64().unwrap() * 1000.).round() as u64);
    }
    let mut saved_lengths = BTreeMap::new();
    for ends in segments.values() {
        assert_eq!(ends.len(), 2);
        assert_eq!(ends[0], ends[1]);
        *saved_lengths.entry(ends[0]).or_insert(0) += 1;
    }
    assert_eq!(
        saved_lengths,
        p.lengths.iter().copied().collect::<BTreeMap<_, _>>(),
        "{}",
        p.name
    );
    // RT-ARCH-138: NVLink PortDef indices are bank-local ordinals, so every
    // source-free saved model, NVLink-bearing or not, reaches artifact egress.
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
    let schedule = fs::read_to_string(artifacts.join("cable_schedule.csv")).unwrap();
    let mut lengths = BTreeMap::new();
    let mut ids = std::collections::BTreeSet::new();
    for row in schedule.lines().skip(1) {
        let cells: Vec<_> = row.split(',').collect();
        assert_eq!(cells.len(), 18);
        assert!(ids.insert(cells[0].to_owned()));
        assert_eq!((cells[5], cells[7]), ("Mpo8", "8"));
        let length = (cells[8].parse::<f64>().unwrap() * 1000.).round() as u64;
        *lengths.entry(length).or_insert(0) += 1;
    }
    assert_eq!(
        lengths,
        p.lengths.iter().copied().collect::<BTreeMap<_, _>>(),
        "{}",
        p.name
    );
    expected
}

/// RT-ARCH-178: a distinct structure counterpart builds and reopens without
/// sources with its exact physical model, and keeps its own source facts: the
/// pinned structure original authors no logical plane ordinal, so every typed
/// Plane stays unknown instead of inheriting the intent's ordinals.
fn structure_builds_and_reopens_without_sources(p: Project, planes: usize) {
    let reopened = builds_and_reopens_without_sources(p);
    assert_eq!(plane_ordinals(&reopened), vec![Value::Null; planes]);
}

#[test]
fn gb200_ai_pod_960kw_builds_and_reopens_without_sources() {
    builds_and_reopens_without_sources(Project {
        name: "gb200-ai-pod-960kw",
        libraries: CLOS,
        counts: [252, 174, 22, 18, 4032, 4080, 16128],
        domains: 4,
        lengths: &[(1000, 4032), (10000, 2016), (24000, 2016)],
    });
}

#[test]
fn gb200_dual_row_builds_and_reopens_without_sources() {
    builds_and_reopens_without_sources(Project {
        name: "gb200-dual-row",
        libraries: CLOS,
        counts: [252, 174, 22, 18, 4032, 4080, 16128],
        domains: 4,
        lengths: &[(1000, 4032), (6000, 2016), (15000, 2016)],
    });
}

#[test]
fn gb200_4plane_breakout_builds_and_reopens_without_sources() {
    builds_and_reopens_without_sources(Project {
        name: "gb200-4plane-breakout",
        libraries: CLOS,
        counts: [252, 174, 22, 18, 4032, 4080, 16128],
        domains: 4,
        lengths: &[(1000, 4032), (3000, 2016), (6000, 2016)],
    });
}

#[test]
fn gb200_16rack_builds_and_reopens_without_sources() {
    builds_and_reopens_without_sources(Project {
        name: "gb200-16rack",
        libraries: CLOS,
        counts: [288, 224, 26, 22, 4608, 6272, 18432],
        domains: 4,
        lengths: &[(1000, 4608), (5000, 2304), (15000, 2304)],
    });
}

#[test]
fn gb200_merged_core_builds_and_reopens_without_sources() {
    builds_and_reopens_without_sources(Project {
        name: "gb200-merged-core",
        libraries: CLOS,
        counts: [144, 104, 16, 12, 2312, 2624, 9232],
        domains: 4,
        lengths: &[(1000, 2304), (4000, 1152), (10000, 1160)],
    });
}

#[test]
fn gb200_aria_800g_builds_and_reopens_without_sources() {
    builds_and_reopens_without_sources(Project {
        name: "gb200-aria-800g",
        libraries: CLOS,
        counts: [144, 128, 16, 8, 2304, 4160, 9216],
        domains: 4,
        lengths: &[(1000, 2304), (6000, 1152), (15000, 1152)],
    });
}

#[test]
fn gb200_ai_pod_liquid_builds_and_reopens_without_sources() {
    builds_and_reopens_without_sources(Project {
        name: "gb200-ai-pod-liquid",
        libraries: LIQUID,
        counts: [16, 12, 23, 25, 320, 0, 1920],
        domains: 1,
        lengths: &[(4000, 192), (20000, 768)],
    });
}

// Structure counterparts. Counts, domains and stock lengths equal the
// independently pinned structure originals' expansion, which
// `fabric-engine` `verilog_nvidia_gb200_source` compares in full.

#[test]
fn gb200_ai_pod_960kw_structure_builds_and_reopens_without_sources() {
    structure_builds_and_reopens_without_sources(
        Project {
            name: "gb200-ai-pod-960kw-structure",
            libraries: CLOS,
            counts: [252, 174, 22, 18, 4032, 4080, 16128],
            domains: 4,
            lengths: &[(1000, 4032), (10000, 2016), (24000, 2016)],
        },
        4,
    );
}

#[test]
fn gb200_dual_row_structure_builds_and_reopens_without_sources() {
    structure_builds_and_reopens_without_sources(
        Project {
            name: "gb200-dual-row-structure",
            libraries: CLOS,
            counts: [252, 174, 22, 18, 4032, 4080, 16128],
            domains: 4,
            lengths: &[(1000, 4032), (6000, 2016), (15000, 2016)],
        },
        4,
    );
}

#[test]
fn gb200_merged_core_structure_builds_and_reopens_without_sources() {
    structure_builds_and_reopens_without_sources(
        Project {
            name: "gb200-merged-core-structure",
            libraries: CLOS,
            counts: [144, 104, 16, 12, 2312, 2624, 9232],
            domains: 4,
            lengths: &[(1000, 2304), (4000, 1152), (10000, 1160)],
        },
        4,
    );
}

#[test]
fn gb200_aria_800g_structure_builds_and_reopens_without_sources() {
    structure_builds_and_reopens_without_sources(
        Project {
            name: "gb200-aria-800g-structure",
            libraries: CLOS,
            counts: [144, 128, 16, 8, 2304, 4160, 9216],
            domains: 4,
            lengths: &[(1000, 2304), (6000, 1152), (15000, 1152)],
        },
        8,
    );
}
