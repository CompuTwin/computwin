#![cfg(feature = "verilog")]
//! RT-ARCH-814 / RT-ARCH-891 (the 200MW design in the normal suite): analytical and physical
//! snapshot laws of the hop and latency folds on the 200MW design.
//!
//! * Closed-form skeleton counts, hop certification, latency fold unstated-figure counts,
//!   and per-term local skeleton contraction (`per_term_skeleton.rs`) on the minimal copy
//!   (two rows, three racks, two leaf racks, two spines, two uplinks — every repeated module
//!   placed at least twice);
//! * Full-population skeleton, hop certification, and latency fold certification within strict
//!   wall-time and RSS bounds;
//! * Relocated and mixed switch-terminal plane domains published into sealed `model.sqlite`
//!   snapshots, verified after source retirement.
#[path = "support/hyperscale_closed_form.rs"]
#[allow(dead_code)]
mod closed_form;
#[allow(dead_code)]
#[path = "../../fabric-verilog/tests/corpus_checks/mod.rs"]
mod corpus_checks;
#[path = "support/isolated.rs"]
mod isolated;
#[allow(dead_code)]
#[path = "support/per_term_skeleton.rs"]
mod per_term;

use corpus_checks::root;
use fabric_engine::build::{
    constraints::Whole,
    domains::Domains,
    hop_bound::{self, HopCheck},
    latency_fold::{LatencyFold, Way},
    scoped,
    skeleton::Skeleton,
    BuildCx,
};
use fabric_engine::model_store::physical;
use fabric_model::optical::ConstraintMode;
use fabric_model::FabricDef;
use fabric_verilog::{
    constraints::Evaluated,
    elaborate::{BlockDesign, Elaborator},
    project::Project,
    specification::SpecificationRegistry,
};
use std::{collections::BTreeMap, path::Path, time::Duration};

#[derive(Clone, Copy, Debug)]
struct Dims {
    rows: u64,
    racks: u64,
    leaf_racks: u64,
    uplinks: u64,
    spines: u64,
}

const FULL: Dims = Dims {
    rows: 8,
    racks: 22,
    leaf_racks: 6,
    uplinks: 30,
    spines: 48,
};
const MINIMAL: Dims = Dims {
    rows: 2,
    racks: 3,
    leaf_racks: 2,
    uplinks: 2,
    spines: 2,
};
const PLANES: u64 = 2;
const TRAYS: u64 = 8;
const STRANDS_PER_UPLINK: u64 = 12;

const SECONDS: f64 = 64.0;
const MIB: u64 = 1280;
const LATENCY_SECONDS: f64 = 8.0;
const LATENCY_MIB: u64 = 256;

fn elaborator() -> Elaborator {
    let mut elaborator = Elaborator::default();
    elaborator.limits.timeout = Duration::from_secs(900);
    elaborator.limits.max_expansion = 10_000_000;
    elaborator.omit_index_copies = true;
    elaborator
}

struct MinimalBuild {
    flat: FabricDef,
    blocks: BlockDesign,
    registry: SpecificationRegistry,
    scoped: Evaluated,
    archive_latency: Option<fabric_model::latency::LatencyBounds>,
}

impl MinimalBuild {
    fn cx(&self) -> BuildCx<'_> {
        BuildCx::new(&self.blocks, &self.registry)
            .unwrap()
            .with_scoped(&self.scoped)
    }
}

fn build_minimal(design: &Path) -> Result<MinimalBuild, String> {
    let archive = tempfile::tempdir().map_err(|e| e.to_string())?;
    let built = physical::build_archive(design, archive.path(), ConstraintMode::Strict, false)
        .map_err(|e| format!("build_archive: {e:#}"))?;
    let (_, db) = physical::open_archive(archive.path()).map_err(|e| format!("{e:#}"))?;
    let stored = physical::load_primary(&db).map_err(|e| format!("{e:#}"))?;
    let flat = stored.fabric().map_err(|e| format!("{e:#}"))?;
    let project = Project::load(design).map_err(|e| format!("load: {e:#}"))?;
    let (registry, _) = fabric_engine::verilog::read_specifications(&project)
        .map_err(|e| format!("specifications: {e:#}"))?;
    let blocks = elaborator()
        .elaborate_blocks(&project, &BTreeMap::new())
        .map_err(|e| format!("elaborate_blocks: {e:#}"))?;
    let scoped = scoped::evaluate(&project, &blocks).map_err(|e| format!("scoped: {e:#}"))?;
    Ok(MinimalBuild {
        flat,
        blocks,
        registry,
        scoped,
        archive_latency: built.checks.latency,
    })
}

fn staged_with_overlay(dims: Dims) -> (tempfile::TempDir, std::path::PathBuf) {
    let source = root().join("examples/designs/hyperscale-200mw");
    let base = tempfile::tempdir().unwrap();
    for linked in ["libraries", "specifications"] {
        std::os::unix::fs::symlink(root().join(linked), base.path().join(linked)).unwrap();
    }
    let dir = base.path().join("a/b/design");
    std::fs::create_dir_all(&dir).unwrap();
    for file in ["design.v", "constraints.tcl", "design.json"] {
        let text = std::fs::read_to_string(source.join(file)).unwrap();
        let text = if file == "constraints.tcl" {
            let anchor =
                "            set_property RT_REACHABILITY_TERMINALS $pieces($p) [get_domains plane$p]\n";
            let at = text.rfind(anchor).expect("the hall's claim");
            let mut text = text;
            text.insert_str(
                at + anchor.len(),
                "            set_property RT_MAX_HOP_COUNT 12 [get_domains plane$p]\n            set_property RT_MAX_LATENCY_PS 30000000 [get_domains plane$p]\n            set_property RT_MAX_LATENCY_PATH_SPREAD_PS 1000000 [get_domains plane$p]\n",
            );
            text
        } else if file == "design.json" {
            let mut manifest: serde_json::Value = serde_json::from_str(&text).unwrap();
            manifest["parameters"] = serde_json::json!({
                "ROWS": dims.rows, "RACKS": dims.racks, "LEAF_RACKS": dims.leaf_racks,
                "UPLINKS": dims.uplinks, "SPINES": dims.spines});
            manifest.to_string()
        } else {
            text
        };
        std::fs::write(dir.join(file), text).unwrap();
    }
    (base, dir)
}

fn dimensions() {
    let text =
        std::fs::read_to_string(root().join("examples/designs/hyperscale-200mw/design.v")).unwrap();
    let line = text
        .lines()
        .find(|l| l.starts_with("module design #("))
        .expect("the design module");
    for (name, value) in [
        ("ROWS", FULL.rows),
        ("RACKS", FULL.racks),
        ("LEAF_RACKS", FULL.leaf_racks),
        ("UPLINKS", FULL.uplinks),
        ("SPINES", FULL.spines),
    ] {
        assert!(
            line.contains(&format!("{name}={value}")),
            "the design no longer has {name}={value}: {line}"
        );
    }
}

struct Counted {
    components: usize,
    hubs: usize,
    classes: usize,
    groups: usize,
    terminals: u64,
    intervals: usize,
    lanes: u64,
}

fn assert_skeleton_counts(dims: Dims, c: Counted) {
    let leaves = dims.rows * dims.leaf_racks;
    assert_eq!(c.components as u64, PLANES);
    assert_eq!(c.hubs as u64, PLANES * (leaves + dims.spines));
    assert_eq!(c.classes as u64, PLANES * leaves * dims.uplinks);
    assert_eq!(c.groups as u64, PLANES * leaves);
    assert_eq!(c.terminals, PLANES * dims.rows * dims.racks * TRAYS);
    assert_eq!(c.intervals as u64, c.terminals);
    assert_eq!(c.lanes, c.classes as u64 * STRANDS_PER_UPLINK);
}

#[test]
fn the_skeleton_the_hop_bound_and_the_latency_fold_equal_the_flat_build_on_a_minimal_200mw_copy() {
    dimensions();
    let (_base, dir) = staged_with_overlay(MINIMAL);
    let built =
        build_minimal(&dir.join("design.v")).unwrap_or_else(|e| panic!("200mw minimal: {e}"));
    let cx = built.cx();

    let skeleton = cx.get::<Skeleton>(Whole).unwrap();
    assert!(skeleton.unsupported.is_none(), "{:?}", skeleton.unsupported);
    let stats = &skeleton.stats;
    assert_skeleton_counts(
        MINIMAL,
        Counted {
            components: stats.components,
            hubs: stats.hubs,
            classes: stats.classes,
            groups: stats.groups,
            terminals: stats.terminals,
            intervals: stats.intervals,
            lanes: stats.lanes,
        },
    );

    let checked = cx.get::<HopCheck>(Whole).unwrap();
    assert!(checked.unsupported.is_none(), "{:?}", checked.unsupported);
    assert_eq!(checked.verdicts.len() as u64, PLANES);
    for verdict in &checked.verdicts {
        assert!(matches!(verdict.how, hop_bound::How::Certified));
        assert!(verdict.outcome.is_none_or(|o| o.passes()));
    }

    // Tightening the hop cap below the exact 8-hop cross-row path must reject natively.
    {
        let rules = dir.join("constraints.tcl");
        let original = std::fs::read_to_string(&rules).unwrap();
        std::fs::write(
            &rules,
            original.replace("RT_MAX_HOP_COUNT 12", "RT_MAX_HOP_COUNT 6"),
        )
        .unwrap();
        let tight_out = tempfile::tempdir().unwrap();
        let err = physical::build_archive(
            &dir.join("design.v"),
            tight_out.path(),
            ConstraintMode::Strict,
            false,
        )
        .err()
        .expect("hop cap 6 below 8-hop diameter must reject");
        assert!(format!("{err:#}").contains("exceeding 6"), "{err:#}");
        std::fs::write(&rules, original).unwrap();
    }

    let fold = cx.get::<LatencyFold>(Whole).unwrap();
    assert_eq!(fold.domains.len() as u64, PLANES);
    let archive_latency = built.archive_latency.as_ref().expect("archive latency");
    assert_eq!(archive_latency.domains.len() as u64, PLANES);
    for (domain, archived) in fold.domains.iter().zip(&archive_latency.domains) {
        assert_eq!(domain.way, Way::Certified, "{}", domain.scope);
        let result = domain.domain.as_ref().expect("certified domain");
        assert_unstated(MINIMAL, result);
        assert_unstated(MINIMAL, archived);
    }
}

fn assert_unstated(dims: Dims, domain: &fabric_model::latency::LatencyDomain) {
    use fabric_model::latency::LatencyState;
    let leaves = dims.rows * dims.leaf_racks;
    let terminals = dims.rows * dims.racks * TRAYS;
    assert_eq!(domain.state, LatencyState::Unknown, "{}", domain.domain);
    assert!(!domain.exact);
    assert_eq!(domain.worst_half_ps, 0);
    let instances = |term: &str, component: &str| -> u64 {
        domain
            .unstated
            .iter()
            .find(|u| u.term == term && u.component.ends_with(component))
            .unwrap_or_else(|| panic!("no unstated {component} {term}: {:?}", domain.unstated))
            .instances
    };
    assert_eq!(instances("internal_latency", "compute_panel.v1"), terminals);
    assert_eq!(instances("internal_latency", "leaf_panel.v1"), terminals);
    assert_eq!(
        instances("propagation_delay", "fiber.v1"),
        terminals + leaves * dims.uplinks
    );
    assert_eq!(
        instances("forwarding_latency", "leaf.v1 mode eth400"),
        leaves
    );
    assert_eq!(
        instances("forwarding_latency", "spine.v1 mode eth400"),
        dims.spines
    );
    assert_eq!(domain.unstated.len(), 5, "{:?}", domain.unstated);
    let spread = domain.path_spread.as_ref().expect("a path spread");
    assert_eq!(spread.state, LatencyState::Unknown);
    assert_eq!(spread.unstated, domain.unstated);
}

fn the_full_latency_fold() {
    dimensions();
    let (_base, dir) = staged_with_overlay(FULL);
    let project = Project::load(&dir.join("design.v")).unwrap();
    let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
    let blocks = elaborator()
        .elaborate_blocks(&project, &Default::default())
        .unwrap();
    let scoped = scoped::evaluate(&project, &blocks).unwrap();
    let cx = BuildCx::new(&blocks, &registry)
        .unwrap()
        .with_scoped(&scoped);
    let fold = cx.get::<LatencyFold>(Whole).unwrap();
    assert_eq!(fold.domains.len() as u64, PLANES);
    for domain in &fold.domains {
        assert_eq!(domain.way, Way::Certified, "{}", domain.scope);
        let result = domain.domain.as_ref().expect("a certified domain");
        assert_unstated(FULL, result);
        assert_eq!(
            result.terminals,
            FULL.rows * FULL.racks * TRAYS,
            "{}",
            domain.scope
        );
    }
}

#[test]
fn the_full_200mw_latency_fold_is_certified_on_the_term_track_alone() {
    let name = "the_full_200mw_latency_fold_is_certified_on_the_term_track_alone";
    let Some(cost) = isolated::run(name, the_full_latency_fold) else {
        return;
    };
    eprintln!(
        "hop_200mw latency: {:.1} s, peak {} MiB (bounds {LATENCY_SECONDS} s, {LATENCY_MIB} MiB)",
        cost.seconds, cost.peak_mib
    );
    assert!(cost.seconds < LATENCY_SECONDS, "took {:.1} s", cost.seconds);
    assert!(
        cost.peak_mib < LATENCY_MIB,
        "peaked at {} MiB",
        cost.peak_mib
    );
}

fn the_full_skeleton_and_hops() {
    dimensions();
    let (_base, dir) = staged_with_overlay(FULL);
    let project = Project::load(&dir.join("design.v")).unwrap();
    let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
    let blocks = elaborator()
        .elaborate_blocks(&project, &Default::default())
        .unwrap();
    let scoped = scoped::evaluate(&project, &blocks).unwrap();
    let cx = BuildCx::new(&blocks, &registry)
        .unwrap()
        .with_scoped(&scoped);

    let skeleton = cx.get::<Skeleton>(Whole).unwrap();
    assert!(skeleton.unsupported.is_none(), "{:?}", skeleton.unsupported);
    let stats = &skeleton.stats;
    eprintln!("hop_200mw: skeleton {stats:?}");
    assert_skeleton_counts(
        FULL,
        Counted {
            components: stats.components,
            hubs: stats.hubs,
            classes: stats.classes,
            groups: stats.groups,
            terminals: stats.terminals,
            intervals: stats.intervals,
            lanes: stats.lanes,
        },
    );

    let set = cx.get::<Domains>(Whole).unwrap();
    let checked = cx.get::<HopCheck>(Whole).unwrap();
    assert!(checked.unsupported.is_none(), "{:?}", checked.unsupported);
    assert_eq!(
        set.classes.iter().map(|class| class.count).sum::<u128>(),
        u128::from(PLANES)
    );
    assert_eq!(checked.verdicts.len() as u64, PLANES);
    for verdict in &checked.verdicts {
        assert!(
            matches!(verdict.how, hop_bound::How::Certified),
            "{}: not certified",
            verdict.scope
        );
        assert!(
            verdict.outcome.is_none_or(|o| o.passes()),
            "{}: {:?}",
            verdict.scope,
            verdict.outcome
        );
    }
}

#[test]
fn the_full_200mw_skeleton_and_hop_bound_hold_on_the_term_track_alone() {
    let name = "the_full_200mw_skeleton_and_hop_bound_hold_on_the_term_track_alone";
    let Some(cost) = isolated::run(name, the_full_skeleton_and_hops) else {
        return;
    };
    eprintln!(
        "hop_200mw: {:.1} s, peak {} MiB (bounds {SECONDS} s, {MIB} MiB)",
        cost.seconds, cost.peak_mib
    );
    assert!(
        cost.seconds < SECONDS,
        "took {:.1} s (bound {SECONDS} s)",
        cost.seconds
    );
    assert!(
        cost.peak_mib < MIB,
        "peaked at {} MiB (bound {MIB} MiB)",
        cost.peak_mib
    );
}

fn minimal_copy() -> (tempfile::TempDir, MinimalBuild) {
    dimensions();
    let (base, dir) = staged_with_overlay(MINIMAL);
    let built =
        build_minimal(&dir.join("design.v")).unwrap_or_else(|e| panic!("200mw minimal: {e}"));
    (base, built)
}

#[test]
fn the_local_skeleton_of_every_term_equals_the_flat_contraction_in_each_of_its_placements() {
    let (_base, built) = minimal_copy();
    let cx = built.cx();
    let placed = per_term::placements(&cx);
    let (local, by_term) =
        per_term::local_closed(&cx, &placed, false).unwrap_or_else(|e| panic!("{e}"));
    let flat = per_term::flat_of_copy(&cx, &placed, &built.flat).unwrap_or_else(|e| panic!("{e}"));
    eprintln!("hop_200mw per term: closed by term {by_term:?}");
    let diffs = per_term::differences(&local, &flat.closed);
    assert!(
        diffs.is_empty(),
        "{} differences, first: {:#?}",
        diffs.len(),
        &diffs[..diffs.len().min(8)]
    );
    assert!(by_term.len() >= 2, "{by_term:?}");
    assert!(!local.pairs.is_empty() && !local.terminals.is_empty());
    let mut fewer = local.clone();
    let key = fewer.pairs.keys().next().cloned().unwrap();
    *fewer.pairs.get_mut(&key).unwrap() -= 1;
    assert!(per_term::differences(&fewer, &flat.closed)
        .iter()
        .any(|d| d.starts_with("chains ")));
    let mut more = local.clone();
    *more.terminals.values_mut().next().unwrap() += 1;
    assert!(per_term::differences(&more, &flat.closed)
        .iter()
        .any(|d| d.starts_with("terminals ")));
}

#[test]
fn the_gluing_of_local_skeletons_across_a_boundary_equals_the_flat_contraction() {
    let (_base, built) = minimal_copy();
    let cx = built.cx();
    let placed = per_term::placements(&cx);
    let (local, _) = per_term::local_closed(&cx, &placed, true).unwrap_or_else(|e| panic!("{e}"));
    let flat = per_term::flat_of_copy(&cx, &placed, &built.flat).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        flat.hub_hub_hops.keys().copied().collect::<Vec<_>>(),
        vec![3],
        "{:?}",
        flat.hub_hub_hops
    );
    assert_eq!(
        flat.hub_terminal_hops.keys().copied().collect::<Vec<_>>(),
        vec![2],
        "{:?}",
        flat.hub_terminal_hops
    );
    assert!(per_term::differences(&local, &flat.closed).is_empty());
    let counts = per_term::placement_counts(&placed);
    for term in cx.ids().keys() {
        let runs = cx
            .get::<fabric_engine::build::hop_runs::HopRuns>(term)
            .unwrap();
        if runs.class_runs.is_empty() {
            continue;
        }
        for cell in 0..cx.ids().block(term).cells.len() {
            let child = cx
                .ids()
                .child(term, fabric_engine::build::ids::LocalCell(cell as u32));
            assert!(
                counts[&child] >= 2 || counts[&term] == 1,
                "{} places {} once",
                cx.ids().name(term),
                cx.ids().name(child)
            );
        }
    }
}

#[test]
fn relocated_stock_plane_terminals_keep_exact_domain_order_with_sources_retired() {
    use fabric_engine::{
        build::domains::{domain_member_prefix, domain_summaries},
        model_store,
    };
    use std::fs;

    let (inputs, dir) = staged_with_overlay(MINIMAL);
    let manifest = dir.join("design.json");
    let rules = dir.join("constraints.tcl");
    let stock = fs::read_to_string(&rules).unwrap();
    let cap = "set_property RT_MAX_LATENCY_PS 30000000 [get_domains plane$p]";
    let stock = stock
        .lines()
        .filter(|line| {
            !line.contains("RT_MAX_HOP_COUNT") && !line.contains("RT_MAX_LATENCY_PATH_SPREAD")
        })
        .map(|line| format!("{line}\n"))
        .collect::<String>();
    fs::write(&rules, &stock).unwrap();
    let control_dir = tempfile::tempdir().unwrap();
    let control_built =
        physical::build_archive(&manifest, control_dir.path(), ConstraintMode::Warn, false)
            .unwrap();
    let (_, control_db) = physical::open_archive(control_dir.path()).unwrap();
    let control_fabric = physical::load_primary(&control_db)
        .unwrap()
        .fabric()
        .unwrap();
    let control_latency = control_built.checks.latency.expect("control latency");

    let own = "foreach p [array names pins] {lappend pins($p) {*}[get_pins [format {%s/uplink[%d]} $computer $p]]}";
    assert_eq!(stock.matches(own).count(), 1);
    let edited = stock.replace(
        own,
        "foreach p [array names pins] {\n            if {$p != 0 || $t != 0} {lappend pins($p) {*}[get_pins [format {%s/uplink[%d]} $computer $p]]}\n        }",
    );
    let anchor =
        "            set_property RT_REACHABILITY_TERMINALS $pieces($p) [get_domains plane$p]";
    let at = edited.rfind(anchor).unwrap();
    let verbatim = r#"            if {$p == 0} {
                set own {}
                for {set r 0} {$r < 2} {incr r} {
                    for {set k 0} {$k < 3} {incr k} {
                        lappend own {*}[get_pins [format {rows[%d]/row/racks[%d]/unit/computers[0]/unit/uplink[0]} $r $k]]
                    }
                }
                set_property RT_REACHABILITY_TERMINALS [list {*}$pieces($p) {*}$own] [get_domains plane$p]
            } else {
                set_property RT_REACHABILITY_TERMINALS $pieces($p) [get_domains plane$p]
            }"#;
    let moved = format!(
        "{}{}{}",
        &edited[..at],
        verbatim,
        &edited[at + anchor.len()..]
    );

    let output = tempfile::tempdir().unwrap();
    fs::write(&rules, moved.replace(cap, "")).unwrap();
    let flat_before = model_store::flat_expansions_on_this_thread();
    let uncapped_dir = output.path().join("uncapped");
    let uncapped =
        physical::build_archive(&manifest, &uncapped_dir, ConstraintMode::Warn, false).unwrap();
    assert!(uncapped.checks.latency.is_none());
    assert!(uncapped.checks.report.passed());

    fs::write(&rules, &moved).unwrap();
    let base_archive = output.path().join("base");
    let sealed =
        physical::build_archive(&manifest, &base_archive, ConstraintMode::Warn, false).unwrap();
    let base_latency = sealed.checks.latency.clone().expect("moved latency");
    for (actual, old) in base_latency.domains.iter().zip(&control_latency.domains) {
        assert_eq!(actual.terminals, 48);
        assert_eq!(actual.classes, old.classes);
        assert_eq!(actual.unstated, old.unstated);
    }
    let replay_archive = output.path().join("replayed");
    let replay_seal = physical::rebuild_matching(
        &manifest,
        &replay_archive,
        ConstraintMode::Warn,
        &sealed.seal,
    )
    .unwrap();
    assert_eq!(
        sealed.seal.to_json().unwrap(),
        replay_seal.to_json().unwrap()
    );
    assert_eq!(
        fs::read(base_archive.join(model_store::MODEL_FILE)).unwrap(),
        fs::read(replay_archive.join(model_store::MODEL_FILE)).unwrap()
    );
    assert_eq!(model_store::flat_expansions_on_this_thread(), flat_before);

    let original = "lappend own {*}[get_pins [format {rows[%d]/row/racks[%d]/unit/computers[0]/unit/uplink[0]} $r $k]]";
    assert_eq!(moved.matches(original).count(), 1);
    let also_listed = original.replace("computers[0]", "computers[1]");
    let redundant = moved.replace(original, &format!("{original}\n{also_listed}"));
    fs::write(&rules, redundant).unwrap();
    let flat_before = model_store::flat_expansions_on_this_thread();
    let union_archive = output.path().join("union");
    let union_built =
        physical::build_archive(&manifest, &union_archive, ConstraintMode::Warn, false).unwrap();
    let union_latency = union_built.checks.latency.expect("union latency");
    assert_eq!(model_store::flat_expansions_on_this_thread(), flat_before);

    inputs.close().unwrap();
    let saved = [
        (&base_archive, base_latency),
        (&union_archive, union_latency),
    ];
    for (archive_dir, latency) in saved {
        let (_, db) = physical::open_archive(archive_dir).unwrap();
        let stored = physical::load_primary(&db).unwrap();
        assert_eq!(stored.latency_bounds().unwrap(), Some(latency));
        let expanded = stored.fabric().unwrap();
        assert_eq!(
            expanded.required_reachability_domains,
            control_fabric.required_reachability_domains
        );
        for declaration in domain_summaries(&stored.model, &stored.model).unwrap() {
            assert_eq!((declaration.count, declaration.members), (1, 48));
            let mut expected =
                control_fabric.required_reachability_domains[&declaration.first_key].clone();
            expected.sort_by(|a, b| fabric_model::path_order::compare_paths(a, b));
            assert_eq!(
                domain_member_prefix(&stored.model, declaration.class, 0, 48).unwrap(),
                expected
            );
        }
    }
}

#[test]
fn packet_switch_terminals_beside_logical_nvlink_keep_exact_report() {
    use fabric_engine::model_store;
    use fabric_model::normalized::Table;
    use std::fs;

    let (inputs, dir) = staged_with_overlay(MINIMAL);
    let manifest = dir.join("design.json");
    let rules = dir.join("constraints.tcl");
    let stock = fs::read_to_string(&rules).unwrap();
    let stock = stock
        .lines()
        .filter(|line| !line.contains("RT_MAX_HOP_COUNT") && !line.contains("RT_MAX_LATENCY"))
        .map(|line| format!("{line}\n"))
        .collect::<String>();
    let anchor =
        "            set_property RT_REACHABILITY_TERMINALS $pieces($p) [get_domains plane$p]";
    let at = stock.rfind(anchor).unwrap();
    let side = "rows[0]/row/leaf_planes[0]/plane/leaf_racks[0]/unit/leaf/p[0]";
    let mixed = |side: &str| {
        let changed = format!(
            "            if {{$p == 0}} {{\n\
                 set members [list {{*}}$pieces($p) {{*}}[get_pins {{{side}}}]]\n\
                 set_property RT_REACHABILITY_TERMINALS $members [get_domains plane$p]\n\
             }} else {{\n\
                 set_property RT_REACHABILITY_TERMINALS $pieces($p) [get_domains plane$p]\n\
             }}"
        );
        format!("{}{}{}", &stock[..at], changed, &stock[at + anchor.len()..])
    };
    fs::write(&rules, mixed(side)).unwrap();

    let output = tempfile::tempdir().unwrap();
    let flat_before = model_store::flat_expansions_on_this_thread();
    let base_archive = output.path().join("base");
    let sealed =
        physical::build_archive(&manifest, &base_archive, ConstraintMode::Warn, false).unwrap();
    assert!(sealed.checks.report.passed());
    let replay_archive = output.path().join("replayed");
    let replay_seal = physical::rebuild_matching(
        &manifest,
        &replay_archive,
        ConstraintMode::Warn,
        &sealed.seal,
    )
    .unwrap();
    assert_eq!(
        sealed.seal.to_json().unwrap(),
        replay_seal.to_json().unwrap()
    );
    assert_eq!(
        fs::read(base_archive.join(model_store::MODEL_FILE)).unwrap(),
        fs::read(replay_archive.join(model_store::MODEL_FILE)).unwrap()
    );
    assert_eq!(model_store::flat_expansions_on_this_thread(), flat_before);

    let cap = "set_property RT_MAX_LATENCY_PS 30000000 [get_domains plane0]";
    let capped = mixed(side);
    let selected = "set_property RT_REACHABILITY_TERMINALS $members [get_domains plane$p]";
    assert_eq!(capped.matches(selected).count(), 1);
    let capped = capped.replace(selected, &format!("{selected}\n{cap}"));
    fs::write(&rules, &capped).unwrap();
    let flat_before = model_store::flat_expansions_on_this_thread();
    let capped_archive = output.path().join("capped");
    let capped_built =
        physical::build_archive(&manifest, &capped_archive, ConstraintMode::Warn, false).unwrap();
    let latency = capped_built.checks.latency.clone().expect("capped latency");
    assert_eq!(latency.domains[0].terminals, 49);
    assert_eq!(latency.domains[0].worst_ps, 0);
    assert!(!latency.domains[0].exact);
    assert!(!latency.domains[0].unstated.is_empty());
    let replay_archive = output.path().join("capped-replay");
    let replay_seal = physical::rebuild_matching(
        &manifest,
        &replay_archive,
        ConstraintMode::Warn,
        &capped_built.seal,
    )
    .unwrap();
    assert_eq!(
        capped_built.seal.to_json().unwrap(),
        replay_seal.to_json().unwrap()
    );
    assert_eq!(
        fs::read(capped_archive.join(model_store::MODEL_FILE)).unwrap(),
        fs::read(replay_archive.join(model_store::MODEL_FILE)).unwrap()
    );
    assert_eq!(model_store::flat_expansions_on_this_thread(), flat_before);

    let wrong_plane = side.replace("leaf_planes[0]", "leaf_planes[1]");
    assert_ne!(wrong_plane, side);
    fs::write(&rules, mixed(&wrong_plane)).unwrap();
    let wrong_archive = output.path().join("wrong");
    let wrong = physical::build_archive(&manifest, &wrong_archive, ConstraintMode::Warn, false)
        .err()
        .expect("the other plane cannot reach the selected plane's NICs");
    let expected_error = format!("{wrong:#}");
    assert!(
        expected_error.contains("are unreachable"),
        "{expected_error}"
    );

    inputs.close().unwrap();
    let (_, capped_conn) = physical::open_archive(&capped_archive).unwrap();
    assert_eq!(
        physical::load_primary(&capped_conn)
            .unwrap()
            .latency_bounds()
            .unwrap(),
        Some(latency)
    );
    let (_, base_conn) = physical::open_archive(&base_archive).unwrap();
    let stored = physical::load_for_graph(&base_conn).unwrap();
    let expanded = stored.fabric().unwrap();
    let sizes = expanded
        .required_reachability_domains
        .values()
        .map(Vec::len)
        .collect::<Vec<_>>();
    assert_eq!(sizes, [49, 48]);
    let logical_links = expanded
        .internal_topology
        .as_ref()
        .unwrap()
        .logical_links
        .len() as u128;
    assert!(logical_links > 0);
    let logical_population: u128 = stored
        .model
        .rows
        .keys()
        .filter(|key| key.table == Table::TopoLogicalLinks)
        .map(|key| stored.model.placement_counts[&key.term])
        .sum();
    assert_eq!(logical_population, logical_links);
}
