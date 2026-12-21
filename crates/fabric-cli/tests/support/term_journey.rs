//! The source-free journey of a design that builds as a term project (RT-ARCH-833 piece R5b):
//! `build`, then, with the sources deleted, `design`, `inspect`, `validate` and `artifacts`.
//!
//! Each build publishes `model.sqlite` and its seal at `trust/model.sqlite.json`. The journey
//! checks each shared term and its multiplicity against the design dimensions in [`TermJourney`].
//! On a reduced design it can also expand the stored model inside the test to compare individual
//! connection segments with the public cable schedule.
#![allow(dead_code)]
use fabric_model::normalized::{Model, RowKey, Table};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    process::{Command, Output},
    time::Instant,
};

pub fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}

pub fn ok(output: Output) -> Vec<u8> {
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

/// A command, timed: its seconds are in the test log as `cli_step <step> seconds=<n>`.
pub fn timed(step: &str, command: &mut Command) -> Vec<u8> {
    let started = Instant::now();
    let output = ok(command.output().unwrap());
    eprintln!(
        "cli_step {step} seconds={:.2}",
        started.elapsed().as_secs_f64()
    );
    output
}

/// An in-process step of a journey, timed like a command.
pub fn step<T>(name: &str, body: impl FnOnce() -> T) -> T {
    let started = Instant::now();
    let value = body();
    eprintln!(
        "cli_step {name} seconds={:.2}",
        started.elapsed().as_secs_f64()
    );
    value
}

/// The cables of a model by length in mm, asked once per class: the length of a cable cell is that
/// of the cable type it places, and the cell counts as often as its term is placed.
pub fn cables_by_class(model: &Model) -> BTreeMap<u64, u128> {
    let mut lengths = BTreeMap::new();
    for (key, row) in model
        .rows
        .iter()
        .filter(|(key, _)| key.table == Table::Cables)
    {
        let times = model.placement_counts.get(&key.term).copied().unwrap_or(0);
        let cell = row["cell"].as_u64().unwrap() as usize;
        let child = model.cells_of(key.term)[cell].child;
        let cable_type = &model.rows[&RowKey {
            term: child,
            table: Table::CableTypes,
            key: String::new(),
        }];
        let nm = cable_type["length_nm"].as_u64().unwrap();
        assert_eq!(nm % 1_000_000, 0, "{nm} nm is not whole mm");
        *lengths.entry(nm / 1_000_000).or_default() += times;
    }
    lengths
}

/// What a design says about its term project, by formula of its dimensions.
pub struct TermJourney<'a> {
    /// The project directory (`design.v` and its manifest): it is deleted after the build.
    pub source: &'a Path,
    /// A directory for the outputs; the caller removes it.
    pub scratch: &'a Path,
    /// The instances below the root, by formula.
    pub instances: u128,
    /// The entries of the tables `inspect` counts by multiplication, by formula.
    pub inventory: Vec<(&'static str, u128)>,
    /// The connections, by formula, when the model does not count them by multiplication (a design
    /// with panels): they are then counted from the flat view.
    pub connections: Option<u128>,
    /// The cables by length in mm, by formula.
    pub cables: BTreeMap<u64, u128>,
    /// The facts of the other rows (computes, transceivers, ...), asked once per class.
    pub classes: &'a dyn Fn(&Model),
    /// The facts of one row of the cable schedule, besides its 17 cells.
    pub schedule_row: &'a dyn Fn(&[&str]),
    /// Whether the journey compares the connections and their segments with the flat view of the
    /// model (`flat_view_segments`). RT-ARCH-891: that comparison expands every instance, so a
    /// repeating design is never expanded flat at full size: the full-size journey sets this
    /// `false` and checks its schedule from the terms (cables by class, rows by formula), and
    /// the same journey on a minimal copy of the design (`flat_view: true`) holds the
    /// comparison.
    pub flat_view: bool,
}

impl TermJourney<'_> {
    pub fn run(&self) {
        let graph = self.scratch.join("model.graph");
        timed(
            "build",
            cli()
                .arg("build")
                .arg(self.source.join("design.v"))
                .arg("-o")
                .arg(&graph),
        );
        // Every build publishes the sealed structural model.
        assert!(graph.join("model.sqlite").is_file());
        assert!(!graph.join("system-model.json").exists());
        let seal_bytes = fs::read(graph.join("trust/model.sqlite.json")).unwrap();
        let seal = fabric_engine::model_store::Seal::from_json(&seal_bytes).unwrap();
        assert!(seal.graph.is_none());
        assert!(!graph.join("lower.receipt.json").exists());

        // The classes of the model, once each with its multiplicity.
        step("model_classes", || {
            use fabric_engine::model_store::{read_normalized, StoredModel};
            let model = read_normalized(&graph.join("model.sqlite"), &seal).unwrap();
            let stored = StoredModel::new(model).unwrap();
            assert_eq!(stored.instances, self.instances);

            (self.classes)(&stored.model);
            assert_eq!(cables_by_class(&stored.model), self.cables);
            // A class is a term: far fewer than the instances it stands for.
            assert!((stored.model.terms.len() as u128) < self.instances.min(1000));
        });

        fs::remove_dir_all(self.source).unwrap();
        assert!(!self.source.exists());
        // These three commands only read the sealed model. Design writes a separate workspace,
        // so its load can overlap inspect and validation.
        let workspace = self.scratch.join("workspace");
        let (designed, inspected, validated) = std::thread::scope(|scope| {
            let designed = scope.spawn(|| {
                timed(
                    "design_workspace",
                    cli()
                        .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
                        .arg("design")
                        .arg(&graph)
                        .arg("-w")
                        .arg(&workspace),
                )
            });
            let inspected = scope.spawn(|| {
                timed(
                    "inspect_source_free",
                    cli()
                        .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
                        .arg("inspect")
                        .arg(&graph),
                )
            });
            let validated = scope.spawn(|| {
                timed(
                    "validate_source_free",
                    cli()
                        .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
                        .arg("validate")
                        .arg(&graph)
                        .args(["--format", "json"]),
                )
            });
            // Join every child before propagating any failure. Command::output waits for its
            // subprocess, including when a sibling command fails.
            (designed.join(), inspected.join(), validated.join())
        });
        // A successful design command may print the validation summary when a row warns.
        let designed = String::from_utf8(designed.unwrap()).unwrap();
        assert!(
            designed.is_empty() || designed.starts_with("Validation: PASS ("),
            "design printed {designed}"
        );
        // The workspace's desired state is the sealed pair, byte for byte as the build wrote it.
        assert_eq!(
            fs::read(workspace.join("desired/model.sqlite")).unwrap(),
            fs::read(graph.join("model.sqlite")).unwrap()
        );
        assert_eq!(
            fs::read(workspace.join("desired/trust/model.sqlite.json")).unwrap(),
            seal_bytes
        );
        self.check_inspect(&serde_json::from_slice(&inspected.unwrap()).unwrap(), &seal);
        // `validate` recomputes the checks of the model at full size: no row says they were
        // decided at build time and not recomputed.
        let report: Value = serde_json::from_slice(&validated.unwrap()).unwrap();
        assert_eq!(report["passed"], true);
        assert_eq!(report["authority"]["evidence_level"], "diagnostic_only");
        assert!(
            report["checks"]
                .as_array()
                .unwrap()
                .iter()
                .all(|row| row["check_name"] != "validate.rederivation"),
            "validate did not recompute the checks of the model"
        );

        let artifacts = self.scratch.join("artifacts");
        timed(
            "artifacts_source_free",
            cli()
                .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
                .arg("artifacts")
                .arg("-w")
                .arg(&workspace)
                .arg("-o")
                .arg(&artifacts),
        );
        assert_eq!(
            fs::read(workspace.join("desired/model.sqlite")).unwrap(),
            fs::read(graph.join("model.sqlite")).unwrap()
        );
        // The schedule lists every cable of the design: 17 cells a row, a unique id each, as many
        // rows as the formula says, and the lengths of the classes.
        let schedule = fs::read_to_string(artifacts.join("cable_schedule.csv")).unwrap();
        let mut scheduled = BTreeMap::new();
        let mut ids = BTreeSet::new();
        for row in schedule.lines().skip(1) {
            let cells: Vec<_> = row.split(',').collect();
            assert_eq!(cells.len(), 18, "{row}");
            assert!(ids.insert(cells[0].to_owned()), "duplicate cable {row}");
            (self.schedule_row)(&cells);
            let length = (cells[8].parse::<f64>().unwrap() * 1000.).round() as u64;
            *scheduled.entry(length).or_insert(0u128) += 1;
        }
        assert_eq!(ids.len() as u128, self.cables.values().sum::<u128>());
        assert_eq!(scheduled, self.cables);
        // Every connection segment is a scheduled cable and the reverse. The segments are the
        // flat view of the model (within its bound, which the model records): the connections
        // list their segments by nature. Only on a minimal copy (`flat_view`): the flat view
        // lists every instance.
        if self.flat_view {
            step("flat_view_segments", || {
                let stored =
                    fabric_engine::model_store::read_sealed(&graph.join("model.sqlite"), &seal)
                        .unwrap();
                let view = stored.flat_view().unwrap();
                if let Some(connections) = self.connections {
                    assert_eq!(view.fabric.connections.len() as u128, connections);
                }
                let segments: BTreeSet<String> = view
                    .fabric
                    .connections
                    .iter()
                    .flat_map(|connection| connection.segment_cable_ids.iter().cloned())
                    .collect();
                assert_eq!(segments, ids);
            });
        }
    }

    /// `inspect` reads the sealed model: its identity, its inventory by multiplication, and the
    /// rows the build decided.
    fn check_inspect(&self, document: &Value, seal: &fabric_engine::model_store::Seal) {
        assert_eq!(document["format"], "computwin.model.v1");
        assert_eq!(document["model_id"], seal.model_id);
        assert_eq!(
            document["instances"].as_u64().unwrap() as u128,
            self.instances
        );
        assert!(document.get("expansion_budget").is_none());
        assert_eq!(document["graph"], json!(seal.graph));
        assert!(document["terms"]["count"].as_u64().unwrap() > 0);
        let inventory = document["inventory"].as_object().unwrap();
        for (table, want) in &self.inventory {
            assert_eq!(
                inventory[*table].as_u64().map(u128::from),
                Some(*want),
                "{table}"
            );
        }
        if self.connections.is_some() {
            // The route tables of a design with panels are not counted by multiplication.
            assert!(document["inventory_not_counted"]["connections"].is_string());
        }
        assert!(!document["checks"].as_array().unwrap().is_empty());
        for row in document["checks"].as_array().unwrap() {
            assert!(
                row["passed"] == true || row["severity"] != "error",
                "a stored check failed: {row}"
            );
        }
    }
}
