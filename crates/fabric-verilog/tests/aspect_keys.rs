//! RT-ARCH-814 step 3: dependence analysis and aspect keys.
//!
//! Soundness is checked by brute force: for every design, terms with equal aspect keys must have
//! equal aspect content after expansion, where the content is computed here from the elaborated
//! modules alone (cells, pins, the net partition) and shares nothing with the analysis except the
//! definition of which part kinds an aspect reads. Sharing is asserted on the hyperscale designs,
//! and a mutation shows the key splits when a rotation parameter reaches an NVLink cell.
use crate::corpus_checks::{
    aspect_keys::{
        registry_kinds, soundness, table_of, terms_agree_with_the_tree, Kinds, Oracle, Subject,
        EXCLUDED, FALLBACK,
    },
    corpus, root, stale_entries, sweep_subset,
};
use fabric_design::ir::{Module, ModuleDeclaration};
use fabric_verilog::{
    aspects::{Aspect, AspectTable},
    elaborate::{ordered_sources, Limits},
    native::{elaborate, Input, Native, Outcome, TermDesign},
    project::{ParameterValue, Project},
};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

struct Loaded {
    native: Native,
    terms: TermDesign,
    kinds: Kinds,
}

impl Subject for Loaded {
    fn modules(&self) -> &BTreeMap<String, Module> {
        &self.native.modules
    }
    fn declarations(&self) -> &BTreeMap<String, ModuleDeclaration> {
        &self.native.declarations
    }
    fn terms(&self) -> &TermDesign {
        &self.terms
    }
    fn kinds(&self) -> &Kinds {
        &self.kinds
    }
}

/// A native load: the design, or the reason the reader hands it to Yosys.
#[allow(dead_code)]
enum Load {
    Done(Box<Loaded>),
    Fallback(String),
}

fn load(project: &Project) -> Result<Load, String> {
    let mut parameters = project.manifest.parameters.clone();
    for (name, domain) in &project.manifest.parameter_domains {
        parameters.insert(name.clone(), domain[0].clone());
    }
    let sources = ordered_sources(project).map_err(|e| format!("{e:#}"))?;
    let outcome = elaborate(&Input {
        project,
        parameters: &parameters as &BTreeMap<String, ParameterValue>,
        sources: &sources,
        include_dirs: project
            .include_roots
            .iter()
            .map(|r| (r.clone(), r.clone()))
            .collect(),
        max_depth: Limits::default().max_depth,
        omit_index_copies: false,
    });
    match outcome {
        Outcome::Done(mut native) => {
            let terms = native.term_design(&project.manifest.top);
            Ok(Load::Done(Box::new(Loaded {
                native: *native,
                terms,
                kinds: registry_kinds(project)?,
            })))
        }
        Outcome::Fallback(reason) => Ok(Load::Fallback(reason)),
        Outcome::Failed(e) => Err(format!("native front end fails: {e:#}")),
    }
}

fn load_design(design: &str) -> Result<Load, String> {
    let project = Project::load(root().join(design)).map_err(|e| format!("load: {e:#}"))?;
    load(&project)
}

/// The failures of a subset sweep against these lists (the shared check, on one design at a time).
fn sweep_with(
    designs: &[String],
    full: bool,
    excluded_list: &[(&str, &str)],
    fallback_list: &[(&str, &str)],
) -> Vec<String> {
    let mut failures = sweep_subset("aspect_keys", designs, excluded_list, |design| {
        crate::corpus_checks::aspect_keys::run(design, fallback_list)
    });
    if full {
        failures.extend(stale_entries(&corpus(), &[excluded_list, fallback_list]));
    }
    failures
}

fn sweep(designs: &[String]) {
    let failures = sweep_with(designs, false, EXCLUDED, FALLBACK);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A representative subset: several topology families, the 200MW design and a fallback.
#[test]
fn equal_aspect_keys_have_equal_content_on_representative_designs() {
    let subset = crate::corpus_checks::representative(&[
        "minimal-leaf-spine",
        "clos",
        "dragonfly",
        "torus",
        "datacenter",
        "dual-rail-clos",
        "board-pads",
        "cm2-hypercube",
        "gb200-single-hall-leaf",
        "hyperscale-200mw",
        "riscv-hall",
    ]);
    sweep(&subset);
}

/// The lists are enforced: a stale entry, a missing entry and a design that does not check each
/// fail the sweep.
#[test]
fn a_stale_or_missing_list_entry_fails_the_sweep() {
    let clos = "examples/designs/clos/design.v".to_owned();
    let hall = "examples/designs/riscv-hall/design.v".to_owned();
    let both = [clos.clone(), hall.clone()];
    let all = corpus();
    assert!(all.contains(&clos) && all.contains(&hall));
    // the honest lists pass
    assert_eq!(
        sweep_with(&both, false, &[], FALLBACK),
        Vec::<String>::new()
    );
    // a fallback that is not listed fails
    let failures = sweep_with(&both, false, &[], &[]);
    assert!(
        failures.iter().any(|f| f.contains("is not listed")),
        "{failures:?}"
    );
    // a design listed as a fallback that elaborates natively fails
    let failures = sweep_with(
        &both,
        false,
        &[],
        &[(&*hall, "is named like"), (&*clos, "any")],
    );
    assert!(
        failures.iter().any(|f| f.contains("elaborates natively")),
        "{failures:?}"
    );
    // a fallback listed for another construct fails
    let failures = sweep_with(&both, false, &[], &[(&*hall, "some other construct")]);
    assert!(
        failures.iter().any(|f| f.contains("not for")),
        "{failures:?}"
    );
    // an excluded design that checks fails
    let failures = sweep_with(&both, false, &[(&*clos, "reason")], FALLBACK);
    assert!(
        failures.iter().any(|f| f.contains("now compares")),
        "{failures:?}"
    );
    // a stale entry (not in the corpus) fails a full sweep
    let failures = sweep_with(
        &both,
        true,
        &[("examples/designs/gone/design.v", "x")],
        FALLBACK,
    );
    assert!(
        failures.iter().any(|f| f.contains("not a corpus design")),
        "{failures:?}"
    );
}

// ---- sharing, asserted ---------------------------------------------------------------------------

fn classes_of_module(table: &AspectTable, module: &str, a: Aspect) -> usize {
    let terms = &table.terms_of_module[module];
    let classes = table.classes(a);
    classes
        .iter()
        .filter(|(_, members)| members.iter().any(|t| terms.contains(t)))
        .count()
}

/// How many distinct contents the terms really have, against the classes the keys found: the
/// difference is sharing the syntactic analysis gives up.
fn precision(label: &str, loaded: &Loaded, table: &AspectTable) {
    let mut oracle = Oracle::new(&loaded.native.modules, &loaded.kinds);
    for aspect in Aspect::ALL {
        let mut exact: BTreeSet<(String, u32)> = BTreeSet::new();
        for (name, term) in &loaded.terms.term_of {
            let module = loaded.terms.terms.get(*term).module.to_string();
            exact.insert((module, oracle.content(aspect, name)));
        }
        eprintln!(
            "aspect_keys {label} precision {} keys={} exact={}",
            aspect.name(),
            table.sharing(aspect).classes,
            exact.len()
        );
        for (module, terms) in &table.terms_of_module {
            let keyed: BTreeSet<_> = terms.iter().map(|t| table.id_of(aspect, *t)).collect();
            let real = exact.iter().filter(|(m, _)| **m == **module).count();
            if keyed.len() != real {
                eprintln!(
                    "aspect_keys {label} precision {} {module}: {} keys for {real} contents",
                    aspect.name(),
                    keyed.len()
                );
            }
        }
    }
}

/// Per parsed module with several terms: its terms and classes per aspect.
fn breakdown(label: &str, table: &AspectTable) {
    for (module, terms) in &table.terms_of_module {
        if terms.len() > 1 {
            let per: Vec<String> = Aspect::ALL
                .iter()
                .map(|a| format!("{}={}", a.name(), classes_of_module(table, module, *a)))
                .collect();
            eprintln!(
                "aspect_keys {label} {module} terms={} {}",
                terms.len(),
                per.join(" ")
            );
        }
    }
}

#[test]
fn the_2gw_design_shares_what_its_source_says() {
    let Load::Done(loaded) = load_design("tests/fixtures/verilog/hyperscale-2gw/design.v").unwrap()
    else {
        panic!("2GW is outside the native subset");
    };
    let table = table_of(&loaded);
    table.report();
    // The full defaults, from the source: HALLS=192, FLOORS=12, SPINE_HALLS=4, ROWS=8, RACKS=10,
    // SPINE_FACES=128. A term is one distinct parameter tuple of a module.
    let (racks, spine_halls, spine_faces, halls, rows) =
        (10_usize, 4_usize, 128_usize, 192_usize, 8_usize);
    let d = racks * 9 / 2; // faces of a leaf each way
    let terms = |m: &str| table.terms_of_module.get(m).map_or(0, |t| t.len());
    let of = |m: &str, a| classes_of_module(&table, m, a);
    // A row-end rack holds PL D parts (PL = 8 planes while a leaf has at most 48 up faces) in
    // trays of 8 or the remainder: one tray form per distinct population.
    let pl = if d <= 48 { 8 } else { 4 };
    let parts = pl * d;
    let eor_trays: BTreeSet<usize> = (0..parts.div_ceil(8))
        .map(|x| (parts - 8 * x).min(8))
        .collect();
    assert_eq!(eor_trays, BTreeSet::from([8]));
    assert_eq!(terms("hs_eor_tray"), eor_trays.len());
    assert_eq!(of("hs_eor_tray", Aspect::Inventory), eor_trays.len());
    // A spine hall differs by its class count: TR = 2 D trunks per pair and plane over the spine
    // halls, SQ or SQ + 1 classes (23, 23, 22 and 22).
    let (tr, pairs) = (2 * d, halls * rows / 2);
    let classes: BTreeSet<usize> = (0..spine_halls)
        .map(|h| tr / spine_halls + usize::from(h < tr % spine_halls))
        .collect();
    assert_eq!(classes, BTreeSet::from([22, 23]));
    assert_eq!(terms("hs_spine_hall"), classes.len());
    assert_eq!(of("hs_spine_hall", Aspect::Inventory), classes.len());
    // A spine rack holds SPR = 48 / (2 + ceil(F / 24)) spines (6 with the 6U frame of 128
    // positions); 4,416 and 4,224 spines (CH 32 C/2 with C = PAIRS / CELL cells) fill whole racks.
    let cells = pairs / (spine_faces / 2);
    let spr = 48 / (2 + spine_faces.div_ceil(24));
    assert_eq!((cells, spr), (12, 6));
    let racks_of_hall: BTreeSet<usize> = classes
        .iter()
        .flat_map(|ch| {
            let spines = 32 * ch * (cells / 2);
            (0..spines.div_ceil(spr)).map(move |x| (spines - spr * x).min(spr))
        })
        .collect();
    assert_eq!(racks_of_hall, BTreeSet::from([6]));
    assert_eq!(terms("hs_spine_rack"), racks_of_hall.len());
    // The hall, the row, the leaf rack, the patch group, the panel tray, the node rack, the trunk,
    // the row-end rack, the parts, the frame and the spine have one form at any population: their
    // parameters do not depend on the hall, the row or the plane.
    for one in [
        "hs_hall",
        "hs_row",
        "hs_leaf_rack",
        "hs_group",
        "hs_panel_tray",
        "hs_eor_rack",
        "hs_trunk",
        "hs_shuffle",
        "hs_shuffle2",
        "hs_frame",
        "hs_spine",
        "hs_leaf",
        "hs_datacenter",
        "hs_floor",
    ] {
        assert_eq!(terms(one), 1, "{one}");
    }
    // A node rack differs by its parity and a computer by its phase (2 parity + node) mod 4: two
    // and four terms that share every aspect of the wiring (the phase is a plane fact, structural
    // for nothing the wiring reads).
    assert_eq!(terms("hs_compute_rack"), 2);
    assert_eq!(terms("hs_computer"), 4);
    for aspect in [
        Aspect::Inventory,
        Aspect::Interface,
        Aspect::Internal,
        Aspect::Cabling,
        Aspect::Connectivity,
    ] {
        assert_eq!(
            of("hs_computer", aspect),
            1,
            "PHASE is read by no aspect: {aspect:?}"
        );
    }
    // A 4-lane cable has three lengths in use: the 1.5 m panel patch, the 15 m node trunk, row-end
    // patch and frame patch (one parameter set), and the 175 m row-end trunk.
    assert_eq!(terms("hs_lane_cable"), 3);
    assert_eq!(of("hs_lane_cable", Aspect::Inventory), 3);
    assert_eq!(of("hs_compute_rack", Aspect::Internal), 1);
    breakdown("2gw", &table);
    precision("2gw", &loaded, &table);
    // every aspect check holds on the whole design too
    let checked = soundness(&loaded, &table).unwrap();
    eprintln!(
        "aspect_keys 2gw terms={} groups={} {:?}",
        checked.terms, checked.groups, checked.sharing
    );
    terms_agree_with_the_tree(&loaded).unwrap();
}

fn rotations(loaded: &Loaded) -> BTreeSet<String> {
    let rack = "rt_hs200_compute_rack";
    loaded
        .terms
        .term_of
        .iter()
        .filter(|(_, t)| &*loaded.terms.terms.get(**t).module == rack)
        .map(|(name, _)| {
            loaded.native.modules[name].parameter_default_values["ROT"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect()
}

#[test]
fn the_200mw_design_shares_one_internal_class_across_rotations() {
    let Load::Done(loaded) = load_design("examples/designs/hyperscale-200mw/design.v").unwrap()
    else {
        panic!("200MW is outside the native subset");
    };
    let table = table_of(&loaded);
    table.report();
    let rack = "rt_hs200_compute_rack";
    let variants = table.terms_of_module[rack].len();
    let rots = rotations(&loaded).len();
    assert!(rots > 1, "the rack has several ROT values");
    assert_eq!(variants, rots, "one rack term per ROT value");
    let of = |a| classes_of_module(&table, rack, a);
    assert_eq!(of(Aspect::Internal), 1, "ROT never reaches an NVLink cell");
    assert_eq!(of(Aspect::Inventory), 1);
    assert_eq!(of(Aspect::Cabling), rots);
    assert_eq!(of(Aspect::Connectivity), rots);
    assert_eq!(of(Aspect::Structure), rots);
    let internal = table.structural_params(rack, Aspect::Internal).unwrap();
    assert!(!internal.iter().any(|n| &**n == "ROT"), "{internal:?}");
    let cabling = table.structural_params(rack, Aspect::Cabling).unwrap();
    assert!(cabling.iter().any(|n| &**n == "ROT"), "{cabling:?}");
    breakdown("200mw", &table);
    precision("200mw", &loaded, &table);
    let checked = soundness(&loaded, &table).unwrap();
    eprintln!(
        "aspect_keys 200mw terms={} groups={} {:?}",
        checked.terms, checked.groups, checked.sharing
    );
}

/// Make `ROT` reach the NVLink cells (it rotates which switch-tray port a link lands on) and the
/// internal class splits into one per `ROT` value.
#[test]
fn a_rot_dependent_nvlink_connection_splits_the_internal_class() {
    let library =
        std::fs::read_to_string(root().join("libraries/devices/hyperscale_200mw.v")).unwrap();
    let before = "switch_ports[(v%8)*576+t*72+v/8]";
    assert_eq!(library.matches(before).count(), 1);
    let mutated = library.replace(before, "switch_ports[(v%8)*576+((t+ROT)%8)*72+v/8]");
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("hyperscale_200mw.v"), mutated).unwrap();
    // the rest of the project, copied beside it (a manifest names its files relative to itself)
    for (from, to) in [
        ("examples/designs/hyperscale-200mw/design.v", "design.v"),
        (
            "libraries/topologies/hyperscale_200mw_fabric.v",
            "hyperscale_200mw_fabric.v",
        ),
        ("libraries/topologies/rotating_tier.v", "rotating_tier.v"),
        (
            "specifications/configured/hyperscale-200mw.json",
            "hyperscale-200mw.json",
        ),
        (
            "specifications/configured/hyperscale-200mw-plane-intent.json",
            "plane-intent.json",
        ),
    ] {
        std::fs::copy(root().join(from), dir.path().join(to)).unwrap();
    }
    let manifest = json!({
        "format": "computwin.design.v1",
        "top": "design",
        "sources": [
            "design.v", "hyperscale_200mw.v", "hyperscale_200mw_fabric.v", "rotating_tier.v",
        ],
        "specifications": ["hyperscale-200mw.json", "plane-intent.json"],
    });
    std::fs::write(dir.path().join("design.json"), manifest.to_string()).unwrap();
    let project = Project::load(dir.path().join("design.json")).unwrap();
    let Load::Done(loaded) = load(&project).unwrap() else {
        panic!("the mutated design is outside the native subset");
    };
    let table = table_of(&loaded);
    let rack = "rt_hs200_compute_rack";
    let rots = rotations(&loaded).len();
    let of = |a| classes_of_module(&table, rack, a);
    assert_eq!(
        of(Aspect::Internal),
        rots,
        "ROT is now structural for internal"
    );
    let internal = table.structural_params(rack, Aspect::Internal).unwrap();
    assert!(internal.iter().any(|n| &**n == "ROT"), "{internal:?}");
    // the split is real: the contents differ between ROT values too
    let mut oracle = Oracle::new(&loaded.native.modules, &loaded.kinds);
    let racks: Vec<&String> = loaded
        .terms
        .term_of
        .iter()
        .filter(|(_, t)| &*loaded.terms.terms.get(**t).module == rack)
        .map(|(n, _)| n)
        .collect();
    let contents: BTreeSet<u32> = racks
        .iter()
        .map(|n| oracle.content(Aspect::Internal, n))
        .collect();
    assert_eq!(contents.len(), rots);
    // and the aspects that never read the NVLink wiring keep their sharing
    assert_eq!(of(Aspect::Inventory), 1);
}

#[test]
fn terms_ride_on_the_elaborated_design_only_for_the_native_front_end() {
    use fabric_verilog::elaborate::{Elaborator, Frontend};
    let project =
        Project::load(root().join("examples/designs/minimal-leaf-spine/design.v")).unwrap();
    let mut elaborator = Elaborator::default();
    elaborator.frontend = Frontend::Native;
    let design = elaborator
        .elaborate_native_only(&project, &BTreeMap::new())
        .unwrap()
        .unwrap();
    let terms = design
        .terms
        .as_ref()
        .and_then(|t| t.get::<TermDesign>())
        .expect("a native elaboration carries its terms");
    assert_eq!(terms.term_of.len(), design.modules.len());
    assert_eq!(terms.name_of[&terms.top], design.top);
    let kinds = registry_kinds(&project).unwrap();
    let table = AspectTable::from_design(&design, &|s: &str| kinds.get(s).copied()).unwrap();
    assert_eq!(table.terms().count(), design.modules.len());
}
