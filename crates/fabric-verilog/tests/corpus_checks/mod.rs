#![allow(dead_code, unused_imports)]
//! The corpus comparisons, as functions over already-built producers (RT-ARCH-814).
//!
//! Every differential test of the native corpus (block tree, native front end, aspect keys, net
//! classes, memoized checks, normalized rows) compares one producer's output with an oracle's. The
//! comparison lives here, once, and takes the producers' outputs by reference. Two callers use it:
//!
//! * each differential test file runs it on a small representative subset in the default lane,
//!   building the few producers it needs itself;
//! * `crates/fabric-engine/tests/corpus_sweep.rs` runs it on the whole corpus in the XL lane,
//!   building each expensive producer (yosys elaboration, native elaboration, block tree, flat
//!   lowering) once per design and sharing it across every check.
//!
//! Included by path (`#[path = ".../corpus_checks/mod.rs"] mod corpus_checks;`) from the
//! `fabric-verilog` integration binary and from the `fabric-engine` test targets, so a check
//! module refers to its siblings as `crate::corpus_checks`.
use fabric_verilog::{
    block_tree::BlockTree,
    elaborate::{ElaboratedDesign, Elaborator, Frontend, Limits},
    project::{ParameterValue, Project},
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};

pub mod aspect_keys;
pub mod block_tree;
pub mod minimal;
pub mod native_frontend;

pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Every design of the native corpus manifest, as paths relative to the repository root.
pub fn corpus() -> Vec<String> {
    let manifest: Value = serde_json::from_str(
        &std::fs::read_to_string(root().join("tests/verilog/oracles/corpus-native-manifest.json"))
            .unwrap(),
    )
    .unwrap();
    manifest["examples"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect()
}

/// The named example designs, which must all be in the corpus.
pub fn representative(names: &[&str]) -> Vec<String> {
    let designs = corpus();
    let subset: Vec<String> = names
        .iter()
        .map(|n| format!("examples/designs/{n}/design.v"))
        .filter(|d| designs.contains(d))
        .collect();
    assert_eq!(
        subset.len(),
        names.len(),
        "every representative design is in the corpus: {subset:?}"
    );
    subset
}

/// An elaborator for one corpus design with the budgets the corpus needs.
pub fn elaborator(project: &Project, frontend: Frontend) -> Elaborator {
    let mut elaborator = Elaborator::default();
    elaborator.frontend = frontend;
    elaborator.limits.timeout = Duration::from_secs(900);
    // The corpus holds designs above the default 1,000,000 flat instances (Colossus is the largest).
    elaborator.limits.max_expansion = 10_000_000;
    // A design that authors larger budgets (Blue Gene/L: 4 GiB of netlist, an hour) gets them, as
    // `ResolutionLimits::with_budgets` would give it.
    let authored = &project.manifest.resource_budgets;
    if let Some(seconds) = authored.elaboration_seconds {
        elaborator.limits.timeout = elaborator.limits.timeout.max(Duration::from_secs(seconds));
    }
    if let Some(bytes) = authored.elaboration_output_bytes {
        elaborator.limits.max_output_bytes = elaborator.limits.max_output_bytes.max(bytes);
    }
    elaborator
}

/// The first value of every parameter domain, the choices of a plain run.
pub fn first_choices(project: &Project) -> BTreeMap<String, ParameterValue> {
    project
        .manifest
        .parameter_domains
        .iter()
        .map(|(name, domain)| (name.clone(), domain[0].clone()))
        .collect()
}

/// The choices a compile resolved to, read from its evidence, for the domains the project declares.
pub fn resolved_choices(
    project: &Project,
    evidence_parameters: &BTreeMap<String, ParameterValue>,
) -> Result<BTreeMap<String, ParameterValue>, String> {
    project
        .manifest
        .parameter_domains
        .keys()
        .map(|name| {
            let value = evidence_parameters
                .get(name)
                .ok_or_else(|| format!("resolved parameter {name} missing from the evidence"))?;
            Ok((name.clone(), value.clone()))
        })
        .collect()
}

/// The pinned-toolchain elaboration of a project with the given choices, and the limits it ran under.
pub fn elaborate_yosys(
    project: &Project,
    choices: &BTreeMap<String, ParameterValue>,
) -> (anyhow::Result<ElaboratedDesign>, Limits) {
    let elaborator = elaborator(project, Frontend::Yosys);
    let design = elaborator.elaborate(project, choices);
    (design, elaborator.limits)
}

pub fn build_tree(limits: &Limits, design: &ElaboratedDesign) -> Result<BlockTree, String> {
    BlockTree::build(
        &design.top,
        &design.modules,
        &design.declarations,
        limits.max_unique_work,
        limits.max_depth,
    )
    .map_err(|e| format!("block tree: {e:#}"))
}

/// How one check settled for one design, against its explicit exclusion list.
#[derive(Debug, PartialEq, Eq)]
pub enum Settled {
    /// It compared; the line says what was compared.
    Compared(String),
    /// A listed design that still fails, with the reason it is listed.
    Excluded(String),
    /// A regression, or an exclusion that no longer holds.
    Failed(String),
}

/// A listed design must keep failing and an unlisted one must compare, so neither a regression nor
/// a quiet fix goes unnoticed.
pub fn settle(design: &str, excluded: &[(&str, &str)], result: Result<String, String>) -> Settled {
    let excluded = excluded.iter().find(|(name, _)| *name == design);
    match (result, excluded) {
        (Ok(line), None) => Settled::Compared(line),
        (Err(error), Some((_, reason))) => {
            Settled::Excluded(format!("excluded ({reason}): {error}"))
        }
        (Err(error), None) => Settled::Failed(format!("{design} does not compare: {error}")),
        (Ok(_), Some((_, reason))) => {
            Settled::Failed(format!("{design} is excluded ({reason}) but now compares"))
        }
    }
}

/// List entries that name no corpus design.
pub fn stale_entries(designs: &[String], lists: &[&[(&str, &str)]]) -> Vec<String> {
    lists
        .iter()
        .flat_map(|list| list.iter())
        .filter(|(name, _)| !designs.iter().any(|d| d == name))
        .map(|(name, _)| format!("list entry {name} is not a corpus design"))
        .collect()
}

/// The default-lane subset sweep of one check: run it on each design, settle it, and return the
/// failures.
pub fn sweep_subset(
    check: &str,
    designs: &[String],
    excluded: &[(&str, &str)],
    run: impl Fn(&str) -> Result<String, String>,
) -> Vec<String> {
    let mut failures = Vec::new();
    for design in designs {
        match settle(design, excluded, run(design)) {
            Settled::Compared(line) => eprintln!("{check} {design} {line}"),
            Settled::Excluded(line) => eprintln!("{check} {design} {line}"),
            Settled::Failed(failure) => failures.push(failure),
        }
    }
    failures
}
