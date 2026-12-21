#![cfg(feature = "verilog")]
//! The named-200MW hyperscale halls (intent and structure, standard and planar) are verified by
//! analysis, not by comparison with a saved expansion (RT-ARCH-809), plus the full-scale boundary
//! of the 2GW design (its flat instance count is a closed formula of the dimensions).
//!
//! A hall is `ROWS` rows of `RACKS` NVL72 compute racks (eight 72-GPU computers and eight NVSwitch
//! trays each), `LEAF_RACKS` leaf racks per row and plane, and `SPINES` spine racks per plane.
//! The expected wiring is written below as formulas of those parameters: the computer NIC `p` of
//! row ordinal `o = rack*8 + tray` goes through a patch cable, the compute panel, a trunk and the
//! leaf panel to leaf `o % LEAF_RACKS` of its plane, port `o / LEAF_RACKS`; leaf `g` uplink `u`
//! goes to spine `(g + u) % SPINES` of its plane; GPU `v/8` link `v%8` of tray `t` is cabled to
//! NVSwitch tray `v%8`, port `t*72 + v/8`. The panel faces follow the authored decimal-text order
//! (rack 10 sorts before rack 2). The product's own analyses then check the build: cable chains
//! through the panels, `validate_materialized`, the plane reachability domains and the graph's
//! distances between NICs against hops over the formula graph.
//! `small_halls_satisfy_the_formulas_and_reject_wrong_designs` builds every named design at small
//! authored dimensions and shows that wrong designs fail; the full-population tests run the same
//! analysis on the complete halls. Full-population runs: use --release.
#[path = "support/hyperscale_closed_form.rs"]
mod closed_form;
#[path = "support/hyperscale_200mw_design_rows.rs"]
mod full_200mw_rows_by_formula;
#[path = "support/hyperscale_2gw_handoff.rs"]
mod full_2gw_handoff;
#[path = "support/hyperscale_2gw_design_rows.rs"]
mod full_2gw_rows_by_formula;
#[path = "support/isolated.rs"]
mod isolated;
#[path = "support/hyperscale_2gw_terms.rs"]
#[allow(dead_code)]
mod terms_2gw;
use fabric_model::FabricDef;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::{fs, path::PathBuf, time::Instant};

include!("support/topology_analysis.rs");
use topo::*;
include!("support/wired_design.rs");
#[path = "support/hyperscale_200mw_flat.rs"]
mod flat;
#[path = "support/hyperscale_200mw_formulas.rs"]
mod formulas;
#[path = "support/hyperscale_200mw_terms.rs"]
mod terms;
use flat::*;
use formulas::*;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Copy a project with flattened libraries to a temporary directory, optionally
/// overriding parameters, and build its physical archive through the real elaborator.
fn compile_archive(
    project: &str,
    parameters: Option<Value>,
) -> anyhow::Result<(
    tempfile::TempDir,
    tempfile::TempDir,
    fabric_engine::model_store::physical::BuiltArchive,
)> {
    let dir = flat::stage(project, parameters);
    let archive = tempfile::tempdir()?;
    let started = Instant::now();
    let result = fabric_engine::model_store::physical::build_archive(
        &dir.path().join("design.v"),
        archive.path(),
        Default::default(),
        false,
    );
    eprintln!(
        "native {project} seconds={:.2} ok={}",
        started.elapsed().as_secs_f64(),
        result.is_ok()
    );
    result.map(|built| (dir, archive, built))
}

/// The hall: build archive, verify expanded fabric & disclosures, rebuild-match and verify again.
fn verify(
    h: &Hs,
    source_dir: &tempfile::TempDir,
    archive: &tempfile::TempDir,
    built: &fabric_engine::model_store::physical::BuiltArchive,
) -> FabricDef {
    use fabric_engine::model_store::physical;
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    let disclosures = stored.disclosures().unwrap();
    let fabric = stored.fabric().unwrap();
    assert_model(h, &fabric);
    assert!(disclosures.power_budgets.is_empty());
    assert!(disclosures.isolation_findings.is_empty());
    let started = Instant::now();
    let replay = tempfile::tempdir().unwrap();
    let rebuilt = physical::rebuild_matching(
        &source_dir.path().join("design.v"),
        replay.path(),
        Default::default(),
        &built.seal,
    )
    .unwrap();
    assert_eq!(rebuilt, built.seal);
    eprintln!(
        "rebuild_matching {} seconds={:.2}",
        h.project,
        started.elapsed().as_secs_f64()
    );
    let (_, reopened_db) = physical::open_archive(replay.path()).unwrap();
    let reopened = physical::load_primary(&reopened_db)
        .unwrap()
        .fabric()
        .unwrap();
    assert_model(h, &reopened);
    fabric
}

/// The four full named-200MW designs are built by the term track alone and asserted on the term
/// model of the build (RT-ARCH-814 step 7z): one flat build costs about 15 GB and tens of minutes,
/// so no test here compiles flat. Every flat assertion has a term counterpart, in the table of the
/// ticket's "Step 7z result": counts, endpoints, cables and domains (`term_violations`); the NVLink
/// incidences, GPU-owned boundaries, NVSwitch forwarding and the per-device parts of the inventory
/// (`unit_violations`, over every unit with the racks each covers); the rack positions at the
/// authored pitch (`frame_violations`); the plane scopes and ordinals (`term_violations`); the
/// distances between the sampled NICs (`composed_distance_violations`, from the hop skeleton) and
/// the design rows by formula; `validate_materialized` (the root report of the ladder and
/// `root_violations`); `model.sqlite` archive round trip and the formulas again on the loaded
/// model; and the rejection of the other original's formulas.
///
/// Plain tests of the normal suite, each in a process of its own.
/// RT-ARCH-1023, law 3 of the stored-graph reader on a full-size model: with the chains stored,
/// every fallback counter of the adapter is 0, no term lists a link, and the real vertices summed
/// over the placements of the terms equal the vertex counts the model states; until the chains are
/// stored the reader refuses by name, and that is what is asserted (never "no chains").
fn reader_law(design: &str, stored: &fabric_engine::model_store::StoredModel) {
    reader_law_of(design, &stored.model, &stored.graph);
}

fn saved_reader_law(
    design: &str,
    model: &fabric_model::normalized::Model,
    path: &std::path::Path,
    seal: &fabric_engine::model_store::Seal,
) -> anyhow::Result<()> {
    let db = fabric_engine::model_store::physical::open_sealed(path, seal)?;
    let stored = fabric_engine::model_store::physical::load_for_graph(&db)?;
    reader_law_of(design, model, &stored.graph);
    Ok(())
}

fn reader_law_of(
    design: &str,
    model: &fabric_model::normalized::Model,
    graph: &fabric_engine::term_graph::TermGraphs,
) {
    use fabric_engine::term_graph::local_graph::LocalGraphs;
    use fabric_engine::term_graph::Val;
    let started = Instant::now();
    let g = match LocalGraphs::from_physical_model(model, graph) {
        Err(error) => {
            let words = format!("{error:#}");
            assert!(
                words.contains("chains are not stored yet: RT-ARCH-1008"),
                "{design}: the reader refused with other words: {words}"
            );
            eprintln!("reader law {design}: refused by name: {words}");
            return;
        }
        Ok(g) => g,
    };
    for (name, count) in g.counters() {
        assert_eq!(count, 0, "{design}: {name} must be zero");
    }
    let mut vertices = 0u128;
    for (key, placements) in &model.placement_counts {
        if let Some(&t) = g.ids.get(&i64::from(key.0)) {
            vertices += placements * u128::from(g.own_vertices[t]);
        }
    }
    let stated: u128 = graph
        .rows("tg_count")
        .iter()
        .filter(|r| r[0] == Val::Int(i64::from(model.root.0)))
        .filter(|r| matches!(&r[1], Val::Text(w) if w == "vertex.port" || w == "vertex.forwarding"))
        .map(|r| match &r[3] {
            Val::Int(n) => *n as u128,
            _ => 0,
        })
        .sum();
    assert_eq!(vertices, stated, "{design}: real vertices by placements");
    let proxies: Vec<u32> = (0..g.terms.len())
        .map(|t| g.terms[t].vertices - g.own_vertices[t])
        .collect();
    let largest_box = g
        .groups
        .iter()
        .flatten()
        .map(|b| b.n.iter().map(|&n| u64::from(n)).product::<u64>() * u64::from(b.np))
        .max()
        .unwrap_or(0);
    eprintln!(
        "reader law {design}: {} terms, proxy vertices per term max {} total {}, largest box {largest_box}, counters {:?}, {:.1} s",
        g.terms.len(),
        proxies.iter().max().copied().unwrap_or(0),
        proxies.iter().map(|&p| u64::from(p)).sum::<u64>(),
        g.counters(),
        started.elapsed().as_secs_f64()
    );
}

fn build_without_placement_expansion<T>(
    name: &str,
    build: impl FnOnce() -> anyhow::Result<T>,
) -> T {
    use fabric_engine::{
        build::{bandwidth, expand},
        model_store::flat_expansions_started,
    };
    let expansions = flat_expansions_started();
    let listings = expand::placement_listings_in_process();
    bandwidth::reset_listed();
    let built =
        build().unwrap_or_else(|error| panic!("{name}: the build does not complete: {error:#}"));
    let measured = (
        flat_expansions_started() - expansions,
        expand::placement_listings_in_process() - listings,
        bandwidth::placements_listed(),
        bandwidth::placements_enumerated(),
    );
    assert_eq!(measured, (0, 0, 0, 0), "{name} expanded the physical model");
    eprintln!("normalized build {name}: flat expansions, whole-model listings, bandwidth listings and enumerated placements = {measured:?}");
    built
}

fn full_200mw_assertions(h: Hs) {
    use fabric_engine::build::outcome::Outcome;
    use fabric_engine::model_store::physical;
    let design = root()
        .join("examples/designs")
        .join(h.project)
        .join("design.v");
    let project = fabric_verilog::project::Project::load(&design).unwrap();
    let project_root = project.root.clone();
    let directory = tempfile::tempdir().unwrap();
    let started = Instant::now();
    let sealed = build_without_placement_expansion(h.project, || {
        physical::build_archive(&design, directory.path(), Default::default(), false)
    });
    eprintln!(
        "full 200MW {} physical::build_archive {:.1} s",
        h.project,
        started.elapsed().as_secs_f64()
    );
    let (open_seal, db) = physical::open_archive(directory.path()).unwrap();
    assert_eq!(open_seal.model_id, sealed.seal.model_id);
    let loaded = physical::load_for_graph(&db).unwrap();
    reader_law(h.project, &loaded);
    assert!(sealed.checks.report.passed(), "{}", h.project);
    assert!(
        fabric_engine::build::fixed_routes_terms::stored_findings(&loaded.model)
            .unwrap()
            .is_none(),
        "{}: the build stored fixed routes",
        h.project
    );
    let (all, covered, structure_of_intent, checks) = terms::on_terms(&design, |cx, model| {
        let started = Instant::now();
        let fact = fabric_engine::build::fixed_routes_terms::stored_fact(cx, model).unwrap();
        eprintln!(
            "full 200MW {} fixed routes (stored_fact) {:.3} s, splits 0 (none authored)",
            h.project,
            started.elapsed().as_secs_f64()
        );
        assert!(fact.is_none(), "{}: fixed routes derived", h.project);
        let portable =
            fabric_engine::build::term_build::portable_cells(&project_root, model.clone()).unwrap();
        if portable != loaded.model {
            let different_slot = portable.cells.iter().find_map(|(term, cells)| {
                cells
                    .iter()
                    .zip(loaded.model.cells.get(term)?)
                    .enumerate()
                    .find_map(|(slot, (lowered, stored))| {
                        (lowered != stored).then_some((term, slot, lowered, stored))
                    })
            });
            let different_row = portable
                .rows
                .iter()
                .find(|(key, row)| loaded.model.rows.get(*key) != Some(row));
            panic!(
                "{}: the lowered model is not the built one; first changed cell slot: {different_slot:?}; first changed row: {different_row:?}",
                h.project
            );
        }
        let checks = fabric_engine::build::uncomposed::checks(
            cx,
            &project,
            cx.scoped().expect("scoped evaluation"),
            model,
            cx.design().tree.flat_instances(),
            Default::default(),
        )
        .unwrap();
        let mut all = terms::more_violations(&h, cx, model);
        all.push(("terms", terms::term_violations(&h, cx, model)));
        let covered = terms::unit_violations(&h, cx, model).1;
        let other = Hs {
            panel_u: if h.panel_u.is_some() { None } else { Some(32) },
            plane_ordinals: !h.plane_ordinals,
            ..h
        };
        let structure_of_intent = terms::term_violations(&other, cx, model);
        let unplaced = if h.project == "hyperscale-200mw-structure" {
            h.rows * h.racks
        } else {
            0
        };
        full_200mw_rows_by_formula::assert_full_200mw_rows(
            cx,
            model,
            &checks.design,
            h.project,
            (h.rows, h.racks, h.nics),
            unplaced,
        );
        (all, covered, structure_of_intent, checks)
    })
    .unwrap();
    let decided = |name: &str, outcome: &Outcome| {
        assert!(
            matches!(outcome, Outcome::Passed | Outcome::NotApplicable(_)),
            "{} {name}: {outcome:?}",
            h.project
        );
    };
    for (name, outcome) in &checks.root.obligations {
        decided(name, outcome);
    }
    for (row, name, outcome) in &checks.persisted.rows {
        decided(&format!("persisted {row} {name}"), outcome);
    }
    for (name, outcome) in &checks.invariants {
        decided(name, outcome);
    }
    decided("conductor", &checks.conductor);
    for row in [17, 30] {
        assert!(
            matches!(checks.persisted.outcome(row), Outcome::NotApplicable(_)),
            "{} persisted row {row}: {:?}",
            h.project,
            checks.persisted.outcome(row)
        );
    }
    for (name, violations) in &all {
        assert!(
            violations.is_empty(),
            "{} {name}: {:#?}",
            h.project,
            &violations[..violations.len().min(4)]
        );
    }
    assert_eq!(covered.compute, (h.rows * h.racks) as u128);
    assert_eq!(covered.leaf, (h.rows * h.nics * h.leaf_racks) as u128);
    assert_eq!(covered.spine, (h.nics * h.spines) as u128);
    assert!(
        structure_of_intent.iter().any(|w| w.contains("panel unit"))
            && structure_of_intent
                .iter()
                .any(|w| w.contains("plane ordinal")),
        "{}: {structure_of_intent:#?}",
        h.project
    );
    let report = fabric_verify::design_validation::composed_design_report(
        &checks.design,
        &sealed.checks.producer,
    )
    .unwrap();
    assert!(report.checks_passed(), "{}", h.project);
    physical::replay_authored_clauses(&db).unwrap();
    assert_eq!(loaded.instances, sealed.checks.instances, "{}", h.project);
    eprintln!(
        "full 200MW {}: units {covered:?}, {:.1} s",
        h.project,
        started.elapsed().as_secs_f64()
    );
}

/// The bounds of the four tests. Measured (each in a process of its own): workstation, test
/// profile, the four at once: 10.9 to 14.9 s, 825 to 927 MiB; engine suite on tinkara (4dcc0ea9):
/// 16.8, 17.8, 23.5 and 24.0 s, 739 to 867 MiB. Seconds: 120 (the 60 of the first bound was 2.5 times
/// slowest suite run, 24.0 s); mebibytes: 1.5 times the highest peak (927),
/// rounded up to 256. The ticket's "Step 7z result" has the figures. The build runs on every
/// core, so the thread's CPU time is no measure of it.
// Seconds, RT-ARCH-915: 4 x 43.3 s (tinkara, in the suite of da70ffdd) and 1.6 x 69.5 s (epyc, in the
// suite of e56d8716) = 173.2 s, rounded up: the bound holds on the slower node under load.
const MW200_SECONDS: f64 = 200.0;
const MW200_MIB: u64 = 1536;

fn bounded_200mw(test: &'static str, h: Hs) {
    let Some(cost) = isolated::run(test, move || full_200mw_assertions(h)) else {
        return;
    };
    isolated::log_at_exit(&format!(
        "full 200MW {test}: {:.1} s, peak {} MiB",
        cost.seconds, cost.peak_mib
    ));
    assert!(
        cost.seconds < MW200_SECONDS,
        "{} took {:.1} s (bound {MW200_SECONDS} s)",
        h.project,
        cost.seconds
    );
    assert!(
        cost.peak_mib < MW200_MIB,
        "{} peaked at {} MiB (bound {MW200_MIB} MiB)",
        h.project,
        cost.peak_mib
    );
}

#[test]
fn hyperscale_200mw_intent_matches_complete_original() {
    bounded_200mw(
        "hyperscale_200mw_intent_matches_complete_original",
        MW200_INTENT,
    );
}

#[test]
fn hyperscale_200mw_structure_is_an_independent_original() {
    // The hand-authored structure is a design of its own: it differs from the intent in that its
    // compute panel has no authored rack unit (checked by `panel_u`); the intent's formulas are
    // rejected for it (inside the assertions).
    bounded_200mw(
        "hyperscale_200mw_structure_is_an_independent_original",
        MW200_STRUCTURE,
    );
}

#[test]
fn hyperscale_200mw_planar_intent_matches_complete_original() {
    bounded_200mw(
        "hyperscale_200mw_planar_intent_matches_complete_original",
        PLANAR_INTENT,
    );
}

#[test]
fn hyperscale_200mw_planar_structure_matches_complete_original() {
    bounded_200mw(
        "hyperscale_200mw_planar_structure_matches_complete_original",
        PLANAR_STRUCTURE,
    );
}

// ---------------------------------------------------------------------------------------------
// Small halls: every named design at small authored dimensions, with the mutation controls.

fn small(h: &Hs) -> Hs {
    Hs {
        rows: 2,
        racks: 3,
        leaf_racks: 2,
        spines: 4,
        ..*h
    }
}

fn small_parameters(h: &Hs) -> Value {
    serde_json::json!({"ROWS": h.rows, "RACKS": h.racks, "LEAF_RACKS": h.leaf_racks,
        "UPLINKS": UPLINKS, "SPINES": h.spines})
}

/// Deliberately wrong halls: each must be flagged by the analyses.
fn mutations_are_rejected(h: &Hs, good: &FabricDef, archive: &std::path::Path) {
    let view = fabric_engine::materialization::materialize(good, Default::default()).unwrap();
    let e = h.expected();
    assert_eq!(hall_analyses(good, &view, h, &e), Vec::<String>::new());
    let nic = |c: &fabric_model::ConnectionDef| {
        c.src_path.contains("/nic") || c.dst_path.contains("/nic")
    };
    let endpoints: Vec<usize> = good
        .connections
        .iter()
        .enumerate()
        .filter(|(_, c)| nic(c))
        .map(|(i, _)| i)
        .collect();
    let uplinks: Vec<usize> = good
        .connections
        .iter()
        .enumerate()
        .filter(|(_, c)| !nic(c))
        .map(|(i, _)| i)
        .collect();
    // Removed links: an endpoint chain and uplinks at the start, middle and end.
    for index in [
        endpoints[0],
        uplinks[0],
        uplinks[uplinks.len() / 2],
        uplinks[uplinks.len() - 1],
    ] {
        let mut broken = good.clone();
        broken.connections.remove(index);
        assert!(
            !structure_violations(&broken, &view, &e).is_empty(),
            "removed link {index} must reject"
        );
    }
    let mut cut = good.clone();
    cut.connections.remove(endpoints[0]);
    assert!(
        !graph_violations(&cut, &e).is_empty(),
        "graph analysis must see a cut endpoint chain"
    );
    // Miswired pairs: two uplinks trade spines; two endpoint chains trade computers.
    let mut swapped = good.clone();
    let (a, b) = (uplinks[0], uplinks[uplinks.len() - 1]);
    let (da, db) = (
        swapped.connections[a].dst_path.clone(),
        swapped.connections[b].dst_path.clone(),
    );
    assert_ne!(device(&da), device(&db));
    swapped.connections[a].dst_path = db;
    swapped.connections[b].dst_path = da;
    assert!(
        !structure_violations(&swapped, &view, &e).is_empty(),
        "swapped uplinks must reject"
    );
    let mut crossed = good.clone();
    let (sa, sb) = (
        crossed.connections[endpoints[0]].src_path.clone(),
        crossed.connections[endpoints[7]].src_path.clone(),
    );
    assert_ne!(sa, sb);
    crossed.connections[endpoints[0]].src_path = sb;
    crossed.connections[endpoints[7]].src_path = sa;
    assert!(
        !structure_violations(&crossed, &view, &e).is_empty(),
        "crossed endpoints must reject"
    );
    // Two uplinks landing on one spine trade ports: the device-level wiring is unchanged.
    let mut by_spine: HashMap<String, Vec<usize>> = HashMap::new();
    for &i in &uplinks {
        by_spine
            .entry(device(&good.connections[i].dst_path).to_owned())
            .or_default()
            .push(i);
    }
    let pair = by_spine.values().find(|v| v.len() >= 2).unwrap();
    let mut traded = good.clone();
    let (pa, pb) = (
        traded.connections[pair[0]].dst_path.clone(),
        traded.connections[pair[1]].dst_path.clone(),
    );
    assert_ne!(pa, pb);
    traded.connections[pair[0]].dst_path = pb;
    traded.connections[pair[1]].dst_path = pa;
    assert!(
        !structure_violations(&traded, &view, &e).is_empty(),
        "traded spine ports must reject"
    );
    let mut chain = good.clone();
    chain.connections[endpoints[0]].segment_cable_ids.pop();
    assert!(
        !structure_violations(&chain, &view, &e).is_empty(),
        "broken cable chain must reject"
    );
    // Wrong arity and a short switch.
    let wrong = Hs {
        leaf_racks: h.leaf_racks + 1,
        ..*h
    };
    assert!(
        !structure_violations(good, &view, &wrong.expected()).is_empty(),
        "wrong arity must reject"
    );
    let mut short = good.clone();
    short
        .switches
        .iter_mut()
        .find(|s| s.tier == "spine")
        .unwrap()
        .ports
        .pop();
    assert!(
        !structure_violations(&short, &view, &e).is_empty(),
        "short spine must reject"
    );
    // Role, length and domain.
    let mut role = good.clone();
    role.computes[0].ports[0].direction = fabric_model::PortDirection::Fabric;
    assert!(
        !structure_violations(&role, &view, &e).is_empty(),
        "role mutation must reject"
    );
    let mut length = good.clone();
    length.connections[uplinks[0]].length_nm = Some(fabric_model::Length::from_nm(1_000_000));
    assert!(
        !structure_violations(&length, &view, &e).is_empty(),
        "length mutation must reject"
    );
    let mut domain = good.clone();
    domain
        .required_reachability_domains
        .values_mut()
        .next()
        .unwrap()
        .pop();
    assert!(
        !structure_violations(&domain, &view, &e).is_empty(),
        "short domain must reject"
    );
    // NVLink: two incidences trade NVSwitch ports; one is lost.
    let mut nvlink = good.clone();
    let links = &mut nvlink.internal_topology.as_mut().unwrap().logical_links;
    let last = links.len() - 1;
    let first = links.get(0).unwrap().to_port.to_string();
    let last_port = links.get(last).unwrap().to_port.to_string();
    links.get_mut(0).unwrap().to_port = last_port;
    links.get_mut(last).unwrap().to_port = first;
    assert!(
        !nvlink_violations(&nvlink, h).is_empty(),
        "NVLink endpoint swap must reject"
    );
    let mut lost = good.clone();
    let links = &mut lost.internal_topology.as_mut().unwrap().logical_links;
    let second = links.get(1).unwrap().to_port.to_string();
    links.get_mut(0).unwrap().to_port = second;
    assert!(
        !nvlink_violations(&lost, h).is_empty(),
        "lost NVLink must reject"
    );
    // Placement, rack coordinate and installed optic.
    let mut elevated = good.clone();
    elevated
        .device_rack_placements
        .values_mut()
        .next()
        .unwrap()
        .start_u += 1;
    assert!(
        !inventory_violations(&elevated, h).is_empty()
            || !structure_violations(&elevated, &view, &e).is_empty(),
        "rack-unit placement mutation must reject"
    );
    let mut moved = good.clone();
    moved.racks[0].position_3d.as_mut().unwrap().x += 0.6;
    assert!(
        !inventory_violations(&moved, h).is_empty(),
        "rack coordinate mutation must reject"
    );
    let mut optic = good.clone();
    optic.transceivers[0].catalog_ref = Some("OTHER-OPTIC".into());
    assert!(
        !inventory_violations(&optic, h).is_empty(),
        "installed optic mutation must reject"
    );
    // The other original's panel placement (intent U32 against the structure's unknown unit).
    let other = Hs {
        panel_u: if h.panel_u.is_some() { None } else { Some(32) },
        ..*h
    };
    assert!(
        !inventory_violations(good, &other).is_empty(),
        "panel placement of the other original"
    );
    // Source-free SQLite forgeries cross the archive boundary and are rejected.
    use fabric_engine::model_store::{physical, MODEL_FILE};
    let original = archive.join(MODEL_FILE);
    for (idx, sql) in [
        "UPDATE snapshot SET format='forged.v0'",
        "UPDATE installed_component SET binding='sha256:0000' WHERE term = (SELECT MIN(term) FROM installed_component)",
        "DELETE FROM authored_clause WHERE rowid = (SELECT MIN(rowid) FROM authored_clause)",
    ]
    .into_iter()
    .enumerate()
    {
        let forged_path = archive.join(format!("forged_{idx}.sqlite"));
        fs::copy(&original, &forged_path).unwrap();
        {
            let conn = rusqlite::Connection::open(&forged_path).unwrap();
            conn.execute(sql, []).unwrap();
        }
        let forged_seal = physical::seal(&forged_path).unwrap();
        let rejected = match physical::open_sealed(&forged_path, &forged_seal) {
            Err(_) => true,
            Ok(forged_db) => {
                physical::load_primary(&forged_db).is_err()
                    || physical::replay_authored_clauses(&forged_db).is_err()
            }
        };
        assert!(
            rejected,
            "source-free SQLite forgery #{idx} must reject"
        );
    }
}

#[test]
fn small_halls_satisfy_the_formulas_and_reject_wrong_designs() {
    for full in [
        MW200_INTENT,
        MW200_STRUCTURE,
        PLANAR_INTENT,
        PLANAR_STRUCTURE,
    ] {
        let h = small(&full);
        let (dir, archive, built) = compile_archive(h.project, Some(small_parameters(&h))).unwrap();
        let fabric = verify(&h, &dir, &archive, &built);
        mutations_are_rejected(&h, &fabric, archive.path());
    }
}

/// Twelve racks per row make the panel orders differ from numeric order ("10" before "2").
#[test]
fn halls_with_many_racks_follow_the_decimal_text_panel_order() {
    let h = Hs {
        rows: 1,
        racks: 12,
        leaf_racks: 4,
        spines: 4,
        ..MW200_INTENT
    };
    let (dir, archive, built) = compile_archive(h.project, Some(small_parameters(&h))).unwrap();
    verify(&h, &dir, &archive, &built);
    assert_ne!(h.rotation(1), 0, "rack 1 rotates its panel faces");
    assert_ne!(
        h.rank(10, 2),
        10 / h.leaf_racks,
        "decimal-text rank differs from numeric order"
    );
}

#[test]
fn hyperscale_200mw_dimensions_beyond_the_original_reject() {
    // A plain test of the normal suite (the owner, 2026-11-19: the 200MW tests run in the normal
    // suite). The three parameter sets are rejected by the constraint scripts before any
    // elaboration at size; measured on the workstation below 2 s. Bounds: 60 s and 2 GiB, of the
    // test's own process.
    let Some(cost) = isolated::run(
        "hyperscale_200mw_dimensions_beyond_the_original_reject",
        dimensions_beyond_the_original_reject,
    ) else {
        return;
    };
    assert!(
        cost.seconds < 60.0,
        "the three rejections took {:.1} s",
        cost.seconds
    );
    assert!(
        cost.peak_mib < 2048,
        "the three rejections peaked at {} MiB",
        cost.peak_mib
    );
}

fn dimensions_beyond_the_original_reject() {
    for (project, parameters, marker) in [
        (
            MW200_INTENT.project,
            serde_json::json!({"RACKS": 23}),
            "rt_error_hyperscale_200mw_dimensions_exceed_authored_envelope",
        ),
        (
            MW200_INTENT.project,
            serde_json::json!({"ROWS": 9}),
            "rt_error_rotating_tier_port_capacity",
        ),
        (
            PLANAR_INTENT.project,
            serde_json::json!({"UPLINKS": 33}),
            "rt_error_hyperscale_200mw_dimensions_exceed_authored_envelope",
        ),
    ] {
        let error = match compile_archive(project, Some(parameters.clone())) {
            Ok(_) => panic!("{project} {parameters} must reject"),
            Err(e) => format!("{e:#}"),
        };
        assert!(error.contains(marker), "{error}");
    }
}

/// The authored elaboration time budget of the forced-Yosys run of the full 2GW (this test only).
const FORCED_YOSYS_SECONDS: u64 = 20;

#[test]
fn full_2gw_part_stops_at_its_wall_deadline() {
    const TEST: &str = "full_2gw_part_stops_at_its_wall_deadline";
    let body = |part: &str| {
        if part == "control" {
            std::thread::sleep(std::time::Duration::from_secs(3));
        }
    };
    // The child always re-enters the first call, even when it runs the second part.
    if isolated::run_part(TEST, "prepare", &[], 10, body).is_none() {
        return;
    }
    let panic = std::panic::catch_unwind(|| isolated::run_part(TEST, "control", &[], 1, body))
        .expect_err("the second part exceeded its own deadline");
    assert!(panic
        .downcast_ref::<String>()
        .unwrap()
        .contains("part control exceeded its 1 s wall-time bound"));
}

/// The full 2GW (the unchanged fixture, 34,869,521 instances) is built by the product, and what is
/// built is the source of the design (RT-ARCH-814 step 7z). A plain test of the normal suite (the
/// owner, 2026-11-19: the full 2GW runs in the normal test suite, no exceptions).
///
/// Three parts, each in a process of its own over one temporary directory (so that the time and
/// the peak of each are its own, and the reopen reads a file another process wrote):
///
/// * `build`: `physical::build_archive` publishes a normalized snapshot. The
///   S1 to S11 source oracle, root invariants, 33 persisted rows and six worded design rows
///   check the built model, which is then written and sealed.
/// * `reopen`: the file verifies against its seal, loads, and is the model that was built.
/// * `again`: an independently written model gives the same model ID and file digest. The
///   standalone test builds it, while the opt-in canonical test verifies the normal CLI output.
///
/// When the front end is forced to Yosys the test runs the bounded forced-Yosys branch and returns.
#[test]
fn hyperscale_2gw_full_scale_matches_its_source() {
    if fabric_verilog::elaborate::Frontend::from_env() == fabric_verilog::elaborate::Frontend::Yosys
    {
        let Some(cost) = isolated::run(full_2gw_handoff::ENGINE_TEST, full_2gw_forced_yosys) else {
            return;
        };
        assert!(
            cost.seconds < 300.0,
            "forced-Yosys full 2GW took {:.1} s",
            cost.seconds
        );
        assert!(
            cost.peak_mib < 3328,
            "forced-Yosys full 2GW peaked at {} MiB",
            cost.peak_mib
        );
        return;
    }
    let cli_again = std::env::var_os(full_2gw_handoff::CLI_AGAIN_DIRECTORY).map(PathBuf::from);
    let standalone = cli_again.is_none().then(|| tempfile::tempdir().unwrap());
    let directory = match &cli_again {
        Some(cli_again) => {
            assert!(cli_again.is_absolute());
            cli_again.parent().unwrap().join("engine-oracle")
        }
        None => standalone.as_ref().unwrap().path().to_path_buf(),
    };
    let path = directory.to_str().unwrap();
    // The bounds of each part: seconds of the build parts are the 10-minute envelope of the
    // ticket (see `FULL_BUILD_SECONDS`); mebibytes 1.5 times the measured peak, rounded up to 256 (the peak of a
    // process of its own does not depend on its neighbours). The measured figures are in the
    // ticket's "Step 7z result".
    let parts: [(&str, &[(&str, &str)], u32, u64); 3] = [
        (
            "build",
            &[(PART_DIRECTORY, path), ("COMPUTWIN_STAGE_TIMING", "1")],
            FULL_BUILD_SECONDS,
            FULL_BUILD_MIB,
        ),
        (
            "reopen",
            &[(PART_DIRECTORY, path)],
            FULL_REOPEN_SECONDS,
            FULL_REOPEN_MIB,
        ),
        (
            "again",
            &[(PART_DIRECTORY, path)],
            FULL_AGAIN_SECONDS,
            FULL_AGAIN_MIB,
        ),
    ];
    for (part, env, seconds, mib) in parts {
        let Some(cost) = isolated::run_part(
            full_2gw_handoff::ENGINE_TEST,
            part,
            env,
            seconds,
            full_2gw_part,
        ) else {
            return;
        };
        eprintln!(
            "hyperscale_2gw_full_scale_matches_its_source part {part}: {:.1} s, peak {} MiB",
            cost.seconds, cost.peak_mib
        );
        assert!(
            cost.seconds < f64::from(seconds),
            "the full 2GW part {part} took {:.1} s (bound {seconds} s)",
            cost.seconds
        );
        assert!(
            cost.peak_mib < mib,
            "the full 2GW part {part} peaked at {} MiB (bound {mib} MiB)",
            cost.peak_mib
        );
    }
}

/// The directory the parts share, in the environment of each.
const PART_DIRECTORY: &str = "COMPUTWIN_2GW_PART_DIRECTORY";
/// Measured, each part in a process of its own: workstation (test profile) / engine suite on
/// tinkara (4dcc0ea9): `build` 72.5 s and 2,184 MiB / 122.3 s and 1,878 MiB; `reopen` 0.2 s and 163
/// MiB / 0.6 s and 100 MiB; `again` 58.8 s and 2,443 MiB / 107.6 s and 1,656 MiB; `build` also took
/// 137 s on xeon. Mebibytes: 1.5 times the highest peak of the part, rounded up to 256 (3,276 to
/// 3,328; 245 to 256; 3,664 to 3,840); memory does not depend on contention. Seconds of the two
/// build parts: the envelope RT-ARCH-814 states for the build, 10 minutes (600 s; set by the owner
/// on 2026-11-15; the ticket's memory envelope is 16,384 MiB). A wall bound tighter than the
/// envelope fails under contention on a shared node: 339.7 s was seen once, with two engine suites
/// on one node (RT-ARCH-874), against a bound of 300 s. `reopen` takes 0.6 s; its 300 s is unchanged.
const FULL_BUILD_SECONDS: u32 = 600;
const FULL_BUILD_MIB: u64 = 3328;
const FULL_REOPEN_SECONDS: u32 = 300;
const FULL_REOPEN_MIB: u64 = 256;
const FULL_AGAIN_SECONDS: u32 = 600;
const FULL_AGAIN_MIB: u64 = 3840;

fn full_2gw_part(part: &str) {
    let directory = PathBuf::from(std::env::var(PART_DIRECTORY).expect("the shared directory"));
    match part {
        "build" => full_2gw_build_part(&directory),
        "reopen" => full_2gw_reopen_part(&directory),
        "again" => full_2gw_again_part(&directory),
        other => panic!("no part {other}"),
    }
}

/// The product's archive build of the fixture, from the path `computwin build` is given
/// (`design.json`).
fn full_2gw_built(
    design: &std::path::Path,
    output: &std::path::Path,
) -> fabric_engine::model_store::physical::BuiltArchive {
    let started = Instant::now();
    let built = build_without_placement_expansion("full-2gw", || {
        fabric_engine::model_store::physical::build_archive(
            design,
            output,
            fabric_model::optical::ConstraintMode::Strict,
            false,
        )
    });
    eprintln!(
        "full_2gw physical::build_archive seconds={:.2}",
        started.elapsed().as_secs_f64()
    );
    built
}

#[test]
fn the_reduced_2gw_source_oracle_matches_the_built_model() {
    let fixture = terms_2gw::stage_2gw_cfg(closed_form::Cfg {
        halls: 2,
        floors: 2,
        spine_halls: 2,
        rows: 2,
        racks: 2,
        floor_scope: 0,
        spine_faces: 8,
    });
    let design = fixture.path().join("design.json");
    let archive = tempfile::tempdir().unwrap();
    let sealed = fabric_engine::model_store::physical::build_archive(
        &design,
        archive.path(),
        Default::default(),
        false,
    )
    .unwrap();
    let path = archive.path().join("model.sqlite");
    let seal = sealed.seal;
    let db = fabric_engine::model_store::physical::open_sealed(&path, &seal).unwrap();
    let loaded = fabric_engine::model_store::physical::load_primary(&db).unwrap();
    drop(db);
    let project = fabric_verilog::project::Project::load(&design).unwrap();
    terms_2gw::lowered(fixture.path(), |_, model, _| {
        let source =
            fabric_engine::build::term_build::portable_cells(&project.root, model.clone()).unwrap();
        assert!(
            source == loaded.model,
            "the reduced model the oracle read is not the model that was built"
        );
    });
    saved_reader_law("reduced 2GW archive", &loaded.model, &path, &seal).unwrap();
    use std::io::Write;
    std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all(b"changed")
        .unwrap();
    let error = saved_reader_law("reduced 2GW archive", &loaded.model, &path, &seal)
        .expect_err("the prior seal cannot authenticate the changed archive");
    assert_eq!(error.to_string(), "system model integrity mismatch");
}

fn full_2gw_build_part(directory: &std::path::Path) {
    use fabric_engine::build::outcome::Outcome;
    let full = closed_form::FULL;
    let fixture = terms_2gw::fixture_dir();
    // 1. The unchanged fixture, the product's default budget.
    terms_2gw::check_no_parameters(&fixture).unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(
        fabric_verilog::elaborate::Limits::default().max_expansion,
        1_000_000
    );
    let pending = tempfile::tempdir_in(directory).unwrap();
    let staged = pending.path().join("model.sqlite");
    let sealed = full_2gw_built(&fixture.join("design.json"), pending.path());
    // 2. The instance count, a closed formula of the dimensions.
    let instances = closed_form::flat_instances(&full);
    assert_eq!(instances, 34_869_521);
    assert_eq!(sealed.checks.instances, instances);
    let seal = sealed.seal;
    let disclosures = sealed.checks.producer;
    let writer_peak = isolated::peak_rss_mib();
    let built_model = {
        let db = fabric_engine::model_store::physical::open_sealed(&staged, &seal).unwrap();
        let loaded = fabric_engine::model_store::physical::load_primary(&db).unwrap();
        assert_eq!(loaded.instances, instances);
        assert!(!loaded.sources.is_empty());
        assert_eq!(loaded.checks.len(), 6);
        loaded.model
    };
    saved_reader_law("hyperscale-2gw", &built_model, &staged, &seal).unwrap();
    eprintln!(
        "full_2gw before source replay: writer peak {writer_peak} MiB, reader peak {} MiB",
        isolated::peak_rss_mib()
    );
    // 3. The source oracle S1 to S11 over the term model, and the model it read is the built one.
    let started = Instant::now();
    let project = fabric_verilog::project::Project::load(fixture.join("design.v")).unwrap();
    let project_root = project.root.clone();
    assert!(
        fabric_engine::build::fixed_routes_terms::stored_findings(&built_model)
            .unwrap()
            .is_none(),
        "the full 2GW stored fixed routes"
    );
    let checks = terms_2gw::lowered(&fixture, |cx, model, report| {
        let fixed = Instant::now();
        let fact = fabric_engine::build::fixed_routes_terms::stored_fact(cx, model).unwrap();
        eprintln!(
            "full_2gw fixed routes (stored_fact) seconds={:.3}, splits 0 (none authored)",
            fixed.elapsed().as_secs_f64()
        );
        assert!(fact.is_none(), "the full 2GW derived fixed routes");
        let scoped = report.scoped.as_ref().expect("scoped report");
        assert_eq!(scoped.domains, full.domain_stats());
        assert!(
            fabric_engine::build::term_build::portable_cells(&project_root, model.clone()).unwrap()
                == built_model,
            "the model the oracle read is not the model that was built"
        );
        let racks = (full.halls * full.rows * full.racks) as u128;
        assert_eq!(racks, 15_360);
        // The compute racks, the NVLink ports each requires and the incidences they make.
        let (_chips, required) = terms_2gw::nvlink_state(cx);
        assert_eq!(required, racks * 2_592);
        assert_eq!(required / 2, racks * 1_296);
        assert_eq!(required / 2, 19_906_560);
        // S9: the time of the walk decides its form.
        const RATE_LANES: u64 = 100_000;
        const CHECK_LANES: u64 = 20_000;
        let spent = terms_2gw::lane_path_seconds(cx, model, &full, RATE_LANES);
        eprintln!(
            "full_2gw lane_path {RATE_LANES} lanes {spent:.2} s, every one of {} lanes would take {:.0} s",
            full.node_lanes(),
            spent * full.node_lanes() as f64 / RATE_LANES as f64
        );
        let spent = terms_2gw::walk_seconds(cx, model, &full, CHECK_LANES);
        eprintln!(
            "full_2gw per-lane check of {CHECK_LANES} lanes {spent:.2} s, every lane would take {:.0} s",
            spent * full.node_lanes() as f64 / CHECK_LANES as f64
        );
        let checked = terms_2gw::assert_source(cx, model, &full);
        assert_eq!(checked.walk, Some(terms_2gw::walk_for(&full)));
        eprintln!(
            "full_2gw source oracle: walk={:?} node_lanes_walked={} up_lanes_sampled={} up_pairs={} steps={:?} peaks_mib={:?}",
            checked.walk,
            checked.node_lanes_walked,
            checked.up_lanes_sampled,
            checked.up_pairs,
            checked.seconds,
            checked.peaks
        );
        fabric_engine::build::uncomposed::checks(
            cx,
            &project,
            cx.scoped().expect("scoped evaluation"),
            model,
            instances,
            fabric_model::optical::ConstraintMode::Strict,
        )
        .unwrap()
    });
    let _ = full_2gw_rows_by_formula::assert_full_2gw_report(&checks.design, &disclosures);
    eprintln!(
        "full_2gw source oracle total {:.1} s",
        started.elapsed().as_secs_f64()
    );
    // 4. The root report and the invariants: every row passed or does not apply.
    let decided = |name: &str, outcome: &Outcome| {
        assert!(
            matches!(outcome, Outcome::Passed | Outcome::NotApplicable(_)),
            "{name}: {outcome:?}"
        );
    };
    assert_eq!(checks.root.obligations.len(), 14);
    for (name, outcome) in &checks.root.obligations {
        decided(name, outcome);
    }
    for (name, outcome) in &checks.invariants {
        decided(name, outcome);
    }
    assert!(matches!(checks.conductor, Outcome::NotApplicable(_)));
    // 5. The 33 persisted rows: 'N' is not applicable to this design, 'P' passes.
    const NOT_APPLICABLE: [u8; 14] = [2, 3, 4, 7, 8, 12, 13, 14, 15, 17, 19, 25, 30, 31];
    assert_eq!(checks.persisted.rows.len(), 33);
    for row in 1..=33u8 {
        let outcome = checks.persisted.outcome(row);
        let expect_not_applicable = NOT_APPLICABLE.contains(&row) || row == 33;
        match (expect_not_applicable, outcome) {
            (true, Outcome::NotApplicable(_)) | (false, Outcome::Passed) => {}
            _ => {
                panic!("persisted row {row} is {outcome:?}, the table says {expect_not_applicable}")
            }
        }
    }
    assert_eq!(
        checks.persisted.capacity.sliced_ends,
        2 * (full.node_lanes() + full.uplink_lanes()) as u128
    );
    // 6. The six worded design rows, as the CLI prints them, then 7. the model, written and sealed.
    full_2gw_rows_by_formula::assert_full_2gw_summaries(&checks.design);
    let path = directory.join("model.sqlite");
    std::fs::rename(staged, &path).unwrap();
    std::fs::write(directory.join("seal.json"), seal.to_json().unwrap()).unwrap();
    eprintln!(
        "full_2gw model written: {} bytes, model id {}",
        std::fs::metadata(&path).unwrap().len(),
        seal.model_id
    );
    graph_table_stats(&path);
}

/// The stored term graph of the full 2GW: rows and bytes per table, and the largest per-term
/// counts of `tg_chain` and `tg_name` link rows as stored (runs) and expanded (`n * outer`).
fn graph_table_stats(path: &std::path::Path) {
    let conn =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    let mut bytes: std::collections::BTreeMap<String, i64> = Default::default();
    if let Ok(mut query) = conn.prepare("SELECT name, sum(pgsize) FROM dbstat GROUP BY name") {
        for row in query
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
            .unwrap()
        {
            let (name, n) = row.unwrap();
            bytes.insert(name, n);
        }
    }
    for table in [
        "physical_term",
        "cell",
        "physical_fact",
        "placement_context",
    ] {
        let rows: i64 = conn
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap();
        eprintln!(
            "full_2gw physical table {table}: {rows} rows, {} bytes",
            bytes.get(table).copied().unwrap_or(-1)
        );
    }
}

fn full_2gw_reopen_part(directory: &std::path::Path) {
    let path = directory.join("model.sqlite");
    let seal = fabric_engine::model_store::Seal::from_json(
        &std::fs::read(directory.join("seal.json")).unwrap(),
    )
    .unwrap();
    let started = Instant::now();
    let db = fabric_engine::model_store::physical::open_sealed(&path, &seal)
        .unwrap_or_else(|e| panic!("the written model does not verify: {e:#}"));
    let verified = started.elapsed().as_secs_f64();
    let loaded = fabric_engine::model_store::physical::load_primary(&db).unwrap();
    eprintln!(
        "full_2gw reopen: verify {verified:.2} s, load {:.2} s",
        started.elapsed().as_secs_f64() - verified
    );
    let instances = closed_form::flat_instances(&closed_form::FULL);
    assert_eq!(loaded.instances, instances);
    assert_eq!(loaded.checks.len(), 6);
    eprintln!(
        "full_2gw reopen: {} bytes, {} terms",
        std::fs::metadata(&path).unwrap().len(),
        loaded.model.terms.len()
    );
}

fn full_2gw_again_part(directory: &std::path::Path) {
    let first = fabric_engine::model_store::Seal::from_json(
        &std::fs::read(directory.join("seal.json")).unwrap(),
    )
    .unwrap();
    if let Some(cli_again) = std::env::var_os(full_2gw_handoff::CLI_AGAIN_DIRECTORY) {
        let seal = full_2gw_handoff::verify_again(
            &directory.join("model.sqlite"),
            &first,
            std::path::Path::new(&cli_again),
        )
        .unwrap();
        println!("{}", full_2gw_handoff::receipt(&seal));
        return;
    }
    let again_dir = tempfile::tempdir_in(directory).unwrap();
    let second = fabric_engine::model_store::physical::build_archive(
        &terms_2gw::fixture_dir().join("design.json"),
        again_dir.path(),
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )
    .unwrap()
    .seal;
    assert_eq!(second.model_id, first.model_id, "the model id");
    assert_eq!(second.sha256, first.sha256, "the file digest");
}

/// A forced Yosys run of the full size is bounded by a small authored elaboration time budget of a
/// staged copy (the product's defaults and the fixture's own budgets are not changed): it stops at
/// the watchdog, not after the 832 s output-size stop. Yosys is the independent oracle of the 2GW
/// on reduced builds only (see `native_frontend_differential`).
fn full_2gw_forced_yosys() {
    let started = Instant::now();
    let fixture = root().join("tests/fixtures/verilog/hyperscale-2gw");
    let manifest: Value =
        serde_json::from_slice(&fs::read(fixture.join("design.json")).unwrap()).unwrap();
    assert_eq!(
        manifest["parameters"],
        serde_json::json!({}),
        "unchanged full defaults"
    );
    let staged = tempfile::tempdir().unwrap();
    for name in [
        "design.v",
        "components.v",
        "specifications.json",
        "constraints.tcl",
    ] {
        fs::copy(fixture.join(name), staged.path().join(name)).unwrap();
    }
    let mut bounded = manifest.clone();
    bounded["resource_budgets"]["elaboration_seconds"] = serde_json::json!(FORCED_YOSYS_SECONDS);
    fs::write(staged.path().join("design.json"), bounded.to_string()).unwrap();
    let out = tempfile::tempdir().unwrap();
    let error = match fabric_engine::model_store::physical::build_archive(
        &staged.path().join("design.v"),
        out.path(),
        Default::default(),
        false,
    ) {
        Ok(_) => panic!("full 2GW forced Yosys now compiles: promote it with a full source oracle"),
        Err(e) => e,
    };
    eprintln!(
        "native_2gw_full seconds={:.2} error={}",
        started.elapsed().as_secs_f64(),
        error
    );
    // Forced Yosys cannot elaborate the full size: the documented refusal is the watchdog of the
    // small authored budget, reached in seconds.
    assert!(
        error.is::<fabric_verilog::watchdog::WatchdogExpired>()
            || error
                .chain()
                .any(|c| c.is::<fabric_verilog::watchdog::WatchdogExpired>()),
        "{error:#}"
    );
    assert!(
        started.elapsed().as_secs() < 10 * FORCED_YOSYS_SECONDS,
        "the forced-Yosys branch is bounded: {:.1} s",
        started.elapsed().as_secs_f64()
    );
}

/// The closed formula of the flat instance count equals the elaborated instance list of reduced
/// builds (one hall, two floors with a floor scope, four floors of one hall, a covering of four
/// cells of two row pairs, 4 and 6 racks per row), which is what makes it a lower bound for the
/// full population.
#[test]
fn the_2gw_flat_instance_formula_matches_reduced_elaborations() {
    use closed_form::Cfg;
    let cfg = |halls, floors, spine_halls, rows, racks, floor_scope, spine_faces| Cfg {
        halls,
        floors,
        spine_halls,
        rows,
        racks,
        floor_scope,
        spine_faces,
    };
    for cfg in [
        cfg(1, 1, 1, 2, 2, 0, 128),
        cfg(2, 2, 2, 2, 2, 0, 128),
        cfg(4, 4, 4, 2, 2, 0, 128),
        cfg(2, 1, 1, 2, 4, 1, 128),
        cfg(1, 1, 1, 4, 6, 0, 128),
        cfg(8, 2, 2, 2, 2, 0, 4),
    ] {
        let source = root().join("tests/fixtures/verilog/hyperscale-2gw");
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "design.v",
            "components.v",
            "specifications.json",
            "constraints.tcl",
        ] {
            fs::copy(source.join(name), dir.path().join(name)).unwrap();
        }
        let mut manifest: Value =
            serde_json::from_slice(&fs::read(source.join("design.json")).unwrap()).unwrap();
        manifest["parameters"] = serde_json::json!({"HALLS":cfg.halls,"FLOORS":cfg.floors,
            "SPINE_HALLS":cfg.spine_halls,"ROWS_PER_HALL":cfg.rows,"RACKS_PER_ROW":cfg.racks,
            "FLOOR_SCOPE":cfg.floor_scope,"SPINE_FACES":cfg.spine_faces});
        fs::write(dir.path().join("design.json"), manifest.to_string()).unwrap();
        let project = fabric_verilog::project::Project::load(dir.path().join("design.v")).unwrap();
        let elaborated = fabric_verilog::elaborate::Elaborator::default()
            .elaborate(&project, &Default::default())
            .unwrap();
        assert_eq!(
            elaborated.instances.len() as u128,
            closed_form::flat_instances(&cfg),
            "{cfg:?}"
        );
    }
}
