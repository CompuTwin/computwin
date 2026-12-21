// The 200MW-family journeys' shared code (RT-ARCH-833 piece R5b), `include!`d by each
// journey's test binary so that the gate runs the three journeys side by side.
use fabric_model::normalized::{Model, Table};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

#[allow(dead_code)]
#[path = "../../../fabric-engine/tests/support/hyperscale_closed_form.rs"]
mod closed_form;
// The `mw200` formulas of RT-ARCH-833 piece R2 (shared with the engine's inventory test): the
// entries of the flat tables of a 200MW-family design from its dimensions.
#[allow(dead_code)]
#[path = "../../../fabric-engine/tests/support/hyperscale_inventory.rs"]
mod formulas;
#[path = "term_journey.rs"]
mod term_journey;
#[allow(unused_imports)]
use term_journey::{cables_by_class, TermJourney};

/// The dimensions of a 200MW-family design: the defaults of the module parameters of its
/// `design.v` and the facts of its device library (`libraries/devices/hyperscale_200mw.v`).
#[derive(Clone, Copy)]
struct Dimensions {
    rows: u128,
    racks: u128,
    leaf_racks: u128,
    uplinks: u128,
    spines: u128,
    /// The NICs of a computer, which is the number of planes.
    nics: u128,
    trunk_mm: u64,
    uplink_mm: u64,
}

/// The full-size designs: eight rows of 22 compute racks, six leaf racks per plane and row, 30
/// uplinks per leaf, 48 spines per plane.
const FULL: Dimensions = Dimensions {
    rows: 8,
    racks: 22,
    leaf_racks: 6,
    uplinks: 30,
    spines: 48,
    nics: 2,
    trunk_mm: 3000,
    uplink_mm: 50_000,
};
/// The computers of a compute rack: eight, each with 576 NVLink ports (`rt_hs200_compute_rack`).
const COMPUTERS_PER_RACK: u128 = 8;
const NVLINK_PORTS: u64 = 576;
/// The faces of a leaf (`rt_hs200_leaf`, `inout [63:0] p`) and of a spine (`rt_hs200_spine`,
/// `inout [31:0] p`): every one of them has a transceiver; a computer has one per NIC.
const LEAF_PORTS: u128 = 64;
const SPINE_PORTS: u128 = 32;
/// The length of the patch cables of a compute rack and of a leaf rack, in mm (`LENGTH_MM(1000)`).
const PATCH_MM: u64 = 1000;

impl Dimensions {
    fn with_nics(self, nics: u128) -> Self {
        Self { nics, ..self }
    }
    fn compute_racks(&self) -> u128 {
        self.rows * self.racks
    }
    fn computers(&self) -> u128 {
        self.compute_racks() * COMPUTERS_PER_RACK
    }
    fn leaf_racks(&self) -> u128 {
        self.rows * self.nics * self.leaf_racks
    }
    fn spine_racks(&self) -> u128 {
        self.nics * self.spines
    }
    fn transceivers(&self) -> u128 {
        self.computers() * self.nics
            + self.leaf_racks() * LEAF_PORTS
            + self.spine_racks() * SPINE_PORTS
    }
    /// One connection per lane of a plane: the computers' and the leaves' uplinks.
    fn connections(&self) -> u128 {
        self.nics * (self.computers() + self.rows * self.leaf_racks * self.uplinks)
    }
    /// The cables by length in mm: a patch on each side of every computer's trunk, the trunk, and
    /// the uplinks.
    fn cables_by_length(&self) -> BTreeMap<u64, u128> {
        let mut lengths = BTreeMap::new();
        let mut add = |mm: u64, n: u128| *lengths.entry(mm).or_insert(0) += n;
        add(PATCH_MM, 2 * self.nics * self.computers());
        add(self.trunk_mm, self.nics * self.computers());
        add(
            self.uplink_mm,
            self.rows * self.leaf_racks * self.nics * self.uplinks,
        );
        lengths
    }
    fn cables(&self) -> u128 {
        self.cables_by_length().values().sum()
    }
    /// The instances strictly below the root of the design: the placements of every class. A
    /// computer holds 72 GPUs, a rack 8 x 576 NVLink incidences, 8 NVLink switch trays, one panel
    /// and `nics x 8` patch cables; the hall, the datacenter, a row, a leaf plane, a spine plane
    /// and its row, and the rotating tier of each plane hold the rest.
    fn instances(&self) -> u128 {
        let compute_racks = self.compute_racks();
        let leaf_racks = self.leaf_racks();
        let per_leaf_rack = 3; // the rack, its leaf and its panel
        let per_spine_rack = 2; // the rack and its spine
        let per_plane = 3; // the spine plane, its row and the rotating tier
        let per_compute_rack = 1 // the rack
            + 1 // its panel
            + COMPUTERS_PER_RACK * (1 + 72 + 1) // computers, their GPUs, the switch trays
            + COMPUTERS_PER_RACK * NVLINK_PORTS as u128; // the incidences
        2 + self.rows * (1 + self.nics) // the hall and the datacenter; rows and leaf planes
            + compute_racks * per_compute_rack
            + leaf_racks * per_leaf_rack
            + self.spine_racks() * per_spine_rack
            + self.nics * per_plane
            + self.cables()
    }
    fn mw200(&self) -> formulas::Mw200 {
        formulas::Mw200 {
            rows: self.rows,
            racks: self.racks,
            leaf_racks: self.leaf_racks,
            uplinks: self.uplinks,
            spines: self.spines,
            nics: self.nics,
        }
    }
}

struct Expected {
    project: &'static str,
    dimensions: Dimensions,
    /// The catalog reference every transceiver has: the MPO12 or the MPO8 optic.
    optic: &'static str,
}

/// The facts of the compute and transceiver rows of `model`, asked once per class: a class is a
/// term of the model, its rows are read once and counted as often as the term is placed. The
/// cables are read the same way by the journey itself.
fn check_classes(model: &Model, d: &Dimensions, optic: &str) {
    let placed = |term| model.placement_counts.get(term).copied().unwrap_or(0);
    let (mut computers, mut transceivers, mut classes) = (0, 0, 0);
    let mut optics = BTreeMap::<String, u128>::new();
    for (key, row) in &model.rows {
        let times = placed(&key.term);
        match key.table {
            Table::Computes => {
                // The expected NIC count, 576 NVLink ports, no part and no position.
                assert_eq!(row["num_nics"], d.nics as u64, "{key:?}");
                assert_eq!(row["num_nvlink_ports"], NVLINK_PORTS, "{key:?}");
                assert!(
                    row["part"].is_null() && row["position_3d"].is_null(),
                    "{key:?}"
                );
                computers += times;
                classes += 1;
            }
            Table::Transceivers => {
                // OSFP with one catalog reference and no part.
                assert_eq!(row["form_factor"], "OSFP", "{key:?}");
                assert!(row["part"].is_null(), "{key:?}");
                *optics
                    .entry(row["catalog_ref"].as_str().unwrap().into())
                    .or_default() += times;
                transceivers += times;
                classes += 1;
            }
            _ => {}
        }
    }
    assert_eq!(computers, d.computers());
    assert_eq!(transceivers, d.transceivers());
    assert_eq!(
        optics,
        BTreeMap::from([(optic.to_string(), d.transceivers())])
    );
    // A class is a term: far fewer than the instances it stands for.
    assert!(classes < 1000, "{classes}");
}

/// The inventory by multiplication (what `inspect` prints, from `model_inventory`) against the
/// formulas: every table the 200MW formulas name, and the transceivers.
fn check_inventory(inventory: &BTreeMap<String, Option<u128>>, d: &Dimensions) {
    let mut wanted = formulas::mw200(&d.mw200());
    wanted.push(("transceivers", d.transceivers()));
    for (table, want) in wanted {
        assert_eq!(inventory[table], Some(want), "{table}");
    }
}

/// The 200MW project staged with flattened libraries (and, when given, other dimensions than the
/// design's own).
fn stage(directory: &Path, project: &str, parameters: Option<Value>) -> PathBuf {
    let source = directory.join("source");
    fs::create_dir_all(source.join("lib")).unwrap();
    let original = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs")
        .join(project);
    for file in ["design.v", "constraints.tcl"] {
        fs::copy(original.join(file), source.join(file)).unwrap();
    }
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();
    let mut sources = vec![json!("design.v")];
    for library in manifest["sources"].as_array().unwrap().iter().skip(1) {
        let path = original.join(library.as_str().unwrap());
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
    for (index, specification) in manifest["specifications"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        let name = format!("specifications{index}.json");
        fs::copy(
            original.join(specification.as_str().unwrap()),
            source.join(&name),
        )
        .unwrap();
        specifications.push(Value::from(name));
    }
    manifest["specifications"] = specifications.into();
    if let Some(parameters) = parameters {
        manifest["parameters"] = parameters;
    }
    fs::write(
        source.join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    source
}

fn project_builds_and_reopens_without_sources(expected: Expected) {
    journey(&expected, expected.dimensions, None, false);
}

/// The minimal copy of the design (two rows of three racks, two leaf racks, two spines, two
/// uplinks: every repeated module twice), staged from the original with these parameters
/// (RT-ARCH-891): the same journey, and its connections and segments compared with the flat view,
/// which the full-size journey does not do (it never expands a repeating design flat).
fn minimal_copy_journey_equals_the_flat_view(expected: Expected) {
    let d = Dimensions {
        rows: 2,
        racks: 3,
        leaf_racks: 2,
        uplinks: 2,
        spines: 2,
        ..expected.dimensions
    };
    let parameters = json!({"ROWS": d.rows as u64, "RACKS": d.racks as u64,
        "LEAF_RACKS": d.leaf_racks as u64, "UPLINKS": d.uplinks as u64, "SPINES": d.spines as u64});
    journey(&expected, d, Some(parameters), true);
}

fn journey(expected: &Expected, d: Dimensions, parameters: Option<Value>, flat_view: bool) {
    let directory = tempfile::tempdir().unwrap();
    let source = stage(directory.path(), expected.project, parameters);
    let mut inventory = formulas::mw200(&d.mw200());
    inventory.push(("transceivers", d.transceivers()));
    TermJourney {
        source: &source,
        scratch: directory.path(),
        instances: d.instances(),
        inventory,
        // The connections of a design with panels are counted from the flat view.
        connections: Some(d.connections()),
        cables: d.cables_by_length(),
        classes: &|model| check_classes(model, &d, expected.optic),
        // The cable schedule has 17 cells a row and nothing else is asserted of a row.
        schedule_row: &|_| {},
        flat_view,
    }
    .run();
}
