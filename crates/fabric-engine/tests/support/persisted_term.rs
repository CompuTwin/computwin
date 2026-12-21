#![allow(dead_code)]
//! The persisted-model checks of the term track on one project (`fabric_engine::build::model_checks`).
use fabric_engine::build::{
    model_checks::{self, Inputs, PersistedReport},
    scoped, term_lower, BuildCx,
};
use fabric_model::normalized::Model;
use fabric_verilog::{
    constraints::Evaluated,
    elaborate::{BlockDesign, Elaborator, Evidence},
    project::{project_relative, Project},
};
use std::{collections::BTreeMap, path::Path, time::Duration};

/// The blocks of the project, as the term track reads them.
pub fn blocks_of(project: &Project) -> Result<BlockDesign, String> {
    let mut elaborator = Elaborator::default();
    elaborator.limits.timeout = Duration::from_secs(900);
    elaborator.limits.max_expansion = 10_000_000;
    elaborator.omit_index_copies = true;
    let mut blocks = elaborator
        .elaborate_blocks(project, &BTreeMap::new())
        .map_err(|e| format!("elaborate_blocks: {e:#}"))?;
    blocks
        .order_term_cells()
        .map_err(|e| format!("order_term_cells: {e:#}"))?;
    Ok(blocks)
}

/// Run `f` on the term build of the project at `design`: the context, the model `term_lower`
/// returned (mutable, for the tests that tamper a row), the evaluated constraints, the relativized
/// elaboration evidence, and the project root.
pub fn with_term_parts<T>(
    design: &Path,
    f: impl FnOnce(&BuildCx<'_>, &mut Model, &mut Evaluated, &mut Evidence, &Path) -> T,
) -> Result<T, String> {
    let project = Project::load(design).map_err(|e| format!("load: {e:#}"))?;
    let (registry, _) = fabric_engine::verilog::read_specifications(&project)
        .map_err(|e| format!("specifications: {e:#}"))?;
    let blocks = blocks_of(&project)?;
    let constraints =
        scoped::evaluate(&project, &blocks).map_err(|e| format!("scoped evaluation: {e:#}"))?;
    let cx = BuildCx::for_compilation(&blocks, &registry)
        .map_err(|e| format!("{e:#}"))?
        .with_scoped(&constraints);
    let mut model = term_lower(&cx).map_err(|e| format!("{e:#}"))?;
    let mut mutable_constraints = constraints.clone();
    let mut evidence = blocks.evidence.clone();
    for input in &mut evidence.inputs {
        input.path = project_relative(&project.root, &input.path)
            .ok_or_else(|| format!("project_relative failed: {}", input.path.display()))?
            .into();
    }
    Ok(f(
        &cx,
        &mut model,
        &mut mutable_constraints,
        &mut evidence,
        &project.root,
    ))
}

/// Run `f` on the term build of the project at `design` with default persisted-check `Inputs`.
pub fn with_term<T>(
    design: &Path,
    f: impl FnOnce(&BuildCx<'_>, &mut Model, &Evaluated, &Inputs<'_>) -> T,
) -> Result<T, String> {
    with_term_parts(design, |cx, model, constraints, evidence, root| {
        let resolution = Default::default();
        let inputs = Inputs {
            evidence,
            root,
            resolution: &resolution,
            bandwidth_member_sources: Vec::new(),
            mode: fabric_model::optical::ConstraintMode::Strict,
            decided: Default::default(),
        };
        f(cx, model, constraints, &inputs)
    })
}

/// Run the term track and its persisted checks over `design` (a `design.json` or `design.v`).
/// `Err` is the term track's error in its words.
pub fn term_report(design: &Path) -> Result<PersistedReport, String> {
    with_term(design, |cx, model, constraints, inputs| {
        model_checks::persisted_checks(cx, model, constraints, inputs).map_err(|e| format!("{e:#}"))
    })?
}
