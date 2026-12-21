#![cfg(feature = "verilog")]
//! RT-ARCH-328: exact fixture cardinalities stated by public docs.
//!
//! Most `#[test]`s here are named as `evidence` by rows of
//! `docs/performance/claims.json`, which is maintained by hand. Each documented count is checked
//! twice (RT-ARCH-809): against a formula of the design's own parameters (racks, trays per rack,
//! GPUs per tray, planes) and against the native model the compiler builds, and the same population
//! check is shown to reject a wrong population. The retired intent fixtures and their frozen
//! expansion are not read. Designs too large to build here (the named 200MW and 2GW halls) are
//! built at reduced populations, which fixes the per-rack and per-tray constants from the native
//! model, and the formula is then evaluated at the design's authored parameters.
//! The walkthrough-05 and 16-rack NVL72 tests have no catalog row since their docs pages were
//! removed. The single rack count is read from the native Verilog compiler.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use fabric_model::internal_topology::ComponentKind;
use fabric_model::FabricDef;

use crate::fam5_graph as g;
use crate::fam5_topologies::{design_parameters, Tiered};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// What the native model holds, counted from the model: computers, GPUs, NIC ports and the racks
/// that contain computers.
#[derive(Debug, PartialEq, Eq)]
struct Counts {
    compute_racks: usize,
    trays: usize,
    gpus: usize,
    /// Computers per compute rack, every rack the same.
    per_rack: BTreeSet<usize>,
    /// GPU packages per computer.
    gpus_per_tray: BTreeSet<usize>,
    /// NIC ports per computer.
    nics_per_tray: BTreeSet<usize>,
}

fn counts(f: &FabricDef) -> Counts {
    let computes: BTreeSet<&str> = f.computes.iter().map(|c| c.path.as_str()).collect();
    let mut per_rack: BTreeMap<&str, usize> = BTreeMap::new();
    for (device, placement) in &f.device_rack_placements {
        if computes.contains(device.as_str()) {
            *per_rack.entry(placement.rack_path.as_str()).or_default() += 1;
        }
    }
    // GPU packages belong to the computer whose internal topology holds them.
    let mut gpus_of: BTreeMap<&str, usize> = BTreeMap::new();
    for instance in f.internal_topology.iter().flat_map(|v| v.instances.iter()) {
        let n = instance
            .topology
            .components
            .iter()
            .filter(|c| c.kind == ComponentKind::GpuPackage)
            .count();
        if n > 0 {
            *gpus_of.entry(instance.owner_path.as_str()).or_default() += n;
        }
    }
    Counts {
        compute_racks: per_rack.len(),
        trays: f.computes.len(),
        gpus: gpus_of.values().sum(),
        per_rack: per_rack.values().copied().collect(),
        gpus_per_tray: gpus_of.values().copied().collect(),
        nics_per_tray: f.computes.iter().map(|c| c.ports.len()).collect(),
    }
}

/// A population of identical racks of identical trays.
#[derive(Clone, Copy)]
struct Population {
    racks: usize,
    trays_per_rack: usize,
    gpus_per_tray: usize,
}

impl Population {
    fn trays(&self) -> usize {
        self.racks * self.trays_per_rack
    }
    fn gpus(&self) -> usize {
        self.trays() * self.gpus_per_tray
    }
}

/// The violations of a population: rack, tray and GPU counts of the model against the formula.
fn population_violations(f: &FabricDef, want: Population) -> Vec<String> {
    let have = counts(f);
    let mut bad = Vec::new();
    if have.compute_racks != want.racks {
        bad.push(format!(
            "{} compute racks, expected {}",
            have.compute_racks, want.racks
        ));
    }
    if have.trays != want.trays() {
        bad.push(format!("{} trays, expected {}", have.trays, want.trays()));
    }
    if have.per_rack != BTreeSet::from([want.trays_per_rack]) {
        bad.push(format!(
            "trays per rack {:?}, expected {}",
            have.per_rack, want.trays_per_rack
        ));
    }
    if have.gpus != want.gpus() || have.gpus_per_tray != BTreeSet::from([want.gpus_per_tray]) {
        bad.push(format!(
            "{} GPUs ({:?} per tray), expected {}",
            have.gpus,
            have.gpus_per_tray,
            want.gpus()
        ));
    }
    if have.nics_per_tray.contains(&0) {
        bad.push("a tray has no NIC".into());
    }
    bad
}

/// The measured per-rack and per-tray constants of a native model: every compute rack holds the
/// same number of trays, every tray the same number of GPUs.
fn constants(f: &FabricDef) -> (usize, usize) {
    let have = counts(f);
    assert_eq!(
        have.per_rack.len(),
        1,
        "every compute rack holds the same trays"
    );
    assert_eq!(
        have.gpus_per_tray.len(),
        1,
        "every tray holds the same GPUs"
    );
    (
        *have.per_rack.iter().next().unwrap(),
        *have.gpus_per_tray.iter().next().unwrap(),
    )
}

/// Wrong populations that `population_violations` must reject.
fn population_mutations() -> Vec<(&'static str, Box<dyn Fn(&mut FabricDef)>)> {
    vec![
        (
            "a missing tray",
            Box::new(|m: &mut FabricDef| {
                let gone = m.computes.pop().unwrap().path;
                m.device_rack_placements.remove(&gone);
            }),
        ),
        (
            "a missing GPU",
            Box::new(|m: &mut FabricDef| {
                let view = m.internal_topology.as_mut().unwrap();
                let instance = view
                    .instances
                    .iter_mut()
                    .find(|i| {
                        i.topology
                            .components
                            .iter()
                            .any(|c| c.kind == ComponentKind::GpuPackage)
                    })
                    .unwrap();
                let at = instance
                    .topology
                    .components
                    .iter()
                    .position(|c| c.kind == ComponentKind::GpuPackage)
                    .unwrap();
                instance.topology.components.remove(at);
            }),
        ),
        (
            "a tray moved to another rack",
            Box::new(|m: &mut FabricDef| {
                let racks: Vec<String> = m
                    .device_rack_placements
                    .values()
                    .map(|p| p.rack_path.clone())
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect();
                let compute = m.computes[0].path.clone();
                let current = m.device_rack_placements[&compute].rack_path.clone();
                let other = racks.iter().find(|r| **r != current).unwrap().clone();
                m.device_rack_placements
                    .get_mut(&compute)
                    .unwrap()
                    .rack_path = other;
            }),
        ),
        (
            "a tray without a NIC",
            Box::new(|m: &mut FabricDef| {
                m.computes[0].ports.clear();
            }),
        ),
    ]
}

/// NVL72 rack: 18 four-GPU compute trays and 9 NVLink switch trays.
fn nvl72_pod(design: &str, racks: usize) {
    let fabric = g::compile(design);
    let (per_rack, gpus_per_tray) = constants(&fabric);
    // 72 GPUs per rack, in the rack's trays.
    assert_eq!(per_rack * gpus_per_tray, 72);
    let want = Population {
        racks,
        trays_per_rack: per_rack,
        gpus_per_tray,
    };
    assert_eq!(population_violations(&fabric, want), Vec::<String>::new());
    // One NVLink switch tray set per compute rack: nine per rack.
    assert_eq!(
        fabric
            .switches
            .iter()
            .filter(|s| s.tier == "nvlink")
            .count(),
        9 * racks
    );
    let mutations = population_mutations();
    g::assert_rejects(
        &fabric,
        &|m| population_violations(m, want),
        &g::refs(&mutations),
    );
}

#[test]
fn gb200_ai_pod_960kw_public_cardinality() {
    let p = design_parameters("examples/designs/gb200-ai-pod-960kw");
    // Compute racks are ROWS rows of RACKS racks.
    let racks = (p["ROWS"] * p["RACKS"]) as usize;
    nvl72_pod("examples/designs/gb200-ai-pod-960kw", racks);
    let f = g::compile("examples/designs/gb200-ai-pod-960kw");
    let counts = counts(&f);
    // The documented fixture cardinality.
    assert_eq!(counts.trays, 252);
    assert_eq!(counts.compute_racks, 14);
    assert_eq!(counts.gpus, 1_008);
}

#[test]
fn gb200_aria_800g_public_cardinality() {
    let p = design_parameters("examples/designs/gb200-aria-800g");
    let racks = (p["RACKS"] * 1) as usize;
    nvl72_pod("examples/designs/gb200-aria-800g", racks);
    let counts = counts(&g::compile("examples/designs/gb200-aria-800g"));
    assert_eq!(counts.trays, 144);
    assert_eq!(counts.gpus, 576);
}

#[test]
fn gb200_nvl72_16rack_public_cardinality() {
    let p = design_parameters("examples/designs/gb200-16rack");
    let racks = (p["ROWS"] * p["RACKS"]) as usize;
    nvl72_pod("examples/designs/gb200-16rack", racks);
    let counts = counts(&g::compile("examples/designs/gb200-16rack"));
    assert_eq!(counts.compute_racks, 16);
    assert_eq!(counts.trays, 288);
    assert_eq!(counts.gpus, 1_152);
}

/// The eight-plane DGX H100 SuperPOD (`libraries/topologies/nvidia_dgx_superpod_fabric.v`):
/// `ROWS` rows of `RACKS_PER_ROW` racks of four nodes; plane `n` has one leaf per row and one
/// spine; node NIC `n` is on plane `n`, a trunk of `TRUNK_MM` between 1 m patch cords, and every
/// leaf has as many uplinks as nodes in the row, all to its plane's spine at `UPLINK_MM`.
fn dgx_spec() -> (Tiered, Population, usize) {
    let p = design_parameters("examples/designs/nvidia-dgx-h100-superpod");
    let (rows, racks_per_row) = (p["ROWS"] as usize, p["RACKS_PER_ROW"] as usize);
    let (trunk, uplink) = (p["TRUNK_MM"] as u64, p["UPLINK_MM"] as u64);
    let (nodes_per_rack, planes, gpus_per_node, nvlink_per_node) = (4, 8, 8, 4);
    let nodes_per_row = racks_per_row * nodes_per_rack;
    let nodes = rows * nodes_per_row;
    let spec = Tiered {
        computes: nodes,
        compute_ports: planes,
        tiers: vec![
            ("leaf", rows * planes, 64),
            ("spine", planes, 64),
            ("nvlink", nodes * nvlink_per_node, 32),
        ],
        classes: vec![
            ("compute", "leaf", nodes * planes, 12, trunk + 2000),
            ("leaf", "spine", rows * planes * nodes_per_row, 12, uplink),
        ],
        rules: vec![
            ("compute", "leaf", planes, planes, 1),
            ("leaf", "compute", nodes_per_row, nodes_per_row, 1),
            ("leaf", "spine", nodes_per_row, 1, nodes_per_row),
            ("spine", "leaf", rows * nodes_per_row, rows, nodes_per_row),
        ],
        planes,
    };
    let population = Population {
        racks: rows * racks_per_row,
        trays_per_rack: nodes_per_rack,
        gpus_per_tray: gpus_per_node,
    };
    (spec, population, planes)
}

#[test]
fn dgx_h100_superpod_public_cardinality() {
    let (spec, population, nics) = dgx_spec();
    let fabric = g::compile("examples/designs/nvidia-dgx-h100-superpod");
    let have = counts(&fabric);
    assert_eq!(have.trays, 32);
    assert_eq!(have.trays, population.trays());
    assert_eq!(have.gpus_per_tray, BTreeSet::from([8]));
    assert_eq!(have.nics_per_tray, BTreeSet::from([8]));
    assert_eq!(have.nics_per_tray, BTreeSet::from([nics]));
    assert!(fabric
        .computes
        .iter()
        .all(|compute| compute.ports.len() == nics));
    assert_eq!(have.gpus, 256);
    assert_eq!(have.gpus, population.gpus());
    assert_eq!(spec.violations(&fabric), Vec::<String>::new());

    // The same GraphIR lowering and reachability scope as `computwin build`; its edges are the
    // cable lanes, one crossbar edge per switch port and one edge per NVLink incidence.
    let scope = fabric_engine::native_reachability_scope_contract(&fabric).unwrap();
    let (graph, _dir) = fabric_verify::generators::build_graph_from_def_with_scope(&fabric, scope)
        .unwrap_or_else(|error| panic!("build graph: {error}"));
    let cardinality = fabric_engine::graph_lowering_cardinality(&fabric).unwrap();
    assert_eq!(graph.num_edges() as u64, cardinality.num_edges);
    let lanes: usize = spec.classes.iter().map(|c| c.2 * usize::from(c.3)).sum();
    let switch_ports: usize = spec.tiers.iter().map(|t| t.1 * t.2).sum();
    let incidences: usize = spec
        .tiers
        .iter()
        .filter(|t| t.0 == "nvlink")
        .map(|t| t.1 * t.2)
        .sum();
    assert_eq!(
        graph.num_edges() as usize,
        lanes + switch_ports + incidences
    );
    // The count docs/VISION.md states (claims.json row); the formula above is what makes it right.
    assert_eq!(graph.num_edges(), 15_872);

    // Wrong designs are rejected: a population and a wiring check per mutation.
    let mutations = crate::fam5_topologies::tiered_mutations();
    g::assert_rejects(&fabric, &|m| spec.violations(m), &g::refs(&mutations));
    let mutations = population_mutations();
    g::assert_rejects(
        &fabric,
        &|m| population_violations(m, population),
        &g::refs(&mutations),
    );
}

/// Build a copy of a project with its top-module parameters overridden, from the repository's own
/// files, so that a reduced population of a large design can be compiled.
fn compile_reduced(project: &str, parameters: serde_json::Value) -> FabricDef {
    compile_reduced_with_budgets(project, parameters, None)
}

/// A reduced build with explicit resource budgets (the lane-shuffled 2GW fixture needs more
/// constraint time and memory than the defaults give).
fn compile_reduced_with_budgets(
    project: &str,
    parameters: serde_json::Value,
    budgets: Option<serde_json::Value>,
) -> FabricDef {
    let original = root().join(project);
    let dir = tempfile::tempdir().unwrap();
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(original.join("design.json")).unwrap()).unwrap();
    std::fs::create_dir(dir.path().join("lib")).unwrap();
    let mut sources = Vec::new();
    for source in manifest["sources"].as_array().unwrap() {
        let path = original.join(source.as_str().unwrap());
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
        std::fs::copy(&path, dir.path().join("lib").join(&name)).unwrap();
        sources.push(serde_json::Value::from(format!("lib/{name}")));
    }
    manifest["sources"] = sources.into();
    let mut specifications = Vec::new();
    for (index, specification) in manifest["specifications"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        let name = format!("specifications{index}.json");
        std::fs::copy(
            original.join(specification.as_str().unwrap()),
            dir.path().join(&name),
        )
        .unwrap();
        specifications.push(serde_json::Value::from(name));
    }
    manifest["specifications"] = specifications.into();
    manifest["library_dirs"] = serde_json::json!([]);
    if original.join("constraints.tcl").exists() {
        std::fs::copy(
            original.join("constraints.tcl"),
            dir.path().join("constraints.tcl"),
        )
        .unwrap();
        manifest["constraints"] = serde_json::json!(["constraints.tcl"]);
    }
    manifest["parameters"] = parameters;
    if let Some(budgets) = budgets {
        manifest["resource_budgets"] = budgets;
    }
    std::fs::write(
        dir.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    crate::phys::build(&dir.path().join("design.json"))
        .unwrap_or_else(|error| panic!("{project} reduced must compile: {error:#}"))
        .fabric
}

#[test]
fn named_200mw_public_cardinality() {
    // `ROWS` rows of `RACKS` compute racks. Two reduced populations fix the trays per rack and
    // the GPUs per tray from the native model; the formula is then evaluated at the authored
    // population.
    let project = "examples/designs/hyperscale-200mw";
    let small = compile_reduced(project, serde_json::json!({"ROWS": 1, "RACKS": 2}));
    let larger = compile_reduced(project, serde_json::json!({"ROWS": 2, "RACKS": 4}));
    let (per_rack, gpus_per_tray) = constants(&small);
    assert_eq!(constants(&larger), (per_rack, gpus_per_tray));
    let nics = counts(&small).nics_per_tray;
    assert_eq!(
        population_violations(
            &small,
            Population {
                racks: 2,
                trays_per_rack: per_rack,
                gpus_per_tray
            }
        ),
        Vec::<String>::new()
    );
    assert_eq!(
        population_violations(
            &larger,
            Population {
                racks: 8,
                trays_per_rack: per_rack,
                gpus_per_tray
            }
        ),
        Vec::<String>::new()
    );
    assert_eq!(nics, BTreeSet::from([2]));
    let mutations = population_mutations();
    let want = Population {
        racks: 2,
        trays_per_rack: per_rack,
        gpus_per_tray,
    };
    g::assert_rejects(
        &small,
        &|m| population_violations(m, want),
        &g::refs(&mutations),
    );

    let p = design_parameters(project);
    let racks = (p["ROWS"] * p["RACKS"]) as usize;
    let authored = Population {
        racks,
        trays_per_rack: per_rack,
        gpus_per_tray,
    };
    assert_eq!(authored.trays(), 1_408);
    assert_eq!(authored.gpus(), 101_376);
}

#[test]
fn power_capped_200mw_public_cardinality() {
    // `COMPUTE_RACKS` racks of eight computers with eight GPUs each, in rows of at most 24 racks.
    let project = "examples/designs/datacenter";
    let fabric = g::compile(project);
    let racks = design_parameters(project)["COMPUTE_RACKS"] as usize;
    let (per_rack, gpus_per_tray) = constants(&fabric);
    let want = Population {
        racks,
        trays_per_rack: per_rack,
        gpus_per_tray,
    };
    assert_eq!(population_violations(&fabric, want), Vec::<String>::new());
    assert_eq!(counts(&fabric).gpus, 11_584);
    assert_eq!(want.gpus(), 11_584);
}

/// The budgets of the reduced builds of the 2GW fixture.
fn budgets_2gw() -> serde_json::Value {
    serde_json::json!({
        "constraint_seconds": 1800,
        "constraint_commands": 5_000_000,
        "constraint_memory_bytes": 4_294_967_296u64
    })
}

/// The named 2GW fixture is too large to expand outside an epyc heavy.lock window. Reduced
/// populations of the same project (two halls of two rows of two racks, two halls of two rows of
/// four racks; rows and racks per row are even) fix the per-rack and per-tray constants from the native model, and
/// the formula is evaluated at the authored `HALLS * ROWS_PER_HALL * RACKS_PER_ROW`.
#[test]
fn named_2gw_public_cardinality() {
    let project = "tests/fixtures/verilog/hyperscale-2gw";
    let reduced = |halls: usize, rows: usize, racks: usize| {
        compile_reduced_with_budgets(
            project,
            serde_json::json!({"HALLS": halls, "FLOORS": 1, "SPINE_HALLS": 1, "ROWS_PER_HALL": rows, "RACKS_PER_ROW": racks}),
            Some(budgets_2gw()),
        )
    };
    let small = reduced(2, 2, 2);
    let larger = reduced(2, 2, 4);
    let (per_rack, gpus_per_tray) = constants(&small);
    assert_eq!(constants(&larger), (per_rack, gpus_per_tray));
    let population = |halls: usize, rows: usize, racks: usize| Population {
        racks: halls * rows * racks,
        trays_per_rack: per_rack,
        gpus_per_tray,
    };
    assert_eq!(
        population_violations(&small, population(2, 2, 2)),
        Vec::<String>::new()
    );
    assert_eq!(
        population_violations(&larger, population(2, 2, 4)),
        Vec::<String>::new()
    );
    // Halls are counted from the model: each reduced build has the parameter's number of halls
    // (the spine halls hold no computer).
    let halls_of = |f: &FabricDef| {
        f.computes
            .iter()
            .filter_map(|c| c.path.split('/').find(|s| s.starts_with("halls[")))
            .collect::<BTreeSet<_>>()
            .len()
    };
    assert_eq!(halls_of(&small), 2);
    let mutations = population_mutations();
    let want = population(2, 2, 2);
    g::assert_rejects(
        &small,
        &|m| population_violations(m, want),
        &g::refs(&mutations),
    );

    let p = design_parameters(project);
    let (halls, rows, racks) = (
        p["HALLS"] as usize,
        p["ROWS_PER_HALL"] as usize,
        p["RACKS_PER_ROW"] as usize,
    );
    let authored = population(halls, rows, racks);
    // HALLS * ROWS * RACKS racks of 18 computers of 4 GPUs: 192 halls of 8 rows of 10 node racks.
    assert_eq!((halls, rows, racks), (192, 8, 10));
    assert_eq!(authored.racks, halls * rows * racks);
    assert_eq!(authored.racks, 15_360);
    assert_eq!(authored.trays(), authored.racks * 18);
    assert_eq!(authored.trays(), 276_480);
    assert_eq!(authored.gpus(), authored.racks * 18 * 4);
    assert_eq!(authored.gpus(), 1_105_920);
}

/// The floors and halls a build has, counted from the computers' paths: `(floors, halls per
/// floor)`; a single-floor build has no `floors[` path segment and reports one floor.
fn floors_and_halls(f: &FabricDef) -> (usize, BTreeSet<usize>) {
    let mut floors: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for c in &f.computes {
        let floor = c
            .path
            .split('/')
            .find(|s| s.starts_with("floors["))
            .unwrap_or("");
        if let Some(hall) = c.path.split('/').find(|s| s.starts_with("halls[")) {
            floors.entry(floor).or_default().insert(hall);
        }
    }
    (floors.len(), floors.values().map(BTreeSet::len).collect())
}

fn floor_violations(f: &FabricDef, floors: usize, halls: usize) -> Vec<String> {
    let (got_floors, per_floor) = floors_and_halls(f);
    let mut bad = Vec::new();
    if got_floors != floors {
        bad.push(format!("floors {got_floors}, want {floors}"));
    }
    if per_floor != BTreeSet::from([halls / floors]) {
        bad.push(format!(
            "halls per floor {per_floor:?}, want {}",
            halls / floors
        ));
    }
    bad
}

/// The authored multi-floor branch (`FLOORS > 1`) of the 2 GW design, built at a reduced
/// population: `HALLS` halls are divided over `FLOORS` floors, and the rack population is still
/// `HALLS * ROWS_PER_HALL * RACKS_PER_ROW`.
#[test]
fn named_2gw_multi_floor_branch_has_the_floor_and_rack_cardinality() {
    let project = "tests/fixtures/verilog/hyperscale-2gw";
    let authored = design_parameters(project);
    assert!(authored["FLOORS"] > 1, "the authored design is multi-floor");
    assert_eq!(authored["HALLS"] % authored["FLOORS"], 0);
    // Two rows (rows are even) of two node racks; two floors of two halls (two spine halls, one
    // per floor), and the same halls on one floor (one spine hall).
    let (halls, floors, rows, racks) = (4usize, 2usize, 2usize, 2usize);
    let fabric = compile_reduced_with_budgets(
        project,
        serde_json::json!({"HALLS": halls, "FLOORS": floors, "SPINE_HALLS": floors, "ROWS_PER_HALL": rows, "RACKS_PER_ROW": racks}),
        Some(budgets_2gw()),
    );
    let single = compile_reduced_with_budgets(
        project,
        serde_json::json!({"HALLS": halls, "FLOORS": 1, "SPINE_HALLS": 1, "ROWS_PER_HALL": rows, "RACKS_PER_ROW": racks}),
        Some(budgets_2gw()),
    );
    let (per_rack, gpus_per_tray) = constants(&fabric);
    assert_eq!(constants(&single), (per_rack, gpus_per_tray));
    let want = Population {
        racks: halls * rows * racks,
        trays_per_rack: per_rack,
        gpus_per_tray,
    };
    assert_eq!(population_violations(&fabric, want), Vec::<String>::new());
    // The floor split changes the hierarchy, not the population.
    assert_eq!(population_violations(&single, want), Vec::<String>::new());
    assert_eq!(
        floor_violations(&fabric, floors, halls),
        Vec::<String>::new()
    );
    assert_eq!(floor_violations(&single, 1, halls), Vec::<String>::new());
    // A single-floor build must not pass as the two-floor design, nor the reverse.
    assert!(!floor_violations(&single, floors, halls).is_empty());
    assert!(!floor_violations(&fabric, 1, halls).is_empty());
    assert!(
        !floor_violations(&fabric, floors, halls + floors).is_empty(),
        "wrong halls per floor"
    );
    let mutations = population_mutations();
    g::assert_rejects(
        &fabric,
        &|m| population_violations(m, want),
        &g::refs(&mutations),
    );
}

#[test]
fn walkthrough_05_complex_ai_training_public_cardinality() {
    // `GPU_BUDGET` GPUs in complete racks of eight eight-GPU computers.
    let project = "examples/designs/onboarding-ai-training";
    let budget = design_parameters(project)["GPU_BUDGET"] as usize;
    let fabric = g::compile(project);
    let (per_rack, gpus_per_tray) = constants(&fabric);
    let endpoint_gpus_per_rack = per_rack * gpus_per_tray;
    let want = Population {
        racks: budget / endpoint_gpus_per_rack,
        trays_per_rack: per_rack,
        gpus_per_tray,
    };
    assert_eq!(population_violations(&fabric, want), Vec::<String>::new());
    assert_eq!(budget, 512);
    assert_eq!(endpoint_gpus_per_rack, 64);
    assert_eq!(want.racks, 8);
    assert_eq!(want.gpus(), budget);
    let mutations = population_mutations();
    g::assert_rejects(
        &fabric,
        &|m| population_violations(m, want),
        &g::refs(&mutations),
    );
}

#[test]
fn single_gb200_nvl72_rack_public_cardinality() {
    let compiled = crate::phys::build(&root().join("examples/designs/nvl72-one-rack/design.v"))
        .unwrap_or_else(|error| panic!("nvl72-one-rack must compile: {error:#}"));
    let fabric = &compiled.fabric;
    let components: Vec<_> = fabric
        .internal_topology
        .as_ref()
        .expect("configured internal topology")
        .instances
        .iter()
        .flat_map(|instance| &instance.topology.components)
        .collect();
    let count = |kind: ComponentKind| components.iter().filter(|c| c.kind == kind).count();
    assert_eq!(count(ComponentKind::GpuPackage), 72);
    assert_eq!(
        fabric
            .switches
            .iter()
            .filter(|switch| switch.tier == "nvlink")
            .count(),
        9
    );
    assert_eq!(count(ComponentKind::NetworkAsic), 18);
}
