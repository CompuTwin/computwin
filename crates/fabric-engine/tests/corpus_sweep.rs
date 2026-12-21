#![cfg(feature = "verilog")]
//! Analytical structural and physical-snapshot soundness laws across the whole native corpus (XL lane).
//!
//! For each corpus design, the harness runs 6 pure analytical / structural soundness laws:
//! 1. `block_tree`: `fabric-verilog` `BlockTree` expansion & identity collision law
//! 2. `net_classes`: `NetClasses::global_net` bit-partition equivalence law
//! 3. `native_frontend`: native structural Verilog frontend vs Yosys elaboration + `Bits` normal form
//! 4. `aspect_keys`: brute-force `AspectTable` dependence soundness law
//! 5. `term_full`: scale & `minimal_law::assert_repeats_twice` + full-scale `physical::build_archive`
//!    composition check on repeating designs
//! 6. `physical_snapshot`: `physical::build_archive`, `physical::open_archive` + `physical::load_primary`,
//!    `physical::replay_authored_clauses(&db)` verification, and normalized `placement_counts`
//!    conservation (root has count 1; every placed term family has positive placement count matching
//!    parent×cell sums).

#[allow(dead_code)]
#[path = "../../fabric-verilog/tests/corpus_checks/mod.rs"]
mod corpus_checks;
#[path = "support/corpus/minimal_law.rs"]
mod minimal_law;
#[path = "support/corpus/net_classes.rs"]
mod net_classes;

mod phases {
    use std::sync::{Mutex, OnceLock};
    use std::time::Instant;

    static STARTS: Mutex<Vec<(String, String, u64, f64)>> = Mutex::new(Vec::new());
    static EPOCHS: Mutex<Vec<(String, Instant)>> = Mutex::new(Vec::new());
    static TRACED: Mutex<Vec<String>> = Mutex::new(Vec::new());
    static SWEEP_START: OnceLock<Instant> = OnceLock::new();

    pub fn begin(label: &str) {
        let mut epochs = EPOCHS.lock().unwrap_or_else(|e| e.into_inner());
        epochs.retain(|(l, _)| l != label);
        epochs.push((label.to_owned(), Instant::now()));
    }

    pub fn take(label: &str) -> Vec<(String, f64, Option<f64>)> {
        let mut starts = STARTS.lock().unwrap_or_else(|e| e.into_inner());
        let taken = fabric_model::stage_timing::phases::take(label)
            .into_iter()
            .map(|(name, seconds)| {
                let at = starts
                    .iter()
                    .position(|(l, n, bits, _)| {
                        l == label && *n == name && *bits == seconds.to_bits()
                    })
                    .map(|i| starts.remove(i).3);
                (name, seconds, at)
            })
            .collect();
        starts.retain(|(l, ..)| l != label);
        taken
    }

    pub fn sweep_started() {
        SWEEP_START.get_or_init(Instant::now);
    }

    pub fn trace(label: &str) {
        let mut traced = TRACED.lock().unwrap_or_else(|e| e.into_inner());
        if !traced.iter().any(|l| l == label) {
            traced.push(label.to_owned());
        }
    }

    fn is_traced(label: &str) -> bool {
        TRACED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|l| l == label)
    }

    pub fn memory_gb() -> Option<(f64, f64)> {
        let text = std::fs::read_to_string("/proc/self/status").ok()?;
        let kb = |key: &str| -> Option<f64> {
            text.lines()
                .find_map(|l| l.strip_prefix(key))?
                .trim()
                .strip_suffix("kB")?
                .trim()
                .parse::<f64>()
                .ok()
        };
        Some((kb("VmRSS:")? / 1e6, kb("VmHWM:")? / 1e6))
    }

    struct StepEnd<'a> {
        emit: &'a dyn Fn(&str),
        head: String,
        started: Instant,
    }

    impl Drop for StepEnd<'_> {
        fn drop(&mut self) {
            (self.emit)(&format!(
                "{} end {} lasted={:.1}s",
                self.head,
                now_fields(),
                self.started.elapsed().as_secs_f64()
            ));
        }
    }

    fn now_fields() -> String {
        let t = SWEEP_START
            .get_or_init(Instant::now)
            .elapsed()
            .as_secs_f64();
        match memory_gb() {
            Some((rss, _)) => format!("t={t:.0}s rss={rss:.1}GB"),
            None => format!("t={t:.0}s"),
        }
    }

    pub fn step<T>(label: &str, kind: &str, name: &str, f: impl FnOnce() -> T) -> T {
        if !is_traced(label) {
            return f();
        }
        step_to(&|line| eprintln!("{line}"), label, kind, name, f)
    }

    pub fn step_to<T>(
        emit: &dyn Fn(&str),
        label: &str,
        kind: &str,
        name: &str,
        f: impl FnOnce() -> T,
    ) -> T {
        let head = format!("corpus_sweep: step {label} {kind} {name}");
        emit(&format!("{head} start {}", now_fields()));
        let _end = StepEnd {
            emit,
            head,
            started: Instant::now(),
        };
        f()
    }
}

use corpus_checks::{
    aspect_keys, block_tree, build_tree, corpus, elaborate_yosys, first_choices, native_frontend,
    root, settle, stale_entries, Settled,
};
use fabric_engine::model_store::physical;
use fabric_model::{
    normalized::{Model, TermKey},
    optical::ConstraintMode,
};
use fabric_verilog::{
    elaborate::ElaboratedDesign,
    project::{ParameterValue, Project},
};
use std::{
    collections::{BTreeMap, VecDeque},
    panic::{catch_unwind, AssertUnwindSafe},
    path::Path,
    sync::{Condvar, Mutex},
    time::Instant,
};

/// The 6 analytical soundness laws, in the order a design runs and reports them.
const CHECKS: [&str; 6] = [
    "block_tree",
    "net_classes",
    "native_frontend",
    "aspect_keys",
    "term_full",
    "physical_snapshot",
];

/// Retained expected-negative corpus design: must fail `physical::build_archive` with exact
/// `E2:NicCoverage` invariant evidence.
const EXPECTED_NEGATIVE_NIC_COVERAGE: &str = "examples/designs/opg256-shared-nics/design.v";

fn selected_checks() -> Option<&'static Vec<String>> {
    static SELECTED: std::sync::OnceLock<Option<Vec<String>>> = std::sync::OnceLock::new();
    SELECTED
        .get_or_init(|| {
            let text = std::env::var("CORPUS_SWEEP_CHECKS").ok()?;
            let names: Vec<String> = text
                .split(',')
                .map(|n| n.trim().to_owned())
                .filter(|n| !n.is_empty())
                .collect();
            assert!(
                !names.is_empty(),
                "CORPUS_SWEEP_CHECKS names no check; the checks are {CHECKS:?}"
            );
            for name in &names {
                assert!(
                    CHECKS.contains(&name.as_str()),
                    "CORPUS_SWEEP_CHECKS names {name:?}, which is no check; the checks are {CHECKS:?}"
                );
            }
            Some(names)
        })
        .as_ref()
}

fn active(check: &str) -> bool {
    selected_checks().map_or(true, |names| names.iter().any(|n| n == check))
}

fn excluded(check: &str) -> &'static [(&'static str, &'static str)] {
    match check {
        "block_tree" => block_tree::EXCLUDED,
        "net_classes" => net_classes::EXCLUDED,
        "native_frontend" => native_frontend::EXCLUDED,
        "aspect_keys" => aspect_keys::EXCLUDED,
        "term_full" => &[],
        "physical_snapshot" => &[],
        _ => unreachable!("{check}"),
    }
}

const LARGE: &[(&str, f64)] = &[];

fn large_gb(design: &str) -> Option<f64> {
    LARGE
        .iter()
        .find(|(name, _)| design.contains(name))
        .map(|(_, gb)| *gb)
}

fn is_large(design: &str) -> bool {
    large_gb(design).is_some()
}

fn heavy_budget_gb() -> Option<f64> {
    memory_budget_gb().map(|gb| gb * 0.75)
}

const LONGEST_FIRST: &[&str] = &[
    "cm2-hypercube",
    "gb200-single-hall-leaf",
    "showcase-alps",
    "showcase-lumi",
    "riscv-hall",
];

fn start_rank(design: &str) -> usize {
    LONGEST_FIRST
        .iter()
        .position(|name| design.contains(name))
        .unwrap_or(LONGEST_FIRST.len())
}

struct CheckRun {
    check: &'static str,
    settled: Settled,
    seconds: f64,
}

struct DesignRun {
    design: String,
    producers: Vec<(&'static str, f64)>,
    checks: Vec<CheckRun>,
    phases: Vec<(String, f64, Option<f64>)>,
    seconds: f64,
}

fn release_freed_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: `malloc_trim` takes no pointer and only returns free pages to the system.
    unsafe {
        libc::malloc_trim(0);
    }
}

fn guarded<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(result) => result,
        Err(payload) => {
            let text = payload
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| payload.downcast_ref::<&str>().copied())
                .unwrap_or("non-string panic");
            Err(format!("panicked: {text}"))
        }
    }
}

fn timed(
    design: &str,
    check: &'static str,
    f: impl FnOnce() -> Result<String, String>,
) -> CheckRun {
    if !active(check) {
        return CheckRun {
            check,
            settled: Settled::Compared("not selected (CORPUS_SWEEP_CHECKS)".to_owned()),
            seconds: 0.0,
        };
    }
    fabric_model::stage_timing::mark(&format!("{design} check {check} start"));
    let started = Instant::now();
    let result = phases::step(design, "check", check, || guarded(f));
    let seconds = started.elapsed().as_secs_f64();
    fabric_model::stage_timing::mark(&format!("{design} check {check} end"));
    let settled = settle(design, excluded(check), result);
    CheckRun {
        check,
        settled,
        seconds,
    }
}

fn memory_budget_gb() -> Option<f64> {
    if let Some(gb) = env_number("CORPUS_SWEEP_MEM_GB") {
        return Some(gb as f64);
    }
    let limit = std::fs::read_to_string("/sys/fs/cgroup/memory.max")
        .ok()
        .and_then(|t| t.trim().parse::<f64>().ok());
    let total = std::fs::read_to_string("/proc/meminfo").ok().and_then(|t| {
        t.lines()
            .find_map(|l| l.strip_prefix("MemTotal:"))?
            .trim()
            .strip_suffix("kB")?
            .trim()
            .parse::<f64>()
            .ok()
            .map(|kb| kb * 1e3)
    });
    match (limit, total) {
        (Some(l), Some(t)) => Some(l.min(t) / 1e9),
        (Some(l), None) => Some(l / 1e9),
        (None, Some(t)) => Some(t / 1e9),
        (None, None) => None,
    }
}

fn overlapped_peak_gb(design: &str) -> Option<f64> {
    static PEAKS: std::sync::OnceLock<Vec<(String, f64)>> = std::sync::OnceLock::new();
    PEAKS
        .get_or_init(|| {
            shards()
                .into_iter()
                .filter_map(|s| s.overlapped_peak_gb.map(|gb| (s, gb)))
                .flat_map(|(s, gb)| s.designs.into_iter().map(move |d| (d, gb)))
                .collect()
        })
        .iter()
        .find(|(d, _)| d == design)
        .map(|(_, gb)| *gb)
}

fn overlapped(design: &str) -> bool {
    match std::env::var("CORPUS_SWEEP_OVERLAP").as_deref() {
        Ok("1") => return true,
        Ok("0") => return false,
        _ => {}
    }
    match (overlapped_peak_gb(design), memory_budget_gb()) {
        (Some(peak), Some(budget)) => budget >= peak,
        _ => false,
    }
}

fn joined<T>(handle: std::thread::ScopedJoinHandle<'_, T>) -> T {
    handle
        .join()
        .unwrap_or_else(|p| std::panic::resume_unwind(p))
}

impl DesignRun {
    fn new(design: &str) -> Self {
        Self {
            design: design.to_owned(),
            producers: Vec::new(),
            checks: Vec::new(),
            phases: Vec::new(),
            seconds: 0.0,
        }
    }

    fn produce<T>(&mut self, name: &'static str, f: impl FnOnce() -> T) -> T {
        fabric_model::stage_timing::mark(&format!("{} producer {name} start", self.design));
        let started = Instant::now();
        let value = phases::step(&self.design, "producer", name, f);
        fabric_model::stage_timing::mark(&format!("{} producer {name} end", self.design));
        self.producers.push((name, started.elapsed().as_secs_f64()));
        fabric_model::stage_timing::mark(&format!("{} produced {name}", self.design));
        value
    }

    fn check(&mut self, check: &'static str, f: impl FnOnce() -> Result<String, String>) {
        let run = timed(&self.design, check, f);
        fabric_model::stage_timing::mark(&format!("{} checked {check}", self.design));
        release_freed_memory();
        fabric_model::stage_timing::mark(&format!("{} trimmed after {check}", self.design));
        self.checks.push(run);
    }

    fn fail_rest(&mut self, reason: &str) {
        for check in CHECKS {
            if !self.checks.iter().any(|c| c.check == check) {
                self.check(check, || Err(reason.to_owned()));
            }
        }
    }
}

fn elaborated(y: &anyhow::Result<ElaboratedDesign>) -> Result<&ElaboratedDesign, String> {
    y.as_ref().map_err(|e| format!("elaborate: {e:#}"))
}

fn run_design(design: &str) -> DesignRun {
    let started = Instant::now();
    phases::begin(design);
    if is_large(design) {
        phases::trace(design);
    }
    let mut run = DesignRun::new(design);
    match catch_unwind(AssertUnwindSafe(|| run_checks(&mut run, design))) {
        Ok(()) => {}
        Err(_) => run.fail_rest("the design's run panicked before this check"),
    }
    run.fail_rest("not run");
    run.checks
        .sort_by_key(|c| CHECKS.iter().position(|n| *n == c.check));
    run.phases = phases::take(design);
    run.seconds = started.elapsed().as_secs_f64();
    run
}

fn run_checks(run: &mut DesignRun, design: &str) {
    let input = corpus_checks::minimal::design_path(design);
    let project = match Project::load(&input.design) {
        Ok(project) => project,
        Err(e) => return run.fail_rest(&format!("load: {e:#}")),
    };
    let first = first_choices(&project);
    let overlap = overlapped(design);
    eprintln!(
        "corpus_sweep: {design}: schedule {} (overlapped peak {:?} GB, budget {:?} GB)",
        if overlap {
            "overlapped"
        } else {
            "one after the other"
        },
        overlapped_peak_gb(design),
        memory_budget_gb().map(f64::round)
    );

    if overlap {
        let (side, outcome, snapshot) = std::thread::scope(|scope| {
            let side = scope.spawn(|| {
                let mut side = DesignRun::new(design);
                let outcome = catch_unwind(AssertUnwindSafe(|| {
                    verilog_side(&mut side, design, &project, &first)
                }));
                (side, outcome)
            });
            let snapshot = timed(design, "physical_snapshot", || {
                physical_snapshot(design, &input)
            });
            let (side, outcome) = joined(side);
            (side, outcome, snapshot)
        });
        run.producers.splice(0..0, side.producers);
        run.checks.extend(side.checks);
        run.checks.push(snapshot);
        if let Err(payload) = outcome {
            std::panic::resume_unwind(payload);
        }
    } else {
        verilog_side(run, design, &project, &first);
        run.check("physical_snapshot", || physical_snapshot(design, &input));
    }
    run.check("term_full", || term_full(design, &input));
}

fn verilog_side(
    run: &mut DesignRun,
    design: &str,
    project: &Project,
    first: &BTreeMap<String, ParameterValue>,
) {
    let (y, limits) = run.produce("yosys", || elaborate_yosys(project, first));
    let ty = y
        .as_ref()
        .ok()
        .map(|d| run.produce("block_tree", || build_tree(&limits, d)));
    let classes = y
        .as_ref()
        .ok()
        .map(|d| run.produce("net_classes", || net_classes::classes_of(d)));
    let native = run.produce("native", || native_frontend::elaborate_native(project));
    let tn = match &native {
        Ok(Ok(d)) => Some(run.produce("native_block_tree", || build_tree(&limits, d))),
        _ => None,
    };

    run.check("block_tree", || {
        let d = elaborated(&y)?;
        let tree = ty.as_ref().expect("built when Yosys elaborates");
        block_tree::check(&limits, d, tree.as_ref().map_err(Clone::clone)?)
    });
    run.check("net_classes", || {
        let d = elaborated(&y)?;
        net_classes::check(d, classes.as_ref().expect("built when Yosys elaborates"))
    });
    run.check("native_frontend", || {
        native_frontend::verdict(
            design,
            native_frontend::compare(&y, &native, ty.as_ref(), tn.as_ref()),
        )
    });
    run.check("aspect_keys", || {
        aspect_keys::check(
            design,
            native_frontend::FALLBACK,
            &aspect_keys::registry_kinds(project),
            &native,
            tn.as_ref(),
        )
    });
    drop((native, tn, classes, y, ty));
    release_freed_memory();
    fabric_model::stage_timing::mark(&format!("{design} native dropped"));
}

/// Verify normalized `placement_counts` conservation on `model`:
/// - `model.root` is a base term (`variant_of == None`) with count 1 and no parent cell placing it;
/// - every variant term references a base term of the same label and has positive placement count;
/// - every base term family (`base_count + sum(variant_counts)`) has positive placement count and,
///   for every non-root base term, equals `sum_{parent} parent_family_count * cell_multiplicity`.
fn verify_placement_counts_conservation(model: &Model) -> Result<u128, String> {
    if !model.terms.contains_key(&model.root) {
        return Err(format!(
            "root term {:?} missing from model.terms",
            model.root
        ));
    }
    if model.terms[&model.root].variant_of.is_some() {
        return Err(format!("root term {:?} cannot be a variant", model.root));
    }
    if !model.placement_counts.keys().eq(model.terms.keys()) {
        return Err("placement_counts keys differ from model.terms keys".to_owned());
    }
    let root_count = model.placement_counts[&model.root];
    if root_count != 1 {
        return Err(format!("root placement count is {root_count}, expected 1"));
    }

    let mut family_counts: BTreeMap<TermKey, u128> = BTreeMap::new();
    for (&id, term) in &model.terms {
        let count = model.placement_counts[&id];
        match term.variant_of {
            None => {
                *family_counts.entry(id).or_default() += count;
            }
            Some(base) => {
                let Some(base_term) = model.terms.get(&base) else {
                    return Err(format!("variant {id:?} references missing base {base:?}"));
                };
                if base_term.variant_of.is_some() {
                    return Err(format!("variant {id:?} references non-base term {base:?}"));
                }
                if term.label != base_term.label {
                    return Err(format!(
                        "variant {id:?} label {:?} differs from base {base:?} label {:?}",
                        term.label, base_term.label
                    ));
                }
                if count == 0 {
                    return Err(format!(
                        "variant term {} ({id:?}) has non-positive placement count 0",
                        term.label
                    ));
                }
                *family_counts.entry(base).or_default() += count;
            }
        }
    }

    if family_counts[&model.root] != 1 {
        return Err(format!(
            "root family placement count is {}, expected 1",
            family_counts[&model.root]
        ));
    }

    let mut child_expected: BTreeMap<TermKey, u128> = BTreeMap::new();
    for (&parent, cells) in &model.cells {
        let Some(parent_term) = model.terms.get(&parent) else {
            return Err(format!(
                "cells entry references unknown parent term {parent:?}"
            ));
        };
        if parent_term.variant_of.is_some() {
            return Err(format!("variant term {parent:?} must not own cells"));
        }
        let parent_total = family_counts[&parent];
        for cell in cells {
            let Some(child_term) = model.terms.get(&cell.child) else {
                return Err(format!(
                    "cell {} in {} references unknown child {:?}",
                    cell.name, parent_term.label, cell.child
                ));
            };
            if child_term.variant_of.is_some() {
                return Err(format!(
                    "cell {} in {} references variant child {:?}",
                    cell.name, parent_term.label, cell.child
                ));
            }
            *child_expected.entry(cell.child).or_default() += parent_total;
        }
    }

    if let Some(&root_incoming) = child_expected.get(&model.root) {
        if root_incoming != 0 {
            return Err(format!(
                "root term {} is placed {root_incoming} times by parent cells",
                model.terms[&model.root].label
            ));
        }
    }

    let mut total_instances = 0u128;
    for (&base, &stored_family) in &family_counts {
        let label = &model.terms[&base].label;
        if stored_family == 0 {
            return Err(format!(
                "placed term family {label} ({base:?}) has non-positive placement count 0"
            ));
        }
        if base != model.root {
            let expected = child_expected.get(&base).copied().unwrap_or(0);
            if stored_family != expected {
                return Err(format!(
                    "placement conservation violated on {label} ({base:?}): stored {stored_family} != parent*cell sum {expected}"
                ));
            }
        }
        total_instances += stored_family;
    }

    Ok(total_instances)
}

/// Build `path` with `physical::build_archive`, reopen with `open_archive` + `load_primary`,
/// verify `replay_authored_clauses(&db)` passes with 0 unsupported physical-port clauses, and
/// verify `placement_counts` conservation.
fn verify_archive_build_and_reopen(
    path: &Path,
) -> Result<(physical::BuiltArchive, usize, usize, u128), String> {
    let dir = tempfile::tempdir().map_err(|e| format!("tempdir: {e}"))?;
    let built = physical::build_archive(path, dir.path(), ConstraintMode::Strict, false)
        .map_err(|e| format!("build_archive: {e:#}"))?;
    let (_seal, db) =
        physical::open_archive(dir.path()).map_err(|e| format!("open_archive: {e:#}"))?;
    let stored = physical::load_primary(&db).map_err(|e| format!("load_primary: {e:#}"))?;
    let replay =
        physical::replay_authored_clauses(&db).map_err(|e| format!("replay_clauses: {e:#}"))?;
    let unsupported_port_clauses: Vec<_> = replay
        .unsupported_clauses
        .iter()
        .filter(|c| c.rule == "RT_PHYSICAL_PORT")
        .collect();
    if !unsupported_port_clauses.is_empty() {
        return Err(format!(
            "{} unsupported RT_PHYSICAL_PORT clause(s) in authored replay",
            unsupported_port_clauses.len()
        ));
    }
    let total_clauses = usize::try_from(
        db.query_row("select count(*) from authored_clause", [], |r| {
            r.get::<_, i64>(0)
        })
        .map_err(|e| format!("authored_clause count: {e}"))?,
    )
    .map_err(|e| format!("authored_clause count: {e}"))?;
    let accounted = replay.verified_port_clauses
        + replay.required_proof_clauses
        + replay.unsupported_clauses.len();
    if accounted != total_clauses {
        return Err(format!(
            "authored_clause accounting mismatch: replay accounted {accounted} != stored {total_clauses}"
        ));
    }
    let conserved_instances = verify_placement_counts_conservation(&stored.model)?;
    // `built.checks.instances` counts non-root elaborated instances (`BlockTree::flat_instances`),
    // while `conserved_instances` includes the single root term (+ 1).
    if conserved_instances != built.checks.instances + 1 {
        return Err(format!(
            "conserved term placements ({conserved_instances}) != flat_instances + 1 ({})",
            built.checks.instances + 1
        ));
    }
    Ok((
        built,
        stored.model.terms.len(),
        replay.verified_port_clauses,
        conserved_instances,
    ))
}

fn physical_snapshot(design: &str, path: &Path) -> Result<String, String> {
    if design == EXPECTED_NEGATIVE_NIC_COVERAGE {
        let dir = tempfile::tempdir().map_err(|e| format!("tempdir: {e}"))?;
        let err = match physical::build_archive(path, dir.path(), ConstraintMode::Strict, false) {
            Ok(_) => {
                return Err(
                    "expected E2:NicCoverage failure on opg256-shared-nics, but build_archive succeeded"
                        .to_owned(),
                )
            }
            Err(err) => err,
        };
        let failed = err.downcast::<physical::FailedChecks>().map_err(|other| {
            format!("expected typed FailedChecks on opg256-shared-nics, got: {other:#}")
        })?;
        if failed.violations.len() != 1
            || failed.violations[0].invariant != "E2:NicCoverage"
            || !failed.violations[0]
                .message
                .contains("64 compute NICs not in any connection")
        {
            return Err(format!(
                "unexpected invariant violations on opg256-shared-nics: {:?}",
                failed.violations
            ));
        }
        return Ok(
            "expected negative verified: [E2:NicCoverage] 64 compute NICs not in any connection"
                .to_owned(),
        );
    }
    let (_built, terms, verified_ports, conserved_instances) =
        verify_archive_build_and_reopen(path)?;
    Ok(format!(
        "physical snapshot sealed & reopened: {terms} terms, {conserved_instances} conserved placements, {verified_ports} verified port clauses"
    ))
}

/// Scale & `minimal_law::assert_repeats_twice` + full-scale `physical::build_archive` composition
/// check on repeating designs.
fn term_full(design: &str, minimal_path: &Path) -> Result<String, String> {
    if !corpus_checks::minimal::is_reduced(design) {
        return Ok("not reduced: the checks ran on the design itself".to_owned());
    }
    let full_path = root().join(design);
    let full_tree = block_tree_of(&full_path)?;
    let minimal_tree = block_tree_of(minimal_path)?;
    minimal_law::assert_repeats_twice(&full_tree, &minimal_tree)?;
    if full_tree.flat_instances() <= minimal_tree.flat_instances() {
        return Err(format!(
            "full design instances ({}) not greater than minimal copy ({})",
            full_tree.flat_instances(),
            minimal_tree.flat_instances()
        ));
    }
    let (full_built, full_terms, _, full_placements) = verify_archive_build_and_reopen(&full_path)?;
    let (min_built, _, _, min_placements) = verify_archive_build_and_reopen(minimal_path)?;
    if full_placements <= min_placements {
        return Err(format!(
            "full archive placements ({full_placements}) not greater than minimal archive ({min_placements})"
        ));
    }
    let check_outcomes = |report: &fabric_validate::ValidationReport| -> Vec<(String, bool)> {
        report
            .checks()
            .iter()
            .map(|c| (c.check_name().to_owned(), c.passed))
            .collect()
    };
    let full_outcomes = check_outcomes(&full_built.checks.report);
    let min_outcomes = check_outcomes(&min_built.checks.report);
    if full_outcomes != min_outcomes {
        return Err(format!(
            "validation outcomes differ between full design and minimal copy: full {full_outcomes:?}, minimal {min_outcomes:?}"
        ));
    }
    Ok(format!(
        "full physical archive: {full_terms} terms, {full_placements} placements (minimal {min_placements}), {} checks match",
        full_outcomes.len()
    ))
}

fn block_tree_of(path: &Path) -> Result<fabric_verilog::block_tree::BlockTree, String> {
    let project = Project::load(path).map_err(|e| format!("load: {e:#}"))?;
    let mut elaborator = fabric_verilog::elaborate::Elaborator::default();
    elaborator.limits.timeout = std::time::Duration::from_secs(900);
    elaborator.limits.max_expansion = 10_000_000;
    elaborator.omit_index_copies = true;
    elaborator
        .elaborate_blocks(&project, &first_choices(&project))
        .map(|blocks| blocks.tree)
        .map_err(|e| format!("elaborate_blocks: {e:#}"))
}

struct Queue {
    state: Mutex<(VecDeque<String>, usize, f64)>,
    changed: Condvar,
    heavy: usize,
    budget: Option<f64>,
}

impl Queue {
    fn new(designs: Vec<String>, heavy: usize, budget: Option<f64>) -> Self {
        Self {
            state: Mutex::new((designs.into(), 0, 0.0)),
            changed: Condvar::new(),
            heavy,
            budget,
        }
    }

    fn admits(&self, design: &str, running: usize, reserved: f64) -> bool {
        match large_gb(design) {
            None => true,
            Some(gb) => {
                running == 0
                    || (running < self.heavy
                        && self.budget.map_or(true, |budget| reserved + gb <= budget))
            }
        }
    }

    fn next(&self) -> Option<String> {
        let mut state = self.state.lock().unwrap();
        loop {
            if state.0.is_empty() {
                return None;
            }
            let at = state
                .0
                .iter()
                .position(|d| self.admits(d, state.1, state.2));
            if let Some(at) = at {
                let design = state.0.remove(at).unwrap();
                if let Some(gb) = large_gb(&design) {
                    state.1 += 1;
                    state.2 += gb;
                }
                return Some(design);
            }
            state = self.changed.wait(state).unwrap();
        }
    }

    fn done(&self, design: &str) {
        let mut state = self.state.lock().unwrap();
        if let Some(gb) = large_gb(design) {
            state.1 -= 1;
            state.2 -= gb;
        }
        self.changed.notify_all();
    }
}

fn memory_gb() -> Option<(f64, f64)> {
    phases::memory_gb()
}

fn env_number(name: &str) -> Option<usize> {
    std::env::var(name).ok().map(|v| {
        v.parse()
            .unwrap_or_else(|_| panic!("{name} must be a number, not {v:?}"))
    })
}

fn describe(run: &DesignRun) -> String {
    let producers: Vec<String> = run
        .producers
        .iter()
        .map(|(name, seconds)| format!("{name}={seconds:.1}s"))
        .collect();
    let checks: Vec<String> = run
        .checks
        .iter()
        .map(|c| {
            let mark = match c.settled {
                Settled::Compared(_) => "ok",
                Settled::Excluded(_) => "excluded",
                Settled::Failed(_) => "FAILED",
            };
            format!("{}={:.1}s({mark})", c.check, c.seconds)
        })
        .collect();
    let phases: Vec<String> = run
        .phases
        .iter()
        .map(|(name, seconds, at)| match at {
            Some(at) => format!("{name}={seconds:.1}s@t{at:.1}"),
            None => format!("{name}={seconds:.1}s"),
        })
        .collect();
    format!(
        "corpus_sweep {} {:.1}s | producers: {} | checks: {} | phases: {}",
        run.design,
        run.seconds,
        producers.join(" "),
        checks.join(" "),
        phases.join(" ")
    )
}

fn slowest(runs: &[DesignRun], count: usize) -> Vec<String> {
    let mut order: Vec<&DesignRun> = runs.iter().collect();
    order.sort_by(|a, b| b.seconds.total_cmp(&a.seconds));
    order
        .into_iter()
        .take(count)
        .map(|run| {
            let check = run
                .checks
                .iter()
                .max_by(|a, b| a.seconds.total_cmp(&b.seconds))
                .map(|c| format!("{} {:.1}s", c.check, c.seconds))
                .unwrap_or_default();
            let phase = run
                .phases
                .iter()
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(name, s, _)| format!("{name} {s:.1}s"))
                .unwrap_or_else(|| "none".to_owned());
            format!(
                "corpus_sweep: slowest {} {:.1}s | check {check} | sub-oracle {phase}",
                run.design, run.seconds
            )
        })
        .collect()
}

struct Report {
    counts: Vec<String>,
    failures: Vec<String>,
}

fn summarize(runs: &[DesignRun], designs: &[String], corpus: &[String], full: bool) -> Report {
    let mut counts = Vec::new();
    let mut failures = Vec::new();
    for check in CHECKS.into_iter().filter(|c| active(c)) {
        let (mut compared, mut skipped, mut seconds) = (0, 0, 0.0);
        for design in designs {
            let run = runs
                .iter()
                .find(|r| &r.design == design)
                .and_then(|r| r.checks.iter().find(|c| c.check == check));
            match run {
                None => failures.push(format!("[{check}] {design} was not run")),
                Some(c) => {
                    seconds += c.seconds;
                    match &c.settled {
                        Settled::Compared(_) => compared += 1,
                        Settled::Excluded(_) => skipped += 1,
                        Settled::Failed(failure) => failures.push(format!("[{check}] {failure}")),
                    }
                }
            }
        }
        if full {
            for stale in stale_entries(corpus, &[excluded(check)]) {
                failures.push(format!("[{check}] {stale}"));
            }
        }
        counts.push(format!(
            "corpus_sweep: {check} {compared}/{} ({skipped} excluded, {seconds:.0}s summed over designs)",
            designs.len()
        ));
    }
    Report { counts, failures }
}

#[derive(Debug)]
struct Shard {
    name: String,
    designs: Vec<String>,
    #[allow(dead_code)]
    side_by_side_peak_gb: Option<f64>,
    overlapped_peak_gb: Option<f64>,
}

fn shards() -> Vec<Shard> {
    let text = std::fs::read_to_string(root().join("tests/verilog/oracles/corpus-shards.json"))
        .expect("tests/verilog/oracles/corpus-shards.json is readable");
    let file: serde_json::Value = serde_json::from_str(&text).expect("corpus-shards.json parses");
    file["shards"]
        .as_array()
        .expect("corpus-shards.json has a shards list")
        .iter()
        .map(|shard| Shard {
            side_by_side_peak_gb: shard["side_by_side_peak_gb"].as_f64(),
            overlapped_peak_gb: shard["overlapped_peak_gb"].as_f64(),
            name: shard["name"]
                .as_str()
                .expect("a shard has a name")
                .to_owned(),
            designs: shard["designs"]
                .as_array()
                .expect("a shard has a designs list")
                .iter()
                .map(|d| d.as_str().expect("a design is a path").to_owned())
                .collect(),
        })
        .collect()
}

fn shard_problems(all: &[String], shards: &[Shard]) -> Vec<String> {
    let mut problems = Vec::new();
    let mut seen: std::collections::BTreeMap<&str, Vec<&str>> = Default::default();
    let mut names = std::collections::BTreeSet::new();
    for shard in shards {
        if !names.insert(shard.name.as_str()) {
            problems.push(format!("shard {} is listed twice", shard.name));
        }
        if shard.designs.is_empty() {
            problems.push(format!("shard {} has no design", shard.name));
        }
        for design in &shard.designs {
            seen.entry(design).or_default().push(&shard.name);
        }
    }
    for design in all {
        match seen.get(design.as_str()).map(Vec::as_slice) {
            None | Some([]) => problems.push(format!("{design} is in no shard")),
            Some([_]) => {}
            Some(many) => problems.push(format!("{design} is in {} shards: {many:?}", many.len())),
        }
    }
    for design in seen.keys() {
        if !all.iter().any(|d| d == design) {
            problems.push(format!("{design} is in a shard but not in the manifest"));
        }
    }
    problems
}

fn selected_shard() -> Option<Shard> {
    let name = std::env::var("CORPUS_SWEEP_SHARD")
        .ok()
        .filter(|n| !n.is_empty())?;
    let mut all = shards();
    let names: Vec<String> = all.iter().map(|s| s.name.clone()).collect();
    let at = all.iter().position(|s| s.name == name).unwrap_or_else(|| {
        panic!("CORPUS_SWEEP_SHARD={name:?} is no shard; the shards are {names:?}")
    });
    Some(all.swap_remove(at))
}

#[test]
fn rack_to_chip_counts_idle_interiors_without_hiding_an_isolated_switch() {
    let original = root().join("examples/designs/rack-to-chip");
    for isolated in [false, true] {
        let mut recipe = corpus_checks::minimal::Recipe {
            parameters: [
                ("SERVER_COUNT".into(), 2.into()),
                ("GPU_SERVER_COUNT".into(), 0.into()),
            ]
            .into(),
            ..Default::default()
        };
        if isolated {
            recipe.replace.push((
                "endmodule".into(),
                "    wire [31:0] spare_ports;\n    rt_spine32 spare(.p(spare_ports));\nendmodule"
                    .into(),
            ));
        }
        let copy = corpus_checks::minimal::stage(&original, &recipe);
        let constraints = copy.design.with_file_name("constraints.tcl");
        let script = std::fs::read_to_string(&constraints).unwrap();
        std::fs::write(&constraints, script.replace("$i < 8", "$i < 2")).unwrap();

        let flat_calls = fabric_engine::model_store::flat_expansions_on_this_thread();
        let archive = tempfile::tempdir().unwrap();
        let built =
            physical::build_archive(&copy.design, archive.path(), ConstraintMode::Strict, false);
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            flat_calls
        );
        if isolated {
            let err = built
                .err()
                .expect("isolated switch must fail graph.no_partitions");
            match err.downcast::<physical::FailedChecks>() {
                Ok(failed) => {
                    let row = failed
                        .checks
                        .report
                        .checks()
                        .iter()
                        .find(|check| check.check_name() == "graph.no_partitions")
                        .unwrap();
                    assert!(!row.passed, "{row:?}");
                }
                Err(error) => {
                    assert!(
                        format!("{error:#}").contains("`graph.no_partitions`"),
                        "{error:#}"
                    );
                }
            }
        } else {
            let built = built.unwrap();
            let row = built
                .checks
                .report
                .checks()
                .iter()
                .find(|check| check.check_name() == "graph.no_partitions")
                .unwrap();
            assert!(row.passed, "{row:?}");
            assert_eq!(
                row.details.as_ref().unwrap()["components_without_endpoints_or_switches"],
                22
            );
            assert_eq!(
                row.message,
                "graph has 1 connected component(s) with 140 vertices"
            );
        }
    }
}

#[test]
fn a_finishing_sweep_cannot_delete_another_readers_staged_inputs() {
    use corpus_checks::minimal;
    use std::sync::Barrier;

    let design = "examples/designs/cm-2-subcube/design.v";
    let reader = minimal::design_path(design);
    let manifest = reader.with_file_name("design.json");
    let other = minimal::design_path(design);
    let other_manifest = other.with_file_name("design.json");
    assert!(manifest.is_file() && other_manifest.is_file());
    let barrier = Barrier::new(2);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            barrier.wait();
            barrier.wait();
            Project::load(&reader.design)
                .expect("reader still owns both the source and its manifest");
        });
        barrier.wait();
        drop(other);
        barrier.wait();
        assert!(!other_manifest.exists());
    });
    drop(reader);
    assert!(
        !manifest.exists(),
        "last reader left a staged directory behind"
    );
}

#[test]
fn every_minimal_copy_is_of_a_corpus_design_and_stages_without_duplicated_files() {
    let all = corpus();
    let manifest: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root().join("tests/verilog/oracles/corpus-minimal.json")).unwrap(),
    )
    .unwrap();
    for design in corpus_checks::minimal::reduced_designs() {
        assert!(all.contains(&design), "{design} is no corpus design");
        let staged = corpus_checks::minimal::design_path(&design);
        assert!(staged.is_file(), "{design}: nothing staged");
        assert_ne!(staged.design, root().join(&design), "{design}: not staged");
        let variant = &manifest["variants"][&design];
        let original: serde_json::Value = serde_json::from_slice(
            &std::fs::read(root().join(&design).with_file_name("design.json")).unwrap(),
        )
        .unwrap();
        let staged_manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(staged.with_file_name("design.json")).unwrap())
                .unwrap();
        for (name, value) in variant["parameters"].as_object().into_iter().flatten() {
            let declared = original["parameters"].get(name).is_some()
                || std::fs::read_to_string(root().join(&design))
                    .unwrap()
                    .contains(&format!("{name}="));
            assert!(declared, "{design}: {name} is no parameter of the design");
            assert_eq!(&staged_manifest["parameters"][name], value, "{design}");
            assert!(value.as_u64().is_some_and(|v| v >= 2), "{design}: {name}");
            if let Some(full) = original["parameters"][name].as_u64() {
                assert!(
                    value.as_u64().unwrap() < full,
                    "{design}: {name} not reduced"
                );
            }
        }
    }
}

#[test]
fn the_minimal_copy_law_accepts_a_copy_that_repeats_and_refuses_one_that_does_not() {
    use corpus_checks::minimal::{stage, Recipe};
    let original = root().join("examples/designs/hyperscale-200mw");
    let sized = |rows: u64, racks: u64, leaf_racks: u64, uplinks: u64, spines: u64| {
        let recipe = Recipe::from_json(&serde_json::json!({"parameters": {
            "ROWS": rows, "RACKS": racks, "LEAF_RACKS": leaf_racks, "UPLINKS": uplinks, "SPINES": spines}}));
        let staged = stage(&original, &recipe);
        let tree = block_tree_of(&staged.design).expect("the block tree");
        (staged, tree)
    };
    let (_a, bigger) = sized(4, 5, 3, 4, 3);
    let (_b, minimal) = sized(2, 3, 2, 2, 2);
    minimal_law::assert_repeats_twice(&bigger, &minimal).expect("a copy that repeats");
    let (_c, one_row) = sized(1, 3, 2, 2, 2);
    let error = minimal_law::assert_repeats_twice(&bigger, &one_row).unwrap_err();
    assert!(error.contains("at least twice"), "{error}");
    let other = stage(&root().join("examples/designs/clos"), &Recipe::default());
    let clos = block_tree_of(&other.design).expect("the block tree");
    let error = minimal_law::assert_repeats_twice(&bigger, &clos).unwrap_err();
    assert!(error.contains("shape"), "{error}");
}

#[test]
fn every_minimal_copy_places_every_repeated_module_at_least_twice() {
    let mut failures = Vec::new();
    for design in corpus_checks::minimal::reduced_designs() {
        let result = block_tree_of(&root().join(&design)).and_then(|full| {
            let minimal = block_tree_of(&corpus_checks::minimal::design_path(&design))?;
            minimal_law::assert_repeats_twice(&full, &minimal)
        });
        if let Err(why) = result {
            failures.push(format!("{design}: {why}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn the_esp32_designs_stage_as_minimal_copies_that_keep_their_structure() {
    let root_dir = corpus_checks::minimal::external_root();
    if !root_dir.join("nanodc/computwin/design.v").is_file() {
        eprintln!(
            "the_esp32_designs_stage_as_minimal_copies...: no copies under {} (F1_EXTERNAL_ROOT): not run",
            root_dir.display()
        );
        return;
    }
    for (key, dir) in [
        ("xiao-v2", "xiao-cluster/computwin"),
        ("xiao-v1-pico", "xiao-cluster/computwin"),
        ("nanodc", "nanodc/computwin"),
    ] {
        let staged = corpus_checks::minimal::external(key);
        let (_, _, _, min_placements) = verify_archive_build_and_reopen(&staged.design)
            .unwrap_or_else(|e| panic!("{key}: the minimal copy builds: {e}"));
        let recipe = corpus_checks::minimal::external_recipe(key).unwrap();
        let whole = corpus_checks::minimal::stage(
            &root_dir.join(dir),
            &corpus_checks::minimal::Recipe {
                manifest: recipe.manifest.clone(),
                ..Default::default()
            },
        );
        let full = block_tree_of(&whole.design).unwrap_or_else(|e| panic!("{key}: {e}"));
        let minimal = block_tree_of(&staged.design).unwrap_or_else(|e| panic!("{key}: {e}"));
        minimal_law::assert_repeats_twice(&full, &minimal).unwrap_or_else(|e| panic!("{key}: {e}"));
        if key == "nanodc" {
            assert!(min_placements < full.flat_instances() + 1);
            assert!(min_placements >= 2 * 8, "two subcubes of eight blades");
        }
    }
}

#[test]
fn every_corpus_design_is_in_exactly_one_shard() {
    let problems = shard_problems(&corpus(), &shards());
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn a_bad_shard_assignment_is_refused() {
    let shard = |name: &str, designs: &[&str]| Shard {
        side_by_side_peak_gb: None,
        overlapped_peak_gb: None,
        name: name.to_owned(),
        designs: designs.iter().map(|d| (*d).to_owned()).collect(),
    };
    let all: Vec<String> = ["a", "b", "c"].iter().map(|d| (*d).to_owned()).collect();
    assert!(shard_problems(&all, &[shard("x", &["a", "b"]), shard("y", &["c"])]).is_empty());
    let none = shard_problems(&all, &[shard("x", &["a", "b"])]);
    assert_eq!(none, ["c is in no shard"]);
    let two = shard_problems(&all, &[shard("x", &["a", "b"]), shard("y", &["b", "c"])]);
    assert_eq!(two.len(), 1);
    assert!(two[0].starts_with("b is in 2 shards"), "{two:?}");
    let unknown = shard_problems(&all, &[shard("x", &["a", "b", "c", "d"])]);
    assert_eq!(unknown, ["d is in a shard but not in the manifest"]);
    let same = shard_problems(&all, &[shard("x", &["a", "b", "c"]), shard("x", &[])]);
    assert_eq!(same.len(), 2, "{same:?}");
}

#[test]
#[ignore = "XL: elaborates and builds the whole native corpus once and runs every analytical soundness law on it"]
fn every_differential_comparison_holds_across_the_native_corpus() {
    let started = Instant::now();
    phases::sweep_started();
    let all = corpus();
    let only = std::env::var("CORPUS_SWEEP_ONLY").unwrap_or_default();
    let shard = selected_shard();
    if let Some(shard) = &shard {
        let problems = shard_problems(&all, &shards());
        assert!(problems.is_empty(), "{}", problems.join("\n"));
        eprintln!(
            "corpus_sweep: shard {} of the corpus ({} designs)",
            shard.name,
            shard.designs.len()
        );
    }
    let mut designs: Vec<String> = all
        .iter()
        .filter(|d| only.split(',').any(|part| d.contains(part)))
        .filter(|d| shard.as_ref().map_or(true, |s| s.designs.contains(d)))
        .cloned()
        .collect();
    assert!(
        !designs.is_empty(),
        "no corpus design contains {only:?} in the selected shard"
    );
    designs.sort_by_key(|d| (!is_large(d), start_rank(d)));
    let jobs = env_number("CORPUS_SWEEP_JOBS")
        .unwrap_or_else(|| {
            std::thread::available_parallelism()
                .map(usize::from)
                .unwrap_or(1)
                .min(16)
        })
        .max(1);
    let heavy = env_number("CORPUS_SWEEP_HEAVY").unwrap_or(5).max(1);
    eprintln!(
        "corpus_sweep: {} designs, {jobs} workers, at most {heavy} large at once within {:?} GB",
        designs.len(),
        heavy_budget_gb()
    );
    if let Some(names) = selected_checks() {
        eprintln!(
            "corpus_sweep: PARTIAL RUN, only the checks {names:?} (CORPUS_SWEEP_CHECKS); this is not the gate's run and must not count as it"
        );
    }
    let queue = Queue::new(designs.clone(), heavy, heavy_budget_gb());
    let finished = Mutex::new(Vec::new());
    let sweep_done = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let mut waited = 0u64;
            while !sweep_done.load(std::sync::atomic::Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_secs(1));
                waited += 1;
                if waited % 30 == 0 {
                    if let Some((now, peak)) = memory_gb() {
                        eprintln!(
                            "corpus_sweep: memory t={:.0}s rss={now:.1}GB peak={peak:.1}GB",
                            started.elapsed().as_secs_f64()
                        );
                    }
                }
            }
        });
        let mut workers = Vec::new();
        for _ in 0..jobs.min(designs.len()) {
            workers.push(scope.spawn(|| {
                while let Some(design) = queue.next() {
                    let run = run_design(&design);
                    eprintln!("{}", describe(&run));
                    if std::env::var_os("CORPUS_SWEEP_COUNTS").is_some() {
                        for c in &run.checks {
                            if let Settled::Compared(text) = &c.settled {
                                eprintln!("counts {} {}: {text}", run.design, c.check);
                            }
                        }
                    }
                    finished.lock().unwrap().push(run);
                    queue.done(&design);
                }
            }));
        }
        let outcomes: Vec<_> = workers.into_iter().map(|w| w.join()).collect();
        sweep_done.store(true, std::sync::atomic::Ordering::Relaxed);
        for outcome in outcomes {
            if let Err(panic) = outcome {
                std::panic::resume_unwind(panic);
            }
        }
    });
    let runs = finished.into_inner().unwrap();
    let report = summarize(
        &runs,
        &designs,
        &all,
        only.is_empty() && selected_checks().is_none(),
    );
    for line in &report.counts {
        eprintln!("{line}");
    }
    for line in slowest(&runs, 5) {
        eprintln!("{line}");
    }
    if selected_checks().is_some() {
        eprintln!("corpus_sweep: PARTIAL RUN (CORPUS_SWEEP_CHECKS): not the gate's run");
    }
    eprintln!(
        "corpus_sweep: {} designs in {:.0}s wall",
        designs.len(),
        started.elapsed().as_secs_f64()
    );
    if report.failures.is_empty() && selected_checks().is_none() {
        let mut swept = designs.clone();
        swept.sort();
        eprintln!(
            "COMPUTWIN_CORPUS_SWEPT {}",
            serde_json::json!({
                "shard": shard.as_ref().map(|s| s.name.as_str()),
                "designs": swept,
                "checks": CHECKS,
                "coverage_variants": [],
                "coverage_needed": [],
            })
        );
    }
    assert!(
        report.failures.is_empty(),
        "{} failures:\n{}",
        report.failures.len(),
        report.failures.join("\n")
    );
}

fn synthetic(design: &str, outcomes: &[(&'static str, Result<&str, &str>)]) -> DesignRun {
    let mut run = DesignRun::new(design);
    for (check, outcome) in outcomes {
        let result = outcome.map(str::to_owned).map_err(str::to_owned);
        run.check(check, move || result);
    }
    run.fail_rest("not run");
    run
}

#[test]
fn failures_are_collected_per_design_and_check() {
    let ok = [
        ("block_tree", Ok("a")),
        ("net_classes", Ok("b")),
        ("native_frontend", Ok("c")),
        ("aspect_keys", Ok("d")),
        ("term_full", Ok("e")),
        ("physical_snapshot", Ok("f")),
    ];
    let good = synthetic("examples/designs/good/design.v", &ok);
    let mut bad_outcomes = ok.to_vec();
    bad_outcomes[1] = ("net_classes", Err("node counts 3 against 4"));
    bad_outcomes[5] = ("physical_snapshot", Err("placement conservation violated"));
    let bad = synthetic("examples/designs/bad/design.v", &bad_outcomes);
    let designs = vec![good.design.clone(), bad.design.clone()];
    let report = summarize(&[good, bad], &designs, &designs, false);
    assert_eq!(report.failures.len(), 2, "{:?}", report.failures);
    assert!(report.failures[0]
        .starts_with("[net_classes] examples/designs/bad/design.v does not compare"));
    assert!(report.failures[0].contains("node counts 3 against 4"));
    assert!(report.failures[1].starts_with("[physical_snapshot] "));
    assert!(
        report.counts[0].contains("block_tree 2/2"),
        "{:?}",
        report.counts
    );
    assert!(
        report.counts[1].contains("net_classes 1/2"),
        "{:?}",
        report.counts
    );
    let missing = summarize(&[], &designs, &designs, false);
    assert_eq!(missing.failures.len(), 2 * CHECKS.len());
}

#[test]
fn a_panicking_check_fails_alone() {
    let mut run = DesignRun::new("examples/designs/x/design.v");
    run.check("block_tree", || panic!("assertion failed: a == b"));
    run.check("net_classes", || Ok("fine".into()));
    assert!(matches!(&run.checks[0].settled, Settled::Failed(f) if f.contains("assertion failed")));
    assert!(matches!(run.checks[1].settled, Settled::Compared(_)));
}

#[test]
fn every_traced_step_prints_a_start_and_an_end_line() {
    let lines = Mutex::new(Vec::<String>::new());
    let emit = |l: &str| lines.lock().unwrap().push(l.to_owned());
    phases::step_to(&emit, "d", "producer", "native", || ());
    let _ = catch_unwind(AssertUnwindSafe(|| {
        phases::step_to(&emit, "d", "check", "physical_snapshot", || {
            panic!("a law fails")
        })
    }));
    phases::step_to(&emit, "d", "check", "outer", || {
        phases::step_to(&emit, "d", "phase", "inner", || ())
    });
    let lines = lines.into_inner().unwrap();
    assert_eq!(lines.len(), 8, "{lines:?}");
    for name in ["native", "physical_snapshot", "outer", "inner"] {
        let own: Vec<&String> = lines
            .iter()
            .filter(|l| l.contains(&format!(" {name} ")))
            .collect();
        assert_eq!(own.len(), 2, "{name}: {own:?}");
        assert!(own[0].contains(" start t="), "{own:?}");
        assert!(
            own[1].contains(" end t=") && own[1].contains(" lasted="),
            "{own:?}"
        );
    }
    assert_eq!(phases::step("small", "check", "x", || 7), 7);
}

#[test]
fn a_panicking_check_fails_alone_when_checks_overlap() {
    let design = "examples/designs/x/design.v";
    let mut run = DesignRun::new(design);
    let (side, beside, joined_late) = std::thread::scope(|scope| {
        let side = scope.spawn(|| {
            let mut side = DesignRun::new(design);
            side.check("block_tree", || panic!("assertion failed: a == b"));
            side.check("net_classes", || Ok("fine".into()));
            side
        });
        let beside = scope.spawn(|| timed(design, "physical_snapshot", || Ok("fine".into())));
        let late = timed(design, "term_full", || panic!("assertion failed: c == d"));
        (joined(side), joined(beside), late)
    });
    run.producers.splice(0..0, side.producers);
    run.checks.extend(side.checks);
    run.checks.extend([beside, joined_late]);
    run.fail_rest("not run");
    let settled = |name: &str| {
        &run.checks
            .iter()
            .find(|c| c.check == name)
            .unwrap_or_else(|| panic!("{name} has no run"))
            .settled
    };
    assert!(matches!(settled("block_tree"), Settled::Failed(f) if f.contains("a == b")));
    assert!(matches!(settled("net_classes"), Settled::Compared(_)));
    assert!(matches!(settled("physical_snapshot"), Settled::Compared(_)));
    assert!(matches!(settled("term_full"), Settled::Failed(f) if f.contains("c == d")));
    assert_eq!(run.checks.len(), CHECKS.len(), "no check twice or lost");
}

#[test]
fn physical_snapshot_law_passes_and_rejects_broken_placement_counts() {
    let snapshot = |design| physical_snapshot(design, &corpus_checks::minimal::design_path(design));
    let ok = snapshot("examples/designs/minimal-leaf-spine/design.v").unwrap();
    assert!(ok.contains("1 verified port clauses"), "{ok}");

    let neg = snapshot(EXPECTED_NEGATIVE_NIC_COVERAGE).unwrap();
    assert!(neg.contains("E2:NicCoverage"), "{neg}");

    let dir = tempfile::tempdir().unwrap();
    let path = root().join("examples/designs/minimal-leaf-spine/design.v");
    physical::build_archive(&path, dir.path(), ConstraintMode::Strict, false).unwrap();
    let (_seal, db) = physical::open_archive(dir.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    assert!(verify_placement_counts_conservation(&stored.model).is_ok());

    let mut bad_root = stored.model.clone();
    *bad_root.placement_counts.get_mut(&bad_root.root).unwrap() = 2;
    assert!(verify_placement_counts_conservation(&bad_root)
        .unwrap_err()
        .contains("root placement count"));

    let non_root = *stored
        .model
        .terms
        .keys()
        .find(|&&k| k != stored.model.root)
        .unwrap();
    let mut bad_zero = stored.model.clone();
    *bad_zero.placement_counts.get_mut(&non_root).unwrap() = 0;
    assert!(verify_placement_counts_conservation(&bad_zero)
        .unwrap_err()
        .contains("non-positive placement count"));

    let mut bad_sum = stored.model.clone();
    *bad_sum.placement_counts.get_mut(&non_root).unwrap() += 1;
    assert!(verify_placement_counts_conservation(&bad_sum)
        .unwrap_err()
        .contains("placement conservation violated"));
}
