//! Full-sized showcase-grid torus projects: authoring and source-free reopen.
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

#[path = "support/term_journey.rs"]
mod term_journey;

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

/// Copy one project with only its two library files and its specification into a directory of
/// `directory`, with the manifest naming them.
fn stage(directory: &Path, name: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let source = directory.join("source");
    fs::create_dir_all(source.join("lib")).unwrap();
    let original = root.join("examples/designs").join(name);
    for file in ["design.v", "constraints.tcl"] {
        fs::copy(original.join(file), source.join(file)).unwrap();
    }
    for file in ["devices/showcase_grid.v", "topologies/torus_lattice.v"] {
        fs::copy(
            root.join("libraries").join(file),
            source.join("lib").join(file.replace('/', "_")),
        )
        .unwrap();
    }
    fs::copy(
        root.join(format!("specifications/configured/{name}.json")),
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
    source
}

/// Stage one project, then build it and save a workspace; delete every source and reopen with
/// HDL tooling disabled. `counts` are the independently pinned original counts. The designs this
/// journey covers build as flat projects.
fn journey(name: &str, counts: &[(&str, usize)], cables: usize) {
    let directory = tempfile::tempdir().unwrap();
    let source = stage(directory.path(), name);
    // Build is the only source-consuming step in this journey (RT-ARCH-403).
    // Validation below reads this saved model; source command coverage lives
    // in the small verilog_authoring and native_workflow tests.
    let graph = directory.path().join(format!("{name}.graph"));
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
    for (field, count) in counts {
        assert_eq!(f[field].as_array().unwrap().len(), *count, "{field}");
    }
    assert!(f["panels"].as_array().is_none_or(|p| p.is_empty()));
    assert_eq!(
        f["required_reachability_domains"]
            .as_object()
            .unwrap()
            .len(),
        1
    );
    for computer in f["computes"].as_array().unwrap() {
        assert_eq!(computer["num_nics"], 1);
        assert!(computer["part"].is_null() && computer["position_3d"].is_null());
    }
    fs::remove_dir_all(&source).unwrap();
    assert!(!source.exists());
    // Workspace creation consumes the same sealed graph as inspect/validate.
    let workspace = directory.path().join("workspace");
    ok(cli()
        .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
        .arg("design")
        .arg(&graph)
        .arg("-w")
        .arg(&workspace)
        .output()
        .unwrap());
    let desired = fs::read(workspace.join("desired/model.sqlite")).unwrap();
    assert_eq!(flat_fabric(&workspace.join("desired")), expected["fabric"]);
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
    let authority: Value =
        serde_json::from_slice(&fs::read(artifacts.join("authority.json")).unwrap()).unwrap();
    assert_eq!(authority["evidence_level"], "diagnostic_only");
    let schedule = fs::read_to_string(artifacts.join("cable_schedule.csv")).unwrap();
    let mut lengths = std::collections::BTreeMap::new();
    let mut ids = std::collections::BTreeSet::new();
    for row in schedule.lines().skip(1) {
        let cells: Vec<_> = row.split(',').collect();
        assert!(ids.insert(cells[0].to_owned()));
        assert_eq!(cells[5], "LcDuplex");
        assert_eq!(cells[7], "2");
        let length = (cells[8].parse::<f64>().unwrap() * 1000.).round() as u64;
        *lengths.entry(length).or_insert(0usize) += 1;
    }
    assert_eq!(ids.len(), cables);
    let computers = counts.iter().find(|(f, _)| *f == "computes").unwrap().1;
    assert_eq!(
        lengths,
        std::collections::BTreeMap::from([(1000, computers), (2000, cables - computers)])
    );
}

#[test]
fn cray_t3e_full_project_builds_and_reopens_without_sources() {
    journey(
        "showcase-cray-t3e",
        &[
            ("computes", 2048),
            ("switches", 2048),
            ("racks", 64),
            ("connections", 8192),
            ("transceivers", 18432),
            ("connectors", 16384),
        ],
        8192,
    );
}

#[test]
fn jaguar_full_project_builds_and_reopens_without_sources() {
    journey(
        "showcase-jaguar",
        &[
            ("computes", 18688),
            ("switches", 18720),
            ("racks", 390),
            ("connections", 74848),
            ("transceivers", 168448),
            ("connectors", 149696),
        ],
        74848,
    );
}

#[test]
fn fugaku_full_project_builds_and_reopens_without_sources() {
    journey(
        "showcase-fugaku",
        &[
            ("computes", 13248),
            ("switches", 13248),
            ("racks", 35),
            ("connections", 52992),
            ("transceivers", 119232),
            ("connectors", 105984),
        ],
        52992,
    );
}

/// What a Blue Gene/L design of a `d0 x d1 x d2` wrapped torus says about its term project, by
/// formula of the dimensions (32 blades a rack, 32 racks a row, as in `rt_bgl_hall`).
struct Torus {
    nodes: u128,
}

impl Torus {
    const BLADES_PER_RACK: u128 = 32;
    const RACKS_PER_ROW: u128 = 32;
    /// One 2 m cable per node and dimension: the three dimensions wrap.
    const TORUS_CABLES_PER_NODE: u128 = 3;

    fn new(d0: u128, d1: u128, d2: u128) -> Self {
        Self {
            nodes: d0 * d1 * d2,
        }
    }
    fn racks(&self) -> u128 {
        self.nodes / Self::BLADES_PER_RACK
    }
    /// A blade: a computer, a router and the 1 m cable joining them.
    fn cables(&self) -> u128 {
        self.nodes * (1 + Self::TORUS_CABLES_PER_NODE)
    }
    /// A blade holds four instances (blade, computer, router, 1 m cable); the rest are the torus
    /// cables, the racks, the rows, the hall, its torus lattice and the datacenter.
    fn instances(&self) -> u128 {
        self.nodes * 4
            + self.nodes * Self::TORUS_CABLES_PER_NODE
            + self.racks()
            + self.racks().div_ceil(Self::RACKS_PER_ROW)
            + 3
    }
    fn inventory(&self) -> Vec<(&'static str, u128)> {
        // Faces: the computer has one, the router eight (`rt_bgl_router`, `inout [7:0] p`).
        let transceivers = self.nodes * (1 + 8);
        vec![
            ("computes", self.nodes),
            ("switches", self.nodes),
            ("racks", self.racks()),
            ("panels", 0),
            ("connections", self.cables()),
            ("transceivers", transceivers),
            ("connectors", 2 * self.cables()),
            ("required_reachability_domains", 1),
        ]
    }
    fn cables_by_length(&self) -> std::collections::BTreeMap<u64, u128> {
        std::collections::BTreeMap::from([
            (1000, self.nodes),
            (2000, self.nodes * Self::TORUS_CABLES_PER_NODE),
        ])
    }
    /// Every computer has one NIC, no part and no position, asked once per class.
    fn check_classes(&self, model: &fabric_model::normalized::Model) {
        use fabric_model::normalized::Table;
        let placed = |term| model.placement_counts.get(term).copied().unwrap_or(0);
        let mut computers = 0;
        for (key, row) in model
            .rows
            .iter()
            .filter(|(key, _)| key.table == Table::Computes)
        {
            assert_eq!(row["num_nics"], 1);
            assert!(row["part"].is_null() && row["position_3d"].is_null());
            computers += placed(&key.term);
        }
        assert_eq!(computers, self.nodes);
    }
}

/// Full Blue Gene/L (65,536 blades) builds as a term project (RT-ARCH-833): every fact is asked
/// once per class of the model, and every number is a formula of the torus dimensions (the
/// design's own parameters, a wrapped 32 x 32 x 64 torus).
#[test]
fn blue_gene_l_full_project_builds_and_reopens_without_sources() {
    blue_gene_l_journey(Torus::new(32, 32, 64), None);
}

/// RT-ARCH-891: the journey on the minimal copy of the design (a wrapped 4 x 4 x 4 torus, two
/// racks) with its segments compared with the flat view: the full-size journey does not expand
/// the design flat.
#[test]
fn blue_gene_l_minimal_copy_journey_equals_the_flat_view() {
    blue_gene_l_journey(Torus::new(4, 4, 4), Some((4, 4, 4)));
}

fn blue_gene_l_journey(torus: Torus, minimal: Option<(u128, u128, u128)>) {
    let directory = tempfile::tempdir().unwrap();
    let source = stage(directory.path(), "showcase-blue-gene-l");
    if let Some((d0, d1, d2)) = minimal {
        let manifest = source.join("design.json");
        let mut document: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        document["parameters"] = json!({"D0": d0, "D1": d1, "D2": d2, "RACKS_PER_ROW": 32});
        fs::write(&manifest, serde_json::to_vec(&document).unwrap()).unwrap();
    }
    term_journey::TermJourney {
        source: &source,
        scratch: directory.path(),
        instances: torus.instances(),
        inventory: torus.inventory(),
        connections: None,
        cables: torus.cables_by_length(),
        classes: &|model| torus.check_classes(model),
        schedule_row: &|cells| {
            assert_eq!(cells[5], "LcDuplex");
            assert_eq!(cells[7], "2");
        },
        flat_view: minimal.is_some(),
    }
    .run();
}

/// The formulas hold for the same design at other dimensions, in process: they are the formulas
/// the journey holds the full-size model to.
#[test]
fn the_blue_gene_l_formulas_hold_at_other_dimensions() {
    for (d0, d1, d2) in [(4u128, 4u128, 4u128), (8, 4, 2)] {
        let directory = tempfile::tempdir().unwrap();
        let source = stage(directory.path(), "showcase-blue-gene-l");
        let manifest = source.join("design.json");
        let mut document: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        document["parameters"] = json!({"D0": d0, "D1": d1, "D2": d2, "RACKS_PER_ROW": 32});
        fs::write(&manifest, serde_json::to_vec(&document).unwrap()).unwrap();
        let torus = Torus::new(d0, d1, d2);
        let archive = tempfile::tempdir().unwrap();
        fabric_engine::model_store::physical::build_archive(
            &source.join("design.v"),
            archive.path(),
            Default::default(),
            false,
        )
        .unwrap();
        let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
        let stored = fabric_engine::model_store::physical::load_primary(&db).unwrap();
        assert_eq!(stored.instances, torus.instances(), "{d0}x{d1}x{d2}");
        torus.check_classes(&stored.model);
        assert_eq!(
            term_journey::cables_by_class(&stored.model),
            torus.cables_by_length()
        );
        let inventory = fabric_engine::model_inventory::inventory(&stored.model);
        for (table, want) in torus.inventory() {
            let counted = inventory
                .counts
                .iter()
                .find(|(t, _)| t.name() == table)
                .unwrap()
                .1;
            assert_eq!(*counted, Some(want), "{table}");
        }
    }
}
