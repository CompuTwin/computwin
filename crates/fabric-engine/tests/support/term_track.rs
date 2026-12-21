//! The term track over one project, for the tests that assert both tracks (RT-ARCH-814 step
//! 4b.5d): the flat build is the oracle, `term_lower` is run on the same sources.
#![allow(dead_code)]
#[path = "corpus/wiring_law.rs"]
pub mod wiring_law;

use fabric_engine::build::{term_lower, BuildCx};
use fabric_model::FabricDef;
use fabric_verilog::{elaborate::Elaborator, project::Project};
use std::{collections::BTreeMap, path::Path, time::Duration};

/// Run `f` on the build context of the project at `design` (no constraints).
pub fn with_cx<T>(
    design: &Path,
    f: impl FnOnce(&BuildCx<'_>) -> Result<T, String>,
) -> Result<T, String> {
    let project = Project::load(design).map_err(|e| format!("load: {e:#}"))?;
    let (registry, _) = fabric_engine::verilog::read_specifications(&project)
        .map_err(|e| format!("specifications: {e:#}"))?;
    let mut elaborator = Elaborator::default();
    elaborator.limits.timeout = Duration::from_secs(900);
    elaborator.limits.max_expansion = 10_000_000;
    let blocks = elaborator
        .elaborate_blocks(&project, &BTreeMap::new())
        .map_err(|e| format!("elaborate_blocks: {e:#}"))?;
    let cx = BuildCx::new(&blocks, &registry).map_err(|e| format!("{e:#}"))?;
    f(&cx)
}

/// The words with which the term track refuses the project, or `None` when it builds.
pub fn term_error(design: &Path) -> Option<String> {
    with_cx(design, |cx| {
        term_lower(cx).map(|_| ()).map_err(|e| format!("{e:#}"))
    })
    .err()
}

/// The power and route oracles on the project: the term track's power network and fabric
/// services equal the flat build's `flat`.
pub fn oracles(design: &Path, flat: &FabricDef) -> Result<wiring_law::PowerCounts, String> {
    with_cx(design, |cx| {
        let model = term_lower(cx).map_err(|e| format!("term_lower: {e:#}"))?;
        wiring_law::check_route_law(cx, &model, flat)?;
        wiring_law::check_power_law(cx, &model, flat)
    })
}
