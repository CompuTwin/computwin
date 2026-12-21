//! Full-original ignored grouped-showcase journeys.

// The Colossus journey no longer uses `run_parallel_reopens`; the other binaries do.
#[allow(dead_code)]
#[path = "support/showcase_grouped.rs"]
mod showcase_grouped;
#[path = "support/term_journey.rs"]
mod term_journey;

use serde_json::{json, Value};
use showcase_grouped::{CLOS, DRAGONFLY};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

/// Copy a showcase project into `directory/source` the way the grouped journeys stage every
/// project: `design.v`, `constraints.tcl`, the libraries under `lib`, the configured
/// specification, and the manifest rewritten to name them (`resource_budgets` as authored).
fn stage(directory: &Path, name: &str, libraries: &[&str]) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let source = directory.join("source");
    fs::create_dir_all(source.join("lib")).unwrap();
    let original = root.join("examples/designs").join(name);
    for file in ["design.v", "constraints.tcl"] {
        fs::copy(original.join(file), source.join(file)).unwrap();
    }
    for file in libraries {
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

fn stage_colossus(directory: &Path) -> PathBuf {
    stage(directory, "showcase-colossus", CLOS)
}

fn independent_graph_report_rows(source: &Path) -> Value {
    use fabric_verify::design_validation::{with_design_validation, DesignCheckInputs};

    let archive = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::build_archive(
        &source.join("design.v"),
        archive.path(),
        Default::default(),
        false,
    )
    .unwrap();
    let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    let stored = fabric_engine::model_store::physical::load_for_graph(&db).unwrap();
    let fabric = stored.fabric().unwrap();
    let producer = stored.disclosures().unwrap();
    let scope = fabric_engine::native_reachability_scope_contract(&fabric).unwrap();
    let (index, _temporary) =
        fabric_verify::generators::build_graph_from_def_with_scope(&fabric, scope).unwrap();
    let (report, _) = with_design_validation(
        DesignCheckInputs {
            fabric: &fabric,
            producer: &producer,
        },
        index,
        Default::default(),
        |report| report.into_display_report(),
    )
    .unwrap();
    json!(report.checks())
}

/// What a grouped Dragonfly (`rt_sdf_datacenter`) says about its term project, by formula of its
/// parameters. Group `g` holds `computers / groups` computers, plus one for the lowest
/// `computers % groups` groups, in racks of `per_rack`; each group has `switches` router racks, a
/// local all-to-all mesh of its routers, and every pair of groups has `links` global cables.
#[derive(Clone, Copy)]
struct Dragonfly {
    system: u32,
    groups: u128,
    switches: u128,
    links: u128,
    computers: u128,
    per_rack: u128,
    nics: u128,
    compute_panel: u128,
    ports: u128,
    /// Local, global, patch, trunk and drop cable lengths in mm.
    local_mm: u64,
    global_mm: u64,
    patch_mm: u64,
    trunk_mm: u64,
    drop_mm: u64,
}

impl Dragonfly {
    /// The parameters of `examples/designs/showcase-frontier/design.v`.
    const FRONTIER: Dragonfly = Dragonfly {
        system: 3,
        groups: 74,
        switches: 32,
        links: 4,
        computers: 9408,
        per_rack: 8,
        nics: 4,
        compute_panel: 32,
        ports: 64,
        local_mm: 2000,
        global_mm: 10000,
        patch_mm: 1000,
        trunk_mm: 3000,
        drop_mm: 1000,
    };
    /// The parameters of `examples/designs/showcase-el-capitan/design.v`.
    const EL_CAPITAN: Dragonfly = Dragonfly {
        system: 2,
        groups: 88,
        computers: 11136,
        ..Dragonfly::FRONTIER
    };
    /// The parameters of `examples/designs/showcase-aurora/design.v`.
    const AURORA: Dragonfly = Dragonfly {
        system: 1,
        groups: 128,
        links: 2,
        computers: 10624,
        nics: 8,
        compute_panel: 64,
        ..Dragonfly::FRONTIER
    };

    /// The parameters of `examples/designs/showcase-lumi/design.v`.
    const LUMI: Dragonfly = Dragonfly {
        system: 4,
        groups: 24,
        computers: 2978,
        ..Dragonfly::FRONTIER
    };

    /// The authored wrapper, including the defaults used by a minimal copy.
    fn design_v(&self) -> String {
        let (remainder_parameter, remainder_argument) = if self.system == Self::LUMI.system {
            (
                ", REMAINDER_TO_LAST=0",
                ".REMAINDER_TO_LAST(REMAINDER_TO_LAST),",
            )
        } else {
            ("", "")
        };
        format!(
            "module design #(parameter COMPUTERS={computers}, GROUPS={groups}, SWITCHES={switches},\
             LINKS_PER_PAIR={links}{remainder_parameter});\n\
             rt_sdf_datacenter #(.SYSTEM({}),.GROUPS(GROUPS),.SWITCHES(SWITCHES),\
             .LINKS_PER_PAIR(LINKS_PER_PAIR),{remainder_argument}\
             .COMPUTERS(COMPUTERS),.NODES_PER_RACK({}),.NICS({}),.COMPUTE_PANEL({}),.PORTS({}),\
             .SWITCH_PANEL(64),.LOCAL_MM({}),.GLOBAL_MM({}),.PATCH_MM({}),.TRUNK_MM({}),\
             .DROP_MM({})) DC();\nendmodule\n",
            self.system,
            self.per_rack,
            self.nics,
            self.compute_panel,
            self.ports,
            self.local_mm,
            self.global_mm,
            self.patch_mm,
            self.trunk_mm,
            self.drop_mm,
            computers = self.computers,
            groups = self.groups,
            switches = self.switches,
            links = self.links,
        )
    }
    /// Computers of group `g`: the remainder goes to the lowest groups.
    fn group_computers(&self, g: u128) -> u128 {
        self.computers / self.groups + u128::from(g < self.computers % self.groups)
    }
    fn group_racks(&self, g: u128) -> u128 {
        self.group_computers(g).div_ceil(self.per_rack)
    }
    fn compute_racks(&self) -> u128 {
        (0..self.groups).map(|g| self.group_racks(g)).sum()
    }
    fn routers(&self) -> u128 {
        self.groups * self.switches
    }
    fn endpoints(&self) -> u128 {
        self.computers * self.nics
    }
    /// A router's local cable to each of the others in its group.
    fn local_cables(&self) -> u128 {
        self.groups * self.switches * (self.switches - 1) / 2
    }
    fn global_cables(&self) -> u128 {
        self.groups * (self.groups - 1) / 2 * self.links
    }
    /// The cables between panels and routers: the connections the model counts. One trunk per
    /// endpoint attachment (computer and NIC).
    fn connections(&self) -> u128 {
        self.endpoints() + self.local_cables() + self.global_cables()
    }
    /// A patch and a drop besides each trunk.
    fn cables(&self) -> u128 {
        self.connections() + 2 * self.endpoints()
    }
    fn inventory(&self) -> Vec<(&'static str, u128)> {
        vec![
            ("computes", self.computers),
            ("switches", self.routers()),
            // a compute rack per group rack and a router rack per router, each with its panel
            ("racks", self.compute_racks() + self.routers()),
            ("panels", self.compute_racks() + self.routers()),
            ("connections", self.connections()),
            // a face per NIC of a computer, one per router port
            (
                "transceivers",
                self.endpoints() + self.routers() * self.ports,
            ),
            ("connectors", 2 * self.cables()),
            ("required_reachability_domains", 1),
        ]
    }
    fn cables_by_length(&self) -> BTreeMap<u64, u128> {
        let mut lengths = BTreeMap::new();
        for (mm, count) in [
            (self.patch_mm, self.endpoints()),
            (self.trunk_mm, self.endpoints()),
            (self.drop_mm, self.endpoints()),
            (self.local_mm, self.local_cables()),
            (self.global_mm, self.global_cables()),
        ] {
            *lengths.entry(mm).or_insert(0) += count;
        }
        lengths
    }
    /// The instances below the root, every module instantiated: the datacenter and its hall; per
    /// group the group, its compute racks (a rack, its panel, its computers and a patch per
    /// computer and NIC), per router a rack, the router, its panel and two slot orders, the local
    /// mesh, a trunk and a drop per endpoint; per group a global bank; the global cables.
    fn instances(&self) -> u128 {
        let mut total = 2;
        for g in 0..self.groups {
            let computers = self.group_computers(g);
            let endpoints = computers * self.nics;
            total += 1 + 2 * self.group_racks(g) + computers * (1 + self.nics);
            total += 5 * self.switches + self.switches * (self.switches - 1) / 2;
            total += 2 * endpoints;
            total += 1; // the global bank
        }
        total + self.global_cables()
    }
    /// A computer has `nics` NICs, asked once per class.
    fn check_classes(&self, model: &fabric_model::normalized::Model) {
        use fabric_model::normalized::Table;
        let mut computers = 0;
        for (key, row) in model
            .rows
            .iter()
            .filter(|(key, _)| key.table == Table::Computes)
        {
            assert_eq!(row["num_nics"], self.nics as u64);
            computers += model.placement_counts.get(&key.term).copied().unwrap_or(0);
        }
        assert_eq!(computers, self.computers);
    }
    /// The journey of the full-size design: no flat view (RT-ARCH-891).
    fn journey(&self, name: &str) {
        self.journey_on(name, false);
    }
    /// The journey on the minimal copy of the design (three groups of four routers and 48
    /// computers, `self`'s other parameters), with its connections and segments compared with the
    /// flat view (RT-ARCH-891): `self` is the full design and `name` its project.
    fn minimal_copy_journey(&self, name: &str) {
        Dragonfly {
            groups: 3,
            switches: 4,
            computers: 48,
            ..*self
        }
        .journey_on(name, true);
    }
    fn journey_on(&self, name: &str, flat_view: bool) {
        let directory = tempfile::tempdir().unwrap();
        let source = stage(directory.path(), name, DRAGONFLY);
        if flat_view {
            // The minimal copy: this Dragonfly's own `design.v` and `COMPUTERS`.
            fs::write(source.join("design.v"), self.design_v()).unwrap();
            let manifest = source.join("design.json");
            let mut document: Value =
                serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
            document["parameters"] = json!({"COMPUTERS": self.computers as u64});
            fs::write(&manifest, serde_json::to_vec(&document).unwrap()).unwrap();
        }
        let expected = flat_view.then(|| independent_graph_report_rows(&source));
        term_journey::TermJourney {
            source: &source,
            scratch: directory.path(),
            instances: self.instances(),
            // The connections of a design with panels are not counted by multiplication: the
            // journey counts them from the flat view (`connections` below).
            inventory: self
                .inventory()
                .into_iter()
                .filter(|(table, _)| *table != "connections")
                .collect(),
            connections: Some(self.connections()),
            cables: self.cables_by_length(),
            classes: &|model| self.check_classes(model),
            schedule_row: &|cells| {
                assert_eq!(cells[5], "Mpo12");
                assert_eq!(cells[7], "12");
            },
            flat_view,
        }
        .run();
        if let Some(expected) = expected {
            let model = directory.path().join("model.graph");
            let report: Value =
                serde_json::from_slice(&term_journey::ok(detached_validate(&model))).unwrap();
            assert_eq!(report["checks"], expected, "{name}");
            if name == "showcase-frontier" {
                assert_forged_dragonfly_report_is_refused(directory.path(), &model);
            }
        }
    }
}

fn detached_validate(model: &Path) -> std::process::Output {
    term_journey::cli()
        .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
        .arg("validate")
        .arg(model)
        .args(["--format", "json"])
        .output()
        .unwrap()
}

fn assert_forged_dragonfly_report_is_refused(directory: &Path, model: &Path) {
    use fabric_engine::model_store::{self, Seal, MODEL_FILE, SEAL_FILE};

    let original = Seal::from_json(&fs::read(model.join(SEAL_FILE)).unwrap()).unwrap();
    let db = model_store::physical::open_sealed(&model.join(MODEL_FILE), &original).unwrap();
    let result: String = db
        .query_row(
            "SELECT result FROM validation ORDER BY position LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let mut forged: Value = serde_json::from_str(&result).unwrap();
    forged["check_name"] = json!("invariant.no_duplicate_interfaces");
    forged["message"] = json!("a forged extra invariant finding");
    let altered = directory.join("altered.graph");
    fs::create_dir_all(altered.join("trust")).unwrap();
    let path = altered.join(MODEL_FILE);
    fs::copy(model.join(MODEL_FILE), &path).unwrap();
    let db = rusqlite::Connection::open(&path).unwrap();
    assert_eq!(
        db.execute(
            "INSERT INTO validation(position,result) SELECT max(position)+1, ?1 FROM validation",
            [forged.to_string()]
        )
        .unwrap(),
        1
    );
    drop(db);
    let changed = model_store::physical::seal(&path).unwrap();
    assert_ne!(changed.model_id, original.model_id);
    fs::write(altered.join(SEAL_FILE), changed.to_json().unwrap()).unwrap();
    fs::copy(
        model.join("trust/authority.json"),
        altered.join("trust/authority.json"),
    )
    .unwrap();
    model_store::physical::open_sealed(&path, &changed).unwrap();
    let output = detached_validate(&altered);
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains("the stored report has additional findings outside the rederived report"),
        "{error}"
    );
}

/// The formulas state the designs: each `design.v` holds exactly the parameters of its
/// [`Dragonfly`] (comments and whitespace aside).
#[test]
fn the_dragonfly_parameters_are_those_of_their_designs() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let code = |text: &str| {
        text.lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect::<String>()
            .split_whitespace()
            .collect::<String>()
    };
    for (name, dragonfly, population) in [
        (
            "showcase-frontier",
            Dragonfly::FRONTIER,
            json!({"COMPUTERS": 9856, "GROUPS": 77}),
        ),
        (
            "showcase-el-capitan",
            Dragonfly::EL_CAPITAN,
            json!({"COMPUTERS": 11520, "GROUPS": 90}),
        ),
        (
            "showcase-aurora",
            Dragonfly::AURORA,
            json!({"COMPUTERS": 10624, "GROUPS": 166}),
        ),
        (
            "showcase-lumi",
            Dragonfly::LUMI,
            json!({"COMPUTERS": 2978, "GROUPS": 24, "REMAINDER_TO_LAST": 1}),
        ),
    ] {
        let directory = root.join("examples/designs").join(name);
        let authored = fs::read_to_string(directory.join("design.v")).unwrap();
        assert_eq!(code(&authored), code(&dragonfly.design_v()), "{name}");
        let manifest = |file: &str| -> Value {
            serde_json::from_slice(&fs::read(directory.join(file)).unwrap()).unwrap()
        };
        let mut expected = manifest("design.json");
        assert_eq!(
            expected["parameters"],
            json!({"COMPUTERS": dragonfly.computers as u64}),
            "{name}/design.json"
        );
        // Both populations share the same library, specifications and constraints.
        expected["parameters"] = population;
        assert_eq!(
            manifest("design-population.json"),
            expected,
            "{name}/design-population.json"
        );
    }
}

/// Frontier (9,408 computers, 74 groups) builds as a term project (RT-ARCH-834): every fact is
/// asked once per class of the model, and every number is a formula of the design's parameters.
#[test]
#[ignore = "large: full-original Frontier build; run explicitly"]
fn frontier_full_project_builds_and_reopens_without_sources() {
    Dragonfly::FRONTIER.journey("showcase-frontier");
}

#[test]
#[ignore = "large: full-original El Capitan build; run explicitly"]
fn el_capitan_full_project_builds_and_reopens_without_sources() {
    Dragonfly::EL_CAPITAN.journey("showcase-el-capitan");
}

#[test]
#[ignore = "large: full-original Aurora build; run explicitly"]
fn aurora_full_project_builds_and_reopens_without_sources() {
    Dragonfly::AURORA.journey("showcase-aurora");
}

/// RT-ARCH-891: the journeys on the minimal copies (three groups, four routers a group, 48
/// computers) with their connections and segments compared with the flat view: the full-size
/// journeys do not expand the design flat.
#[test]
fn frontier_minimal_copy_journey_equals_the_flat_view() {
    Dragonfly::FRONTIER.minimal_copy_journey("showcase-frontier");
}

#[test]
fn frontier_unequal_groups_rederive_the_fabric_only_finding() {
    // Use the two authentic group populations, 127 and 128, and their 32
    // router layout. A correlated route crosses the shorter last rack.
    Dragonfly {
        groups: 3,
        computers: 383,
        ..Dragonfly::FRONTIER
    }
    .journey_on("showcase-frontier", true);
}

#[test]
fn aurora_partial_final_racks_rederive_the_fabric_only_finding() {
    // Keep the full Aurora group's 83 nodes and its short eleventh rack.
    // With eight NICs, attachment runs change rack and node on the same axis.
    Dragonfly {
        groups: 3,
        computers: 249,
        ..Dragonfly::AURORA
    }
    .journey_on("showcase-aurora", true);
}

#[test]
fn el_capitan_minimal_copy_journey_equals_the_flat_view() {
    Dragonfly::EL_CAPITAN.minimal_copy_journey("showcase-el-capitan");
}

#[test]
fn aurora_minimal_copy_journey_equals_the_flat_view() {
    Dragonfly::AURORA.minimal_copy_journey("showcase-aurora");
}

/// The formulas hold for the same library at other dimensions, in process, with the shipped
/// constraint scripts unedited: they are the formulas the journeys hold the full-size models to.
/// The dimensions cover groups of one compute rack, a partial last rack, two kinds of group and
/// more groups than a hall row.
#[test]
fn the_dragonfly_formulas_hold_at_other_dimensions() {
    let small = |groups, computers| Dragonfly {
        groups,
        computers,
        ..Dragonfly::FRONTIER
    };
    for dragonfly in [small(3, 24), small(4, 107), small(10, 203), small(10, 160)] {
        let directory = tempfile::tempdir().unwrap();
        let source = stage(directory.path(), "showcase-frontier", DRAGONFLY);
        fs::write(source.join("design.v"), dragonfly.design_v()).unwrap();
        let manifest = source.join("design.json");
        let mut document: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        document["parameters"] = json!({"COMPUTERS": dragonfly.computers as u64});
        fs::write(&manifest, serde_json::to_vec(&document).unwrap()).unwrap();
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
        assert_eq!(
            stored.instances,
            dragonfly.instances(),
            "{} groups, {} computers",
            dragonfly.groups,
            dragonfly.computers
        );
        dragonfly.check_classes(&stored.model);
        assert_eq!(
            term_journey::cables_by_class(&stored.model),
            dragonfly.cables_by_length()
        );
        let inventory = fabric_engine::model_inventory::inventory(&stored.model);
        for (table, want) in dragonfly.inventory() {
            let counted = inventory
                .counts
                .iter()
                .find(|(t, _)| t.name() == table)
                .map(|(_, counted)| *counted);
            if let Some(Some(counted)) = counted {
                assert_eq!(counted, want, "{table}");
            } else {
                assert_eq!(table, "connections");
            }
        }
    }
}

/// What a multi-hall planar Clos (`rt_scl_multihall_datacenter`) says about its term project, by
/// formula of its parameters. Each hall has `rows` rows of `racks` compute racks, the last
/// holding `long_last` (the first `long_halls` halls) or `short_last` racks; every row has one
/// leaf plane per NIC (`planes`).
struct Clos {
    halls: u128,
    long_halls: u128,
    rows: u128,
    racks: u128,
    long_last: u128,
    short_last: u128,
    nodes: u128,
    planes: u128,
    spines: u128,
    cores: u128,
    ports: u128,
    uplink_port: u128,
    uplinks: u128,
    spine_uplink_port: u128,
    /// Patch, trunk, drop, leaf-to-spine and spine-to-core cable lengths in mm.
    patch_mm: u64,
    trunk_mm: u64,
    drop_mm: u64,
    spine_mm: u64,
    core_mm: u64,
}

impl Clos {
    /// The parameters of `examples/designs/showcase-colossus/design.v`.
    const COLOSSUS: Clos = Clos {
        halls: 17,
        long_halls: 14,
        rows: 8,
        racks: 24,
        long_last: 16,
        short_last: 15,
        nodes: 8,
        planes: 8,
        spines: 46,
        cores: 23,
        ports: 64,
        uplink_port: 32,
        uplinks: 32,
        spine_uplink_port: 32,
        patch_mm: 1000,
        trunk_mm: 3000,
        drop_mm: 1000,
        spine_mm: 6000,
        core_mm: 10000,
    };

    const FOUR_HALL_COLOSSUS: Clos = Clos {
        halls: 4,
        long_halls: 2,
        rows: 2,
        racks: 3,
        long_last: 2,
        short_last: 1,
        planes: 8,
        spines: 3,
        cores: 2,
        ..Self::COLOSSUS
    };

    /// The `design.v` of this Clos (`COMPUTE_PANEL` and `LEAF_PANEL` as authored for Colossus).
    fn design_v(&self) -> String {
        format!(
            "module design;\nrt_scl_multihall_datacenter #(.SYSTEM(2),.HALLS({}),.LONG_HALLS({}),\
             .ROWS({}),.RACKS({}),.LONG_LAST({}),.SHORT_LAST({}),.NODES({}),.PLANES({}),\
             .COMPUTE_PANEL(64),.SPINES({}),.CORES({}),.PORTS({}),.LEAF_PANEL(32),\
             .UPLINK_PORT({}),.UPLINKS({}),.SPINE_UPLINK_PORT({}),.PATCH_MM({}),.TRUNK_MM({}),\
             .DROP_MM({}),.SPINE_MM({}),.CORE_MM({})) DC();\nendmodule\n",
            self.halls,
            self.long_halls,
            self.rows,
            self.racks,
            self.long_last,
            self.short_last,
            self.nodes,
            self.planes,
            self.spines,
            self.cores,
            self.ports,
            self.uplink_port,
            self.uplinks,
            self.spine_uplink_port,
            self.patch_mm,
            self.trunk_mm,
            self.drop_mm,
            self.spine_mm,
            self.core_mm
        )
    }
    /// Leaves of one plane of a row of `racks` racks: one per `uplink_port` row entries.
    fn leaves_of(&self, racks: u128) -> u128 {
        (racks * self.nodes).div_ceil(self.uplink_port)
    }
    /// Racks of the last row of hall `h`.
    fn last_racks(&self, h: u128) -> u128 {
        if h < self.long_halls {
            self.long_last
        } else {
            self.short_last
        }
    }
    fn compute_racks(&self) -> u128 {
        (0..self.halls)
            .map(|h| (self.rows - 1) * self.racks + self.last_racks(h))
            .sum()
    }
    fn computes(&self) -> u128 {
        self.compute_racks() * self.nodes
    }
    /// Every hall has the leaf count of a long hall (the design refuses otherwise).
    fn hall_leaves(&self) -> u128 {
        (self.rows - 1) * self.leaves_of(self.racks) + self.leaves_of(self.long_last)
    }
    fn leaves(&self) -> u128 {
        self.planes * self.halls * self.hall_leaves()
    }
    fn spine_switches(&self) -> u128 {
        self.planes * self.halls * self.spines
    }
    fn core_switches(&self) -> u128 {
        self.planes * self.halls * self.cores
    }
    fn switches(&self) -> u128 {
        self.leaves() + self.spine_switches() + self.core_switches()
    }
    /// One patch, one trunk and one drop per computer and plane.
    fn patch_cables(&self) -> u128 {
        self.computes() * self.planes
    }
    fn spine_cables(&self) -> u128 {
        self.leaves() * self.uplinks
    }
    fn core_cables(&self) -> u128 {
        self.spine_switches() * (self.ports - self.spine_uplink_port)
    }
    /// The cables between panels and switches: the connections the model counts.
    fn connections(&self) -> u128 {
        self.patch_cables() + self.spine_cables() + self.core_cables()
    }
    fn cables(&self) -> u128 {
        self.connections() + 2 * self.patch_cables()
    }
    fn inventory(&self) -> Vec<(&'static str, u128)> {
        vec![
            ("computes", self.computes()),
            ("switches", self.switches()),
            // every compute rack and every switch has its own rack
            ("racks", self.compute_racks() + self.switches()),
            // a compute panel per compute rack, a leaf panel per leaf
            ("panels", self.compute_racks() + self.leaves()),
            ("connections", self.connections()),
            // a face per NIC of a computer, one per switch port
            (
                "transceivers",
                self.computes() * self.planes + self.switches() * self.ports,
            ),
            ("connectors", 2 * self.cables()),
        ]
    }
    fn cables_by_length(&self) -> BTreeMap<u64, u128> {
        let mut lengths = BTreeMap::new();
        for (mm, count) in [
            (self.patch_mm, self.patch_cables()),
            (self.trunk_mm, self.patch_cables()),
            (self.drop_mm, self.patch_cables()),
            (self.spine_mm, self.spine_cables()),
            (self.core_mm, self.core_cables()),
        ] {
            *lengths.entry(mm).or_insert(0) += count;
        }
        lengths
    }
    /// The instances below the root, every module instantiated: the datacenter, per hall the hall,
    /// its rows (a compute rack with its panel, computers, slot orders and patches; a slot order
    /// per rack and plane; per plane a leaf plane with, per leaf, a rack, leaf, panel and two slot
    /// orders, and the drops; the trunks) and its planes (rows of spines and cores with their
    /// racks and devices); per plane the fabric with its two rotating maps and grouped fibers.
    fn instances(&self) -> u128 {
        let mut total = 1; // the datacenter
        for h in 0..self.halls {
            total += 1; // the hall
            for row in 0..self.rows {
                let last = row == self.rows - 1;
                let racks = if last { self.last_racks(h) } else { self.racks };
                let entries = racks * self.nodes;
                let leaves = self.leaves_of(if last { self.long_last } else { self.racks });
                total += 1; // the row
                total += racks * (1 + 1 + self.nodes + self.planes + self.nodes * self.planes);
                total += racks * self.planes;
                total += self.planes * (1 + leaves * 5 + entries);
                total += self.planes * entries; // trunks
            }
            // a hall plane: itself, spine and core rows, a rack and a device per spine and core
            total += self.planes * (1 + 2 + 2 * self.spines + 2 * self.cores);
        }
        // a plane fabric: itself, two rotating maps, a fiber group per leaf and per spine, with
        // their fibers
        let sources = self.halls * self.hall_leaves();
        let destinations = self.halls * self.spines;
        total += self.planes
            * (1 + 2
                + sources * (1 + self.uplinks)
                + destinations * (1 + self.ports - self.spine_uplink_port));
        total
    }
    /// The computers have one NIC per plane, asked once per class.
    fn check_classes(&self, model: &fabric_model::normalized::Model) {
        use fabric_model::normalized::Table;
        let mut computers = 0;
        for (key, row) in model
            .rows
            .iter()
            .filter(|(key, _)| key.table == Table::Computes)
        {
            assert_eq!(row["num_nics"], self.planes as u64);
            computers += model.placement_counts.get(&key.term).copied().unwrap_or(0);
        }
        assert_eq!(computers, self.computes());
    }
}

/// The formulas state the design: `design.v` of Colossus holds exactly the parameters of
/// [`Clos::COLOSSUS`] (comments and whitespace aside).
#[test]
fn the_colossus_parameters_are_those_of_its_design() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let authored =
        fs::read_to_string(root.join("examples/designs/showcase-colossus/design.v")).unwrap();
    let code = |text: &str| {
        text.lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect::<String>()
            .split_whitespace()
            .collect::<String>()
    };
    assert_eq!(code(&authored), code(&Clos::COLOSSUS.design_v()));
}

/// Colossus (25,000 computers, 17 halls) builds as a term project (RT-ARCH-833): every fact is
/// asked once per class of the model, and every number is a formula of the design's parameters.
#[test]
#[ignore = "large: full-original Colossus build; run explicitly"]
fn colossus_full_project_builds_and_reopens_without_sources() {
    let clos = Clos::COLOSSUS;
    let directory = tempfile::tempdir().unwrap();
    let source = stage_colossus(directory.path());
    term_journey::TermJourney {
        source: &source,
        scratch: directory.path(),
        instances: clos.instances(),
        // The connections of a design with panels are not counted by multiplication: the journey
        // counts them from the flat view (`connections` below).
        inventory: clos
            .inventory()
            .into_iter()
            .filter(|(table, _)| *table != "connections")
            .collect(),
        connections: Some(clos.connections()),
        cables: clos.cables_by_length(),
        classes: &|model| clos.check_classes(model),
        schedule_row: &|cells| {
            assert_eq!(cells[5], "Mpo12");
            assert_eq!(cells[7], "12");
        },
        flat_view: false,
    }
    .run();
}

/// RT-ARCH-891: the Colossus journey on a minimal copy (four halls, two long, two rows of three
/// racks, the last row of two or one, three spines and two cores a plane) with its connections
/// and segments compared with the flat view: the full-size journey does not expand the design flat.
#[test]
fn colossus_minimal_copy_journey_equals_the_flat_view() {
    let clos = Clos::FOUR_HALL_COLOSSUS;
    let directory = tempfile::tempdir().unwrap();
    let source = stage_colossus(directory.path());
    fs::write(source.join("design.v"), clos.design_v()).unwrap();
    term_journey::TermJourney {
        source: &source,
        scratch: directory.path(),
        instances: clos.instances(),
        inventory: clos
            .inventory()
            .into_iter()
            .filter(|(table, _)| *table != "connections")
            .collect(),
        connections: Some(clos.connections()),
        cables: clos.cables_by_length(),
        classes: &|model| clos.check_classes(model),
        schedule_row: &|cells| {
            assert_eq!(cells[5], "Mpo12");
            assert_eq!(cells[7], "12");
        },
        flat_view: true,
    }
    .run();
}

#[test]
fn detached_colossus_ranked_routes_rederive_the_complete_report() {
    use fabric_engine::model_store::{self, Seal, MODEL_FILE, SEAL_FILE};

    let directory = tempfile::tempdir().unwrap();
    let source = stage_colossus(directory.path());
    fs::write(source.join("design.v"), Clos::FOUR_HALL_COLOSSUS.design_v()).unwrap();
    let build = |graph: &Path| {
        let output = Command::new(env!("CARGO_BIN_EXE_computwin"))
            .arg("build")
            .arg(source.join("design.v"))
            .arg("-o")
            .arg(graph)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    let ordinary = directory.path().join("ordinary.graph");
    build(&ordinary);
    let rows_from_graph = independent_graph_report_rows(&source);
    fs::remove_dir_all(source).unwrap();

    let seal = |graph: &Path| Seal::from_json(&fs::read(graph.join(SEAL_FILE)).unwrap()).unwrap();
    let sealed = seal(&ordinary);
    assert!(sealed.graph.is_none());

    let validate = |graph: &Path, filter: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_computwin"))
            .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
            .arg("validate")
            .arg(graph)
            .args(["--format", "json"])
            .args(filter)
            .output()
            .unwrap()
    };
    let report = |graph: &Path| {
        let output = validate(graph, &[]);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["passed"], true);
        assert_eq!(report["authority"]["evidence_level"], "diagnostic_only");
        report["checks"].clone()
    };
    assert_eq!(report(&ordinary), rows_from_graph);

    let mut forged = rows_from_graph
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["check_name"] == "graph.uniform_degree")
        .unwrap()
        .clone();
    forged["check_name"] = json!("invariant.no_duplicate_interfaces");
    forged["message"] = json!("a forged extra invariant finding");
    let altered = directory.path().join("altered.graph");
    fs::create_dir_all(altered.join("trust")).unwrap();
    let altered_db = altered.join(MODEL_FILE);
    fs::copy(ordinary.join(MODEL_FILE), &altered_db).unwrap();
    rusqlite::Connection::open(&altered_db)
        .unwrap()
        .execute(
            "INSERT INTO validation SELECT coalesce(max(position), -1) + 1, ?1 FROM validation",
            [forged.to_string()],
        )
        .unwrap();
    let changed = model_store::physical::seal(&altered_db).unwrap();
    assert_ne!(changed.model_id, sealed.model_id);
    assert_ne!(changed.sha256, sealed.sha256);
    fs::write(altered.join(SEAL_FILE), changed.to_json().unwrap()).unwrap();
    fs::copy(
        ordinary.join("trust/authority.json"),
        altered.join("trust/authority.json"),
    )
    .unwrap();
    model_store::physical::open_sealed(&altered_db, &changed).unwrap();
    let rejected = validate(&altered, &["--checks", "graph.no_bridges"]);
    assert!(!rejected.status.success());
    assert!(rejected.stdout.is_empty());
    let error = String::from_utf8_lossy(&rejected.stderr);
    assert!(
        error.contains("the stored report has additional findings outside the rederived report"),
        "{error}"
    );
}

/// The formulas hold for the same library at other dimensions, in process: they are the formulas
/// the journey holds the full-size model to.
#[test]
fn the_colossus_formulas_hold_at_other_dimensions() {
    #[allow(clippy::too_many_arguments)]
    let small =
        |halls, long_halls, rows, racks, long_last, short_last, planes, spines, cores| Clos {
            halls,
            long_halls,
            rows,
            racks,
            long_last,
            short_last,
            planes,
            spines,
            cores,
            ..Clos::COLOSSUS
        };
    // Rows of 3 racks (24 entries: one leaf of 32 ports) and of 5 racks (40: two leaves). The
    // eight planes stay: the configured computer specification has eight NIC faces.
    for clos in [
        small(2, 1, 2, 3, 2, 1, 8, 3, 2),
        small(3, 2, 3, 5, 4, 3, 8, 8, 12),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let source = stage_colossus(directory.path());
        fs::write(source.join("design.v"), clos.design_v()).unwrap();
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
        assert_eq!(stored.instances, clos.instances());
        clos.check_classes(&stored.model);
        assert_eq!(
            term_journey::cables_by_class(&stored.model),
            clos.cables_by_length()
        );
        let inventory = fabric_engine::model_inventory::inventory(&stored.model);
        for (table, want) in clos.inventory() {
            let counted = inventory
                .counts
                .iter()
                .find(|(t, _)| t.name() == table)
                .map(|(_, counted)| *counted);
            // A table counted by multiplication equals its formula; the connections of a design
            // with panels are not counted by multiplication.
            if let Some(Some(counted)) = counted {
                assert_eq!(counted, want, "{table}");
            } else {
                assert_eq!(table, "connections");
            }
        }
    }
}
