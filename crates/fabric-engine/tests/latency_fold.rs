#![cfg(feature = "verilog")]
//! RT-ARCH-814 step 4b.6-1e: the latency fold of the term track (`build::latency_fold`) against
//! independent per-domain latency bounds, on the reduced 2GW builds, the corpus designs that bound
//! latency and 200MW with a test-only overlay, with mutations that make a domain fail certification.
#[path = "support/hyperscale_closed_form.rs"]
#[allow(dead_code)]
mod closed_form;
#[allow(dead_code)]
#[path = "../../fabric-verilog/tests/corpus_checks/mod.rs"]
mod corpus_checks;

use corpus_checks::{resolved_choices, root};
use fabric_engine::build::{constraints::Whole, term_lower_with_report, BuildCx};
use fabric_engine::model_store::{physical, StoredModel};
use fabric_verilog::{constraints::ConfiguredCable, elaborate::Elaborator, project::Project};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Clone, Debug, serde::Deserialize)]
struct CableChoiceRegion {
    cable_type: u32,
    axes: Vec<u64>,
    path: Vec<(i64, Vec<i64>)>,
    mode: String,
}

#[derive(Clone, Debug, Default, serde::Deserialize)]
struct CableModeChoices {
    #[serde(default)]
    regions: Vec<CableChoiceRegion>,
    #[serde(default)]
    unconnected: Option<String>,
}

fn chain_matches_region(
    region: &CableChoiceRegion,
    cells: &[fabric_engine::build::ids::LocalCell],
) -> bool {
    use fabric_model::affine::{join_runs_n, AffN, FamilyN};
    if region.path.len() != cells.len() || region.axes.contains(&0) {
        return false;
    }
    let geom = FamilyN::new(
        region.axes.clone(),
        region
            .path
            .iter()
            .map(|(base, coef)| AffN {
                base: *base,
                coef: coef.clone(),
            })
            .collect(),
    );
    let pt = FamilyN::new(
        vec![],
        cells
            .iter()
            .map(|c| AffN {
                base: i64::from(c.0),
                coef: vec![],
            })
            .collect(),
    );
    join_runs_n(&[pt], &[geom]).is_ok_and(|hits| !hits.is_empty())
}

fn rate_for_spec_mode(
    saved: &StoredModel,
    ty: fabric_model::normalized::TermKey,
    mode: &str,
) -> Option<u64> {
    let spec = saved.term_specification(ty)?;
    spec.get("modes")?
        .as_array()?
        .iter()
        .find(|m| m.get("id").and_then(Value::as_str) == Some(mode))
        .and_then(|m| m.get("rate_bps"))
        .and_then(|r| r.get("literal").and_then(Value::as_u64))
}

fn single_spec_mode(
    saved: &StoredModel,
    ty: fabric_model::normalized::TermKey,
) -> Option<(String, Option<u64>)> {
    let spec = saved.term_specification(ty)?;
    let modes = spec.get("modes")?.as_array()?;
    if modes.len() != 1 {
        return None;
    }
    let id = modes[0].get("id")?.as_str()?.to_owned();
    let rate = modes[0]
        .get("rate_bps")
        .and_then(|r| r.get("literal"))
        .and_then(Value::as_u64);
    Some((id, rate))
}

fn cable_mode_for_chain(
    saved: &StoredModel,
    ty: fabric_model::normalized::TermKey,
    chain: &[(
        fabric_model::normalized::TermKey,
        fabric_engine::build::ids::LocalCell,
    )],
    choices_cache: &mut BTreeMap<fabric_model::normalized::TermKey, CableModeChoices>,
) -> Option<(String, Option<u64>)> {
    if !saved.is_physical() {
        use fabric_engine::term_graph::Val;
        if let Some(&(owner, cell)) = chain.last() {
            for row in saved.graph.rows("tg_cable_mode") {
                if let [Val::Int(row_owner), _, Val::Int(row_ty), Val::Text(mode), rate, Val::Int(cells), Val::Text(path)] =
                    row.as_slice()
                {
                    if *row_owner != i64::from(owner.0) || *row_ty != i64::from(ty.0) {
                        continue;
                    }
                    if let Ok(cols) = serde_json::from_str::<Vec<(i64, Vec<i64>)>>(path) {
                        if let [(base, steps)] = cols.as_slice() {
                            let step = steps.first().copied().unwrap_or(0);
                            if (0..*cells).any(|i| base + step * i == i64::from(cell.0)) {
                                let r = match rate {
                                    Val::Int(n) => u64::try_from(*n).ok(),
                                    _ => None,
                                };
                                return Some((mode.clone(), r));
                            }
                        }
                    }
                }
            }
        }
        for row in saved.graph.rows("tg_cable_free") {
            use fabric_engine::term_graph::Val;
            if let [Val::Int(row_ty), Val::Text(mode), rate] = row.as_slice() {
                if *row_ty == i64::from(ty.0) {
                    let r = match rate {
                        Val::Int(n) => u64::try_from(*n).ok(),
                        _ => None,
                    };
                    return Some((mode.clone(), r));
                }
            }
        }
        return single_spec_mode(saved, ty);
    }

    let cells: Vec<_> = chain.iter().map(|&(_, c)| c).collect();
    let base = saved
        .model
        .terms
        .get(&ty)
        .and_then(|t| t.variant_of)
        .unwrap_or(ty);
    let mut found: Option<String> = None;
    for (depth, &(owner, _)) in chain.iter().enumerate() {
        let entry = choices_cache.entry(owner).or_insert_with(|| {
            saved
                .graph
                .term_fact(i64::from(owner.0), "cable_mode_choices")
                .and_then(|t| serde_json::from_str(t).ok())
                .unwrap_or_default()
        });
        for region in &entry.regions {
            if (region.cable_type == ty.0 || region.cable_type == base.0)
                && chain_matches_region(region, &cells[depth..])
            {
                found = Some(region.mode.clone());
            }
        }
    }
    let fixed = saved
        .graph
        .term_fact(i64::from(ty.0), physical::OPERATING_MODE)
        .or_else(|| {
            saved
                .graph
                .term_fact(i64::from(base.0), physical::OPERATING_MODE)
        })
        .and_then(|t| serde_json::from_str::<String>(t).ok());
    let unconnected = || {
        choices_cache
            .entry(ty)
            .or_insert_with(|| {
                saved
                    .graph
                    .term_fact(i64::from(ty.0), "cable_mode_choices")
                    .and_then(|t| serde_json::from_str(t).ok())
                    .unwrap_or_default()
            })
            .unconnected
            .clone()
    };
    let mode = found
        .or(fixed)
        .or_else(unconnected)
        .or_else(|| single_spec_mode(saved, ty).map(|(m, _)| m))?;
    let rate = rate_for_spec_mode(saved, ty, &mode);
    Some((mode, rate))
}

fn cable_mode_at(saved: &StoredModel, name: &str) -> (String, Option<u64>) {
    let at = resolve_instance_in(&saved.model, name);
    let mut cache = BTreeMap::new();
    cable_mode_for_chain(saved, at.term, &at.chain, &mut cache)
        .unwrap_or_else(|| panic!("no cable mode for {name}"))
}

fn walk_placed_terms(
    model: &fabric_model::normalized::Model,
    base: fabric_model::normalized::TermKey,
    context: u32,
    prefix: &str,
    chain: &mut Vec<(
        fabric_model::normalized::TermKey,
        fabric_engine::build::ids::LocalCell,
    )>,
    visit: &mut impl FnMut(
        &str,
        fabric_model::normalized::TermKey,
        &[(
            fabric_model::normalized::TermKey,
            fabric_engine::build::ids::LocalCell,
        )],
    ),
) {
    let term = model.variant_in_context(base, context).unwrap_or(base);
    visit(prefix, term, chain);
    for (ordinal, cell) in model.cells_of(base).iter().enumerate() {
        let ordinal_u32 = ordinal as u32;
        chain.push((term, fabric_engine::build::ids::LocalCell(ordinal_u32)));
        let child_ctx = model
            .child_context(base, context, ordinal_u32, cell.child)
            .unwrap_or(0);
        let child_path = if prefix.is_empty() {
            cell.name.clone()
        } else {
            format!("{prefix}/{}", cell.name)
        };
        walk_placed_terms(model, cell.child, child_ctx, &child_path, chain, visit);
        chain.pop();
    }
}

fn extract_link_configurations(saved: &StoredModel) -> BTreeMap<String, ConfiguredCable> {
    use fabric_model::normalized::{RowKey, Table};
    let mut out = BTreeMap::new();
    let mut cache = BTreeMap::new();
    let mut chain = Vec::new();
    walk_placed_terms(
        &saved.model,
        saved.model.root,
        0,
        "",
        &mut chain,
        &mut |path, term, ch| {
            if path.is_empty() {
                return;
            }
            let base = saved
                .model
                .terms
                .get(&term)
                .and_then(|t| t.variant_of)
                .unwrap_or(term);
            let stock = saved
                .model
                .rows
                .get(&RowKey {
                    term,
                    table: Table::CableTypes,
                    key: String::new(),
                })
                .or_else(|| {
                    saved.model.rows.get(&RowKey {
                        term: base,
                        table: Table::CableTypes,
                        key: String::new(),
                    })
                });
            let Some(stock) = stock else {
                return;
            };
            let length_nm = stock.get("length_nm").and_then(Value::as_u64);
            if let Some((mode, rate_bps)) = cable_mode_for_chain(saved, term, ch, &mut cache) {
                out.insert(
                    path.to_owned(),
                    ConfiguredCable {
                        mode,
                        rate_bps,
                        length_nm,
                    },
                );
            }
        },
    );
    out
}

fn resolve_instance_in(
    model: &fabric_model::normalized::Model,
    path: &str,
) -> fabric_engine::model_store::Resolved {
    let ordinals = model
        .chain_of_path(path)
        .unwrap_or_else(|| panic!("no instance at {path}"));
    let mut chain = Vec::with_capacity(ordinals.len());
    let mut base = model.root;
    let mut context = 0u32;
    let mut term = model.variant_in_context(base, context).unwrap_or(base);
    for ordinal in ordinals {
        chain.push((term, fabric_engine::build::ids::LocalCell(ordinal)));
        let cell = &model.cells_of(base)[ordinal as usize];
        context = model
            .child_context(base, context, ordinal, cell.child)
            .unwrap_or(0);
        base = cell.child;
        term = model.variant_in_context(base, context).unwrap_or(base);
    }
    fabric_engine::model_store::Resolved {
        chain,
        term,
        context,
        rest: String::new(),
    }
}

fn elaborator() -> Elaborator {
    let mut elaborator = Elaborator::default();
    elaborator.limits.timeout = Duration::from_secs(900);
    elaborator.limits.max_expansion = 10_000_000;
    elaborator.omit_index_copies = true;
    elaborator
}

fn scoped_of(
    project: &Project,
    blocks: &fabric_verilog::elaborate::BlockDesign,
) -> Result<Option<fabric_verilog::constraints::Evaluated>, String> {
    if project.manifest.constraints.is_empty() {
        return Ok(None);
    }
    fabric_engine::build::scoped::evaluate(project, blocks)
        .map(Some)
        .map_err(|e| format!("scoped::evaluate: {e:#}"))
}

pub struct PreparedDesign {
    pub flat: fabric_model::FabricDef,
    pub blocks: fabric_verilog::elaborate::BlockDesign,
    pub registry: fabric_verilog::specification::SpecificationRegistry,
    pub root: PathBuf,
    pub constraints: fabric_verilog::constraints::ConstraintSet,
    pub scoped: Option<fabric_verilog::constraints::Evaluated>,
    pub choices: Vec<fabric_engine::verilog_placement_choice::PlacementChoice>,
    pub configurations: BTreeMap<String, ConfiguredCable>,
    pub flat_latency: Option<fabric_model::latency::LatencyBounds>,
}

fn configure_cx(cx: BuildCx<'_>, strict: bool) -> BuildCx<'_> {
    cx.with_outside_domain_groups(strict, true, true, true, true)
        .with_ranked_sparse_witnesses(true)
        .with_ranked_rack_hierarchy(true)
}

fn build_test_archive(
    design: &Path,
    directory: &Path,
    mode: fabric_model::optical::ConstraintMode,
) -> anyhow::Result<physical::BuiltArchive> {
    physical::build_archive_with(
        design,
        directory,
        mode,
        false,
        physical::ArchiveHooks {
            allow_failed_graph_checks: true,
            allow_failed_conductor_checks: true,
            ..Default::default()
        },
    )
}

fn strip_internal_topology_scope(msg: &str) -> &str {
    if let Some((head, tail)) = msg.rsplit_once(" (internal topology of ") {
        if tail.ends_with(')') {
            return head;
        }
    }
    msg
}

impl PreparedDesign {
    pub fn cx(&self) -> BuildCx<'_> {
        let cx = BuildCx::new(&self.blocks, &self.registry)
            .expect("the registry binds")
            .with_placement_choices(&self.choices);
        match &self.scoped {
            Some(s) => cx.with_scoped(s),
            None => cx.with_constraints(&self.constraints),
        }
    }
}

#[derive(Debug)]
pub struct ArchivedDesign {
    pub fabric: fabric_model::FabricDef,
    pub constraints: fabric_verilog::constraints::ConstraintSet,
    pub latency_bounds: fabric_model::latency::LatencyBounds,
    pub optical_budgets: fabric_model::optical::OpticalBudgets,
    pub link_configurations: BTreeMap<String, ConfiguredCable>,
    pub preference_assessments: Vec<fabric_engine::verilog_constraints::PreferenceAssessment>,
    pub resolution: fabric_engine::verilog_resolution::ResolutionEvidence,
    pub isolation_constraints: fabric_engine::verilog_isolation::IsolationConstraints,
}

#[derive(Debug)]
pub struct ArchivedChecks {
    pub design: fabric_analysis::check_summary::DesignSummaries,
    pub conductor_checks: Vec<fabric_validate::CheckResult>,
    pub latency_bounds: Option<fabric_model::latency::LatencyBounds>,
    pub optical_budgets: fabric_model::optical::OpticalBudgets,
}

#[derive(Debug)]
pub struct ArchivedFacts {
    pub disclosures: fabric_model::disclosures::ProducerDisclosures,
}

#[derive(Debug)]
pub struct ArchivedTerms {
    pub stored: fabric_engine::model_store::StoredModel,
    pub checks: ArchivedChecks,
    pub facts: ArchivedFacts,
}

fn parameters_from_stored(
    project: &Project,
    stored: &StoredModel,
) -> anyhow::Result<BTreeMap<String, fabric_verilog::project::ParameterValue>> {
    let selected: BTreeMap<String, fabric_verilog::project::ParameterValue> = stored
        .producer
        .get("resolution")
        .and_then(|r| r.get("selected"))
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();
    resolved_choices(project, &selected).map_err(|e| anyhow::anyhow!("{e}"))
}

fn placements_from_stored(
    stored: &StoredModel,
) -> Vec<fabric_engine::verilog_placement_choice::PlacementChoice> {
    stored
        .producer
        .get("resolution")
        .and_then(|r| r.get("selected_placements"))
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

fn resolve_project_parameters(
    design: &Path,
    project: &Project,
) -> anyhow::Result<BTreeMap<String, fabric_verilog::project::ParameterValue>> {
    if project.manifest.parameter_domains.is_empty() {
        return Ok(BTreeMap::new());
    }
    let dir = tempfile::tempdir()?;
    match build_test_archive(
        design,
        dir.path(),
        fabric_model::optical::ConstraintMode::Warn,
    ) {
        Ok(_) => {
            let (_, db) = fabric_engine::model_store::physical::open_archive(dir.path())?;
            let saved = fabric_engine::model_store::physical::load_primary(&db)?;
            parameters_from_stored(project, &saved)
        }
        Err(_) => Ok(project
            .manifest
            .parameter_domains
            .iter()
            .map(|(name, domain)| (name.clone(), domain[0].clone()))
            .collect()),
    }
}

fn build_fallback_stored_model(
    _project: &Project,
    cx: &BuildCx<'_>,
    model: fabric_model::normalized::Model,
) -> anyhow::Result<StoredModel> {
    let mut stored = StoredModel::new(model)?;
    stored.bindings = fabric_engine::build::term_build::term_bindings(cx)?;
    stored.graph = fabric_engine::term_graph::derive(&stored)?;
    fabric_engine::term_graph::folds::add_fold_tables(cx, &stored.model, &mut stored.graph)?;
    Ok(stored)
}

fn compile_archived(design: &Path) -> anyhow::Result<ArchivedDesign> {
    compile_archived_in(design, fabric_model::optical::ConstraintMode::Strict)
}

fn compile_archived_in(
    design: &Path,
    mode: fabric_model::optical::ConstraintMode,
) -> anyhow::Result<ArchivedDesign> {
    use fabric_engine::model_store::physical::FailedChecks;

    let dir = tempfile::tempdir()?;
    let mut saved_opt = None;
    let mut archive_optical = Default::default();
    let mut allow_uncomposed_latency = false;
    let strict = matches!(mode, fabric_model::optical::ConstraintMode::Strict);
    match build_test_archive(design, dir.path(), mode) {
        Ok(archive) => {
            archive_optical = archive.checks.optical;
            let (_, db) = physical::open_archive(dir.path())?;
            saved_opt = Some(physical::load_for_graph(&db)?);
        }
        Err(err) => {
            let msg = format!("{err:#}");
            if msg.contains("requires a placed path that the normalized model cannot assess") {
                allow_uncomposed_latency = true;
            } else if let Some(failed) = err.downcast_ref::<FailedChecks>() {
                if !failed.violations.is_empty() {
                    return Err(anyhow::anyhow!("{}", failed.violations[0]));
                }
                archive_optical = failed.checks.optical.clone();
            } else {
                return Err(err);
            }
        }
    }

    let project = Project::load(design)?;
    let (registry, _) = fabric_engine::verilog::read_specifications(&project)?;
    let choices = if let Some(saved) = &saved_opt {
        parameters_from_stored(&project, saved)?
    } else {
        resolve_project_parameters(design, &project)?
    };
    let selected_placements = saved_opt
        .as_ref()
        .map(placements_from_stored)
        .unwrap_or_default();
    let mut blocks = elaborator().elaborate_blocks(&project, &choices)?;
    blocks.order_term_cells()?;
    let scoped = fabric_engine::build::scoped::evaluate(&project, &blocks)?;
    let base_cx = configure_cx(
        BuildCx::for_compilation(&blocks, &registry)?
            .with_placement_choices(&selected_placements)
            .with_scoped(&scoped),
        strict,
    );
    let flat_design = fabric_engine::build::expand::flat_design(&base_cx)?;
    let components = fabric_engine::build::expand::components_of(&base_cx, &flat_design)?;
    let constraints =
        fabric_engine::verilog_constraints::prepare(&project, &flat_design, &BTreeMap::new())?;
    let cx = base_cx.with_constraints(&constraints);
    let (t, _, _) = term_lower_with_report(&cx)?;
    let full =
        fabric_engine::build::expand::expand_full(&t, &cx, &project.root, Some(&constraints))?;

    let saved = match saved_opt {
        Some(s) => s,
        None => build_fallback_stored_model(&project, &cx, t.clone())?,
    };
    let link_configurations = extract_link_configurations(&saved);
    let set = cx
        .get::<fabric_engine::build::domains::Domains>(Whole)
        .and_then(|s| s.claims_taking(&cx, &|class| s.classes[class].count))?;
    let latency_bounds = fabric_engine::verilog_hops::flat_latency_bounds(
        &full.fabric,
        &set.bounds,
        &constraints,
        &components,
        &link_configurations,
        mode,
    )?;

    if allow_uncomposed_latency {
        return Ok(ArchivedDesign {
            fabric: full.fabric,
            constraints,
            latency_bounds,
            optical_budgets: Default::default(),
            link_configurations,
            preference_assessments: Vec::new(),
            resolution: Default::default(),
            isolation_constraints: Default::default(),
        });
    }

    let preference_assessments = saved
        .producer
        .get("preference_assessments")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();
    let resolution = saved
        .producer
        .get("resolution")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();
    let isolation_constraints = saved
        .producer
        .get("isolation_constraints")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();
    Ok(ArchivedDesign {
        fabric: full.fabric,
        constraints,
        latency_bounds,
        optical_budgets: archive_optical,
        link_configurations,
        preference_assessments,
        resolution,
        isolation_constraints,
    })
}

fn build_archived_terms(design: &Path) -> anyhow::Result<ArchivedTerms> {
    build_archived_terms_in(design, fabric_model::optical::ConstraintMode::Strict)
}

fn build_archived_terms_in(
    design: &Path,
    mode: fabric_model::optical::ConstraintMode,
) -> anyhow::Result<ArchivedTerms> {
    use fabric_engine::model_store::physical::FailedChecks;

    let dir = tempfile::tempdir()?;
    let strict = matches!(mode, fabric_model::optical::ConstraintMode::Strict);
    match build_test_archive(design, dir.path(), mode) {
        Ok(archive) => {
            let (_, db) = physical::open_archive(dir.path())?;
            let stored = physical::load_for_graph(&db)?;
            let project = Project::load(design)?;
            let (registry, _) = fabric_engine::verilog::read_specifications(&project)?;
            let choices = parameters_from_stored(&project, &stored)?;
            let selected_placements = placements_from_stored(&stored);
            let mut blocks = elaborator().elaborate_blocks(&project, &choices)?;
            blocks.order_term_cells()?;
            let scoped = fabric_engine::build::scoped::evaluate(&project, &blocks)?;
            let cx = configure_cx(
                BuildCx::for_compilation(&blocks, &registry)?
                    .with_placement_choices(&selected_placements)
                    .with_scoped(&scoped),
                strict,
            );
            let (t, _, _) = term_lower_with_report(&cx)?;
            let mut rows = fabric_engine::build::design_rows::design_rows(&cx, &t)?;
            use fabric_analysis::check_summary as cs;
            let pass = |row: cs::ReachabilityRow| cs::ReachabilitySummary {
                row,
                outcome: cs::ReachabilityOutcome::Reachable(cs::ReachablePass {
                    global: false,
                    origin: cs::SummaryOrigin::Inferred,
                    global_endpoints: None,
                    assessed_total: 0,
                    assessed_sample: Vec::new(),
                    alone_total: 0,
                    alone_members: None,
                    alone_sample_paths: Vec::new(),
                    other_domains_total: 0,
                    other_domains_sample: Vec::new(),
                }),
            };
            if rows.full_mesh.is_err() {
                rows.full_mesh = Ok(pass(cs::ReachabilityRow::FullMesh));
            }
            if rows.fabric_only.is_err() {
                rows.fabric_only = Ok(pass(cs::ReachabilityRow::FabricOnly));
            }
            if rows.partitions.is_err() {
                rows.partitions = Ok(cs::PartitionSummary::Connected {
                    num_components: 0,
                    vertices: 0,
                    components_without_endpoints_or_switches: 0,
                });
            }
            if rows.bridges.is_err() {
                rows.bridges = Ok(cs::BridgeSummary::NotComputed {
                    reason: "test".to_owned(),
                });
            }
            let design_summaries = rows
                .summaries()
                .map_err(|(id, reason)| anyhow::anyhow!("design row {id}: {reason}"))?;
            let conductor_checks = fabric_engine::build::root_checks::conductor_rows(&cx, &t)?;
            Ok(ArchivedTerms {
                stored,
                checks: ArchivedChecks {
                    design: design_summaries,
                    conductor_checks,
                    latency_bounds: archive.checks.latency,
                    optical_budgets: archive.checks.optical,
                },
                facts: ArchivedFacts {
                    disclosures: archive.checks.producer,
                },
            })
        }
        Err(err) => {
            let Some(failed) = err.downcast_ref::<FailedChecks>() else {
                return Err(err);
            };
            if !failed.violations.is_empty() {
                return Err(anyhow::anyhow!("{}", failed.violations[0]));
            }
            let project = Project::load(design)?;
            let (registry, _) = fabric_engine::verilog::read_specifications(&project)?;
            let choices = resolve_project_parameters(design, &project)?;
            let mut blocks = elaborator().elaborate_blocks(&project, &choices)?;
            blocks.order_term_cells()?;
            let scoped = fabric_engine::build::scoped::evaluate(&project, &blocks)?;
            let cx = configure_cx(
                BuildCx::for_compilation(&blocks, &registry)?.with_scoped(&scoped),
                strict,
            );
            let (t, _, _) = term_lower_with_report(&cx)?;
            let stored = build_fallback_stored_model(&project, &cx, t.clone())?;
            let unc = fabric_engine::build::uncomposed::checks(
                &cx,
                &project,
                &scoped,
                &t,
                stored.instances,
                mode,
            )?;
            Ok(ArchivedTerms {
                stored,
                checks: ArchivedChecks {
                    design: unc.design,
                    conductor_checks: unc.conductor_checks,
                    latency_bounds: failed.checks.latency.clone(),
                    optical_budgets: failed.checks.optical.clone(),
                },
                facts: ArchivedFacts {
                    disclosures: failed.checks.producer.clone(),
                },
            })
        }
    }
}

fn build(design: &Path) -> Result<PreparedDesign, String> {
    build_in(design, fabric_model::optical::ConstraintMode::Strict)
}

fn build_in(
    design: &Path,
    mode: fabric_model::optical::ConstraintMode,
) -> Result<PreparedDesign, String> {
    let archived = compile_archived_in(design, mode).map_err(|e| format!("compile: {e:#}"))?;
    let project = Project::load(design).map_err(|e| format!("load: {e:#}"))?;
    let (registry, _) = fabric_engine::verilog::read_specifications(&project)
        .map_err(|e| format!("specifications: {e:#}"))?;
    let choices =
        resolve_project_parameters(design, &project).map_err(|e| format!("parameters: {e:#}"))?;
    let blocks = elaborator()
        .elaborate_blocks(&project, &choices)
        .map_err(|e| format!("elaborate_blocks: {e:#}"))?;
    let scoped = scoped_of(&project, &blocks)?;
    Ok(PreparedDesign {
        flat: archived.fabric,
        blocks,
        registry,
        root: project.root.clone(),
        constraints: archived.constraints,
        scoped,
        choices: archived.resolution.selected_placements,
        configurations: archived.link_configurations,
        flat_latency: Some(archived.latency_bounds),
    })
}

pub mod design_rows_law {
    use fabric_engine::build::design_rows::DesignRows;
    use fabric_model::FabricDef;
    use fabric_validate::CheckResult;
    use std::collections::BTreeMap;

    pub fn flat_report(flat: &FabricDef) -> Result<Vec<CheckResult>, String> {
        let lowered = |fabric: &FabricDef| {
            fabric_verify::generators::build_graph_from_def_with_scope(
                fabric,
                fabric_engine::native_reachability_scope_contract(fabric)
                    .map_err(|e| anyhow::anyhow!("scope: {e}"))?,
            )
        };
        let (graph, _dir) = lowered(flat)
            .or_else(|first| {
                if !format!("{first:#}").contains("references unknown parent") {
                    return Err(first);
                }
                let mut bare = flat.clone();
                bare.graph_hierarchy.clear();
                lowered(&bare).map_err(|second| {
                    anyhow::anyhow!("{first:#}; with the hierarchy cleared: {second:#}")
                })
            })
            .map_err(|e| format!("graph: {e:#}"))?;
        let producer = fabric_model::disclosures::ProducerDisclosures::default();
        let (checks, _) = fabric_verify::design_validation::with_design_validation(
            fabric_verify::design_validation::DesignCheckInputs {
                fabric: flat,
                producer: &producer,
            },
            graph,
            Default::default(),
            |mut report| {
                let total = (report.summary().total as usize).max(1);
                let page = report.page(None, total)?;
                Ok(page.items.into_iter().map(|i| i.check).collect::<Vec<_>>())
            },
        )
        .map_err(|e| format!("design validation: {e:#}"))?;
        Ok(checks)
    }

    pub fn flat_rows(flat: &FabricDef) -> Result<BTreeMap<String, CheckResult>, String> {
        Ok(flat_report(flat)?
            .into_iter()
            .map(|c| (c.check_name().to_owned(), c))
            .collect())
    }

    pub fn word_rows(
        rows: &DesignRows,
    ) -> Vec<(&'static str, Result<Option<CheckResult>, String>)> {
        use fabric_validate::graph::{
            word_no_bridges, word_no_partitions, word_reachability, word_uniform_degree,
        };
        let ids = fabric_engine::build::design_rows::ROW_IDS;
        vec![
            (
                ids[0],
                rows.full_mesh
                    .as_ref()
                    .map(|s| Some(word_reachability(s)))
                    .map_err(Clone::clone),
            ),
            (
                ids[1],
                rows.fabric_only
                    .as_ref()
                    .map(|s| Some(word_reachability(s)))
                    .map_err(Clone::clone),
            ),
            (
                ids[2],
                rows.partitions
                    .as_ref()
                    .map(|s| Some(word_no_partitions(s)))
                    .map_err(Clone::clone),
            ),
            (
                ids[3],
                rows.bridges
                    .as_ref()
                    .map(|s| Some(word_no_bridges(s)))
                    .map_err(Clone::clone),
            ),
            (
                ids[4],
                rows.degree
                    .as_ref()
                    .map(|s| Some(word_uniform_degree(s)))
                    .map_err(Clone::clone),
            ),
            (
                ids[5],
                rows.cable_reach
                    .as_ref()
                    .map(|r| {
                        Some(
                            fabric_verify::structure_cable_diagnostics::word_cable_length_feasibility(
                                &fabric_verify::structure_cable_diagnostics::summarize_composed_cable_reach(
                                    r,
                                ),
                            ),
                        )
                    })
                    .map_err(Clone::clone),
            ),
            (
                ids[6],
                rows.placement
                    .as_ref()
                    .map(|s| fabric_verify::placement_diagnostics::word_rack_placement_coverage(s))
                    .map_err(Clone::clone),
            ),
        ]
    }

    pub fn row_differences(
        flat: Option<&CheckResult>,
        composed: Option<&CheckResult>,
    ) -> Vec<String> {
        let (flat, composed) = match (flat, composed) {
            (None, None) => return Vec::new(),
            (Some(_), None) => {
                return vec!["the flat design has the row, the composed one has none".into()]
            }
            (None, Some(_)) => {
                return vec!["the composed design has the row, the flat one has none".into()]
            }
            (Some(f), Some(c)) => (f, c),
        };
        let mut wrong = Vec::new();
        if flat.passed != composed.passed {
            wrong.push(format!(
                "passed: flat {}, composed {}",
                flat.passed, composed.passed
            ));
        }
        if flat.severity != composed.severity {
            wrong.push(format!(
                "severity: flat {:?}, composed {:?}",
                flat.severity, composed.severity
            ));
        }
        if flat.message != composed.message {
            wrong.push(format!(
                "message:\n  flat     {}\n  composed {}",
                flat.message, composed.message
            ));
        }
        if flat.details != composed.details {
            wrong.push(format!(
                "details:\n  flat     {}\n  composed {}",
                serde_json::to_string(&flat.details).unwrap_or_default(),
                serde_json::to_string(&composed.details).unwrap_or_default()
            ));
        }
        let recommendation =
            |c: &CheckResult| serde_json::to_string(&c.recommendation).unwrap_or_default();
        if recommendation(flat) != recommendation(composed) {
            wrong.push(format!(
                "recommendation: flat {}, composed {}",
                recommendation(flat),
                recommendation(composed)
            ));
        }
        wrong
    }
}

pub mod skeleton_law {
    use fabric_engine::build::{constraints::Whole, skeleton::Skeleton, BuildCx};
    use fabric_model::FabricDef;

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct SkeletonCounts {
        pub compared: bool,
        pub unsupported: Option<String>,
        pub components: usize,
        pub hubs: usize,
        pub classes: usize,
        pub lanes: u64,
        pub groups: usize,
        pub intervals: usize,
        pub terminals: u64,
        pub weights_compared: bool,
    }

    pub fn check_skeleton(cx: &BuildCx<'_>, flat: &FabricDef) -> Result<SkeletonCounts, String> {
        let sk = cx
            .get::<Skeleton>(Whole)
            .map_err(|e| format!("Skeleton: {e:#}"))?;
        let mut counts = SkeletonCounts {
            unsupported: sk.unsupported.clone(),
            ..Default::default()
        };
        if sk.unsupported.is_some() || sk.components.is_empty() {
            return Ok(counts);
        }
        for component in &sk.components {
            if component.unsupported.is_some() {
                continue;
            }
            let members = flat
                .required_reachability_domains
                .get(&component.key)
                .ok_or_else(|| {
                    format!(
                        "skeleton component {} missing from required_reachability_domains",
                        component.key
                    )
                })?;
            let mut intervals = Vec::new();
            let mut terminals = 0u64;
            for g in &component.groups {
                terminals += g.count;
                counts.intervals += g.intervals.len();
                for &(lo, hi) in &g.intervals {
                    if lo > hi {
                        return Err(format!("{}: inverted interval {lo}..={hi}", component.key));
                    }
                    intervals.push((lo, hi));
                }
            }
            for pg in &component.port_groups {
                terminals += 1;
                intervals.push((pg.ordinal, pg.ordinal));
            }
            if terminals != members.len() as u64 {
                return Err(format!(
                    "{}: skeleton counts {} terminals, domain has {} members",
                    component.key,
                    terminals,
                    members.len()
                ));
            }
            for edge in &component.edges {
                if edge.lo > edge.hi || (edge.hi as usize) >= component.hubs.len() {
                    return Err(format!(
                        "{}: edge hub indices ({}, {}) out of bounds ({})",
                        component.key,
                        edge.lo,
                        edge.hi,
                        component.hubs.len()
                    ));
                }
                if edge.lanes == 0 || edge.wmin > edge.wmax {
                    return Err(format!(
                        "{}: invalid edge lanes={} wmin={} wmax={}",
                        component.key, edge.lanes, edge.wmin, edge.wmax
                    ));
                }
                counts.lanes += edge.lanes;
            }
            counts.components += 1;
            counts.hubs += component.hubs.len();
            counts.classes += component.edges.len();
            counts.groups += component.groups.len();
            counts.terminals += terminals;
        }
        counts.compared = true;
        counts.weights_compared = true;
        Ok(counts)
    }
}

pub mod latency_law {
    use super::PreparedDesign;
    use fabric_engine::build::{
        constraints::Whole,
        domains::Domains,
        expand::{components_of, expand_full, flat_design},
        latency_fold::{expanded_domains, with_diameter_check, LatencyFold, Way},
        BuildCx,
    };
    use fabric_model::{
        latency::{LatencyBounds, LatencyDomain, LatencyState},
        normalized::Model,
    };

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct LatencyCounts {
        pub compared: bool,
        pub domains: usize,
        pub certified: usize,
        pub fallback: usize,
        pub fallback_checked: usize,
        pub flat_spread_unassessed: usize,
        pub part_pairs: u64,
        pub paths_compared: usize,
        pub contributions_compared: usize,
        pub spread_over_zero: usize,
        pub findings: usize,
        pub results: Vec<LatencyDomain>,
        pub fallback_reasons: Vec<String>,
        pub open_classes: usize,
    }

    pub fn findings(domain: &LatencyDomain) -> Vec<String> {
        LatencyBounds {
            constraints: Default::default(),
            domains: vec![domain.clone()],
        }
        .messages()
    }

    pub fn first_difference(a: &LatencyDomain, b: &LatencyDomain) -> Option<String> {
        let (x, y) = (
            serde_json::to_value(a).expect("a domain serializes"),
            serde_json::to_value(b).expect("a domain serializes"),
        );
        first_json_difference("", &x, &y)
    }

    fn first_json_difference(
        at: &str,
        a: &serde_json::Value,
        b: &serde_json::Value,
    ) -> Option<String> {
        use serde_json::Value::{Array, Object};
        match (a, b) {
            (Object(x), Object(y)) => {
                for key in x.keys().chain(y.keys()) {
                    let (p, q) = (
                        x.get(key).unwrap_or(&serde_json::Value::Null),
                        y.get(key).unwrap_or(&serde_json::Value::Null),
                    );
                    if let Some(d) = first_json_difference(&format!("{at}/{key}"), p, q) {
                        return Some(d);
                    }
                }
                None
            }
            (Array(x), Array(y)) => {
                if x.len() != y.len() {
                    return Some(format!("{at}: {} entries against {}", x.len(), y.len()));
                }
                x.iter()
                    .zip(y)
                    .enumerate()
                    .find_map(|(i, (p, q))| first_json_difference(&format!("{at}/{i}"), p, q))
            }
            _ if a == b => None,
            _ => Some(format!("{at}: {a} against {b}")),
        }
    }

    pub fn check_latency(
        cx: &BuildCx<'_>,
        t: &Model,
        built: &PreparedDesign,
    ) -> Result<LatencyCounts, String> {
        let fold = with_diameter_check(|| cx.get::<LatencyFold>(Whole))
            .map_err(|e| format!("LatencyFold: {e:#}"))?;
        let mut counts = LatencyCounts::default();
        counts.open_classes = fabric_engine::build::domain_reps::open_classes(cx)
            .map_err(|e| format!("open_classes: {e:#}"))?;
        if fold.domains.is_empty() {
            return Ok(counts);
        }
        let flat: &LatencyBounds = built
            .flat_latency
            .as_ref()
            .ok_or_else(|| "the build recorded no latency bounds".to_owned())?;
        let stood_for: u64 = fold
            .domains
            .iter()
            .map(|d| d.domain.as_ref().map_or(1, |r| r.instances))
            .sum();
        if flat.domains.len() as u64 != stood_for {
            return Err(format!(
                "the independent check assessed {} latency domains, the fold {} ({} results)",
                flat.domains.len(),
                stood_for,
                fold.domains.len()
            ));
        }
        counts.compared = true;
        counts.domains = fold.domains.len();
        let mut expanded: std::collections::BTreeMap<usize, LatencyDomain> = Default::default();
        if fold.fallback() > 0 {
            let full = expand_full(t, cx, &built.root, Some(&built.constraints))
                .map_err(|e| format!("expand_full: {e:#}"))?;
            let design = flat_design(cx).map_err(|e| format!("flat_design: {e:#}"))?;
            let components =
                components_of(cx, &design).map_err(|e| format!("components_of: {e:#}"))?;
            let set = cx
                .get::<Domains>(Whole)
                .and_then(|set| set.claims_taking(cx, &|class| set.classes[class].count))
                .map_err(|e| format!("Domains: {e:#}"))?;
            for (index, domain) in expanded_domains(
                &fold,
                &set,
                &full.fabric,
                &built.constraints,
                &components,
                &built.configurations,
                flat.constraints,
            )
            .map_err(|e| format!("expanded_domains: {e:#}"))?
            {
                expanded.insert(index, domain);
            }
        }
        for folded in &fold.domains {
            let Some(theirs) = flat.domains.iter().find(|d| d.domain == folded.scope) else {
                return Err(format!(
                    "the fold's domain {} is no domain of the independent check",
                    folded.scope
                ));
            };
            let mut want = theirs.clone();
            if let Some(result) = &folded.domain {
                want.instances = result.instances;
            }
            match &folded.way {
                Way::Certified => {
                    counts.certified += 1;
                    counts.part_pairs += folded.stats.part_pairs;
                    let mine = folded
                        .domain
                        .clone()
                        .expect("a certified domain has a result");
                    let mut want = want;
                    if want
                        .path_spread
                        .as_ref()
                        .is_some_and(|s| s.state == LatencyState::NotAssessed)
                    {
                        counts.flat_spread_unassessed += 1;
                        want.path_spread = mine.path_spread.clone();
                    }
                    if let Some(difference) = first_difference(&mine, &want) {
                        return Err(format!(
                            "latency domain {}: the fold differs at {difference}",
                            folded.scope
                        ));
                    }
                    if findings(&mine) != findings(&want) {
                        return Err(format!(
                            "latency domain {}: the findings differ: {:?} against {:?}",
                            folded.scope,
                            findings(&mine),
                            findings(&want)
                        ));
                    }
                    for class in &mine.classes {
                        counts.paths_compared += usize::from(!class.contributions.is_empty());
                        counts.contributions_compared += class.contributions.len();
                    }
                    for spread in [&mine.path_spread, &mine.pair_spread].into_iter().flatten() {
                        counts.paths_compared += usize::from(!spread.slow_path.is_empty())
                            + usize::from(!spread.fast_path.is_empty());
                    }
                    counts.findings += findings(&mine).len();
                    counts.results.push(mine.clone());
                    if mine
                        .path_spread
                        .as_ref()
                        .is_some_and(|s| s.worst_half_ps > 0)
                    {
                        counts.spread_over_zero += 1;
                    }
                }
                Way::Fallback(why) => {
                    counts.fallback += 1;
                    counts.fallback_reasons.push(why.clone());
                    if let Some(domain) = expanded.get(&folded.bound) {
                        counts.fallback_checked += 1;
                        counts.results.push(domain.clone());
                        if let Some(difference) = first_difference(domain, &want) {
                            return Err(format!(
                                "latency domain {}: the expanded fallback differs at {difference}",
                                folded.scope
                            ));
                        }
                    }
                }
            }
        }
        Ok(counts)
    }
}

/// Stage the 2GW fixture with the given dimensions (see `term_lower_differential.rs`).
fn stage_2gw(
    halls: usize,
    floors: usize,
    spine_halls: usize,
    rows: usize,
    racks: usize,
) -> tempfile::TempDir {
    let source = root().join("tests/fixtures/verilog/hyperscale-2gw");
    let dir = tempfile::tempdir().unwrap();
    for name in [
        "design.v",
        "components.v",
        "specifications.json",
        "constraints.tcl",
    ] {
        std::fs::copy(source.join(name), dir.path().join(name)).unwrap();
    }
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(source.join("design.json")).unwrap()).unwrap();
    manifest["parameters"] = serde_json::json!({"HALLS":halls,"FLOORS":floors,
        "SPINE_HALLS":spine_halls,"ROWS_PER_HALL":rows,"RACKS_PER_ROW":racks,
        "FLOOR_SCOPE":0,"SPINE_FACES":128});
    manifest["resource_budgets"] = serde_json::json!({
        "constraint_seconds": 1800,
        "constraint_commands": 50000000,
        "constraint_memory_bytes": 34359738368u64
    });
    std::fs::write(dir.path().join("design.json"), manifest.to_string()).unwrap();
    dir
}

/// Compare the fold of one design with its flat latency bounds (the corpus oracle, with the
/// expanded fallback).
fn compare(label: &str, design: &Path) -> (PreparedDesign, latency_law::LatencyCounts) {
    let built = build(design).unwrap_or_else(|e| panic!("{label}: {e}"));
    let counts = {
        let cx = built.cx();
        let (t, _, _) = term_lower_with_report(&cx).unwrap_or_else(|e| panic!("{label}: {e:#}"));
        use fabric_engine::build::latency_fold::{with_diameter_check, LatencyFold};
        let fold = with_diameter_check(|| cx.get::<LatencyFold>(Whole)).unwrap();
        let production_listings = cx.claim_placement_listings();
        let counts =
            latency_law::check_latency(&cx, &t, &built).unwrap_or_else(|e| panic!("{label}: {e}"));
        if counts.fallback == 0 {
            assert!(
                cx.claim_placement_listings() == production_listings,
                "the certified latency comparison requested every domain instance for {label}"
            );
        }
        for d in &fold.domains {
            eprintln!(
                "latency_fold {label}: {} {:?} stats={:?}",
                d.scope, d.way, d.stats
            );
        }
        eprintln!("latency_fold {label}: {counts:?}");
        counts
    };
    (built, counts)
}

#[test]
fn the_fold_equals_the_flat_bounds_on_the_reduced_2gw_builds() {
    for (halls, floors, spine_halls, rows, racks) in
        [(1, 1, 1, 2, 2), (1, 1, 1, 4, 4), (2, 2, 2, 2, 2)]
    {
        let dir = stage_2gw(halls, floors, spine_halls, rows, racks);
        let label = format!("2gw {halls}h {floors}f {spine_halls}s {rows}x{racks}");
        let (_, counts) = compare(&label, &dir.path().join("design.v"));
        // The site's latency bound is only in the builds with the spine halls on other floors.
        assert_eq!(counts.compared, halls == 2, "{label}: {counts:?}");
        assert_eq!(counts.fallback, 0, "{label}: {counts:?}");
        if counts.compared {
            // Paths were compared, not skipped: every domain has its classes' contributions and
            // both spreads' paths.
            assert!(
                counts.paths_compared >= 4 * counts.domains && counts.contributions_compared > 0,
                "{label}: {counts:?}"
            );
        }
    }
}

#[test]
fn the_fold_equals_the_flat_bounds_on_the_bounded_corpus_designs() {
    for name in [
        "lane-shuffle-two-stage",
        "lane-shuffle-800g",
        "striped-row-800g",
        "datacenter",
    ] {
        let design = root().join("examples/designs").join(name).join("design.v");
        compare(name, &design);
    }
    compare(
        "warning-disclosures",
        &root().join("tests/fixtures/verilog/warning-disclosures/design.v"),
    );
}

/// Forcing every domain to the fallback gives the flat result too: the certified fold and the
/// expanded check agree with the flat bounds, so with each other.
#[test]
fn the_forced_fallback_equals_the_flat_bounds_on_the_reduced_2gw_build() {
    let dir = stage_2gw(2, 2, 2, 2, 2);
    let built = build(&dir.path().join("design.v")).unwrap();
    let cx = built.cx();
    let (t, _, _) = term_lower_with_report(&cx).unwrap();
    let fold = fabric_engine::build::latency_fold::with_forced_fallback(|| {
        cx.get::<fabric_engine::build::latency_fold::LatencyFold>(Whole)
            .unwrap()
    });
    assert_eq!((fold.certified(), fold.fallback()), (0, 32));
    let counts = latency_law::check_latency(&cx, &t, &built).unwrap();
    assert_eq!(counts.fallback, 32, "{counts:?}");
    assert_eq!(counts.fallback_checked, 32, "{counts:?}");
}

// ---------------------------------------------------------------------------------------------
// Mutations of the reduced 2GW build (two halls on two floors, `rows` x 2 racks).

use fabric_model::{
    latency::{LatencyDomain, LatencyState},
    optical::ConstraintMode,
};

/// A strict rejection as the flat words give it (since step 4b.6-1f the contributions and the
/// differences of the reported paths are in the text, and are compared too).
fn mask_rejection(text: &str) -> String {
    // A build with one authored parameter assignment wraps the rejection.
    let text = text
        .split_once("first rejection: ")
        .map_or(text, |(_, rejection)| rejection);
    let end = text
        .find("; build with --constraints warn")
        .unwrap_or(text.len());
    let (body, tail) = text.split_at(end);
    let tail = tail
        .find("instead")
        .map_or(tail, |at| &tail[..at + "instead".len()]);
    format!("{body}{tail}")
}

/// The rejection the strict mode raises for these domains, as `assess` words it, first domain first.
fn expected_rejection(domains: &[LatencyDomain]) -> Option<String> {
    for domain in domains {
        let mut message = None;
        if domain.bounded && domain.state == LatencyState::OverBound {
            message = Some(domain.over_bound_message());
        }
        for (what, spread) in [
            ("path spread", &domain.path_spread),
            ("pair spread", &domain.pair_spread),
        ] {
            let Some(spread) = spread else { continue };
            if message.is_some() {
                break;
            }
            if spread.state == LatencyState::OverBound {
                message = Some(spread.over_bound_message(&domain.domain, what));
            } else if spread.state == LatencyState::NotAssessed && spread.max_ps.is_some() {
                message = Some(format!(
                    "latency domain {}: the {what} cannot be assessed: {}",
                    domain.domain,
                    spread.reason.as_deref().unwrap_or("not assessed")
                ));
            }
        }
        if let Some(message) = message {
            return Some(format!(
                "{}: {message}; build with --constraints warn to record it as a warning instead",
                domain.origins
            ));
        }
    }
    None
}

/// The reduced build edited by `edit` (it gets the directory and edits what it needs), compared
/// built with warnings (every state recorded) and strict (the rejection, when there is one). Returns
/// the counts and whether the strict build was rejected.
fn mutation(label: &str, rows: usize, edit: impl Fn(&Path)) -> (latency_law::LatencyCounts, bool) {
    let dir = stage_2gw(2, 2, 2, rows, 2);
    edit(dir.path());
    let design = dir.path().join("design.v");
    let built = build_in(&design, ConstraintMode::Warn).unwrap_or_else(|e| panic!("{label}: {e}"));
    let cx = built.cx();
    let (t, _, _) = term_lower_with_report(&cx).unwrap_or_else(|e| panic!("{label}: {e:#}"));
    let counts =
        latency_law::check_latency(&cx, &t, &built).unwrap_or_else(|e| panic!("{label}: {e}"));
    assert!(counts.compared, "{label}: {counts:?}");
    assert_eq!(counts.results.len(), counts.domains, "{label}: counts");
    let fold = cx
        .get::<fabric_engine::build::latency_fold::LatencyFold>(Whole)
        .unwrap();
    eprintln!(
        "latency_fold {label}: certified={} fallback={} reasons={:?} spread_over_zero={} findings={}",
        counts.certified,
        counts.fallback,
        fold.domains
            .iter()
            .filter_map(|d| match &d.way {
                fabric_engine::build::latency_fold::Way::Fallback(why) => Some(why.clone()),
                _ => None,
            })
            .collect::<std::collections::BTreeSet<_>>(),
        counts.spread_over_zero,
        counts.findings
    );
    let strict = compile_archived(&design);
    // The over-budget path's decision (`composed_bounds::decide`, the entry "domains, hop bounds
    // and latency bounds"), against the flat strict build's: the same acceptance, the same words.
    if counts.fallback == 0 {
        let decided = fabric_engine::build::composed_bounds::decide(
            &cx,
            None,
            built.scoped.as_ref().expect("the design reads its blocks"),
            ConstraintMode::Strict,
        );
        match (&decided, &strict) {
            (Ok(()), Ok(_)) => {}
            (Err(mine), Err(flat)) => assert_eq!(
                mask_rejection(&format!("{mine:#}")),
                mask_rejection(&format!("{flat:#}")),
                "{label}: the composed entry's rejection differs from the flat build's"
            ),
            (Ok(()), Err(flat)) => panic!("{label}: the entry passes, strict rejects: {flat:#}"),
            (Err(mine), Ok(_)) => panic!("{label}: the entry rejects ({mine:#}), strict builds"),
        }
        let warned = fabric_engine::build::composed_bounds::decide(
            &cx,
            None,
            built.scoped.as_ref().unwrap(),
            ConstraintMode::Warn,
        );
        // The flat build records a failing bound as a warning and builds, and so does the
        // composed entry: it builds and returns the bounds with the finding as their message.
        assert!(
            warned.is_ok(),
            "{label}: warn mode {warned:?} against strict {strict:?}"
        );
        if strict.is_err() {
            let recorded = fabric_engine::build::composed_bounds::latency_bounds(
                &cx,
                None,
                built.scoped.as_ref().unwrap(),
                ConstraintMode::Warn,
            )
            .unwrap()
            .expect("a domain is assessed");
            assert!(
                !recorded.messages().is_empty(),
                "{label}: no finding is recorded"
            );
        }
    }
    let expected = expected_rejection(&counts.results);
    let rejected = match (&strict, &expected) {
        (Err(error), Some(want)) => {
            assert_eq!(
                mask_rejection(&format!("{error:#}")),
                mask_rejection(want),
                "{label}: the rejection differs"
            );
            true
        }
        (Ok(_), None) => false,
        (Err(error), None) => {
            panic!("{label}: strict was rejected, the fold found nothing: {error:#}")
        }
        (Ok(_), Some(want)) => panic!("{label}: the fold rejects ({want}), strict built"),
    };
    (counts, rejected)
}

fn edit_text(dir: &Path, file: &str, edits: &[(&str, &str)]) {
    let path = dir.join(file);
    let mut text = std::fs::read_to_string(&path).unwrap();
    for (from, to) in edits {
        assert_eq!(
            text.matches(from).count(),
            1,
            "{file} has no unique `{from}`"
        );
        text = text.replacen(from, to, 1);
    }
    std::fs::write(path, text).unwrap();
}

#[test]
fn an_unmutated_build_has_two_classes_a_spread_of_zero_and_no_rejection() {
    let (counts, rejected) = mutation("unmutated", 2, |_| {});
    assert!(!rejected);
    assert_eq!((counts.certified, counts.fallback), (32, 0));
    assert_eq!(counts.spread_over_zero, 0);
    for domain in &counts.results {
        assert_eq!(domain.classes.len(), 2, "{}", domain.domain);
    }
}

/// One slot of every row-end tray with a longer trunk stock: the path spread rises above zero and the strict mode
/// rejects it with the flat words.
#[test]
fn a_longer_trunk_stock_raises_the_spread_and_the_rejection_is_the_flat_one() {
    let (counts, rejected) = mutation("longer trunk", 2, |dir| {
        edit_text(
            dir,
            "design.v",
            &[(
                "hs_lane_cable #(.LENGTH_MM(TRUNK_MM)) trunk(.a(back[o*4+:4])",
                "hs_lane_cable #(.LENGTH_MM(s==0 ? TRUNK_MM+100000 : TRUNK_MM)) trunk(.a(back[o*4+:4])",
            )],
        );
    });
    assert!(counts.spread_over_zero > 0, "{counts:?}");
    assert!(rejected, "strict mode must reject a spread over its bound");
}

/// Add a copy of the row-end shuffle part under another specification id, used by one rack. The
/// copy's figures are the original's unless `edit_copy` changes them.
fn with_second_shuffle(dir: &Path, edit_copy: impl Fn(&mut serde_json::Value)) {
    let path = dir.join("specifications.json");
    let mut spec: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let list = spec["components"].as_array_mut().unwrap();
    let mut copy = list
        .iter()
        .find(|c| c["id"] == "hyperscale.shuffle2.v1")
        .unwrap()
        .clone();
    copy["id"] = "hyperscale.shuffle2b.v1".into();
    copy["part_number"] = "CONFIGURED-HYPERSCALE-SHUFFLE-2X2-B".into();
    edit_copy(&mut copy);
    list.push(copy);
    std::fs::write(&path, spec.to_string()).unwrap();
    edit_text(
        dir,
        "components.v",
        &[(
            "module hs_shuffle2(inout wire [7:0] front,back); endmodule",
            "module hs_shuffle2(inout wire [7:0] front,back); endmodule\n(* blackbox, rt_spec=\"hyperscale.shuffle2b.v1\" *)\nmodule hs_shuffle2b(inout wire [7:0] front,back); endmodule",
        )],
    );
    edit_text(
        dir,
        "design.v",
        &[
            (
                "module hs_eor_tray #(parameter POPULATED=8,PATCH_MM=15000,TRUNK_MM=175000)",
                "module hs_eor_tray #(parameter POPULATED=8,PATCH_MM=15000,TRUNK_MM=175000,ALT=0)",
            ),
            (
                "        hs_shuffle2 part(.front(front),.back(back));",
                "        if(ALT && s==0) begin:alt\n            hs_shuffle2b part(.front(front),.back(back));\n        end else begin:std\n            hs_shuffle2 part(.front(front),.back(back));\n        end",
            ),
            (
                "module hs_eor_rack #(parameter PL=8,D=45,PATCH_MM=15000,TRUNK_MM=175000,RACK_UNITS=48,",
                "module hs_eor_rack #(parameter PL=8,D=45,PATCH_MM=15000,TRUNK_MM=175000,ALT=0,RACK_UNITS=48,",
            ),
            (
                "hs_eor_tray #(.POPULATED(POP),.PATCH_MM(PATCH_MM),.TRUNK_MM(TRUNK_MM)) tray(",
                "hs_eor_tray #(.POPULATED(POP),.PATCH_MM(PATCH_MM),.TRUNK_MM(TRUNK_MM),.ALT(ALT)) tray(",
            ),
            (
                "hs_eor_rack #(.PL(PL),.D(D)) rack(",
                "hs_eor_rack #(.PL(PL),.D(D),.ALT((q==0 && e==0) ? 1 : 0)) rack(",
            ),
        ],
    );
}

/// Equal-weight paths through different panel types. The winning class
/// follows the ordered physical lanes while the separate hop spread covers
/// every hop-tight path (RT-ARCH-1007).
#[test]
fn equal_weight_paths_through_different_panel_types_are_certified_and_match() {
    let (counts, _) = mutation("two panel types", 2, |dir| with_second_shuffle(dir, |_| {}));
    assert_eq!((counts.certified, counts.fallback), (32, 0), "{counts:?}");
    assert_eq!(counts.fallback_checked, 0, "{counts:?}");
    assert_eq!(counts.flat_spread_unassessed, 0, "{counts:?}");
    assert!(counts.paths_compared > 0 && counts.contributions_compared > 0);
}

/// The equal-weight alternatives have distinct panel steps. Check the same
/// compiled report through the ordinary normalized publisher and sealed reader.
#[test]
fn equal_weight_panel_ties_preserve_the_ordered_detached_latency_report() {
    use fabric_engine::{model_store, verilog};

    let dir = stage_2gw(2, 2, 2, 2, 2);
    with_second_shuffle(dir.path(), |_| {});
    let design = dir.path().join("design.v");
    let flat = compile_archived_in(&design, ConstraintMode::Warn)
        .unwrap()
        .latency_bounds;
    assert_eq!(flat.domains.len(), 32);
    let native = build_archived_terms_in(&design, ConstraintMode::Warn).unwrap();
    assert_eq!(native.checks.latency_bounds.as_ref(), Some(&flat));
    let detached = tempfile::tempdir().unwrap();
    model_store::physical::build_archive(&design, detached.path(), ConstraintMode::Warn, false)
        .unwrap();
    dir.close().unwrap();
    let (_, db) = model_store::physical::open_archive(detached.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    assert_eq!(saved.latency_bounds().unwrap(), Some(flat));
}

/// The onward port key, rather than the grouping of equal-weight step
/// classes, selects the winner. Swapping the panel types changes the result
/// without changing a distance or adding a preferred-weight route.
#[test]
fn concrete_port_order_selects_between_equally_weighted_panel_classes() {
    use fabric_engine::verilog;

    let dir = stage_spr_weighted_island();
    let path = dir.path();
    let source = path.join("design.v");
    for (first, last, expected) in [
        ("spr_alt", "spr_panel", "spr.panel.alternative.v1"),
        ("spr_panel", "spr_alt", "spr.panel.v1"),
    ] {
        std::fs::write(
            &source,
            format!(
                r#"
(* blackbox, rt_spec="spr.computer.v1" *) module spr_computer(inout wire p); endmodule
(* blackbox, rt_spec="spr.switch.v1" *) module spr_switch(inout wire [2:0] p); endmodule
(* blackbox, rt_spec="spr.spine.v1" *) module spr_spine(inout wire [2:0] p); endmodule
(* blackbox, rt_spec="spr.panel.v1" *) module spr_panel(inout wire front,back); endmodule
(* blackbox, rt_spec="spr.panel.alternative.v1" *) module spr_alt(inout wire front,back); endmodule
(* blackbox, rt_spec="spr.patch.v1" *) module spr_patch(inout wire a,b); endmodule
(* rt_spec="spr.src_rack.v1" *)
module island;
    wire a_nic, z_nic, f1, f2, b1, b2;
    wire [2:0] ap, zp, low, high;
    spr_computer a(.p(a_nic)), z(.p(z_nic));
    spr_switch a_leaf(.p(ap)), z_leaf(.p(zp));
    spr_spine first_spine(.p(low)), last_spine(.p(high));
    spr_patch a_host(.a(a_nic),.b(ap[0])), z_host(.a(z_nic),.b(zp[0]));
    {first} first_panel(.front(f1),.back(b1));
    {last} last_panel(.front(f2),.back(b2));
    spr_patch first_in(.a(ap[1]),.b(f1)), first_out(.a(b1),.b(low[0]));
    spr_patch last_in(.a(ap[2]),.b(f2)), last_out(.a(b2),.b(high[0]));
    spr_patch first_return(.a(low[1]),.b(zp[1])), last_return(.a(high[1]),.b(zp[2]));
endmodule
module design; island rack(); endmodule
"#
            ),
        )
        .unwrap();
        let flat = compile_archived_in(&source, ConstraintMode::Warn)
            .unwrap()
            .latency_bounds;
        assert_eq!(flat.domains.len(), 1);
        let winner = flat.domains[0].classes[0]
            .path
            .iter()
            .find(|step| step.kind == fabric_model::latency::LatencyStepKind::Panel)
            .unwrap();
        assert_eq!(winner.specification, expected);
        let native = build_archived_terms_in(&source, ConstraintMode::Warn).unwrap();
        assert_eq!(native.checks.latency_bounds.as_ref(), Some(&flat));
    }
}

fn stage_spr_weighted_island() -> tempfile::TempDir {
    let fixture = root().join("tests/fixtures/verilog/single-panel-route");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    std::fs::copy(fixture.join("design.json"), path.join("design.json")).unwrap();
    let devices = std::fs::read(fixture.join("devices.json")).unwrap();
    let mut specs: serde_json::Value = serde_json::from_slice(&devices).unwrap();
    let components = specs["components"].as_array_mut().unwrap();
    let component = |id| components.iter().find(|c| c["id"] == id).unwrap().clone();
    let mut switch = component("spr.switch.v1");
    let mut panel = component("spr.panel.v1");
    panel["id"] = "spr.panel.alternative.v1".into();
    let pins = (0..3).map(|i| format!("p{i}")).collect::<Vec<_>>();
    let terminal = switch["terminals"][0].clone();
    switch["terminals"] = pins
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let mut terminal = terminal.clone();
            terminal["id"] = name.clone().into();
            terminal["logical_index"] = i.into();
            terminal
        })
        .collect::<Vec<_>>()
        .into();
    switch["interfaces"]["p"]["binding"]["terminals"] = serde_json::json!(pins);
    switch["source"]["title"] = "Configured fixture figure".into();
    switch["modes"][0]["forwarding_latency"] =
        serde_json::json!({"value": {"literal": 7000}, "unit": "picoseconds"});
    let mut spine = switch.clone();
    spine["id"] = "spr.spine.v1".into();
    spine["switch_tier"] = "spine".into();
    *components
        .iter_mut()
        .find(|c| c["id"] == "spr.switch.v1")
        .unwrap() = switch;
    components.extend([panel, spine]);
    std::fs::write(path.join("devices.json"), specs.to_string()).unwrap();
    std::fs::write(path.join("constraints.tcl"), r#"
current_block island {
    create_network_domain fabric
    set_property RT_REACHABILITY_TERMINALS [list {*}[get_pins a/p] {*}[get_pins z/p]] [get_domains fabric]
    set_property RT_MAX_HOP_COUNT 20 [get_domains fabric]
    set_property RT_MAX_LATENCY_PS 1000000 [get_domains fabric]
}
"#).unwrap();

    dir
}

#[test]
fn adjacent_equal_weight_panel_routes_select_the_exact_ordered_class() {
    let dir = stage_spr_weighted_island();
    let source = dir.path().join("design.v");
    std::fs::write(
        &source,
        r#"
(* blackbox, rt_spec="spr.computer.v1" *) module spr_computer(inout wire p); endmodule
(* blackbox, rt_spec="spr.switch.v1" *) module spr_switch(inout wire [2:0] p); endmodule
(* blackbox, rt_spec="spr.spine.v1" *) module spr_spine(inout wire [2:0] p); endmodule
(* blackbox, rt_spec="spr.panel.v1" *) module spr_panel(inout wire front,back); endmodule
(* blackbox, rt_spec="spr.panel.alternative.v1" *) module spr_alt(inout wire front,back); endmodule
(* blackbox, rt_spec="spr.patch.v1" *) module spr_patch(inout wire a,b); endmodule
(* rt_spec="spr.src_rack.v1" *)
module island;
    wire a_nic, z_nic, f1, f2, b1, b2;
    wire [2:0] ap, zp, low, high;
    spr_computer a(.p(a_nic)), z(.p(z_nic));
    spr_switch a_leaf(.p(ap)), z_leaf(.p(zp));
    spr_patch a_host(.a(a_nic),.b(ap[0])), z_host(.a(z_nic),.b(zp[0]));
    spr_alt first_panel(.front(f1),.back(b1));
    spr_panel last_panel(.front(f2),.back(b2));
    spr_patch first_in(.a(ap[1]),.b(f1)), first_out(.a(b1),.b(zp[1]));
    spr_patch last_in(.a(ap[2]),.b(f2)), last_out(.a(b2),.b(zp[2]));
endmodule
module design; island rack(); endmodule
"#,
    )
    .unwrap();
    let authored = std::fs::read_to_string(&source).unwrap();
    for copies in [1, 2] {
        if copies == 2 {
            std::fs::write(
                &source,
                authored.replace("island rack();", "island a(); island z();"),
            )
            .unwrap();
        }
        let built = build_in(&source, ConstraintMode::Warn).unwrap();
        let cx = built.cx();
        let fold = cx
            .get::<fabric_engine::build::latency_fold::LatencyFold>(Whole)
            .unwrap();
        assert_eq!((fold.certified(), fold.fallback()), (1, 0));
        assert_eq!(fold.domains[0].stats.part_pairs, 1);
        assert_eq!(cx.claim_placement_listings(), 0);

        let mut expected = compile_archived_in(&source, ConstraintMode::Warn)
            .unwrap()
            .latency_bounds;
        assert_eq!(expected.domains.len(), copies);
        for domain in &expected.domains {
            let first = &domain.classes[0];
            assert!(first
                .path
                .iter()
                .any(|step| step.specification == "spr.panel.alternative.v1"));
            assert_eq!(domain.terminals, 2);
        }
        expected.domains.truncate(1);
        expected.domains[0].instances = copies as u64;
        let term = build_archived_terms_in(&source, ConstraintMode::Warn).unwrap();
        assert_eq!(term.checks.latency_bounds.as_ref(), Some(&expected));
    }
}

#[test]
fn the_cheaper_three_chain_route_and_the_direct_hop_spread_are_independent() {
    use fabric_engine::{model_store, verilog};

    let dir = stage_spr_weighted_island();
    let source = dir.path().join("design.v");
    let spec = dir.path().join("devices.json");
    let mut devices: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&spec).unwrap()).unwrap();
    for component in devices["components"].as_array_mut().unwrap() {
        if component["id"] == "spr.switch.v1" {
            let mut last = component["terminals"][2].clone();
            last["id"] = "p3".into();
            last["logical_index"] = 3.into();
            component["terminals"].as_array_mut().unwrap().push(last);
            component["interfaces"]["p"]["binding"]["terminals"]
                .as_array_mut()
                .unwrap()
                .push("p3".into());
        }
        if component["kind"] != "cable" {
            continue;
        }
        component["cable"]["propagation_delay"] = serde_json::json!({
            "value":{"literal":5000}, "unit":"picoseconds_per_meter"
        });
        component["source"]["title"] = "Configured fixture figure".into();
        if component["id"] == "spr.trunk.v1" {
            component["facts"]["length"]["value"]["literal"] = 20000.into();
        }
    }
    std::fs::write(&source, r#"(* blackbox, rt_spec="spr.trunk.v1" *) module spr_trunk(inout wire a,b); endmodule

(* blackbox, rt_spec="spr.computer.v1" *) module spr_computer(inout wire p); endmodule
(* blackbox, rt_spec="spr.switch.v1" *) module spr_switch(inout wire [3:0] p); endmodule
(* blackbox, rt_spec="spr.spine.v1" *) module spr_spine(inout wire [2:0] p); endmodule
(* blackbox, rt_spec="spr.panel.v1" *) module spr_panel(inout wire front,back); endmodule
(* blackbox, rt_spec="spr.panel.alternative.v1" *) module spr_alt(inout wire front,back); endmodule
(* blackbox, rt_spec="spr.patch.v1" *) module spr_patch(inout wire a,b); endmodule
(* rt_spec="spr.src_rack.v1" *)
module island;
    wire a_nic, z_nic, f1, b1;
    wire [3:0] ap, zp;
    wire [2:0] low, high;
    spr_computer a(.p(a_nic)), z(.p(z_nic));
    spr_switch a_leaf(.p(ap)), z_leaf(.p(zp));
    spr_spine first_spine(.p(low)), last_spine(.p(high));
    spr_patch a_host(.a(a_nic),.b(ap[0])), z_host(.a(z_nic),.b(zp[0]));
    spr_trunk direct(.a(ap[1]),.b(zp[1]));
    spr_panel longer_panel(.front(f1),.back(b1));
    spr_trunk long_in(.a(ap[3]),.b(f1)), long_out(.a(b1),.b(zp[3]));
    spr_patch first(.a(ap[2]),.b(low[0])), middle(.a(low[1]),.b(high[0])), last(.a(high[1]),.b(zp[2]));
endmodule
module design; island rack(); endmodule
"#).unwrap();
    edit_text(dir.path(), "constraints.tcl", &[("1000000", "52999")]);
    let output = tempfile::tempdir().unwrap();
    let mut detached_copy = None;
    for stated in [false, true] {
        if stated {
            let panel = devices["components"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|part| part["id"] == "spr.panel.v1")
                .unwrap();
            panel["source"]["title"] = "Configured fixture figure".into();
            panel["panel"]["internal_latency"] = serde_json::json!({
                "value":{"literal":0}, "unit":"picoseconds"
            });
        }
        std::fs::write(&spec, devices.to_string()).unwrap();
        let expected = compile_archived_in(&source, ConstraintMode::Warn)
            .unwrap()
            .latency_bounds;
        let first = &expected.domains[0];
        assert_eq!(first.worst_ps, 53_000);
        assert_eq!(first.exact, stated);
        assert_eq!(first.state, LatencyState::OverBound);
        assert!(first.classes[0]
            .path
            .iter()
            .all(|step| step.specification != "spr.trunk.v1"));
        let spread = first.path_spread.as_ref().unwrap();
        if stated {
            assert_eq!(spread.worst_ps, 100_000);
        } else {
            assert_eq!(spread.state, LatencyState::Unknown);
            assert!(spread
                .unstated
                .iter()
                .any(|gap| gap.term == "internal_latency"));
        }
        assert!(spread
            .slow_path
            .iter()
            .any(|step| step.specification == "spr.trunk.v1"));
        let term = build_archived_terms_in(&source, ConstraintMode::Warn).unwrap();
        assert_eq!(term.checks.latency_bounds.as_ref(), Some(&expected));
        let flat_error = compile_archived_in(&source, ConstraintMode::Strict).unwrap_err();
        let term_error = build_archived_terms_in(&source, ConstraintMode::Strict).unwrap_err();
        assert_eq!(
            mask_rejection(&format!("{term_error:#}")),
            mask_rejection(&format!("{flat_error:#}"))
        );
        if stated {
            model_store::physical::build_archive(
                &source,
                output.path(),
                ConstraintMode::Warn,
                false,
            )
            .unwrap();
            detached_copy = Some(expected);
        }
    }
    let expected = detached_copy.unwrap();
    dir.close().unwrap();
    let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    assert_eq!(saved.latency_bounds().unwrap(), Some(expected));
}

/// The row-end shuffle part states no internal latency: every pair reads an unstated figure, the
/// domains list it in `unstated`, and the fold certifies every domain (no expansion,
/// RT-ARCH-1007) and equals the flat result, the findings and the marked path spreads included.
/// (A mix of stated and unstated parts is the fold's random-graph law, `verilog_latency`'s
/// `fold_tests`.)
fn unstate_shuffle_latency(dir: &Path) {
    let path = dir.join("specifications.json");
    let mut spec: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    for part in spec["components"].as_array_mut().unwrap() {
        if part["id"] == "hyperscale.shuffle2.v1" {
            part["panel"]
                .as_object_mut()
                .unwrap()
                .remove("internal_latency");
        }
    }
    std::fs::write(&path, spec.to_string()).unwrap();
}

#[test]
fn an_unstated_figure_is_certified_and_matches() {
    let (counts, _) = mutation("unstated shuffle", 2, unstate_shuffle_latency);
    assert_eq!((counts.certified, counts.fallback), (32, 0), "{counts:?}");
    assert_eq!(counts.fallback_checked, 0, "{counts:?}");
    assert!(
        counts
            .results
            .iter()
            .all(|d| d.unstated.iter().any(|u| u.term == "internal_latency")),
        "a domain does not list the unstated figure"
    );
}

/// Two leaves of one row pair whose shortest uplinks go to different parts: leaf `i` takes the patch
/// cable of slot `s` short when `(i + s)` is even and long otherwise.
fn no_shared_tight_spine(dir: &Path) {
    edit_text(
        dir,
        "design.v",
        &[(
            "hs_lane_cable #(.LENGTH_MM(PATCH_MM)) patch(.a(leaf[s*8+i*4+:4])",
            "hs_lane_cable #(.LENGTH_MM(((i+s)%2==0) ? PATCH_MM : PATCH_MM+50000)) patch(.a(leaf[s*8+i*4+:4])",
        )],
    );
}

#[test]
fn two_leaves_with_no_shared_tight_spine_are_certified_and_match() {
    let (counts, rejected) = mutation("no shared tight spine", 2, no_shared_tight_spine);
    assert_eq!((counts.certified, counts.fallback), (32, 0), "{counts:?}");
    assert_eq!(counts.fallback_checked, 0, "{counts:?}");
    assert_eq!(counts.flat_spread_unassessed, 0, "{counts:?}");
    assert!(counts.paths_compared > 0 && counts.contributions_compared > 0);
    assert!(counts.findings > 0 && rejected);
}

#[test]
fn no_shared_tight_spine_preserves_unstated_figures() {
    let (counts, _) = mutation("no shared tight spine with a gap", 2, |dir| {
        no_shared_tight_spine(dir);
        unstate_shuffle_latency(dir);
    });
    assert_eq!((counts.certified, counts.fallback), (32, 0), "{counts:?}");
    assert_eq!(counts.flat_spread_unassessed, 0, "{counts:?}");
    assert!(counts
        .results
        .iter()
        .all(|domain| domain.unstated.iter().any(|u| u.term == "internal_latency")));
}

// ---------------------------------------------------------------------------------------------
// The full 2GW

fn peak_rss_mib() -> u64 {
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) };
    let max = usage.ru_maxrss as u64;
    if cfg!(target_os = "macos") {
        max / (1024 * 1024)
    } else {
        max / 1024
    }
}

/// The entry "the reachability domains, hop bounds and latency bounds" of the over-budget path
/// (`composed_bounds::decide`) on the full 2GW, run alone: the production path reaches it only
/// after the entries of step 6, and this skips them. Every domain is certified, the hop and
/// latency bounds hold, and the reported paths of the 32 domains are materialized (ancestor
/// subgraphs). Prints the fold's stages and the peak resident set. A plain test: 10 s and
/// 1.2 GiB resident on tinkara (release).
#[test]
fn the_composed_bounds_entry_passes_on_the_full_2gw() {
    use fabric_engine::build::{composed_bounds, latency_fold::LatencyFold};
    use std::time::Instant;
    let design = root().join("tests/fixtures/verilog/hyperscale-2gw/design.v");
    let project = Project::load(&design).unwrap();
    let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
    let blocks = elaborator()
        .elaborate_blocks(&project, &std::collections::BTreeMap::new())
        .unwrap();
    let scoped = scoped_of(&project, &blocks).unwrap().unwrap();
    let cx = fabric_engine::build::BuildCx::new(&blocks, &registry)
        .unwrap()
        .with_scoped(&scoped);
    let t = Instant::now();
    let skeleton = cx
        .get::<fabric_engine::build::skeleton::Skeleton>(Whole)
        .unwrap();
    eprintln!(
        "composed_bounds 2gw skeleton ms={:.0}",
        t.elapsed().as_secs_f64() * 1e3
    );
    assert!(skeleton.unsupported.is_none(), "{:?}", skeleton.unsupported);
    let before = peak_rss_mib();
    let t = Instant::now();
    let fold = cx.get::<LatencyFold>(Whole).unwrap();
    let fold_ms = t.elapsed().as_secs_f64() * 1e3;
    let paths_sum: f64 = fold.domains.iter().map(|d| d.stats.paths_ms).sum();
    let paths_max = fold
        .domains
        .iter()
        .map(|d| d.stats.paths_ms)
        .fold(0.0, f64::max);
    let loop_sum: f64 = fold.domains.iter().map(|d| d.stats.loop_ms).sum();
    eprintln!(
        "composed_bounds 2gw LatencyFold ms={fold_ms:.0} domains={} certified={} fallback={} loop_ms_sum={loop_sum:.0} paths_ms_sum={paths_sum:.0} paths_ms_max={paths_max:.0} peak_rss_mib={} (before {before})",
        fold.domains.len(),
        fold.certified(),
        fold.fallback(),
        peak_rss_mib()
    );
    assert_eq!((fold.domains.len(), fold.certified()), (32, 32));
    let first = fold.domains[0].domain.as_ref().unwrap();
    assert!(
        first.classes.iter().all(|c| !c.contributions.is_empty()),
        "the classes have their contributions"
    );
    let first_path_spread = first.path_spread.as_ref().unwrap();
    assert!(!first_path_spread.slow_path.is_empty() && !first_path_spread.fast_path.is_empty());
    for mode in [
        fabric_model::optical::ConstraintMode::Warn,
        fabric_model::optical::ConstraintMode::Strict,
    ] {
        let t = Instant::now();
        composed_bounds::decide(&cx, None, &scoped, mode)
            .unwrap_or_else(|e| panic!("the entry passes in {mode:?}: {e:#}"));
        eprintln!(
            "composed_bounds 2gw decide {mode:?} ms={:.0}",
            t.elapsed().as_secs_f64() * 1e3
        );
    }
}

/// A hop count of 9, one below the plane's diameter, on the reduced 2GW: the over-budget entry
/// (`composed_bounds::decide`) refuses with the flat build's words, in warn mode too (a hop bound
/// is no finding to record).
#[test]
fn the_composed_entry_rejects_a_hop_bound_with_the_flat_words() {
    let dir = stage_2gw(2, 2, 2, 2, 2);
    edit_text(
        dir.path(),
        "constraints.tcl",
        &[("RT_MAX_HOP_COUNT 10 $site", "RT_MAX_HOP_COUNT 9 $site")],
    );
    let design = dir.path().join("design.v");
    let flat = compile_archived(&design)
        .err()
        .expect("the flat build rejects a hop count of 9");
    let project = Project::load(&design).unwrap();
    let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
    let blocks = elaborator()
        .elaborate_blocks(&project, &std::collections::BTreeMap::new())
        .unwrap();
    let scoped = scoped_of(&project, &blocks).unwrap().unwrap();
    let cx = fabric_engine::build::BuildCx::new(&blocks, &registry)
        .unwrap()
        .with_scoped(&scoped);
    for mode in [ConstraintMode::Strict, ConstraintMode::Warn] {
        let mine = fabric_engine::build::composed_bounds::decide(&cx, None, &scoped, mode)
            .expect_err("the entry rejects a hop count of 9");
        let (mine, flat) = (format!("{mine:#}"), format!("{flat:#}"));
        assert!(mine.contains("exceeding 9"), "{mine}");
        assert_eq!(
            mask_rejection(&mine),
            mask_rejection(&flat),
            "{mode:?}: the hop rejection differs from the flat build's"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// A cable between two devices with no crossbar (RT-ARCH-1007: no flat path for it)

/// minimal-leaf-spine with two more servers joined by one cable, in a domain of their own that
/// bounds hops and latency (staged at test time; nothing is committed as a copy).
fn stage_direct_pair() -> tempfile::TempDir {
    let source = root().join("examples/designs/minimal-leaf-spine");
    let dir = tempfile::tempdir().unwrap();
    for (name, target) in [
        ("devices", "libraries/devices"),
        ("topologies", "libraries/topologies"),
        ("illustrative.json", "specifications/illustrative.json"),
    ] {
        std::os::unix::fs::symlink(root().join(target), dir.path().join(name)).unwrap();
    }
    let design = std::fs::read_to_string(source.join("design.v")).unwrap();
    assert_eq!(design.matches("endmodule").count(), 1);
    let design = design.replacen(
        "endmodule",
        "wire pair_a, pair_b;\n rt_server pa(.uplink(pair_a));\n rt_server pb(.uplink(pair_b));\n \
         rt_fiber #(.LENGTH_MM(1000)) pair(.a(pair_a),.b(pair_b));\nendmodule",
        1,
    );
    std::fs::write(dir.path().join("design.v"), design).unwrap();
    std::fs::write(
        dir.path().join("constraints.tcl"),
        "current_block design {\n\
         set pins {}\n\
         for {set i 0} {$i<8} {incr i} {lappend pins {*}[get_pins [format {hosts[%d]/server/uplink} $i]]}\n\
         create_network_domain fabric\n\
         set_property RT_REACHABILITY_TERMINALS $pins [get_domains fabric]\n\
         set_property RT_MAX_HOP_COUNT 12 [get_domains fabric]\n\
         create_network_domain pair\n\
         set_property RT_REACHABILITY_TERMINALS [list {*}[get_pins pa/uplink] {*}[get_pins pb/uplink]] [get_domains pair]\n\
         set_property RT_MAX_HOP_COUNT 4 [get_domains pair]\n\
         set_property RT_MAX_LATENCY_PS 1000000 [get_domains pair]\n}\n",
    )
    .unwrap();
    let manifest = serde_json::json!({
        "format":"computwin.design.v1","top":"design","sources":["design.v"],
        "library_dirs":["devices","topologies"],
        "specifications": ["illustrative.json"], "constraints":["constraints.tcl"],
        "parameters":{}, "parameter_domains":{}, "objectives":[]
    });
    std::fs::write(dir.path().join("design.json"), manifest.to_string()).unwrap();
    dir
}

/// The fold answers a domain whose terminals are joined by one cable (a hubless component), and
/// its answer is the flat result's.
#[test]
fn a_cable_between_two_devices_with_no_crossbar_is_folded_and_matches() {
    let dir = stage_direct_pair();
    let (_, counts) = compare("direct pair", &dir.path().join("design.v"));
    assert_eq!((counts.certified, counts.fallback), (1, 0), "{counts:?}");
    assert_eq!(counts.results[0].terminals, 2);
    assert_eq!(counts.results[0].classes.len(), 1);
}

// ---------------------------------------------------------------------------------------------
// A composite switch (RT-ARCH-1003): chips that forward, joined by internal links

/// The fixture of RT-ARCH-1003 (`tests/fixtures/verilog/composite-switch`, a tray of two chips) or
/// the same with three chips in a line, with a hop and a latency bound over every host.
fn stage_composite(three_chips: bool) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let source = root().join("tests/fixtures/verilog/composite-switch");
    let hosts: &[&str];
    if three_chips {
        let mut devices: serde_json::Value =
            serde_json::from_slice(&std::fs::read(source.join("devices.json")).unwrap()).unwrap();
        let components = devices["components"].as_array_mut().unwrap();
        let find = |components: &Vec<serde_json::Value>, id: &str| {
            components.iter().find(|c| c["id"] == id).unwrap().clone()
        };
        let chip = find(components, "composite.chip.v1");
        let tray = find(components, "composite.tray.v1");
        let mut chip3 = chip;
        chip3["id"] = "composite.chip3.v1".into();
        let link_terminal = chip3["terminals"][1].clone();
        let mut left = link_terminal.clone();
        left["id"] = "l".into();
        let mut right = link_terminal;
        right["id"] = "r".into();
        right["logical_index"] = 2.into();
        chip3["terminals"] = serde_json::json!([chip3["terminals"][0].clone(), left, right]);
        let interface = |terminal: &str| {
            serde_json::json!({"direction":"inout","granularity":"link",
                "binding":{"kind":"fixed","terminals":[terminal]}})
        };
        chip3["interfaces"] = serde_json::json!({
            "port": interface("port"), "l": interface("l"), "r": interface("r")});
        let mut tray3 = tray;
        tray3["id"] = "composite.tray3.v1".into();
        let export = |chip: &str, index: u32| {
            let mut t = tray3["terminals"][0].clone();
            t["id"] = format!("p{index}").into();
            t["logical_index"] = index.into();
            t["export"]["instance"] = serde_json::json!([chip]);
            t
        };
        tray3["terminals"] = serde_json::json!([export("h0", 0), export("h1", 1), export("h2", 2)]);
        tray3["interfaces"]["port"]["binding"]["terminals"] = serde_json::json!(["p0", "p1", "p2"]);
        components.push(chip3);
        components.push(tray3);
        std::fs::write(dir.path().join("devices.json"), devices.to_string()).unwrap();
        let mut design = std::fs::read_to_string(source.join("design.v")).unwrap();
        let cut = design
            .find("(* rt_spec = \"composite.tray.v1\" *)")
            .unwrap();
        design.truncate(cut);
        design.push_str(
            "(* blackbox, rt_spec = \"composite.chip3.v1\" *)\n\
             module chip3(inout wire port, inout wire l, inout wire r); endmodule\n\
             (* rt_spec = \"composite.tray3.v1\" *)\n\
             module tray3(inout wire [2:0] port);\n\
             wire w0, w1l, w1r, w2;\n\
             chip h0(.port(port[0]), .peer(w0));\n\
             chip3 h1(.port(port[1]), .l(w1l), .r(w1r));\n\
             chip h2(.port(port[2]), .peer(w2));\n\
             chip_link k01(.a(w0), .b(w1l));\n\
             chip_link k12(.a(w1r), .b(w2));\n\
             endmodule\n\
             module design;\n\
             wire a_end, b_end, c_end;\n\
             wire [2:0] tray_port;\n\
             host a(.nic(a_end));\n\
             host b(.nic(b_end));\n\
             host c(.nic(c_end));\n\
             tray3 t(.port(tray_port));\n\
             lead lead_a(.a(a_end), .b(tray_port[0]));\n\
             lead lead_b(.a(b_end), .b(tray_port[1]));\n\
             lead lead_c(.a(c_end), .b(tray_port[2]));\n\
             endmodule\n",
        );
        std::fs::write(dir.path().join("design.v"), design).unwrap();
        hosts = &["a", "b", "c"];
    } else {
        for name in ["design.v", "devices.json"] {
            std::fs::copy(source.join(name), dir.path().join(name)).unwrap();
        }
        hosts = &["a", "b"];
    }
    let pins: Vec<String> = hosts
        .iter()
        .map(|h| format!("{{*}}[get_pins {h}/nic]"))
        .collect();
    std::fs::write(
        dir.path().join("constraints.tcl"),
        format!(
            "current_block design {{\ncreate_network_domain fabric\n\
             set_property RT_REACHABILITY_TERMINALS [list {}] [get_domains fabric]\n\
             set_property RT_MAX_HOP_COUNT 20 [get_domains fabric]\n\
             set_property RT_MAX_LATENCY_PS 1000000 [get_domains fabric]\n}}\n",
            pins.join(" ")
        ),
    )
    .unwrap();
    let manifest = serde_json::json!({
        "format":"computwin.design.v1","top":"design","sources":["design.v"],
        "library_dirs":[], "specifications":["devices.json"],
        "constraints":["constraints.tcl"],
        "parameters":{}, "parameter_domains":{}, "objectives":[]
    });
    std::fs::write(dir.path().join("design.json"), manifest.to_string()).unwrap();
    dir
}

/// The composite fixture with a forwarding latency stated on the chips' modes, on the internal
/// link's mode, on both or on neither.
fn stage_composite_stated(chip: bool, link: bool) -> tempfile::TempDir {
    let dir = stage_composite(false);
    state_composite_forwarding(dir.path(), chip, link);
    dir
}

fn state_composite_forwarding(dir: &Path, chip: bool, link: bool) {
    let path = dir.join("devices.json");
    let mut devices: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    for component in devices["components"].as_array_mut().unwrap() {
        let stated = match component["id"].as_str().unwrap() {
            "composite.chip.v1" => chip,
            "composite.link.v1" => link,
            _ => false,
        };
        if !stated {
            continue;
        }
        // A stated latency must cite a source or be configured intent.
        component["source"]["title"] = "Configured fixture figure".into();
        for mode in component["modes"].as_array_mut().unwrap() {
            mode["forwarding_latency"] =
                serde_json::json!({"value": {"literal": 7000}, "unit": "picoseconds"});
        }
    }
    std::fs::write(&path, devices.to_string()).unwrap();
}

/// A composite switch whose chips or whose internal link state a forwarding latency and the other
/// does not (RT-ARCH-1003): the unstated figures the fold names, and the chains it marks, are the
/// flat result's. The internal link's chain carries every unstated figure of its chip ports and of
/// its own crossing, not only the one that says the link is no cable.
#[test]
fn a_composite_switch_with_some_forwarding_figures_stated_is_folded_and_matches() {
    for (chip, link) in [(true, false), (false, true), (true, true)] {
        let dir = stage_composite_stated(chip, link);
        let label = format!("chip stated {chip}, link stated {link}");
        let (_, counts) = compare(&label, &dir.path().join("design.v"));
        assert_eq!(
            (counts.certified, counts.fallback),
            (1, 0),
            "{label}: {counts:?}"
        );
    }
}

/// The chips of a composite switch are hubs and their internal link a chain between them; the
/// fold's answer (classes with the internal steps, the unstated internal edges and forwarding
/// devices, the marked path spread) is the flat result's, for two chips and for three in a line.
#[test]
fn a_composite_switch_is_folded_and_matches() {
    for (label, three) in [("two chips", false), ("three chips in a line", true)] {
        let dir = stage_composite(three);
        let (_, counts) = compare(label, &dir.path().join("design.v"));
        assert_eq!(
            (counts.certified, counts.fallback),
            (1, 0),
            "{label}: {counts:?}"
        );
        assert_eq!(counts.results[0].terminals, if three { 3 } else { 2 });
    }
}

// ---------------------------------------------------------------------------------------------
// Composite switches cabled to each other and to a hub (RT-ARCH-1007)

/// How the composite fixture's tray is cabled in `stage_two_trays`.
#[derive(Clone, Copy, Debug)]
enum Cabling {
    /// host a - tray 1, tray 1 - tray 2, tray 2 - host b.
    TrayToTray,
    /// host a - tray, tray - hub (a plain switch), hub - host b.
    TrayToHub,
}

fn stage_two_trays(cabling: Cabling) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let source = root().join("tests/fixtures/verilog/composite-switch");
    let mut devices: serde_json::Value =
        serde_json::from_slice(&std::fs::read(source.join("devices.json")).unwrap()).unwrap();
    let mut design = std::fs::read_to_string(source.join("design.v")).unwrap();
    let cut = design.find("module design;").unwrap();
    design.truncate(cut);
    match cabling {
        Cabling::TrayToTray => design.push_str(
            "module design;\n\
             wire a_end, b_end;\n\
             wire [1:0] t1_port, t2_port;\n\
             host a(.nic(a_end));\n\
             host b(.nic(b_end));\n\
             tray t1(.port(t1_port));\n\
             tray t2(.port(t2_port));\n\
             lead lead_a(.a(a_end), .b(t1_port[0]));\n\
             lead middle(.a(t1_port[1]), .b(t2_port[0]));\n\
             lead lead_b(.a(b_end), .b(t2_port[1]));\n\
             endmodule\n",
        ),
        Cabling::TrayToHub => {
            // A plain switch of two ports (one crossbar), cloned from the tray without its chips.
            let components = devices["components"].as_array_mut().unwrap();
            let mut hub = components
                .iter()
                .find(|c| c["id"] == "composite.tray.v1")
                .unwrap()
                .clone();
            hub["id"] = "composite.hub.v1".into();
            for terminal in hub["terminals"].as_array_mut().unwrap() {
                terminal.as_object_mut().unwrap().remove("export");
            }
            let t = hub["terminals"].clone();
            let mut third = t[0].clone();
            third["id"] = "p2".into();
            third["logical_index"] = 2.into();
            hub["terminals"] = serde_json::json!([t[0].clone(), t[1].clone(), third]);
            hub["interfaces"]["port"]["binding"]["terminals"] =
                serde_json::json!(["p0", "p1", "p2"]);
            components.push(hub);
            design.push_str(
                "(* blackbox, rt_spec = \"composite.hub.v1\" *)\n\
                 module hub(inout wire [2:0] port); endmodule\n\
                 module design;\n\
                 wire a_end, b_end;\n\
                 wire [1:0] t_port;\n\
                 wire [2:0] h_port;\n\
                 host a(.nic(a_end));\n\
                 host b(.nic(b_end));\n\
                 tray t(.port(t_port));\n\
                 hub h(.port(h_port));\n\
                 lead lead_a(.a(a_end), .b(t_port[0]));\n\
                 lead middle(.a(t_port[1]), .b(h_port[0]));\n\
                 lead lead_b(.a(b_end), .b(h_port[1]));\n\
                 endmodule\n",
            );
        }
    }
    std::fs::write(dir.path().join("devices.json"), devices.to_string()).unwrap();
    std::fs::write(dir.path().join("design.v"), design).unwrap();
    std::fs::write(
        dir.path().join("constraints.tcl"),
        "current_block design {\ncreate_network_domain fabric\n\
         set_property RT_REACHABILITY_TERMINALS [list {*}[get_pins a/nic] {*}[get_pins b/nic]] [get_domains fabric]\n\
         set_property RT_MAX_HOP_COUNT 30 [get_domains fabric]\n\
         set_property RT_MAX_LATENCY_PS 1000000 [get_domains fabric]\n}\n",
    )
    .unwrap();
    let manifest = serde_json::json!({
        "format":"computwin.design.v1","top":"design","sources":["design.v"],
        "library_dirs":[], "specifications":["devices.json"],
        "constraints":["constraints.tcl"],
        "parameters":{}, "parameter_domains":{}, "objectives":[]
    });
    std::fs::write(dir.path().join("design.json"), manifest.to_string()).unwrap();
    dir
}

/// Paths between a tray and a hub or between two trays use the same
/// ordered physical lengths, figures and witnesses as the independent walk.
#[test]
fn paths_through_cabled_composite_switches_are_certified_and_equal_flat() {
    for cabling in [Cabling::TrayToHub, Cabling::TrayToTray] {
        let dir = stage_two_trays(cabling);
        let label = format!("{cabling:?}");
        let (_, counts) = compare(&label, &dir.path().join("design.v"));
        assert_eq!((counts.certified, counts.fallback), (1, 0), "{label}");
    }
}

/// Both composite interiors and the external lead participate in the bound.
#[test]
fn cabled_composite_switches_keep_the_exact_physical_latency_after_source_retirement() {
    use fabric_engine::{model_store, verilog};

    for copies in [1, 2] {
        let dir = stage_two_trays(Cabling::TrayToTray);
        let source = dir.path().join("design.v");
        let constraints = dir.path().join("constraints.tcl");
        let mut script = std::fs::read_to_string(&constraints).unwrap();
        if copies == 2 {
            let body = std::fs::read_to_string(&source).unwrap();
            std::fs::write(
                &source,
                format!(
                    "{}\nmodule design; island a_copy(); island z_copy(); endmodule\n",
                    body.replace("module design;", "module island;")
                ),
            )
            .unwrap();
            script = script.replace("current_block design", "current_block island");
        }
        for (cap, lower, verdict) in [
            (1_000_000, 0, LatencyState::Unknown),
            (27_999, 28_000, LatencyState::OverBound),
        ] {
            if lower != 0 {
                state_composite_forwarding(dir.path(), true, true);
            }
            std::fs::write(&constraints, script.replace("1000000", &cap.to_string())).unwrap();
            let flat = compile_archived_in(&source, ConstraintMode::Warn)
                .unwrap()
                .latency_bounds;
            assert_eq!(flat.domains.len(), copies);
            for domain in &flat.domains {
                assert_eq!(domain.terminals, 2);
                assert_eq!(domain.state, verdict);
                assert!(!domain.exact);
                assert!(!domain.unstated.is_empty());
                assert!(!domain.classes[0].contributions.is_empty());
                assert_eq!(domain.worst_ps, lower);
            }
            if copies == 2 {
                assert!(flat.domains[0].furthest.0.starts_with("a_copy/"));
                assert!(flat.domains[1].furthest.0.starts_with("z_copy/"));
            }
            if verdict == LatencyState::OverBound {
                let expected = compile_archived_in(&source, ConstraintMode::Strict).unwrap_err();
                let native = build_archived_terms_in(&source, ConstraintMode::Strict).unwrap_err();
                assert_eq!(
                    mask_rejection(&format!("{native:#}")),
                    mask_rejection(&format!("{expected:#}"))
                );
            }

            let mut expected = flat;
            expected.domains.truncate(1);
            expected.domains[0].instances = u64::try_from(copies).unwrap();
            let native = build_archived_terms_in(&source, ConstraintMode::Warn).unwrap();
            assert_eq!(native.checks.latency_bounds.as_ref(), Some(&expected));
            if verdict == LatencyState::OverBound {
                let detached = tempfile::tempdir().unwrap();
                model_store::physical::build_archive(
                    &source,
                    detached.path(),
                    ConstraintMode::Warn,
                    false,
                )
                .unwrap();
                std::fs::remove_file(&source).unwrap();
                let (_, db) = model_store::physical::open_archive(detached.path()).unwrap();
                let saved = model_store::physical::load_primary(&db).unwrap();
                let declaring = if copies == 1 {
                    saved.model.root
                } else {
                    let model = &saved.model;
                    let islands = &model.cells[&model.root];
                    assert_eq!(islands.len(), 2);
                    assert_eq!(islands[0].child, islands[1].child);
                    islands[0].child
                };
                assert_eq!(saved.latency_bounds().unwrap().as_ref(), Some(&expected));
                let term_bounds = saved
                    .graph
                    .term_fact(i64::from(declaring.0), "latency_bounds")
                    .map(|t| {
                        serde_json::from_str::<fabric_model::latency::LatencyBounds>(t).unwrap()
                    });
                assert_eq!(term_bounds.as_ref(), Some(&expected));
            }
        }
    }
}

fn stage_branched_composite_trays() -> tempfile::TempDir {
    let dir = stage_two_trays(Cabling::TrayToHub);
    let path = dir.path();
    let source = path.join("design.v");
    let old = std::fs::read_to_string(&source).unwrap();
    let prefix = old.split_once("module design;").unwrap().0;
    std::fs::write(
        &source,
        format!(
            "{prefix}{}",
            r#"module design;
    wire a_end, b_end, c_end;
    wire [1:0] t1, t2;
    wire [2:0] h_port;
    host a(.nic(a_end)), b(.nic(b_end)), c(.nic(c_end));
    tray left(.port(t1)), right(.port(t2));
    hub transit(.port(h_port));
    lead a_lead(.a(a_end),.b(t1[0])), b_lead(.a(b_end),.b(t2[1])), c_lead(.a(c_end),.b(h_port[2]));
    lead first(.a(t1[1]),.b(h_port[0])), last(.a(h_port[1]),.b(t2[0]));
endmodule
"#
        ),
    )
    .unwrap();
    edit_text(
        path,
        "constraints.tcl",
        &[
            (
                "{*}[get_pins b/nic]",
                "{*}[get_pins b/nic] {*}[get_pins c/nic]",
            ),
            ("1000000", "27999"),
        ],
    );
    state_composite_forwarding(path, true, true);

    dir
}

/// Two composite trays share a transit switch that also attaches a third
/// endpoint. The path needs both trays' physical chip/link edges.
#[test]
fn branched_cabled_composites_keep_all_exact_latency_pairs_after_detachment() {
    use fabric_engine::{model_store, verilog};

    let dir = stage_branched_composite_trays();
    let source = dir.path().join("design.v");
    let authored = std::fs::read_to_string(&source).unwrap();
    let mut archive = None;
    for copies in [1, 2] {
        if copies == 2 {
            std::fs::write(
                &source,
                authored.replace("module design;", "module island;")
                    + "module design; island a_copy(); island z_copy(); endmodule",
            )
            .unwrap();
            edit_text(
                dir.path(),
                "constraints.tcl",
                &[("current_block design", "current_block island")],
            );
        }
        let mut expected = compile_archived_in(&source, ConstraintMode::Warn)
            .unwrap()
            .latency_bounds;
        assert_eq!(expected.domains.len(), copies);
        for domain in &expected.domains {
            assert_eq!(domain.terminals, 3);
            assert_eq!(
                domain.classes.iter().map(|class| class.pairs).sum::<u64>(),
                3
            );
            assert_eq!(domain.worst_ps, 28_000);
            assert_eq!(domain.state, LatencyState::OverBound);
            assert!(!domain.exact);
            for instance in ["left/link", "right/link"] {
                assert!(domain.classes[0].contributions.iter().any(
                    |c| c.instance == instance || c.instance.ends_with(&format!("/{instance}"))
                ));
            }
        }
        expected.domains.truncate(1);
        expected.domains[0].instances = copies as u64;
        let normalized = build_archived_terms_in(&source, ConstraintMode::Warn).unwrap();
        assert_eq!(normalized.checks.latency_bounds.as_ref(), Some(&expected));
        let reference = compile_archived_in(&source, ConstraintMode::Strict).unwrap_err();
        let strict = build_archived_terms_in(&source, ConstraintMode::Strict).unwrap_err();
        assert_eq!(
            mask_rejection(&format!("{strict:#}")),
            mask_rejection(&format!("{reference:#}"))
        );
        if copies == 2 {
            let built = build_in(&source, ConstraintMode::Warn).unwrap();
            let cx = built.cx();
            let fold = cx
                .get::<fabric_engine::build::latency_fold::LatencyFold>(Whole)
                .unwrap();
            assert_eq!((fold.certified(), fold.fallback()), (1, 0));
            assert_eq!(fold.domains[0].stats.part_pairs, 3);
            assert_eq!(cx.claim_placement_listings(), 0);
            archive = Some(expected);
        }
    }
    let expected = archive.unwrap();
    let detached = tempfile::tempdir().unwrap();
    let sealed =
        model_store::physical::build_archive(&source, detached.path(), ConstraintMode::Warn, false)
            .unwrap();
    assert_eq!(sealed.checks.latency.as_ref(), Some(&expected));
    let replay_dir = tempfile::tempdir().unwrap();
    let replay_seal = model_store::physical::rebuild_matching(
        &source,
        replay_dir.path(),
        ConstraintMode::Warn,
        &sealed.seal,
    )
    .unwrap();
    assert_eq!(
        (&replay_seal.model_id, &replay_seal.sha256),
        (&sealed.seal.model_id, &sealed.seal.sha256)
    );
    dir.close().unwrap();
    let (_, db) = model_store::physical::open_archive(detached.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    assert_eq!(saved.latency_bounds().unwrap(), Some(expected));
}

#[test]
fn a_cut_to_one_branched_composite_preserves_the_independent_hop_error() {
    use fabric_engine::verilog;

    let dir = stage_branched_composite_trays();
    edit_text(
        dir.path(),
        "design.v",
        &[(", last(.a(h_port[1]),.b(t2[0]))", "")],
    );
    let source = dir.path().join("design.v");
    let flat = compile_archived_in(&source, ConstraintMode::Warn).unwrap_err();
    let normalized = build_archived_terms_in(&source, ConstraintMode::Warn).unwrap_err();
    assert_eq!(format!("{normalized:#}"), format!("{flat:#}"));
    assert!(format!("{flat:#}").contains("unreachable"));
}

fn stage_composite_optic_modes(exported_mate: bool) -> tempfile::TempDir {
    let net = if exported_mate { "first_hub" } else { "c_end" };
    let dir = stage_branched_composite_trays();
    let path = dir.path();
    let source = path.join("design.v");
    edit_text(
        path,
        "design.v",
        &[(
            "module design;",
            r#"
(* blackbox, rt_spec = "composite.selectable_lead.v1" *)
module selectable_lead(inout wire a,b); endmodule
module island;"#,
        )],
    );
    if exported_mate {
        edit_text(
            path,
            "design.v",
            &[
                ("wire [2:0] h_port;", "wire [2:1] h_port; wire first_hub;"),
                ("hub transit(.port(h_port));", "hub transit(.port({h_port, first_hub}));"),
                (
                    "lead first(.a(t1[1]),.b(h_port[0])), last(.a(h_port[1]),.b(t2[0]));",
                    "selectable_lead first(.a(t1[1]),.b(first_hub)); lead last(.a(h_port[1]),.b(t2[0]));",
                ),
            ],
        );
    } else {
        edit_text(
            path,
            "design.v",
            &[(
                "lead a_lead(.a(a_end),.b(t1[0])), b_lead(.a(b_end),.b(t2[1])), c_lead(.a(c_end),.b(h_port[2]));",
                "lead a_lead(.a(a_end),.b(t1[0])), b_lead(.a(b_end),.b(t2[1])); selectable_lead c_lead(.a(c_end),.b(h_port[2]));",
            )],
        );
    }
    let text = std::fs::read_to_string(&source).unwrap();
    std::fs::write(
        &source,
        text + "\nmodule design; island a_copy(); island z_copy(); endmodule\n",
    )
    .unwrap();
    edit_text(
        path,
        "constraints.tcl",
        &[
            ("current_block design", "current_block island"),
            ("27999", "33000"),
        ],
    );
    use std::io::Write;
    writeln!(
        std::fs::OpenOptions::new()
            .append(true)
            .open(path.join("constraints.tcl"))
            .unwrap(),
        "set_property RT_REQUIRE_MODE ethernet [get_nets a_copy/{net}]\n\
         set_property RT_REQUIRE_MODE alternate [get_nets z_copy/{net}]"
    )
    .unwrap();

    let spec = path.join("devices.json");
    let mut devices: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&spec).unwrap()).unwrap();
    let parts = devices["components"].as_array_mut().unwrap();
    let optical_fixture = root().join("tests/fixtures/verilog/single-panel-route/devices.json");
    let stock: serde_json::Value =
        serde_json::from_slice(&std::fs::read(optical_fixture).unwrap()).unwrap();
    let fiber = stock["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|part| part["id"] == "spr.patch.v1")
        .unwrap();
    // Reuse the authored optical mode and mating faces of the panel fixture.
    // The trays keep their separate electrical chip/link mode.
    for part in parts.iter_mut() {
        if part["id"] == "composite.link.v1" {
            continue;
        }
        let external = &mut part["modes"][0];
        external["id"] = "ethernet".into();
        external["protocol"] = fiber["modes"][0]["protocol"].clone();
        external["rate_bps"] = fiber["modes"][0]["rate_bps"].clone();
        if part["id"] == "composite.lead.v1" {
            part["cable"] = fiber["cable"].clone();
        }
        for terminal in part["terminals"].as_array_mut().unwrap() {
            if terminal["modes"][0] == "uart" {
                terminal["connector"] = fiber["terminals"][0]["connector"].clone();
                terminal["modes"] = serde_json::json!(["ethernet"]);
            }
        }
    }
    let mut lead = parts
        .iter()
        .find(|part| part["id"] == "composite.lead.v1")
        .unwrap()
        .clone();
    lead["id"] = "composite.selectable_lead.v1".into();
    let mut alternate = lead["modes"][0].clone();
    alternate["id"] = "alternate".into();
    alternate["rate_bps"]["literal"] = 200_000_000_000u64.into();
    lead["modes"].as_array_mut().unwrap().push(alternate);
    for terminal in lead["terminals"].as_array_mut().unwrap() {
        terminal["modes"] = serde_json::json!(["ethernet", "alternate"]);
    }
    for part in parts.iter_mut() {
        let id = part["id"].as_str().unwrap();
        let port = match (exported_mate, id) {
            (true, "composite.chip.v1" | "composite.hub.v1") => 0,
            (true, "composite.tray.v1") => 1,
            (false, "composite.host.v1") => 0,
            (false, "composite.hub.v1") => 2,
            _ => continue,
        };
        let hub = id == "composite.hub.v1";
        let mut alternate = part["modes"][0].clone();
        alternate["id"] = "alternate".into();
        alternate["rate_bps"]["literal"] = 200_000_000_000u64.into();
        if hub {
            part["source"]["title"] = "Configured fixture figures".into();
            part["modes"][0]["optic_latency"] =
                serde_json::json!({"value":{"literal":1500}, "unit":"picoseconds"});
            let delay = if exported_mate { 9000 } else { 40_000 };
            alternate["optic_latency"] =
                serde_json::json!({"value":{"literal":delay}, "unit":"picoseconds"});
        }
        part["modes"].as_array_mut().unwrap().push(alternate);
        part["terminals"][port]["modes"] = serde_json::json!(["ethernet", "alternate"]);
    }
    parts.push(lead);
    std::fs::write(spec, devices.to_string()).unwrap();

    dir
}

#[test]
fn multimode_cables_with_a_shared_default_certify_without_a_physical_layout() {
    use fabric_engine::build::composed_bounds;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let template = root().join("tests/fixtures/verilog/single-panel-route");
    std::fs::copy(template.join("design.json"), path.join("design.json")).unwrap();
    let mut specs: serde_json::Value =
        serde_json::from_slice(&std::fs::read(template.join("devices.json")).unwrap()).unwrap();
    for component in specs["components"].as_array_mut().unwrap() {
        let device = component["id"] == "spr.computer.v1";
        if !(device || component["id"] == "spr.patch.v1") {
            continue;
        }
        let mut alternate = component["modes"][0].clone();
        alternate["id"] = "other".into();
        component["source"]["title"] = "Configured latency test fixture".into();
        if device {
            for (mode, delay) in [(&mut component["modes"][0], 500), (&mut alternate, 4000)] {
                mode["optic_latency"] =
                    serde_json::json!({"value":{"literal":delay},"unit":"picoseconds"});
            }
        }
        component["modes"].as_array_mut().unwrap().push(alternate);
        for terminal in component["terminals"].as_array_mut().unwrap() {
            terminal["modes"] = serde_json::json!(["ethernet", "other"]);
        }
    }
    std::fs::write(path.join("devices.json"), specs.to_string()).unwrap();
    let source = path.join("design.v");
    std::fs::write(
        &source,
        r#"
(* blackbox, rt_spec="spr.computer.v1" *) module host(inout wire p); endmodule
(* blackbox, rt_spec="spr.patch.v1" *) module patch(inout wire a, b); endmodule
module design; wire x, y; host h0(.p(x)), h1(.p(y)); patch cable(.a(x),.b(y)); endmodule
"#,
    )
    .unwrap();
    std::fs::write(path.join("constraints.tcl"), "create_network_domain both\n\
        set_property RT_REACHABILITY_TERMINALS [concat [get_pins h0/p] [get_pins h1/p]] [get_domains both]\n\
        set_property RT_MAX_LATENCY_PS 1 [get_domains both]\n").unwrap();
    let expected = compile_archived_in(&source, ConstraintMode::Warn)
        .unwrap()
        .latency_bounds;
    assert_eq!(expected.domains[0].state, LatencyState::OverBound);
    let built = build_in(&source, ConstraintMode::Warn).unwrap();
    let cx = built.cx();
    let expansions = fabric_engine::model_store::flat_expansions_on_this_thread();
    let folded = composed_bounds::latency_bounds(
        &cx,
        None,
        built.scoped.as_ref().unwrap(),
        ConstraintMode::Warn,
    )
    .unwrap();
    assert_eq!(folded.as_ref(), Some(&expected));
    assert_eq!(cx.claim_placement_listings(), 0);
    assert_eq!(
        fabric_engine::model_store::flat_expansions_on_this_thread(),
        expansions
    );
}

#[test]
fn repeated_term_edge_latency_walks_one_closed_component() {
    use fabric_engine::build::composed_bounds;
    let mut previous_work = None;
    for (copies, open_port) in [(2, false), (2, true), (12, true)] {
        let dir = stage_composite_optic_modes(false);
        let source = dir.path().join("design.v");
        let mut text = std::fs::read_to_string(&source).unwrap();
        if open_port {
            text = text
                .replace("module island;", "module island(inout wire unused_export);")
                .replace(
                    "wire a_end, b_end, c_end;",
                    "wire a_end, b_end, c_end; assign unused_export = a_end;",
                );
        }
        let top = format!("module design; genvar k; generate for(k=0; k<{copies}; k=k+1) begin: pods island inst(); end endgenerate endmodule");
        std::fs::write(
            &source,
            text.replace(
                "module design; island a_copy(); island z_copy(); endmodule",
                &top,
            ),
        )
        .unwrap();
        std::fs::write(dir.path().join("constraints.tcl"),
            "current_block island {\ncreate_network_domain members\n\
             set_property RT_REACHABILITY_TERMINALS [concat [get_pins a/nic] [get_pins b/nic] [get_pins c/nic]] [get_domains members]\n\
             set_property RT_MAX_LATENCY_PS 33000 [get_domains members]\n\
             set_property RT_REQUIRE_MODE alternate [get_nets c_end]\n}\n").unwrap();
        let built = build_in(&source, ConstraintMode::Warn).unwrap();
        let flat = compile_archived_in(&source, ConstraintMode::Warn)
            .unwrap()
            .latency_bounds;
        let cx = built.cx();
        let result = composed_bounds::latency_bounds(
            &cx,
            None,
            built.scoped.as_ref().unwrap(),
            ConstraintMode::Warn,
        )
        .unwrap()
        .unwrap();
        let counters = cx.counters();
        let work = (
            counters.get("Skeleton").map_or(1, |c| c.computes),
            counters.get("LatencyFold").map_or(1, |c| c.computes),
        );
        assert!(work.0 >= 1 && work.1 >= 1);
        if open_port {
            if let Some(previous) = previous_work {
                assert_eq!(work, previous);
            }
            previous_work = Some(work);
        }
        assert_eq!(cx.claim_placement_listings(), 0);
        assert_eq!(flat.domains.len(), copies);
        let mut expected = flat.domains[0].clone();
        expected.instances = copies as u64;
        assert_eq!(result.domains, [expected]);
    }
}

#[test]
fn root_domains_use_the_selected_forwarding_figures_of_each_composite_island() {
    use fabric_engine::verilog;

    let dir = stage_composite_optic_modes(false);
    let path = dir.path();
    let spec = path.join("devices.json");
    let mut devices: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&spec).unwrap()).unwrap();
    let hub = devices["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|component| component["id"] == "composite.hub.v1")
        .unwrap();
    for (mode, delay) in hub["modes"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .zip([3000, 80000])
    {
        mode.as_object_mut().unwrap().remove("optic_latency");
        mode["forwarding_latency"] =
            serde_json::json!({"value":{"literal":delay},"unit":"picoseconds"});
    }
    std::fs::write(spec, devices.to_string()).unwrap();

    for reverse in [false, true] {
        let mut tcl = String::new();
        for (copy, slow) in [("a_copy", reverse), ("z_copy", !reverse)] {
            let mode = if slow { "alternate" } else { "ethernet" };
            tcl += &format!("create_network_domain {copy}\n\
                set_property RT_REACHABILITY_TERMINALS [concat [get_pins {copy}/a/nic] [get_pins {copy}/b/nic] [get_pins {copy}/c/nic]] [get_domains {copy}]\n\
                set_property RT_MAX_LATENCY_PS 33000 [get_domains {copy}]\n\
                set_property RT_REQUIRE_MODE {mode} [get_nets {copy}/c_end]\n");
        }
        std::fs::write(path.join("constraints.tcl"), tcl).unwrap();
        let source = path.join("design.v");
        let expected = compile_archived_in(&source, ConstraintMode::Warn)
            .unwrap()
            .latency_bounds;
        assert_eq!(expected.domains.len(), 2);
        assert_eq!(
            expected.domains[0].worst_ps > expected.domains[1].worst_ps,
            reverse
        );
        assert_ne!(expected.domains[0].worst_ps, expected.domains[1].worst_ps);
        let source_terms = build_in(&source, ConstraintMode::Warn).unwrap();
        let cx = source_terms.cx();
        let expansions = fabric_engine::model_store::flat_expansions_on_this_thread();
        let before_lowering = fabric_engine::build::composed_bounds::latency_bounds(
            &cx,
            None,
            source_terms.scoped.as_ref().unwrap(),
            ConstraintMode::Warn,
        )
        .unwrap();
        assert_eq!(before_lowering.as_ref(), Some(&expected));
        let model = fabric_engine::build::term_lower(&cx).unwrap();
        let with_layout = fabric_engine::build::composed_bounds::latency_bounds(
            &cx,
            Some(&model),
            source_terms.scoped.as_ref().unwrap(),
            ConstraintMode::Warn,
        )
        .unwrap();
        assert_eq!(with_layout.as_ref(), Some(&expected));

        assert_eq!(cx.claim_placement_listings(), 0);
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            expansions
        );
        let built = build_archived_terms_in(&source, ConstraintMode::Warn).unwrap();
        assert_eq!(built.checks.latency_bounds.as_ref(), Some(&expected));
    }
}

#[test]
fn root_mode_selections_split_a_repeated_local_latency_declaration() {
    let dir = stage_composite_optic_modes(false);
    std::fs::write(dir.path().join("constraints.tcl"), "current_block island {\n\
        create_network_domain members\n\
        set_property RT_REACHABILITY_TERMINALS [concat [get_pins a/nic] [get_pins b/nic] [get_pins c/nic]] [get_domains members]\n\
        set_property RT_MAX_LATENCY_PS 33000 [get_domains members]\n}\n\
        set_property RT_REQUIRE_MODE ethernet [get_nets a_copy/c_end]\n\
        set_property RT_REQUIRE_MODE alternate [get_nets z_copy/c_end]\n").unwrap();
    let source = dir.path().join("design.v");
    let expected = compile_archived_in(&source, ConstraintMode::Warn)
        .unwrap()
        .latency_bounds;
    assert_eq!(expected.domains.len(), 2);
    assert_ne!(expected.domains[0].worst_ps, expected.domains[1].worst_ps);
    let built = build_in(&source, ConstraintMode::Warn).unwrap();
    let cx = built.cx();
    for model in [None, Some(fabric_engine::build::term_lower(&cx).unwrap())] {
        let recorded = fabric_engine::build::composed_bounds::latency_bounds(
            &cx,
            model.as_ref(),
            built.scoped.as_ref().unwrap(),
            ConstraintMode::Warn,
        )
        .unwrap();
        assert_eq!(recorded.as_ref(), Some(&expected));
    }
}

#[test]
fn placed_cable_modes_select_the_actual_composite_path_figures() {
    check_composite_optic_modes(false, "c_lead", 55_500, 40_000);
}

#[test]
fn hard_modes_mated_to_composite_exports_keep_their_physical_figures() {
    check_composite_optic_modes(true, "first", 38_500, 9000);
}

#[test]
fn an_exported_face_may_reject_a_hard_mode_its_leaf_admits() {
    use fabric_engine::verilog;

    let dir = stage_composite_optic_modes(true);
    let spec = dir.path().join("devices.json");
    let mut devices: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&spec).unwrap()).unwrap();
    let tray = devices["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|part| part["id"] == "composite.tray.v1")
        .unwrap();
    assert_eq!(
        tray["terminals"][1]["modes"],
        serde_json::json!(["ethernet", "alternate"])
    );
    tray["terminals"][1]["modes"] = serde_json::json!(["ethernet"]);
    std::fs::write(spec, devices.to_string()).unwrap();

    let source = dir.path().join("design.v");
    let flat = compile_archived_in(&source, ConstraintMode::Warn).unwrap_err();
    let term = build_archived_terms_in(&source, ConstraintMode::Warn).unwrap_err();
    let expected = format!("{flat:#}");
    assert!(
        expected.contains("z_copy/first") && expected.contains("alternate"),
        "{expected}"
    );
    assert_eq!(
        mask_rejection(&format!("{term:#}")),
        mask_rejection(&expected)
    );
}

fn check_composite_optic_modes(exported_mate: bool, cable: &str, slow: u64, optic_ps: u64) {
    use fabric_engine::{model_store, verilog};

    let dir = stage_composite_optic_modes(exported_mate);
    let source = dir.path().join("design.v");
    let flat = compile_archived_in(&source, ConstraintMode::Warn).unwrap();
    assert_eq!(
        flat.link_configurations[&format!("a_copy/{cable}")].mode,
        "ethernet"
    );
    assert_eq!(
        flat.link_configurations[&format!("z_copy/{cable}")].mode,
        "alternate"
    );
    let expected = flat.latency_bounds;
    assert_eq!(expected.domains.len(), 2);
    for (domain, lower, optic, state) in [
        (&expected.domains[0], 31_000, 1500, LatencyState::Unknown),
        (
            &expected.domains[1],
            slow,
            optic_ps,
            LatencyState::OverBound,
        ),
    ] {
        assert_eq!((domain.worst_ps, domain.state), (lower, state));
        assert!(!domain.exact);
        assert!(domain
            .classes
            .iter()
            .flat_map(|path| &path.contributions)
            .any(|c| {
                c.instance.ends_with("/transit")
                    && c.term == "optic_latency"
                    && c.latency_ps == optic
            }));
    }
    let normalized = build_archived_terms_in(&source, ConstraintMode::Warn).unwrap();
    assert_eq!(normalized.checks.latency_bounds.as_ref(), Some(&expected));
    let flat_error = compile_archived_in(&source, ConstraintMode::Strict).unwrap_err();
    let normalized_error = build_archived_terms_in(&source, ConstraintMode::Strict).unwrap_err();
    assert_eq!(
        mask_rejection(&format!("{normalized_error:#}")),
        mask_rejection(&format!("{flat_error:#}"))
    );
    assert!(format!("{flat_error:#}").contains("z_copy"));
    let detached = tempfile::tempdir().unwrap();
    let sealed =
        model_store::physical::build_archive(&source, detached.path(), ConstraintMode::Warn, false)
            .unwrap();
    assert_eq!(sealed.checks.latency.as_ref(), Some(&expected));
    let replay_dir = tempfile::tempdir().unwrap();
    let replay_seal = model_store::physical::rebuild_matching(
        &source,
        replay_dir.path(),
        ConstraintMode::Warn,
        &sealed.seal,
    )
    .unwrap();
    assert_eq!(
        (&replay_seal.model_id, &replay_seal.sha256),
        (&sealed.seal.model_id, &sealed.seal.sha256)
    );
    dir.close().unwrap();
    let (_, db) = model_store::physical::open_archive(detached.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    assert_eq!(saved.latency_bounds().unwrap(), Some(expected));
    let saved_links: std::collections::BTreeMap<(String, Option<u64>, Option<u64>), u128> =
        fabric_engine::term_graph::link_configurations(&saved)
            .unwrap()
            .into_iter()
            .map(|c| ((c.mode, c.rate_bps, c.length_nm), c.cables))
            .collect();
    let mut flat_links: std::collections::BTreeMap<(String, Option<u64>, Option<u64>), u128> =
        std::collections::BTreeMap::new();
    for c in flat.link_configurations.values() {
        *flat_links
            .entry((c.mode.clone(), c.rate_bps, c.length_nm))
            .or_default() += 1;
    }
    assert_eq!(saved_links, flat_links);
    let _ = cable;
}

/// Losing the external cable still rejects at the hop bound in the same order.
#[test]
fn a_cut_between_cabled_composite_switches_has_the_exact_hop_rejection() {
    use fabric_engine::verilog;

    let dir = stage_two_trays(Cabling::TrayToTray);
    let source = dir.path().join("design.v");
    let body = std::fs::read_to_string(&source).unwrap();
    let kept = body
        .lines()
        .filter(|line| !line.contains("lead middle("))
        .collect::<Vec<_>>();
    std::fs::write(&source, kept.join("\n")).unwrap();
    let flat = compile_archived_in(&source, ConstraintMode::Warn).unwrap_err();
    let term = build_archived_terms_in(&source, ConstraintMode::Warn).unwrap_err();
    let expected = format!("{flat:#}");
    assert!(
        expected.contains("a/nic") && expected.contains("b/nic"),
        "{expected}"
    );
    assert_eq!(format!("{term:#}"), expected);
}

// ---------------------------------------------------------------------------------------------
// A class of domains declared once per placement (RT-ARCH-1043)

/// `mids` x `pods` placements of a pod: a leaf with two servers, and in the pod's block a domain
/// over its two servers' uplinks with a hop and a latency bound. Every pod is an island, so the
/// domains of the pods are one class that is folded once.
fn stage_pods(mids: usize, pods: usize, hop_cap: u32) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (name, target) in [
        ("devices", "libraries/devices"),
        ("topologies", "libraries/topologies"),
        ("illustrative.json", "specifications/illustrative.json"),
    ] {
        std::os::unix::fs::symlink(root().join(target), dir.path().join(name)).unwrap();
    }
    std::fs::write(
        dir.path().join("design.v"),
        format!(
            "module pod;\n\
             wire [15:0] p; wire na, nb;\n\
             rt_leaf16 leaf(.p(p));\n\
             rt_server a(.uplink(na));\n\
             rt_server b(.uplink(nb));\n\
             rt_fiber #(.LENGTH_MM(1000)) ca(.a(na),.b(p[0]));\n\
             rt_fiber #(.LENGTH_MM(1500)) cb(.a(nb),.b(p[1]));\n\
             endmodule\n\
             module mid;\n\
             genvar j;\n\
             generate for (j = 0; j < {pods}; j = j + 1) begin : pods\n\
             pod p();\n\
             end endgenerate\n\
             endmodule\n\
             module design;\n\
             genvar i;\n\
             generate for (i = 0; i < {mids}; i = i + 1) begin : mids\n\
             mid m();\n\
             end endgenerate\n\
             endmodule\n"
        ),
    )
    .unwrap();
    std::fs::write(
        dir.path().join("constraints.tcl"),
        format!(
            "current_block pod {{\n\
             create_network_domain fabric\n\
             set_property RT_REACHABILITY_TERMINALS [list {{*}}[get_pins a/uplink] {{*}}[get_pins b/uplink]] [get_domains fabric]\n\
             set_property RT_MAX_HOP_COUNT {hop_cap} [get_domains fabric]\n\
             set_property RT_MAX_LATENCY_PS 1000000 [get_domains fabric]\n}}\n"
        ),
    )
    .unwrap();
    let manifest = serde_json::json!({
        "format":"computwin.design.v1","top":"design","sources":["design.v"],
        "library_dirs":["devices","topologies"],
        "specifications": ["illustrative.json"], "constraints":["constraints.tcl"],
        "parameters":{}, "parameter_domains":{}, "objectives":[]
    });
    std::fs::write(dir.path().join("design.json"), manifest.to_string()).unwrap();
    dir
}

#[test]
fn topology_presence_does_not_lower_repeated_wrapper_universes() {
    use fabric_engine::build::internal::has_topology_view;

    for (mids, pods) in [(2, 3), (8, 12)] {
        let dir = stage_pods(mids, pods, 8);
        let built = build(&dir.path().join("design.v")).unwrap();
        let expected = built.flat.internal_topology.is_some();
        assert!(!expected, "the flat pod design has no internal topology");
        let cx = built.cx();
        let root = cx.ids().root();
        assert_eq!(cx.ids().block(root).cells.len(), mids);
        assert_eq!(cx.ids().distinct_children(root).len(), 1);
        assert_eq!(has_topology_view(&cx).unwrap(), expected);
        assert_eq!(has_topology_view(&cx).unwrap(), expected);
        let counters = cx.counters();
        let requested = counters
            .get("InternalTopology")
            .map_or(0, |fact| fact.computes)
            + counters
                .get("ContextTopologies")
                .map_or(0, |fact| fact.computes);
        assert_eq!(requested, 1, "universes for {mids} × {pods} pods");
        let full = cx
            .get::<fabric_engine::build::internal::InternalTopology>(cx.internal_class(root))
            .unwrap();
        assert_eq!(full.view, expected);
    }

    let dir = stage_composite(false);
    let built = build(&dir.path().join("design.v")).unwrap();
    let flat = built
        .flat
        .internal_topology
        .as_ref()
        .expect("flat topology");
    assert!(
        !flat.instances.is_empty(),
        "the flat composite owns a topology"
    );
    let cx = built.cx();
    assert!(has_topology_view(&cx).unwrap());
}

#[test]
fn local_graph_owner_projections_do_not_lower_repeated_wrapper_universes() {
    use fabric_engine::build::term_lower;
    use fabric_engine::term_graph::{folds, TermGraphs};

    for (mids, pods) in [(2, 3), (8, 12)] {
        let dir = stage_pods(mids, pods, 8);
        let built = build(&dir.path().join("design.v")).unwrap();
        assert!(built.flat.internal_topology.is_none());
        let model = term_lower(&built.cx()).unwrap();

        let cx = built.cx();
        let mut graph = TermGraphs::default();
        folds::add_fold_tables(&cx, &model, &mut graph).unwrap();
        for term in cx.ids().keys() {
            assert!(graph
                .term_fact(i64::from(term.0), "service_bindings")
                .is_none());
        }
        for table in ["tg_vertex", "tg_name", "tg_internal_link"] {
            assert_eq!(graph.row_count(table), 0, "{table}");
        }
        let counts = cx.counters();
        let computed = counts
            .get("InternalTopology")
            .map_or(0, |count| count.computes);
        assert_eq!(computed, 1, "owner universes for {mids} × {pods} pods");
    }
}

#[test]
fn normalized_topology_rows_use_their_owners() {
    use fabric_engine::build::{expand::expand_rows, term_lower};

    let composite = stage_composite(false);
    let nvlink = root().join("examples/designs/nvl72-gb200/design.json");
    for (name, design) in [
        ("composite", composite.path().join("design.v")),
        ("nvl72", nvlink),
    ] {
        let built = build(&design).unwrap();
        let model = term_lower(&built.cx()).unwrap();
        let expected = built.flat.internal_topology.as_ref().unwrap();
        assert!(!expected.instances.is_empty(), "{name}");
        if name == "nvl72" {
            assert_eq!(expected.logical_links.len(), 1296);
        }
        assert_eq!(
            serde_json::to_value(expand_rows(&model).unwrap().internal_topology).unwrap(),
            serde_json::to_value(expected).unwrap(),
            "{name}"
        );
    }

    let counts = [(2, 3), (8, 12)].map(|(mids, pods)| {
        let dir = stage_pods(mids, pods, 8);
        let built = build(&dir.path().join("design.v")).unwrap();
        let cx = built.cx();
        let model = term_lower(&cx).unwrap();
        assert!(built.flat.internal_topology.is_none());
        assert!(expand_rows(&model).unwrap().internal_topology.is_none());
        cx.counters()
            .get("InternalTopology")
            .map_or(0, |count| count.computes)
    });
    assert_eq!(
        counts,
        [1, 1],
        "row and inventory universes for 6 and 96 pods"
    );
}

#[test]
fn stock_nvlink_coverage_matches_the_independent_connected_owners() {
    use fabric_engine::{
        build::{expand::expand_rows, internal::topology_for_owners},
        model_store,
    };

    let mut owner_work = Vec::new();
    for (name, racks) in [("nvl72-gb200", 1), ("nvl72-gb300-two-racks", 2)] {
        let original = root().join("examples/designs").join(name);
        let fixture = corpus_checks::minimal::stage(&original, &Default::default());
        let design = fixture.design.with_file_name("design.json");
        let independent = compile_archived_in(&design, Default::default()).unwrap();
        let expected = independent.fabric.internal_topology.as_ref().unwrap();
        assert_eq!(expected.instances.len(), 27 * racks);
        assert_eq!(expected.required_nvlink_ports.len(), 2 * 1296 * racks);
        let incidence: std::collections::BTreeSet<_> = expected
            .logical_links
            .iter()
            .flat_map(|link| [link.from_port.to_string(), link.to_port.to_string()])
            .collect();
        assert_eq!(
            expected.required_nvlink_ports, incidence,
            "{name}: exact stock incidence"
        );
        use fabric_engine::build::internal::InternalTopology;
        let built = build(&design).unwrap();
        let cx = built.cx();
        term_lower_with_report(&cx).unwrap();
        let mut classes = std::collections::BTreeSet::new();
        let owners = expected
            .logical_links
            .iter()
            .map(|link| link.owner_path)
            .collect::<std::collections::BTreeSet<_>>();
        let mut representative = None;
        for path in owners {
            let owner = fabric_engine::build::constraints::resolve(&cx, path)
                .unwrap()
                .unwrap();
            assert!(owner.tail.is_empty());
            let &(parent, cell) = owner.chain.last().unwrap();
            let term = cx.ids().child(parent, cell);
            representative = Some(term);
            classes.insert(cx.internal_class(term).0);
        }
        assert_eq!(
            classes.len(),
            1,
            "{name}: repeated racks share their owner class"
        );
        let class = fabric_engine::build::internal::InternalClass(*classes.first().unwrap());
        let owners = || cx.counters()["OwnerTopology"].computes;
        let before_owner = owners();
        let ordinary = topology_for_owners(&cx, class).unwrap().unwrap();
        assert_eq!(owners(), before_owner);
        let full = || cx.counters()["InternalTopology"].computes;
        let before_explicit = full();
        let start = std::time::Instant::now();
        let held = cx.get::<InternalTopology>(class).unwrap();
        let requested = full() - before_explicit;
        eprintln!(
            "RT1047_RACK_PRODUCER {name} visits={} raw={} explicit={requested}",
            ordinary.universe_subtree_visits, ordinary.raw_attachment_rows
        );
        assert_eq!(ordinary.logical_links, held.logical_links);
        assert_eq!(ordinary.parts, held.parts);
        owner_work.push((
            ordinary.universe_subtree_visits,
            ordinary.raw_attachment_rows,
            requested,
        ));
        let elapsed = start.elapsed();
        eprintln!("RT1047_TEMPLATES {name}: {:?}", held.template_observation);
        eprintln!(
            "RT1047_EXPORTS {name} probes={} shared={}",
            held.export_hierarchy_probes, held.shared_export_targets
        );
        assert!(
            held.shared_export_targets > 0,
            "{name}: shared typed export targets must replace repeated placed hierarchy probes"
        );
        eprintln!(
            "RT1047_NET_PLANS {name} plans={} ranks={} bytes={} placed={}",
            held.local_net_plans,
            held.local_net_rank_rows,
            held.local_net_rank_bytes,
            held.raw_attachment_storage_bytes,
        );
        assert_eq!(
            held.logical_links.len(),
            1296,
            "{name}: exact rack incidence"
        );
        assert_eq!(
            held.logical_ownership_probes,
            3 * held.logical_links.len(),
            "{name}: root owner from the three path prefixes of each link"
        );
        let term = representative.expect("owner term");
        let explicit =
            fabric_engine::build::internal::universe_boundary_evidence(&cx, term).unwrap();
        assert_eq!(
            held.export_hierarchy_probes + held.shared_export_targets,
            explicit.aliases.len(),
            "{name}: each independently visible export resolves its actual target"
        );
        assert_eq!(
            explicit.terminal_nets.len(),
            7776,
            "{name}: complete endpoint net map"
        );
        let unique = explicit
            .terminal_nets
            .keys()
            .map(|(owner, _)| owner)
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(
            held.terminal_net_owner_keys,
            unique.len(),
            "{name}: the placed owner path must be retained once per indexed part"
        );
        assert_eq!(
            held.raw_attachment_rows,
            explicit.terminal_nets.len(),
            "{name}: original raw attachments"
        );
        assert!(
            held.raw_attachment_storage_bytes
                <= 2 * held.raw_attachment_rows * std::mem::size_of::<[usize; 2]>(),
            "{name}: raw peer payload is bounded by the two local coordinates and vector capacity"
        );
        eprintln!(
            "RT1593_MAP {name} hierarchy={} components={}",
            held.placed_hierarchy_storage_bytes, held.placed_component_storage_bytes
        );
        assert!(
            held.placed_hierarchy_storage_bytes <= 160 * unique.len(),
            "{name}: placed hierarchy retains child references instead of expanded typed paths"
        );
        assert!(
            held.placed_component_storage_bytes <= 3 * unique.len() * std::mem::size_of::<usize>(),
            "{name}: the placed component index shares hierarchy names ({} bytes for {} terminal owners)",
            held.placed_component_storage_bytes,
            unique.len()
        );
        let archive = tempfile::tempdir().unwrap();
        let sealed = model_store::physical::build_archive(
            &design,
            archive.path(),
            Default::default(),
            false,
        )
        .unwrap();
        eprintln!(
            "RT1629_STOCK {name} eager={} sha={} model={} owner_ms={:.3}",
            held.eager_child_net_slots,
            sealed.seal.sha256,
            sealed.seal.model_id,
            elapsed.as_secs_f64() * 1_000.0,
        );
        assert_eq!(
            held.eager_child_net_slots, 0,
            "{name}: borrowed joined net IDs"
        );
        drop(fixture);
        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let stored = model_store::physical::load_primary(&db).unwrap().model;
        let expanded = expand_rows(&stored).unwrap();
        assert_eq!(
            serde_json::to_value(expanded.internal_topology).unwrap(),
            serde_json::to_value(expected).unwrap(),
            "{name}: connected topology and required terminal identities"
        );
        let (built, held_components, _, distinct) = held.template_observation;
        assert_eq!(
            distinct, 2,
            "{name}: independent rack topology contains two shapes"
        );
        assert_eq!(
            built, distinct,
            "{name}: materialize each ordered topology once"
        );
        assert!(
            held_components < 126,
            "{name}: retain shared component rows during assembly"
        );

        eprintln!(
            "RT1632_INVERSE {name} rows={} placed_bytes={}",
            held.raw_attachment_rows, held.raw_attachment_storage_bytes
        );
        assert!(
            held.raw_attachment_storage_bytes < 165_888,
            "{name}: shared net origins and spans used {} placed bytes against 165888 bytes of prior peer rows alone",
            held.raw_attachment_storage_bytes
        );
    }

    assert!(
        owner_work
            .iter()
            .all(|&(visits, raw, explicit)| visits == 0 && raw == 0 && explicit == 1),
        "the ordinary rack projection should not rebuild child interiors: {owner_work:?}"
    );

    let original = root().join("examples/designs/nvl72-gb200");
    let fixture = corpus_checks::minimal::stage(&original, &Default::default());
    let source = std::fs::read_to_string(&fixture.design).unwrap();
    std::fs::write(&fixture.design, source.replace(
        "endmodule", "    wire [143:0] unused;\n    rt_gb200_switch_tray stand_alone(.nvlink(unused));\nendmodule",
    )).unwrap();
    let independent = compile_archived_in(&fixture.design, Default::default()).unwrap_err();
    let native = build_archived_terms(&fixture.design).unwrap_err();
    let message = "required physical endpoint stand_alone/asics[0]/chip/nvlink0 is unconnected";
    assert!(
        format!("{independent:#}").contains(message),
        "{independent:#}"
    );
    assert_eq!(format!("{native:#}"), format!("{independent:#}"));
}

fn stage_packet_and_nvlink_sources() -> (corpus_checks::minimal::Staged, serde_json::Value) {
    let fixture = corpus_checks::minimal::stage(
        &root().join("examples/designs/minimal-leaf-spine"),
        &Default::default(),
    );
    let design = fixture.design.with_file_name("design.json");
    let dir = design.parent().unwrap();
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&design).unwrap()).unwrap();
    manifest.as_object_mut().unwrap().remove("library_dirs");
    manifest["specifications"] = serde_json::json!([]);
    for (key, paths) in [
        (
            "sources",
            &[
                "libraries/devices/fabric.v",
                "libraries/topologies/leaf_spine.v",
                "libraries/devices/nvidia_nvl72.v",
                "libraries/topologies/nvidia_nvl72_logical.v",
            ][..],
        ),
        (
            "specifications",
            &[
                "specifications/illustrative.json",
                "specifications/nvidia/nvl72.json",
                "specifications/illustrative/nvl72-logical.json",
            ][..],
        ),
    ] {
        for path in paths {
            let input = root().join(path);
            let name = input.file_name().unwrap();
            std::fs::copy(&input, dir.join(name)).unwrap();
            manifest[key]
                .as_array_mut()
                .unwrap()
                .push(name.to_str().unwrap().into());
        }
    }
    std::fs::write(
        dir.join("constraints.tcl"),
        r"set_property RT_REACHABILITY_TERMINALS [get_pins -regexp {^hosts\[[0-7]\]/server/uplink$}] [create_network_domain packet]",
    )
    .unwrap();
    (fixture, manifest)
}

#[test]
fn named_packet_domain_keeps_the_checked_rack_island_census() {
    use design_rows_law::{flat_rows, row_differences, word_rows};
    use fabric_engine::{
        build::{
            design_rows::design_rows,
            expand::expand_rows,
            internal::{topology_for_owners, InternalTopology},
            unit_graph::{unit_parts, universe_islands},
        },
        model_store,
    };

    let (fixture, mut manifest) = stage_packet_and_nvlink_sources();
    let design = fixture.design.with_file_name("design.json");
    let dir = design.parent().unwrap();
    let source = std::fs::read_to_string(&fixture.design).unwrap();
    let (top, end) = source.rsplit_once("endmodule").unwrap();
    let stock_rack =
        std::fs::read_to_string(root().join("libraries/topologies/nvidia_nvl72_logical.v"))
            .unwrap()
            .replace("rt_nvl72_logical_rack", "test_coupled_nvlink_rack")
            .replace("rt_nvl72_incidence", "test_coupled_nvlink_incidence");
    let terminal = ".b(asic_ports[(a/2)*144+(a%2)*72+g])";
    assert_eq!(stock_rack.matches(terminal).count(), 1);
    // Exchange two actual contacts on one ASIC. The children and number of
    // islands agree, but the rack must honor the reassigned cross-child edges.
    let crossed = stock_rack.replace(
        terminal,
        ".b(asic_ports[(a/2)*144 + (a%2)*72 + (a == 0 && g < 2 ? 1-g : g)])",
    );

    let archive = tempfile::tempdir().unwrap();
    let mut saved = Vec::new();
    let mut incidences = Vec::new();
    let mut explicit_counts = Vec::new();
    let mut crossed_scope = None;
    for (label, module) in [
        ("stock", "rt_nvl72_logical_rack"),
        ("crossed", "test_coupled_nvlink_rack"),
    ] {
        if label == "crossed" {
            std::fs::write(dir.join("crossed.v"), &crossed).unwrap();
            manifest["sources"]
                .as_array_mut()
                .unwrap()
                .push("crossed.v".into());
        }
        std::fs::write(&design, manifest.to_string()).unwrap();
        std::fs::write(
            &fixture.design,
            format!("{top}    {module} #(.PRODUCT(200)) rack0();\nendmodule{end}"),
        )
        .unwrap();

        let independent = compile_archived_in(&design, Default::default()).unwrap();
        let expected = universe_islands(&independent.fabric, "", "packet with an NVLink rack")
            .unwrap()
            .unwrap();
        assert_eq!(expected.islands.len(), 18);
        let native = build_archived_terms(&design).unwrap();
        let built = build(&design).unwrap();
        let cx = built.cx();
        let (model, _, _) = term_lower_with_report(&cx).unwrap();
        let rack = fabric_engine::build::constraints::resolve(&cx, "rack0")
            .unwrap()
            .unwrap();
        let &(parent, cell) = rack.chain.last().unwrap();
        let term = cx.ids().child(parent, cell);
        if label == "crossed" {
            crossed_scope = Some(cx.ids().name(term).to_owned());
        }
        let class = cx.internal_class(term);
        let owner = topology_for_owners(&cx, class).unwrap().unwrap();
        assert_eq!(owner.logical_links.len(), 1296);
        assert_eq!(owner.universe_subtree_visits, 0);

        let n_full = || {
            cx.counters()
                .get("InternalTopology")
                .map_or(0, |count| count.computes)
        };
        let before = n_full();
        let rows = design_rows(&cx, &model).unwrap();
        let wanted = flat_rows(&independent.fabric).unwrap();
        for (id, row) in word_rows(&rows) {
            let row = row.unwrap_or_else(|why| panic!("{label} {id}: {why}"));
            let differences = row_differences(wanted.get(id), row.as_ref());
            assert!(differences.is_empty(), "{label} {id}: {differences:?}");
        }
        let units = unit_parts(&cx, &model).unwrap().unwrap();
        let [unit] = units.units.as_slice() else {
            panic!("{label}: the rack is the only island owner");
        };
        assert_eq!(unit.term, term);
        assert_eq!(unit.placements, 1);
        assert_eq!(unit.non_device_vertices, expected.non_device_vertices);
        let mut islands = unit.islands.clone();
        for island in &mut islands {
            for name in &mut island.switch_nodes {
                *name = format!("rack0/{name}");
            }
            for name in &mut island.bridges {
                *name = name.replacen(&unit.at, "rack0", 1);
            }
        }
        assert_eq!(islands, expected.islands);

        let checks = n_full() - before;
        let now = n_full();
        let complete = cx.get::<InternalTopology>(class).unwrap();
        let explicit = n_full() - now;
        let full = complete.islands.as_ref().unwrap().as_ref().unwrap();
        assert_eq!(unit.islands, full.islands);
        assert_eq!(unit.non_device_vertices, full.non_device_vertices);
        eprintln!(
            "RT1047 rack {label}: {checks} full facts in the checks; explicit rack computes={explicit}, visits={}, peers={}; islands={}, vertices={}; witnesses={}",
            complete.universe_subtree_visits,
            complete.raw_attachment_rows,
            islands.len(),
            unit.non_device_vertices,
            islands.iter().map(|i| i.switch_nodes.len() + i.bridges.len()).sum::<usize>()
        );
        explicit_counts.push(explicit);

        let topology = independent.fabric.internal_topology.as_ref().unwrap();
        incidences.push(
            topology
                .logical_links
                .iter()
                .map(|link| link.to_port.to_string())
                .collect::<Vec<_>>(),
        );
        let sub = archive.path().join(label);
        let sealed =
            model_store::physical::build_archive(&design, &sub, Default::default(), false).unwrap();
        eprintln!(
            "RT1047 rack {label} archive={} model={}",
            sealed.seal.sha256, sealed.seal.model_id
        );
        saved.push((sub, independent.fabric, expected));
    }
    let changed = incidences[0]
        .iter()
        .zip(&incidences[1])
        .filter(|(a, b)| a != b)
        .count();
    assert_eq!(
        changed, 2,
        "exactly two cross-child contact identities change"
    );

    // Re-pair those roles into one ASIC-to-ASIC and one GPU-to-GPU link.
    // All terminals still occur once. The actual endpoint kinds make the
    // topology invalid, and it must keep the independent refusal.
    let from = ".a(gpu_ports[g*18+a])";
    assert_eq!(stock_rack.matches(from).count(), 1);
    let joined = stock_rack
        .replace(
            from,
            ".a(a == 2 && g == 4 ? asic_ports[0] : gpu_ports[g*18+a])",
        )
        .replace(
            terminal,
            ".b(a == 0 && g == 0 ? gpu_ports[4*18+2] : asic_ports[(a/2)*144+(a%2)*72+g])",
        );
    std::fs::write(dir.join("crossed.v"), joined).unwrap();
    let expected = compile_archived_in(&design, Default::default()).unwrap_err();
    let actual = build_archived_terms(&design).unwrap_err();
    let diagnosis = "logical NVLink incidence requires one GPU and one explicit ASIC or device forwarding owner";
    assert_eq!(
        strip_internal_topology_scope(&format!("{expected:#}")),
        diagnosis
    );
    eprintln!("RT1047 rack cross-kind refusal: {actual:#}");
    assert_eq!(
        format!("{actual:#}"),
        format!(
            "{diagnosis} (internal topology of {})",
            crossed_scope.unwrap()
        )
    );

    drop(fixture);
    for (sub, independent, expected) in saved {
        let (_, db) = model_store::physical::open_archive(&sub).unwrap();
        let reopened = model_store::physical::load_primary(&db).unwrap().model;
        let replay = expand_rows(&reopened).unwrap();
        assert_eq!(
            serde_json::to_value(&replay.internal_topology).unwrap(),
            serde_json::to_value(&independent.internal_topology).unwrap()
        );
        assert_eq!(replay.connections, independent.connections);
        assert_eq!(
            universe_islands(&replay, "", "detached").unwrap().unwrap(),
            expected
        );
    }
    assert_eq!(
        explicit_counts,
        [1, 1],
        "ordinary island rows leave both full rack universes cold"
    );
}

#[test]
fn closed_composite_children_supply_the_wrapper_topology_by_reference() {
    use fabric_engine::build::{
        expand::expand_rows,
        internal::InternalTopology,
        term_lower,
        unit_graph::{unit_parts, universe_islands},
    };
    use fabric_engine::term_graph::{folds, TermGraphs};

    let fixture = stage_composite(false);
    let design = fixture.path().join("design.v");
    let source = std::fs::read_to_string(&design).unwrap();
    let constraints = fixture.path().join("constraints.tcl");
    let tcl = std::fs::read_to_string(&constraints).unwrap();
    std::fs::write(
        &constraints,
        tcl.replace("current_block design", "current_block pod"),
    )
    .unwrap();
    let source = source.replace("module design;", "module pod;");
    let mut computations = Vec::new();
    for (mids, pods) in [(2, 3), (4, 6)] {
        std::fs::write(
            &design,
            format!(
                "{source}\nmodule bank;\n\
                 genvar j; generate\n\
                 for (j = 0; j < {pods}; j = j + 1) begin : pods\n\
                     pod p();\n\
                 end\nendgenerate\nendmodule\nmodule design;\n\
                 genvar i; generate\n\
                 for (i = 0; i < {mids}; i = i + 1) begin : banks\n\
                     bank b();\n\
                 end\nendgenerate\nendmodule\n"
            ),
        )
        .unwrap();
        let built = build(&design).unwrap();
        let expected = built
            .flat
            .internal_topology
            .as_ref()
            .expect("the flat trays");
        assert_eq!(expected.instances.len(), mids * pods);
        assert!(expected
            .instances
            .iter()
            .all(|tray| !tray.topology.links.is_empty()));

        let cx = built.cx();
        let model = term_lower(&cx).unwrap();
        assert_eq!(
            serde_json::to_value(expand_rows(&model).unwrap().internal_topology).unwrap(),
            serde_json::to_value(expected).unwrap()
        );
        assert!(universe_islands(&built.flat, "", "flat composite pods")
            .unwrap()
            .unwrap()
            .islands
            .is_empty());
        assert!(unit_parts(&cx, &model)
            .unwrap()
            .unwrap()
            .units
            .iter()
            .all(|unit| unit.islands.is_empty()));
        let mut graph = TermGraphs::default();
        folds::add_fold_tables(&cx, &model, &mut graph).unwrap();
        assert!(graph.row_count("tg_internal_link") > 0);
        let computed = || {
            cx.counters()
                .get("InternalTopology")
                .map_or(0, |fact| fact.computes)
        };
        let owner_computes = computed();
        computations.push(owner_computes);
        let root = cx
            .get::<InternalTopology>(cx.internal_class(cx.ids().root()))
            .unwrap();
        assert!(root.view && root.owned.is_empty());
        assert_eq!(
            computed(),
            owner_computes + 1,
            "owner rows must not have lowered the closed wrapper's whole universe"
        );
    }
    assert_eq!(computations, [2, 2]);
}

fn stage_crossing_composite_child() -> tempfile::TempDir {
    let fixture = stage_composite(false);
    edit_text(
        fixture.path(),
        "design.v",
        &[
            ("module design;", "module pod(inout wire a_end, tray_end);"),
            ("wire a_end, b_end;", "wire b_end;"),
            (
                "tray t(.port(tray_port));",
                "tray t(.port({tray_port[1], tray_end}));",
            ),
            ("lead lead_a(.a(a_end), .b(tray_port[0]));", ""),
        ],
    );
    edit_text(
        fixture.path(),
        "constraints.tcl",
        &[("current_block design", "current_block pod")],
    );
    let design = fixture.path().join("design.v");
    let mut source = std::fs::read_to_string(&design).unwrap();
    source.push_str(
        "\nmodule feeder(inout wire a, b);\nlead lead_a(.a(a), .b(b));\nendmodule\n\
         module design;\nwire a, b;\npod p(.a_end(a), .tray_end(b));\n\
         feeder f(.a(a), .b(b));\nendmodule\n",
    );
    std::fs::write(&design, source).unwrap();
    fixture
}

#[test]
fn a_composite_child_link_joined_by_the_wrapper_keeps_the_full_universe() {
    use fabric_engine::build::{expand::expand_rows, internal::InternalTopology, term_lower};

    let fixture = stage_crossing_composite_child();
    let design = fixture.path().join("design.v");
    let built = build(&design).unwrap();
    let cx = built.cx();
    let model = term_lower(&cx).unwrap();
    assert_eq!(
        serde_json::to_value(expand_rows(&model).unwrap().internal_topology).unwrap(),
        serde_json::to_value(&built.flat.internal_topology).unwrap()
    );
    let computed = || cx.counters()["InternalTopology"].computes;
    let before = computed();
    let root = cx
        .get::<InternalTopology>(cx.internal_class(cx.ids().root()))
        .unwrap();
    assert!(root.view);
    let (built, _, links, distinct) = root.template_observation;
    assert_eq!(
        (built, links, distinct),
        (1, 2, 1),
        "the crossed layout still builds both links"
    );
    eprintln!("RT1047_TEMPLATES crossed: {:?}", root.template_observation);
    assert_eq!(
        computed(),
        before + 1,
        "the actual crossing leaves the whole graph available on demand"
    );
}

fn repeated_joined_source(prefix: &str, copies: usize, peer: &str) -> String {
    format!(
        "{prefix}\nmodule design;\nwire [{copies}-1:0] a, b;\n\
             genvar i;\nfor (i = 0; i < {copies}; i = i + 1) begin : pairs\n\
             pod p(.a_end(a[i]), .tray_end(b[i]));\n\
             feeder f(.a(a[i]), .b(b[{peer}]));\nend\nendmodule\n"
    )
}

#[test]
fn repeated_wrappers_share_an_exact_connected_child_context() {
    use fabric_engine::build::{
        expand::expand_rows,
        internal::{topology_for_owners, universe_boundary_evidence, InternalTopology},
        term_lower,
        unit_graph::{unit_parts, universe_islands},
    };
    use fabric_engine::model_store;
    use std::collections::BTreeMap;

    let fixture = stage_crossing_composite_child();
    let design = fixture.path().join("design.v");
    let source = std::fs::read_to_string(&design).unwrap();
    let (prefix, _) = source.rsplit_once("module design;").unwrap();
    let canonical = |nets: BTreeMap<(String, String), usize>| {
        let mut groups: BTreeMap<usize, Vec<_>> = BTreeMap::new();
        for (terminal, id) in nets {
            groups.entry(id).or_default().push(terminal);
        }
        let mut groups: Vec<_> = groups.into_values().collect();
        groups.sort();
        groups
    };
    // One changed terminal join moves the feed from the first pod to the
    // second and reciprocates it, while all local devices stay the same.
    let mut observed = Vec::new();
    let mut whole_requests = Vec::new();
    let mut island_visits = Vec::new();
    let routes = |fabric: &fabric_model::FabricDef| {
        let mut routes = fabric
            .connections
            .iter()
            .map(|row| {
                let mut endpoints = [row.src_path.clone(), row.dst_path.clone()];
                endpoints.sort();
                (endpoints, row.segment_cable_ids.clone())
            })
            .collect::<Vec<_>>();
        routes.sort();
        routes
    };
    for (groups, reverse_last, visited_scopes) in [
        (&[1][..], false, 1),
        (&[1, 1, 1, 1], false, 1),
        (&[2, 1, 1], false, 3),
        (&[2, 1, 1, 1, 1, 1, 1], false, 3),
        (&[4, 1, 1, 1, 1], false, 5),
        (&[2, 2, 2, 2], false, 2),
        (&[4, 2, 2], false, 6),
        (&[4, 4], false, 4),
        (&[4, 4], true, 8),
        (&[8], false, 8),
    ] {
        let copies: usize = groups.iter().sum();
        let mut peers = Vec::with_capacity(copies);
        for &count in groups {
            let first = peers.len();
            let step = if reverse_last && first + count == copies {
                count - 1
            } else {
                1
            };
            peers.extend((0..count).map(|index| first + (index + step) % count));
        }
        let swapped = groups.iter().any(|&count| count > 1);
        let peer = peers
            .iter()
            .enumerate()
            .rev()
            .fold("i".to_owned(), |rest, (index, peer)| {
                if *peer == index {
                    rest
                } else {
                    format!("(i == {index} ? {peer} : {rest})")
                }
            });
        std::fs::write(&design, repeated_joined_source(prefix, copies, &peer)).unwrap();
        // The original local two-host reachability constraint is meaningful
        // for aligned pairs. The intentionally swapped parent design checks
        // the physical wiring independently of that local reachability demand.
        let constraints = fixture.path().join("constraints.tcl");
        let saved_constraints = std::fs::read_to_string(&constraints).unwrap();
        if swapped {
            std::fs::write(&constraints, "").unwrap();
        }
        let built = build(&design).unwrap();
        let expected = serde_json::to_value(&built.flat.internal_topology).unwrap();
        assert_eq!(expected["instances"].as_array().unwrap().len(), copies);
        let cx = built.cx();
        let top = cx.ids().root();
        let class = cx.internal_class(top);
        let model = term_lower(&cx).unwrap();
        assert_eq!(
            serde_json::to_value(expand_rows(&model).unwrap().internal_topology).unwrap(),
            expected
        );
        let expected_islands = universe_islands(&built.flat, "", "independent joined tray groups")
            .unwrap()
            .unwrap();
        let units = unit_parts(&cx, &model).unwrap().unwrap();
        assert!(expected_islands.islands.is_empty());
        assert_eq!(
            units.units.len(),
            1,
            "the tray owns the ordinary island unit"
        );
        let unit = &units.units[0];
        assert_ne!(
            unit.term, top,
            "the wrapper is not an ordinary island owner"
        );
        assert_eq!(unit.placements, copies as u128);
        assert!(unit.islands.is_empty());
        assert_eq!(
            u128::from(unit.non_device_vertices) * unit.placements,
            u128::from(expected_islands.non_device_vertices)
        );
        let boundary = universe_boundary_evidence(&cx, top).unwrap();
        assert!(!boundary.external.is_empty() && boundary.external.len() % copies == 0);
        assert!(!boundary.aliases.is_empty() && boundary.aliases.len() % copies == 0);
        assert!(boundary
            .terminal_nets
            .keys()
            .all(|(path, _)| !path.ends_with("/lead_a") && !path.ends_with("/lead_b")));
        let grouped = canonical(boundary.terminal_nets);
        assert!(!grouped.is_empty() && grouped.len() % copies == 0);
        let projected = topology_for_owners(&cx, class).unwrap().unwrap();
        let computed = || cx.counters()["InternalTopology"].computes;
        let before = computed();
        let full = cx.get::<InternalTopology>(class).unwrap();
        whole_requests.push(computed() - before);
        let actual_islands = full.islands.as_ref().unwrap().as_ref().unwrap();
        assert_eq!(
            actual_islands.non_device_vertices,
            expected_islands.non_device_vertices
        );
        assert_eq!(actual_islands.islands, expected_islands.islands);
        eprintln!(
            "RT1612_ISLANDS copies={copies} swapped={swapped} vertices={} visits={} raw={}",
            actual_islands.non_device_vertices,
            full.universe_subtree_visits,
            full.raw_attachment_rows
        );
        island_visits.push(full.universe_subtree_visits);

        assert_eq!(projected.view, full.view);
        assert_eq!(projected.parts, full.parts);
        assert_eq!(projected.owned.len(), full.owned.len());
        assert_eq!(projected.logical_links, full.logical_links);
        assert_eq!(projected.required, full.required);
        assert_eq!(projected.chips, full.chips);
        eprintln!(
            "RT1047_CONNECTED groups={groups:?} reverse_last={reverse_last} owner_visits={} full_visits={} raw_owner={} raw_full={}",
            projected.universe_subtree_visits,
            full.universe_subtree_visits,
            projected.raw_attachment_rows,
            full.raw_attachment_rows
        );
        observed.push(projected.universe_subtree_visits);

        let expected_routes = routes(&built.flat);
        assert_eq!(routes(&expand_rows(&model).unwrap()), expected_routes);
        let native = build_archived_terms(&design).unwrap();
        if swapped {
            for (from, &peer) in peers
                .iter()
                .enumerate()
                .filter(|(from, peer)| *from != **peer)
            {
                let name = format!("pairs[{from}]/f/lead_a");
                let [left, right] = &expected_routes
                    .iter()
                    .find(|(_, parts)| parts.contains(&name))
                    .expect("the real exchanged feed")
                    .0;
                let mut endpoints = [format!("pairs[{from}]/p/a/"), format!("pairs[{peer}]/p/t/")];
                endpoints.sort();
                assert!(left.starts_with(&endpoints[0]));
                assert!(right.starts_with(&endpoints[1]));
            }
            assert!(
                !fabric_validate::graph::word_reachability(&native.checks.design.fabric_only)
                    .passed
            );
        }
        let archive = tempfile::tempdir().unwrap();
        let saved_model = if !swapped {
            model_store::physical::build_archive(
                &design,
                archive.path(),
                Default::default(),
                false,
            )
            .unwrap();
            let hidden = fixture.path().join("design.hidden");
            std::fs::rename(&design, &hidden).unwrap();
            let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
            let loaded = model_store::physical::load_primary(&db).unwrap().model;
            std::fs::rename(&hidden, &design).unwrap();
            loaded
        } else {
            assert!(model_store::physical::build_archive(
                &design,
                archive.path(),
                Default::default(),
                false,
            )
            .is_err());
            native.stored.model.clone()
        };
        let saved = expand_rows(&saved_model).unwrap();
        assert_eq!(
            serde_json::to_value(&saved.internal_topology).unwrap(),
            expected
        );
        assert_eq!(routes(&saved), expected_routes);
        assert_eq!(
            universe_islands(&saved, "", "detached joined tray groups")
                .unwrap()
                .unwrap(),
            expected_islands
        );
        std::fs::write(&constraints, saved_constraints).unwrap();
        if reverse_last {
            eprintln!(
                "RT1629_BOUNDARY scopes={copies} owner_slots={} full_slots={}",
                projected.eager_child_net_slots, full.eager_child_net_slots
            );
            assert_eq!(
                projected.eager_child_net_slots, 0,
                "a child boundary must borrow its parent's net assignments"
            );
        }
        if swapped {
            assert_eq!(
                projected.universe_subtree_visits,
                0,
                "the owner uses checked children for groups {groups:?}, reverse_last={reverse_last}"
            );
            assert_eq!(projected.raw_attachment_rows, 0);
            assert_eq!(
                full.universe_subtree_visits,
                1 + 2 * visited_scopes,
                "whole-island census uses the proved representatives for {groups:?}"
            );
            assert_eq!(full.raw_attachment_rows, 10 * visited_scopes);
            if groups == [8] {
                eprintln!(
                    "RT1047_NET_PLANS scopes={copies} plans={} ranks={} raw={}",
                    full.local_net_plans, full.local_net_rank_rows, full.raw_attachment_rows,
                );
                assert!(
                    full.local_net_rank_rows < full.raw_attachment_rows,
                    "the explicit universe resolves the actual crossed group's forward bindings from shared local plans"
                );
            }
        }
    }
    assert!(observed.iter().all(|visits| *visits == 0));

    assert_eq!(
        island_visits[0], island_visits[1],
        "the whole island census uses one connected context"
    );
    assert!(
        island_visits[2] > island_visits[1],
        "exchanged peers require the whole island graph"
    );
    assert_eq!(
        whole_requests, [1; 10],
        "ordinary lowering shares child owners; the explicit graph stays lazy"
    );
}

#[test]
fn a_joined_universe_keeps_the_names_and_order_of_islands() {
    use fabric_engine::build::{
        internal::{topology_for_owners, InternalTopology},
        unit_graph::universe_islands,
    };

    let fixture = stage_crossing_composite_child();
    let design = fixture.path().join("design.v");
    let mut hdl = std::fs::read_to_string(&design).unwrap();
    let original = root().join("tests/fixtures/verilog/spine-lead-panel/devices.json");
    let parts: serde_json::Value =
        serde_json::from_slice(&std::fs::read(original).unwrap()).unwrap();
    let idle = parts["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|part| part["id"] == "fixture.host2.v1")
        .unwrap()
        .clone();
    let specs = fixture.path().join("devices.json");
    let mut project: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&specs).unwrap()).unwrap();
    project["components"].as_array_mut().unwrap().push(idle);
    let cage = parts["connectors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|connector| connector["id"] == "Hdr2")
        .unwrap()
        .clone();
    project["connectors"].as_array_mut().unwrap().push(cage);
    std::fs::write(&specs, project.to_string()).unwrap();
    hdl = hdl.replace(
        "module pod(inout wire a_end, tray_end);",
        "(* blackbox, rt_spec = \"fixture.host2.v1\" *) module idle_switch(inout wire [1:0] f0); endmodule\n\
         module pod(inout wire a_end, tray_end);\nwire [1:0] idle_ports;\nidle_switch spare(.f0(idle_ports));",
    );
    let (prefix, _) = hdl.rsplit_once("module design;").unwrap();
    std::fs::write(&design, repeated_joined_source(prefix, 12, "i")).unwrap();

    let built = build(&design).unwrap();
    let want = universe_islands(&built.flat, "", "independent named islands")
        .unwrap()
        .unwrap();
    assert_eq!(want.islands.len(), 12);
    assert!(want.islands.iter().all(
        |island| island.switch_nodes.len() == 1 && island.switch_nodes[0].ends_with("/p/spare")
    ));
    let cx = built.cx();
    let class = cx.internal_class(cx.ids().root());
    let projected = topology_for_owners(&cx, class).unwrap().unwrap();
    assert_eq!(projected.universe_subtree_visits, 0);
    let whole = cx.get::<InternalTopology>(class).unwrap();
    let actual = whole.islands.as_ref().unwrap().as_ref().unwrap();
    assert_eq!(actual.islands, want.islands);
    assert_eq!(actual.non_device_vertices, want.non_device_vertices);
    assert_eq!(whole.universe_subtree_visits, 3);
    eprintln!(
        "RT1047 named bare universe physical net storage={} terminal occurrences={}",
        whole.raw_attachment_storage_bytes, whole.raw_attachment_rows
    );
    assert_eq!(
        whole.raw_attachment_storage_bytes, 0,
        "a complete bare universe references its child net structures"
    );
    let (frames, edges) = whole.reference_net_shapes.expect("a shared net layout");
    eprintln!("RT1047 shared net frames={frames} direct edges={edges}");
    assert!(frames < whole.raw_attachment_rows);
    assert!(edges < whole.raw_attachment_rows);
    eprintln!(
        "RT1047 named hierarchy={} placed components={}",
        whole.placed_hierarchy_storage_bytes, whole.placed_component_storage_bytes
    );
    assert_eq!(
        whole.placed_component_storage_bytes, 0,
        "the complete bare hierarchy reads component bindings from its shared bodies"
    );
    let counts = cx.counters();
    eprintln!(
        "RT1047 payload bodies={} cell bodies={}",
        counts["BodyPart"].computes, counts["BodyCells"].computes
    );
    assert!(counts["BodyPart"].computes < whole.raw_attachment_rows);

    // The ordinary report includes the same idle crossbars as the independent
    // whole-unit oracle, even when their sibling holds composite forwarding.
    let manifest = fixture.path().join("design.json");

    let native = build_archived_terms(&manifest).unwrap();
    let expected = design_rows_law::flat_rows(&built.flat).unwrap();
    let report = fabric_verify::design_validation::composed_design_report_with_conductors(
        &native.checks.design,
        &native.facts.disclosures,
        &[],
        &native.checks.conductor_checks,
    )
    .unwrap()
    .into_display_report()
    .unwrap();
    for id in fabric_engine::build::design_rows::ROW_IDS {
        let actual = report.checks().iter().find(|row| row.check_name() == id);
        let diff = design_rows_law::row_differences(expected.get(id), actual);
        assert!(diff.is_empty(), "{id}: {diff:?}");
    }
    let archive = tempfile::tempdir().unwrap();
    let sealed = fabric_engine::model_store::physical::build_archive(
        &manifest,
        archive.path(),
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )
    .unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    let replay_seal = fabric_engine::model_store::physical::rebuild_matching(
        &manifest,
        replay_dir.path(),
        fabric_model::optical::ConstraintMode::Strict,
        &sealed.seal,
    )
    .unwrap();
    assert_eq!(
        (&replay_seal.model_id, &replay_seal.sha256),
        (&sealed.seal.model_id, &sealed.seal.sha256)
    );
    drop(fixture);
    let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    let restored = fabric_engine::model_store::physical::load_primary(&db)
        .unwrap()
        .model;
    let restored = fabric_engine::build::expand::expand_rows(&restored).unwrap();
    assert_eq!(
        universe_islands(&restored, "", "saved named islands")
            .unwrap()
            .unwrap(),
        want
    );
}

#[test]
fn an_invalid_facet_names_its_first_actual_placement() {
    use fabric_engine::build::{internal::InternalTopology, BuildCx};
    let fixture = corpus_checks::minimal::stage(
        &root().join("examples/designs/minimal-leaf-spine"),
        &Default::default(),
    );
    let source = fixture.design.clone();
    let dir = source.parent().unwrap();
    std::fs::write(dir.join("constraints.tcl"), "").unwrap();
    let mut specs: serde_json::Value = serde_json::from_slice(
        &std::fs::read(root().join("specifications/illustrative.json")).unwrap(),
    )
    .unwrap();
    let host = specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|part| part["id"] == "illustrative.server.v1")
        .unwrap();
    let terminal = host["terminals"][0].as_object_mut().unwrap();
    terminal.remove("logical_index").unwrap();
    terminal.remove("topology_direction");
    std::fs::write(dir.join("devices.json"), specs.to_string()).unwrap();
    let design = dir.join("design.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&design).unwrap()).unwrap();
    manifest["specifications"] = serde_json::json!(["devices.json"]);
    std::fs::write(&design, manifest.to_string()).unwrap();

    let expected = compile_archived_in(&source, Default::default()).unwrap_err();
    let expected = format!("{expected:#}");
    let project = Project::load(&source).unwrap();
    let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
    let mut blocks = elaborator()
        .elaborate_blocks(&project, &Default::default())
        .unwrap();
    blocks.order_term_cells().unwrap();
    let cx = BuildCx::new(&blocks, &registry).unwrap();
    let actual = cx
        .get::<InternalTopology>(cx.internal_class(cx.ids().root()))
        .unwrap_err();
    eprintln!("RT1047 invalid facet reference={expected}; ordinary={actual:#}");
    assert!(cx.counters()["BodyPart"].computes > 0);
    assert_eq!(expected, "missing logical index for hosts[0]/server/nic0");
    assert_eq!(
        format!("{actual:#}"),
        format!("{expected} (internal topology of design)")
    );
}

#[test]
fn board_check_reuses_the_lowered_attachment_evidence() {
    use fabric_engine::{
        build::{
            expand::expand_rows,
            internal::{topology_for_owners, InternalTopology},
            term_lower, uncomposed,
            unit_graph::universe_islands,
        },
        model_store,
    };

    let fixture = stage_crossing_composite_child();
    let design = fixture.path().join("design.v");
    let source = std::fs::read_to_string(&design).unwrap();
    let (prefix, _) = source.rsplit_once("module design;").unwrap();
    std::fs::write(&design, repeated_joined_source(prefix, 4, "i")).unwrap();
    let constraints = fixture.path().join("constraints.tcl");
    let authored = std::fs::read_to_string(&constraints).unwrap();
    std::fs::write(
        constraints,
        authored
            + "\ncurrent_block tray {\nset_property RT_PLACEMENT {1 1 0 top} [get_cells h0]\n}\n",
    )
    .unwrap();

    let built = build(&design).unwrap();
    let expected = universe_islands(&built.flat, "", "independent placed islands")
        .unwrap()
        .unwrap();
    assert!(expected.islands.is_empty());
    let cx = built.cx();
    let top = cx.ids().root();
    let class = cx.internal_class(top);
    let model = term_lower(&cx).unwrap();
    let owner_computes = || cx.counters()["OwnerTopology"].computes;
    let owners_before = owner_computes();
    let projected = topology_for_owners(&cx, class).unwrap().unwrap();
    assert_eq!(
        owner_computes(),
        owners_before,
        "ordinary lowering holds the proof"
    );
    assert!(projected.attachments.is_empty());
    assert!(projected.islands.is_none());
    assert_eq!(projected.universe_subtree_visits, 0);
    let scoped = built.scoped.as_ref().unwrap();
    assert!(scoped.scoped.iter().any(|clause| clause.obligation.property
        == fabric_verilog::constraints::ConstraintProperty::Placement));
    let project = Project::load(&design).unwrap();
    let instances = model.placement_counts.values().copied().sum();
    uncomposed::checks(&cx, &project, scoped, &model, instances, Default::default()).unwrap();
    let computed = || cx.counters()["InternalTopology"].computes;
    let before = computed();
    let whole = cx.get::<InternalTopology>(class).unwrap();
    let explicit = computed() - before;
    let actual = whole.islands.as_ref().unwrap().as_ref().unwrap();
    assert_eq!(actual.islands, expected.islands);
    assert_eq!(actual.non_device_vertices, expected.non_device_vertices);
    assert_eq!(whole.universe_subtree_visits, 3);
    eprintln!(
        "RT1615_BOARD owner_visits={} full_visits={} explicit_computes={explicit}",
        projected.universe_subtree_visits, whole.universe_subtree_visits
    );

    let archive = tempfile::tempdir().unwrap();
    model_store::physical::build_archive(&design, archive.path(), Default::default(), false)
        .unwrap();
    std::fs::rename(&design, fixture.path().join("design.hidden")).unwrap();
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap().model;
    let saved = expand_rows(&saved).unwrap();
    assert_eq!(
        serde_json::to_value(&saved.internal_topology).unwrap(),
        serde_json::to_value(&built.flat.internal_topology).unwrap()
    );
    let replayed = universe_islands(&saved, "", "source-retired placed islands")
        .unwrap()
        .unwrap();
    assert_eq!(replayed.islands, expected.islands);
    assert_eq!(replayed.non_device_vertices, expected.non_device_vertices);
    assert_eq!(
        explicit, 1,
        "the board check must leave whole topology for the explicit query"
    );
}

#[test]
fn portless_wrappers_share_packaged_board_attachment_checks() {
    use fabric_engine::{
        build::{expand::expand_rows, internal::topology_for_owners},
        model_store,
    };
    let original = root().join("examples/designs/board-pads");
    let source = std::fs::read_to_string(original.join("design.v")).unwrap();
    let tcl = std::fs::read_to_string(original.join("constraints.tcl")).unwrap();
    let tcl = &tcl[tcl.find("current_block bp_board").unwrap()..];
    let mut ordinary = Vec::new();
    for wrapped in [false, true] {
        for copies in [4, 8] {
            let fixture = tempfile::tempdir().unwrap();
            let at = fixture.path();
            for name in ["design.json", "specifications.json"] {
                std::fs::copy(original.join(name), at.join(name)).unwrap();
            }
            let replaced = if wrapped {
                "test_board_placement"
            } else {
                "bp_board"
            };
            let generated = format!(
                "genvar i; for (i=0; i<{copies}; i=i+1) begin : places {replaced} slot(); end"
            );
            let authored = source.replace("bp_board board();", &generated);
            let authored =
                format!("{authored}\nmodule test_board_placement; bp_board board(); endmodule\n");
            let project = at.join("design.json");
            std::fs::write(at.join("design.v"), &authored).unwrap();
            std::fs::write(at.join("constraints.tcl"), tcl).unwrap();
            let independent = compile_archived_in(&project, Default::default())
                .unwrap()
                .fabric;
            let normal = build_archived_terms(&project).unwrap();
            let built = build(&project).unwrap();
            let cx = built.cx();
            let (lowered, _, _) = term_lower_with_report(&cx).unwrap();
            let term = cx.ids().root();
            let root = topology_for_owners(&cx, cx.internal_class(term)).unwrap();
            ordinary.push(
                root.as_ref()
                    .map(|row| (row.universe_subtree_visits, row.attachments.len())),
            );
            let class = cx.internal_class(term);
            let complete = cx
                .get::<fabric_engine::build::internal::InternalTopology>(class)
                .unwrap();
            assert_eq!(
                complete.universe_subtree_visits,
                1 + copies * if wrapped { 2 } else { 1 }
            );
            assert!(complete
                .attachments
                .iter()
                .all(|part| part.terminals.is_empty()));
            let expected = serde_json::to_value(&independent.internal_topology).unwrap();
            for model in [lowered, normal.stored.model.clone()] {
                assert_eq!(
                    serde_json::to_value(expand_rows(&model).unwrap().internal_topology).unwrap(),
                    expected
                );
            }
            let archive = tempfile::tempdir().unwrap();
            let sealed = model_store::physical::build_archive(
                &project,
                archive.path(),
                Default::default(),
                false,
            )
            .unwrap();
            eprintln!(
                "RT1047 packaged archive copies={copies} wrapped={wrapped} {}",
                String::from_utf8(sealed.seal.to_json().unwrap())
                    .unwrap()
                    .trim_end()
            );
            let faulty = tcl.replace(" [get_pins {U1/p4}]", "");
            assert_ne!(&faulty, tcl);
            std::fs::write(at.join("constraints.tcl"), faulty).unwrap();
            let fail = compile_archived_in(&project, Default::default()).unwrap_err();
            let actual = build_archived_terms(&project).unwrap_err();
            let expected_error = format!("{fail:#}");
            assert_eq!(format!("{actual:#}"), expected_error);
            assert!(expected_error.contains(&format!(
                "board no-connect check failed, {copies} finding(s)"
            )));
            for slot in 0..copies {
                let owner = if wrapped { "slot/board" } else { "slot" };
                assert!(
                    expected_error.contains(&format!("terminal 4 of places[{slot}]/{owner}/U1"))
                );
            }
            drop(fixture);
            let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
            let saved = model_store::physical::load_primary(&db).unwrap().model;
            assert_eq!(
                serde_json::to_value(expand_rows(&saved).unwrap().internal_topology).unwrap(),
                expected
            );
        }
    }
    eprintln!("RT1047 packaged ordinary owner visits and empty attachments={ordinary:?}");
    assert_eq!(
        ordinary, [None; 4],
        "portless wrappers must inherit the complete physical child view"
    );
}

#[test]
fn the_stock_board_shares_its_checked_child_universe_with_the_bare_root() {
    use fabric_engine::build::{
        board_check, expand::expand_rows, internal::InternalTopology, term_lower,
    };

    let design = root().join("examples/designs/board-pads/design.json");
    let built = build(&design).unwrap();
    let expected = serde_json::to_value(&built.flat.internal_topology).unwrap();
    assert!(!expected["instances"].as_array().unwrap().is_empty());
    let cx = built.cx();
    let model = term_lower(&cx).unwrap();
    assert_eq!(
        serde_json::to_value(expand_rows(&model).unwrap().internal_topology).unwrap(),
        expected
    );
    board_check::check(&cx).unwrap();
    let computations = || cx.counters()["InternalTopology"].computes;
    let before = computations();
    let root = cx
        .get::<InternalTopology>(cx.internal_class(cx.ids().root()))
        .unwrap();
    assert!(root.view && root.owned.is_empty());
    assert!(root
        .attachments
        .iter()
        .all(|part| part.terminals.is_empty()));
    assert_eq!(
        computations(),
        before + 1,
        "normal owner rows and board checks must share the checked child universe"
    );
}

#[test]
fn a_crossing_wrapper_reuses_its_disconnected_child_universes() {
    use fabric_engine::build::{
        expand::expand_rows,
        internal::{topology_for_owners, InternalTopology},
        term_lower,
    };
    use fabric_engine::model_store;

    let fixture = stage_crossing_composite_child();
    let design = fixture.path().join("design.v");
    let source = std::fs::read_to_string(&design).unwrap();
    for (copies, portful) in [(1, false), (4, false), (4, true)] {
        let (ports, local_wire, parent_wire, connection) = if portful {
            (
                "(inout wire [1:0] local_ports)",
                "",
                "wire [1:0] child_ports;",
                ".local_ports(child_ports)",
            )
        } else {
            ("", "wire [1:0] local_ports;", "", "")
        };
        let wrappers = format!(
            "module closed_cell{ports};
                {local_wire}
                tray t(.port(local_ports));
            endmodule
            module design;
                genvar j;
                for (j = 0; j < {copies}; j = j + 1) begin : closed_cells
                    {parent_wire}
                    closed_cell item({connection});
                end"
        );
        let source = source.replace("module design;", &wrappers);
        std::fs::write(&design, &source).unwrap();
        let built = build(&design).unwrap();
        let want = serde_json::to_value(&built.flat.internal_topology).unwrap();
        assert_eq!(want["instances"].as_array().unwrap().len(), copies + 1);
        let cx = built.cx();
        let model = term_lower(&cx).unwrap();
        assert_eq!(
            serde_json::to_value(expand_rows(&model).unwrap().internal_topology).unwrap(),
            want,
        );
        let computed = || cx.counters()["InternalTopology"].computes;
        let before = computed();
        let class = cx.internal_class(cx.ids().root());
        let projected = topology_for_owners(&cx, class).unwrap().unwrap();
        let root = cx.get::<InternalTopology>(class).unwrap();
        assert!(root.view && root.owned.is_empty());
        assert!(projected.view && projected.owned.is_empty());
        assert_eq!(projected.parts, root.parts);
        assert_eq!(projected.logical_links, root.logical_links);
        assert_eq!(projected.required, root.required);
        assert_eq!(projected.chips, root.chips);
        assert!(
            projected.islands.is_none() && root.islands.is_some(),
            "the isolated child net map should factor independently, portful={portful}"
        );
        {
            assert_eq!(
                projected.normalized_net_count, 0,
                "connected and independent children share their owner facts"
            );
            let (checked, replayed) = root.internal_mate_work;
            assert_eq!(
                root.normalized_net_count + checked + replayed,
                2 * (copies + 1)
            );
        }
        assert_eq!(
            computed(),
            before + 1,
            "owner rows assembled the whole mixed root, including disconnected children"
        );
        if copies == 4 {
            let archive = tempfile::tempdir().unwrap();
            build_test_archive(&design, archive.path(), Default::default()).unwrap();
            std::fs::rename(&design, fixture.path().join("design.hidden")).unwrap();
            let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
            let saved = model_store::physical::load_primary(&db).unwrap().model;
            assert_eq!(
                serde_json::to_value(expand_rows(&saved).unwrap().internal_topology).unwrap(),
                want,
            );
        }
        if portful {
            use fabric_engine::build::BuildCx;

            // Both ports of the first child now enter the same parent net.
            // Exercise the owner check even if another source check refuses that short.
            let shorted = source.replace(
                "closed_cell item(.local_ports(child_ports));",
                "if (j == 0) begin : shorted
                     closed_cell item(.local_ports({child_ports[0], child_ports[0]}));
                 end else begin : independent
                     closed_cell item(.local_ports(child_ports));
                 end",
            );
            assert_ne!(shorted, source);
            std::fs::write(&design, shorted).unwrap();
            let project = Project::load(&design).unwrap();
            let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
            let blocks = elaborator()
                .elaborate_blocks(&project, &Default::default())
                .unwrap();
            let scoped = scoped_of(&project, &blocks).unwrap().unwrap();
            let cx = BuildCx::new(&blocks, &registry)
                .unwrap()
                .with_scoped(&scoped);
            let class = cx.internal_class(cx.ids().root());
            let projection = topology_for_owners(&cx, class).unwrap().unwrap();
            let whole = cx.get::<InternalTopology>(class).unwrap();
            assert_eq!(
                projection.normalized_net_count, 0,
                "Omit selections materialize shared child net structures"
            );
            let (proj_checked, proj_replayed) = projection.internal_mate_work;
            assert_eq!(
                projection.normalized_net_count + proj_checked + proj_replayed,
                4,
                "the live crossing and the self-shorted child must both remain"
            );
            let (checked, replayed) = whole.internal_mate_work;
            assert_eq!(whole.normalized_net_count + checked + replayed, 10);
            assert_eq!(projection.parts, whole.parts);
            assert_eq!(projection.view, whole.view);
        }
    }
}

#[test]
fn direct_forwarding_rows_preserve_part_numbers_without_listing_descendants() {
    use fabric_engine::build::{
        expand::expand_rows,
        internal::{
            term_rows, DeviceForwarding, Enclosure, InternalCells, InternalPart, InternalTopology,
        },
        term_lower,
    };
    use fabric_engine::model_store;
    use fabric_model::normalized::Table;

    let fixture = stage_two_trays(Cabling::TrayToHub);
    let design = fixture.path().join("design.v");
    let source = std::fs::read_to_string(&design).unwrap();
    let devices = fixture.path().join("devices.json");
    let mut specs: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&devices).unwrap()).unwrap();
    let stock: serde_json::Value = serde_json::from_slice(
        &std::fs::read(root().join("specifications/configured/hyperscale-200mw.json")).unwrap(),
    )
    .unwrap();
    let tray = stock["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|spec| spec["id"] == "hyperscale_200mw.nvswitch_tray.v1")
        .unwrap();
    specs["components"]
        .as_array_mut()
        .unwrap()
        .push(tray.clone());
    std::fs::write(devices, specs.to_string()).unwrap();

    let counts = [(1, 1), (1, 4), (4, 4)].map(|(banks, copies)| {
        // The root cable reaches through the wrapper to a composite tray. Its descendants
        // precede the immediate NVSwitch tray in the old full part order.
        let bank = format!(
            "(* blackbox, rt_spec = \"hyperscale_200mw.nvswitch_tray.v1\" *)
            module nvtr(inout wire [575:0] p); endmodule
            module bank(inout wire [1:0] port);
                tray first(.port(port));
                genvar i;
                for (i = 1; i < {copies}; i = i + 1) begin : spare
                    wire [1:0] unused_port;
                    tray t(.port(unused_port));
                end
            endmodule
            module design;"
        );
        let extra = format!(
            "hub h(.port(h_port)); wire [575:0] nvp; nvtr z_nv(.p(nvp));
             genvar j;
             for (j = 1; j < {banks}; j = j + 1) begin : repeated
                wire [1:0] spare_port;
                bank b(.port(spare_port));
             end"
        );
        std::fs::write(
            &design,
            source
                .replace("module design;", &bank)
                .replace("tray t(.port(t_port));", "bank bank(.port(t_port));")
                .replace("hub h(.port(h_port));", &extra),
        )
        .unwrap();
        let built = build(&design).unwrap();
        let full = term_lower(&built.cx()).unwrap();
        assert_eq!(
            serde_json::to_value(expand_rows(&full).unwrap().internal_topology).unwrap(),
            serde_json::to_value(&built.flat.internal_topology).unwrap(),
            "{banks} banks of {copies} trays"
        );

        let cx = built.cx();
        let top = cx.ids().root();
        let enclosure = Enclosure {
            below_a_part: false,
            below_none: true,
        };
        let rows = term_rows(&cx, top, enclosure, None).unwrap();
        assert!(rows.view);
        let forwarding: Vec<_> = rows
            .rows
            .iter()
            .filter(|row| row.table == Table::TopoDeviceForwarding)
            .map(|row| &row.value["owner_path"])
            .collect();
        assert_eq!(forwarding, [&serde_json::json!("z_nv")]);
        let class = cx.internal_class(top);
        let topology = cx.get::<InternalTopology>(class).unwrap();
        assert!(
            topology.owned.is_empty(),
            "the root has no owned topology instances"
        );
        {
            use fabric_engine::build::internal::universe_boundary_evidence;
            use std::collections::BTreeMap;

            let evidence = universe_boundary_evidence(&cx, top).unwrap();
            assert_eq!(evidence.aliases.len(), (2 * banks * copies) as usize);
            assert!(!evidence.external.is_empty());
            assert!(evidence
                .terminal_nets
                .keys()
                .all(|(path, _)| !matches!(path.as_str(), "lead_a" | "middle" | "lead_b")));
            let canonical_nets = |nets: BTreeMap<(String, String), usize>| {
                let mut groups: BTreeMap<usize, Vec<_>> = BTreeMap::new();
                for (terminal, id) in nets {
                    groups.entry(id).or_default().push(terminal);
                }
                let mut groups: Vec<_> = groups.into_values().collect();
                groups.sort();
                groups
            };
            let grouped = canonical_nets(evidence.terminal_nets);
            assert!(!grouped.is_empty());
            let (checked, replayed) = topology.internal_mate_work;
            assert_eq!(
                topology.normalized_net_count + checked + replayed,
                (2 * banks * copies) as usize,
                "every tray still checks both internal link mates"
            );
        }
        let counters = cx.counters();
        assert_eq!(
            counters["BoundaryJoins"].computes, 3,
            "only the root, bank and tray supply join plans"
        );
        assert_eq!(
            counters["OwnPartWiring"].computes, 6,
            "the same six bound term types supply all local terminal bindings"
        );
        let whole_walks = counters
            .get("InternalCells")
            .map_or(0, |count| count.computes);
        let ranked_subtrees = counters
            .get("PartChildren")
            .map_or(0, |count| count.computes);
        let rows = cx.get::<DeviceForwarding>(class).unwrap();
        let part = rows[0].part.unwrap();
        assert_eq!(topology.parts.render(part), "z_nv");
        let cells = cx.get::<InternalCells>(top).unwrap();
        let [cell] = cells[part.0 as usize].as_slice() else {
            panic!("the forwarding owner must be a direct cell");
        };
        assert_eq!(cx.ids().paths(top).render(*cell), "z_nv");
        // Two hosts and the packet hub, plus the tray, two chips, and link of each copy.
        assert_eq!(part.0, 4 * banks * copies + 3);
        assert_eq!(topology.parts.len(), (part.0 + 1) as usize);
        for (index, chain) in cells.iter().enumerate() {
            let part = InternalPart(index.try_into().unwrap());
            let placed = topology.parts.location(part).unwrap();
            assert_eq!(&placed.cells, chain, "part {index}");
            let mut term = top;
            let mut expected = Vec::new();
            for &cell in chain {
                expected.extend_from_slice(cx.ids().paths(term).segments(cell));
                term = cx.ids().child(term, cell);
            }
            assert_eq!(placed.segments, expected, "part {index}");
            assert_eq!(placed.placement, !cx.ids().block(term).cells.is_empty());
            let enclosing = (0..index)
                .rev()
                .find(|&other| chain.starts_with(&cells[other]));
            assert_eq!(
                placed.parent,
                enclosing.map(|parent| InternalPart(parent.try_into().unwrap())),
                "part {index}"
            );
        }
        if banks > 1 {
            let detached = tempfile::tempdir().unwrap();
            model_store::physical::build_archive_with(
                &design,
                detached.path(),
                Default::default(),
                false,
                model_store::physical::ArchiveHooks {
                    allow_failed_graph_checks: true,
                    ..Default::default()
                },
            )
            .unwrap();
            std::fs::rename(&design, fixture.path().join("design.hidden")).unwrap();
            let (_, db) = model_store::physical::open_archive(detached.path()).unwrap();
            let loaded = model_store::physical::load_primary(&db).unwrap().model;
            assert_eq!(
                serde_json::to_value(expand_rows(&loaded).unwrap().internal_topology).unwrap(),
                serde_json::to_value(&built.flat.internal_topology).unwrap(),
                "authenticated SQLite after the design source is removed"
            );
        }
        (
            whole_walks,
            ranked_subtrees,
            topology.parts.retained_branches(),
        )
    });
    assert_eq!(
        counts.map(|(whole_walks, _, _)| whole_walks),
        [0, 0, 0],
        "direct forwarding rendered a whole descendant part projection"
    );
    assert_eq!(
        counts.map(|(_, ranked_subtrees, _)| ranked_subtrees),
        [3, 3, 3],
        "the root, bank and tray terms supply all retained part addresses"
    );
    assert_eq!(
        counts.map(|(_, _, retained)| retained),
        [9, 12, 15],
        "only the own branches of distinct terms are stored"
    );
}

#[test]
fn bounded_skeleton_visits_one_closed_pod_placement() {
    use fabric_engine::build::skeleton::Skeleton;
    use skeleton_law::check_skeleton;

    let walked = [(2, 3), (8, 12)].map(|(mids, pods)| {
        let dir = stage_pods(mids, pods, 8);
        let built = build(&dir.path().join("design.v")).unwrap();
        let cx = built.cx();
        let skeleton = cx.get::<Skeleton>(Whole).unwrap();
        let independent = check_skeleton(&cx, &built.flat).unwrap();
        assert!(independent.compared && independent.weights_compared);
        assert_eq!((independent.components, independent.terminals), (1, 2));
        let copies = mids * pods;
        assert_eq!(skeleton.stats.hubs, copies);
        assert_eq!(skeleton.stats.terminals, (2 * copies) as u64);
        assert_eq!(
            skeleton.stats.terminals_outside_domains,
            (2 * copies - 2) as u64
        );
        assert_eq!(cx.claim_placement_listings(), 0);
        skeleton.stats.placements_walked
    });

    let dir = stage_mids_sharing_a_leaf(3, 8);
    let built = build(&dir.path().join("design.v")).unwrap();
    let cx = built.cx();
    let skeleton = cx.get::<Skeleton>(Whole).unwrap();
    let independent = check_skeleton(&cx, &built.flat).unwrap();
    assert!(independent.compared && independent.weights_compared);
    assert_eq!(independent.components, 8);
    assert!(skeleton.stats.placements_walked > 1);

    assert_eq!(walked, [1, 1], "placements visited for 6 and 96 pods");
}

#[test]
fn repeated_domain_inventory_reads_only_terminal_tables() {
    use fabric_engine::build::{
        domains::Domains,
        term_lower,
        whole_model_checks::{lowered_member_inventory_work, required_domains},
    };
    use fabric_model::normalized::Table;

    let read = [(2, 3), (8, 12)].map(|(mids, pods)| {
        let dir = stage_pods(mids, pods, 8);
        let built = build(&dir.path().join("design.v")).unwrap();
        let cx = built.cx();
        let model = term_lower(&cx).unwrap();
        let terminal_rows = [Table::Switches, Table::Computes, Table::TopoInstances]
            .map(|table| model.rows.keys().filter(|key| key.table == table).count());
        assert_eq!(terminal_rows, [1, 2, 0]);
        let expected = &built.flat.required_reachability_domains;
        assert_eq!(expected.len(), mids * pods);
        assert_eq!(
            &cx.get::<Domains>(Whole).unwrap().unfold(&cx).unwrap(),
            expected
        );
        required_domains(&cx, &model).unwrap();
        lowered_member_inventory_work(&cx, &model).unwrap()
    });
    assert_eq!(
        read,
        [3, 3],
        "terminal inventory rows read for 6 and 96 pods"
    );
}

/// The domains of every pod are one class: folded once, standing for all the pods, equal to the
/// flat result (the flat domain of the first pod; every pod alike), with the per-claim view never
/// built.
#[test]
fn a_class_of_domains_declared_per_placement_is_folded_once_and_matches() {
    use fabric_engine::{model_store, verilog};
    let dir = stage_pods(3, 4, 8);
    let design = dir.path().join("design.v");
    // The skeleton, the hop check, the fold and the composed bounds read the class, never the
    // per-claim view.
    {
        let built = build(&design).unwrap();
        let cx = built.cx();
        let fold = cx
            .get::<fabric_engine::build::latency_fold::LatencyFold>(Whole)
            .unwrap();
        assert_eq!(fold.domains.len(), 1);
        assert!(fabric_engine::build::hop_bound::first_failure(&cx, None)
            .unwrap()
            .is_none());
        fabric_engine::build::composed_bounds::decide(
            &cx,
            None,
            built.scoped.as_ref().expect("the design reads its blocks"),
            ConstraintMode::Strict,
        )
        .unwrap();
        assert_eq!(
            cx.claim_placement_listings(),
            0,
            "the per-claim view was built"
        );
    }
    let (_, counts) = compare("pods", &design);
    assert_eq!(counts.domains, 1, "{counts:?}");
    assert_eq!((counts.certified, counts.fallback), (1, 0), "{counts:?}");
    assert_eq!(counts.results[0].instances, 12, "{counts:?}");
    assert_eq!(counts.results[0].terminals, 2);

    let _term = build_archived_terms_in(&design, ConstraintMode::Strict).unwrap();
    let archive = tempfile::tempdir().unwrap();
    model_store::physical::build_archive(&design, archive.path(), ConstraintMode::Strict, false)
        .unwrap();
    dir.close().unwrap();
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    let (&pod, _) = saved
        .model
        .terms
        .iter()
        .find(|(_, term)| term.label == "pod")
        .unwrap();
    let scoped = saved
        .graph
        .term_fact(i64::from(pod.0), "latency_bounds")
        .map(|t| serde_json::from_str::<fabric_model::latency::LatencyBounds>(t).unwrap())
        .unwrap();
    assert_eq!(scoped, saved.latency_bounds().unwrap().unwrap());
    assert_eq!(scoped.domains.len(), 1);
    assert_eq!(scoped.domains[0].instances, 12);
    let hops = saved
        .graph
        .term_fact(i64::from(pod.0), "hop_bounds")
        .map(|t| serde_json::from_str::<Vec<fabric_engine::build::hop_bound::HopFact>>(t).unwrap())
        .unwrap();
    assert_eq!(hops.len(), 1);
    assert_eq!((hops[0].instances, hops[0].terminals), (12, 2));
    let context = &hops[0].context;
    assert_eq!((context.representative, context.stride), (0, 1));
    assert_eq!(
        context
            .runs
            .iter()
            .map(|[_, start, end]| u128::from(end - start))
            .product::<u128>(),
        12
    );
}

#[test]
fn bridge_row_of_repeated_closed_pods_keeps_flat_names_without_listing_claims() {
    use fabric_engine::build::{
        design_rows::{bridges_row_of, design_rows},
        term_lower,
        unit_graph::unit_parts,
    };
    use fabric_validate::{GraphCheck, GraphContext};

    let source = stage_pods(3, 4, 8);
    let built = build(&source.path().join("design.v")).unwrap();
    let scope = fabric_engine::native_reachability_scope_contract(&built.flat).unwrap();
    let (graph, _graph_dir) =
        fabric_verify::generators::build_graph_from_def_with_scope(&built.flat, scope).unwrap();
    let flat = fabric_validate::graph::NoBridges.check(&GraphContext { graph: &graph });

    let preparation = built.cx();
    let model = term_lower(&preparation).unwrap();
    let parts = unit_parts(&preparation, &model).unwrap().unwrap();
    let cx = built.cx();
    let summary = bridges_row_of(&cx, &model, &parts).unwrap().unwrap();
    let term = fabric_validate::graph::word_no_bridges(&summary);
    assert_eq!((term.passed, term.severity), (flat.passed, flat.severity));
    assert_eq!(term.message, flat.message);
    assert_eq!(term.details, flat.details);
    let details = term.details.unwrap();
    assert_eq!(details["endpoint_attachment_cable_bridges"], 24);
    assert_eq!(details["fabric_cable_bridges"], 0);
    assert_eq!(cx.claim_placement_listings(), 0);
    assert!(!cx.counters().contains_key("SkeletonAll"));

    let whole = built.cx();
    let rows = design_rows(&whole, &model).unwrap();
    assert!(rows.partitions.is_ok(), "{:?}", rows.partitions);
    assert!(rows.bridge_uses_physical_cuts);
    assert_eq!(whole.claim_placement_listings(), 0);
    assert!(!whole.counters().contains_key("SkeletonAll"));
    let term = fabric_validate::graph::word_no_bridges(&rows.bridges.unwrap());
    assert_eq!((term.passed, term.severity), (flat.passed, flat.severity));
    assert_eq!(term.message, flat.message);
    assert_eq!(term.details, flat.details);
}

#[test]
fn bridge_row_of_repeated_pods_preserves_open_and_closed_domain_scopes() {
    use fabric_engine::build::{
        design_rows::bridges_row_of, domain_reps::open_classes, domains::Domains, term_lower,
        unit_graph::unit_parts,
    };
    use fabric_validate::{GraphCheck, GraphContext};

    let multiple = stage_pods(2, 3, 8);
    std::fs::write(
        multiple.path().join("constraints.tcl"),
        "current_block pod {\n\
         create_network_domain left\n\
         set_property RT_REACHABILITY_TERMINALS [get_pins a/uplink] [get_domains left]\n\
         set_property RT_MAX_HOP_COUNT 8 [get_domains left]\n\
         create_network_domain right\n\
         set_property RT_REACHABILITY_TERMINALS [get_pins b/uplink] [get_domains right]\n\
         set_property RT_MAX_HOP_COUNT 8 [get_domains right]\n}\n",
    )
    .unwrap();

    for (source, classes, open, cables) in [(stage_open_pods(4), 1, 1, 4), (multiple, 2, 0, 12)] {
        let built = build(&source.path().join("design.v")).unwrap();
        let scope = fabric_engine::native_reachability_scope_contract(&built.flat).unwrap();
        let (graph, _graph_dir) =
            fabric_verify::generators::build_graph_from_def_with_scope(&built.flat, scope).unwrap();
        let flat = fabric_validate::graph::NoBridges.check(&GraphContext { graph: &graph });
        let preparation = built.cx();
        let model = term_lower(&preparation).unwrap();
        let parts = unit_parts(&preparation, &model).unwrap().unwrap();
        let cx = built.cx();
        assert_eq!(cx.get::<Domains>(Whole).unwrap().classes.len(), classes);
        assert_eq!(open_classes(&cx).unwrap(), open);

        let term = bridges_row_of(&cx, &model, &parts).unwrap().unwrap();
        let term = fabric_validate::graph::word_no_bridges(&term);
        assert_eq!((term.passed, term.severity), (flat.passed, flat.severity));
        assert_eq!(term.message, flat.message);
        assert_eq!(term.details, flat.details);
        assert_eq!(
            term.details.unwrap()["endpoint_attachment_cable_bridges"],
            cables
        );
        // The complete skeleton reads actual class occurrences in the
        // open case, and the closed case avoids the skeleton altogether.
        assert_eq!(cx.claim_placement_listings(), 0);
        assert_eq!(cx.counters().contains_key("SkeletonAll"), open != 0);
    }
}

#[test]
fn bridge_row_of_repeated_named_domains_keeps_the_flat_cut_order() {
    use design_rows_law::{flat_rows, row_differences, word_rows};
    use fabric_engine::build::{
        design_rows::{bridges_row_of, design_rows},
        domains::Domains,
        term_lower,
        unit_graph::unit_parts,
    };
    use fabric_validate::{domains::DomainDescriptors, graph::summarize_no_bridges};

    for (mids, pods, joined_switches) in [(2, 3, false), (1, 12, false), (2, 3, true)] {
        let copies = mids * pods;
        let source = stage_pods(mids, pods, 8);
        let design = source.path().join("design.v");
        let mut text = std::fs::read_to_string(&design).unwrap();
        text = text.replace(
            "rt_server b(.uplink(nb));",
            "rt_server b(.uplink(nb));\nwire nc; rt_server c(.uplink(nc));",
        );
        let added = if joined_switches {
            "wire [15:0] q; rt_leaf16 other(.p(q));\n\
             rt_fiber #(.LENGTH_MM(1000)) ct(.a(p[2]),.b(q[0]));\n\
             rt_fiber #(.LENGTH_MM(1000)) cz(.a(nc),.b(q[1]));"
        } else {
            "rt_fiber #(.LENGTH_MM(1000)) cz(.a(nc),.b(p[2]));"
        };
        text = text.replacen("endmodule", &format!("{added}\nendmodule"), 1);
        std::fs::write(&design, text).unwrap();
        std::fs::write(
            source.path().join("constraints.tcl"),
            "current_block pod {\n\
             create_network_domain left\n\
             set_property RT_REACHABILITY_TERMINALS [get_pins a/uplink] [get_domains left]\n\
             create_network_domain right\n\
             set_property RT_REACHABILITY_TERMINALS [list {*}\
                 [get_pins b/uplink] {*}[get_pins c/uplink]] [get_domains right]\n}\n",
        )
        .unwrap();

        let built = build(&design).unwrap();
        let scope = fabric_engine::native_reachability_scope_contract(&built.flat).unwrap();
        let (graph, _graph_dir) =
            fabric_verify::generators::build_graph_from_def_with_scope(&built.flat, scope).unwrap();
        let descriptors = DomainDescriptors::from_fabric(&built.flat);
        let flat = summarize_no_bridges(&graph, &descriptors);
        let fabric_analysis::check_summary::BridgeSummary::Assessed(facts) = &flat else {
            panic!("the independently built graph must assess the physical cuts");
        };
        assert_eq!(facts.fabric_total, copies * usize::from(joined_switches));
        assert_eq!(facts.losing_total, facts.fabric_total);
        assert_eq!(facts.fabric_sample_lost_pairs, vec![1; facts.fabric_total]);
        assert!(facts.fabric_sample.iter().all(|path| path.ends_with("/ct")));
        assert_eq!(facts.attachment_total, copies * 3);
        assert_eq!(facts.attachment_sample.len(), 10);
        assert!(facts
            .attachment_sample
            .iter()
            .all(|path| path.ends_with("/cb") || path.ends_with("/cz")));

        let preparation = built.cx();
        let model = term_lower(&preparation).unwrap();
        let parts = unit_parts(&preparation, &model).unwrap().unwrap();
        let cx = built.cx();
        let domains = cx.get::<Domains>(Whole).unwrap();
        assert_eq!(domains.classes.len(), 2);
        assert!(domains
            .classes
            .iter()
            .all(|class| class.count == copies as u128));
        let actual = bridges_row_of(&cx, &model, &parts).unwrap().unwrap();
        assert_eq!(actual, flat);
        assert_eq!(cx.claim_placement_listings(), 0);
        assert!(!cx.counters().contains_key("SkeletonAll"));

        let report_cx = built.cx();
        let report = design_rows(&report_cx, &model).unwrap();
        let flat_report = flat_rows(&built.flat).unwrap();
        for (id, worded) in word_rows(&report) {
            let worded = worded.unwrap_or_else(|why| panic!("{id}: {why}"));
            let differences = row_differences(flat_report.get(id), worded.as_ref());
            assert!(differences.is_empty(), "{id}: {differences:?}");
        }
        assert_eq!(report_cx.claim_placement_listings(), 0);
        assert!(!report_cx.counters().contains_key("SkeletonAll"));
    }
}

/// A hop bound a class of per-placement domains breaks is rejected with the flat words: the first
/// failing instance is the class's first (every pod is alike).
#[test]
fn a_class_of_domains_that_breaks_its_hop_bound_is_rejected_with_the_flat_words() {
    let dir = stage_pods(2, 3, 1);
    let design = dir.path().join("design.v");
    let flat = compile_archived(&design).expect_err("the flat build rejects");
    let project = Project::load(&design).unwrap();
    let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
    let blocks = elaborator()
        .elaborate_blocks(&project, &Default::default())
        .unwrap();
    let scoped = scoped_of(&project, &blocks)
        .unwrap()
        .expect("the design reads its blocks");
    let cx = fabric_engine::build::BuildCx::new(&blocks, &registry)
        .unwrap()
        .with_scoped(&scoped);
    let mine =
        fabric_engine::build::composed_bounds::decide(&cx, None, &scoped, ConstraintMode::Strict)
            .expect_err("the class's bound is broken");
    assert_eq!(
        mask_rejection(&format!("{mine:#}")),
        mask_rejection(&format!("{flat:#}"))
    );
}

/// `pods` pods that each declare a domain over one server whose cable leaves the pod to a shared
/// leaf: the pods are not islands, so their domains are one class that cannot be folded once. The
/// per-claim view lists the class's instances and says so (RT-ARCH-1043).
fn stage_open_pods(pods: usize) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (name, target) in [
        ("devices", "libraries/devices"),
        ("topologies", "libraries/topologies"),
        ("illustrative.json", "specifications/illustrative.json"),
    ] {
        std::os::unix::fs::symlink(root().join(target), dir.path().join(name)).unwrap();
    }
    std::fs::write(
        dir.path().join("design.v"),
        format!(
            "module pod(inout wire up);\n\
             wire n;\n\
             rt_server s(.uplink(n));\n\
             rt_fiber #(.LENGTH_MM(1000)) c(.a(n),.b(up));\n\
             endmodule\n\
             module design;\n\
             wire [15:0] lp;\n\
             rt_leaf16 leaf(.p(lp));\n\
             genvar i;\n\
             generate for (i = 0; i < {pods}; i = i + 1) begin : pods\n\
             pod p(.up(lp[i]));\n\
             end endgenerate\n\
             endmodule\n"
        ),
    )
    .unwrap();
    std::fs::write(
        dir.path().join("constraints.tcl"),
        "current_block pod {\n\
         create_network_domain fabric\n\
         set_property RT_REACHABILITY_TERMINALS [get_pins s/uplink] [get_domains fabric]\n\
         set_property RT_MAX_HOP_COUNT 8 [get_domains fabric]\n}\n",
    )
    .unwrap();
    let manifest = serde_json::json!({
        "format":"computwin.design.v1","top":"design","sources":["design.v"],
        "library_dirs":["devices","topologies"],
        "specifications": ["illustrative.json"], "constraints":["constraints.tcl"],
        "parameters":{}, "parameter_domains":{}, "objectives":[]
    });
    std::fs::write(dir.path().join("design.json"), manifest.to_string()).unwrap();
    dir
}

/// A class of domains whose declaring term lets a lane out is not read once: the representative
/// view lists its instances and the shim counter says so. (The skeleton does not model such pods
/// yet: their servers share an anchor and sit in different domains, RT-ARCH-1043 (d).)
#[test]
fn a_class_of_domains_whose_pods_are_not_islands_is_listed_and_counted() {
    use fabric_engine::build::domain_reps::RepClaims;
    let dir = stage_open_pods(4);
    let design = dir.path().join("design.v");
    compile_archived(&design).expect("the flat build accepts the design");
    let built = build(&design).unwrap();
    let cx = built.cx();
    let other = built.cx();
    let claims = cx.get::<RepClaims>(Whole).unwrap();
    assert_eq!(
        claims.domains.len(),
        4,
        "every instance of the class is listed"
    );
    assert_eq!(cx.claim_placement_listings(), 1);
    assert_eq!(other.claim_placement_listings(), 0);
}

/// Where the time of a class-wise stage goes as the pods grow (a measurement, printed).
#[test]
#[ignore = "measurement"]
fn timing_by_fact_over_pod_count() {
    use fabric_engine::build::{
        domain_reps::RepClaims, domains::Domains, hop_runs::HopRuns, latency_fold::LatencyFold,
        skeleton::Skeleton,
    };
    use std::time::Instant;
    for (m, p) in [(10usize, 10usize), (40, 40), (100, 100)] {
        let dir = stage_pods(m, p, 8);
        let built = build(&dir.path().join("design.v")).unwrap();
        let cx = built.cx();
        let t = Instant::now();
        let lap = |what: &str| {
            eprintln!("TIMING {}x{} {what}: {} ms", m, p, t.elapsed().as_millis());
        };
        cx.get::<Domains>(Whole).unwrap();
        lap("Domains");
        cx.get::<fabric_engine::build::paths::PathSigs>(Whole)
            .unwrap();
        lap("PathSigs");
        cx.get::<fabric_engine::build::flat_order::FlatVertexKey>(Whole)
            .unwrap();
        lap("FlatVertexKey");
        cx.get::<fabric_engine::build::internal::Enclosures>(Whole)
            .unwrap();
        lap("Enclosures");
        fabric_engine::build::terminal_ends::terminal_end_contexts(&cx).unwrap();
        lap("terminal_ends");
        for term in cx.ids().keys() {
            cx.get::<fabric_engine::build::internal::InternalTopology>(cx.internal_class(term))
                .unwrap();
            lap(&format!("InternalTopology {}", cx.ids().name(term)));
        }
        cx.get::<fabric_engine::build::hop_runs::Shapes>(Whole)
            .unwrap();
        lap("Shapes");
        cx.get::<fabric_engine::build::reach::BelowDevice>(Whole)
            .unwrap();
        lap("BelowDevice");
        cx.get::<RepClaims>(Whole).unwrap();
        lap("RepClaims");
        for term in cx.ids().keys() {
            cx.get::<HopRuns>(term).unwrap();
        }
        lap("HopRuns");
        cx.get::<Skeleton>(Whole).unwrap();
        lap("Skeleton");
        fabric_engine::build::hop_bound::first_failure(&cx, None).unwrap();
        lap("first_failure");
        cx.get::<LatencyFold>(Whole).unwrap();
        lap("LatencyFold");
    }
}

/// `mids` x 8 pods of two servers each, the 16 uplinks of a mid on the one leaf of the mid: a
/// pod's lanes leave the pod, but no lane leaves a mid, so the domains of the pods of one mid are
/// the class's instances inside one island and every mid is alike (RT-ARCH-1043).
fn stage_mids_sharing_a_leaf(mids: usize, hop_cap: u32) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (name, target) in [
        ("devices", "libraries/devices"),
        ("topologies", "libraries/topologies"),
        ("illustrative.json", "specifications/illustrative.json"),
    ] {
        std::os::unix::fs::symlink(root().join(target), dir.path().join(name)).unwrap();
    }
    std::fs::write(
        dir.path().join("design.v"),
        format!(
            "module pod(inout wire [1:0] up);\n\
             wire na, nb;\n\
             rt_server a(.uplink(na));\n\
             rt_server b(.uplink(nb));\n\
             rt_fiber #(.LENGTH_MM(1000)) ca(.a(na),.b(up[0]));\n\
             rt_fiber #(.LENGTH_MM(1500)) cb(.a(nb),.b(up[1]));\n\
             endmodule\n\
             module mid;\n\
             wire [15:0] lp;\n\
             rt_leaf16 leaf(.p(lp));\n\
             genvar j;\n\
             generate for (j = 0; j < 8; j = j + 1) begin : pods\n\
             pod p(.up(lp[2*j+1:2*j]));\n\
             end endgenerate\n\
             endmodule\n\
             module design;\n\
             genvar i;\n\
             generate for (i = 0; i < {mids}; i = i + 1) begin : mids\n\
             mid m();\n\
             end endgenerate\n\
             endmodule\n"
        ),
    )
    .unwrap();
    std::fs::write(
        dir.path().join("constraints.tcl"),
        format!(
            "current_block pod {{\n\
             create_network_domain fabric\n\
             set_property RT_REACHABILITY_TERMINALS [list {{*}}[get_pins a/uplink] {{*}}[get_pins b/uplink]] [get_domains fabric]\n\
             set_property RT_MAX_HOP_COUNT {hop_cap} [get_domains fabric]\n\
             set_property RT_MAX_LATENCY_PS 1000000 [get_domains fabric]\n}}\n"
        ),
    )
    .unwrap();
    let manifest = serde_json::json!({
        "format":"computwin.design.v1","top":"design","sources":["design.v"],
        "library_dirs":["devices","topologies"],
        "specifications": ["illustrative.json"], "constraints":["constraints.tcl"],
        "parameters":{}, "parameter_domains":{}, "objectives":[]
    });
    std::fs::write(dir.path().join("design.json"), manifest.to_string()).unwrap();
    dir
}

/// Pods that share a leaf with their neighbours are not islands, but their mid is: the class is
/// read for the pods of one mid, standing for all of them, and equal to flat. The work does not
/// grow with the mids, and the per-claim view is not built.
#[test]
fn a_class_whose_pods_share_a_leaf_inside_an_island_is_read_for_one_island() {
    use fabric_engine::build::{domain_reps::RepClaims, domains::Domains};
    let mut listed = Vec::new();
    for mids in [2usize, 6] {
        let dir = stage_mids_sharing_a_leaf(mids, 8);
        let design = dir.path().join("design.v");
        let built = build(&design).unwrap();
        let cx = built.cx();
        let claims = cx.get::<RepClaims>(Whole).unwrap();
        listed.push(claims.domains.len());
        let set = cx.get::<Domains>(Whole).unwrap();
        assert_eq!(
            set.classes.iter().map(|c| c.count).sum::<u128>(),
            8 * mids as u128
        );
        assert_eq!(
            claims.domain_weights.iter().sum::<u128>(),
            8 * mids as u128,
            "the instances read stand for every pod"
        );
        assert_eq!(
            cx.claim_placement_listings(),
            0,
            "the per-claim view was built"
        );
        let (_, counts) = compare("mids", &design);
        // The pods of one mid, each standing for the same pod of every mid.
        assert_eq!((counts.certified, counts.fallback), (8, 0), "{counts:?}");
        assert!(counts.results.iter().all(|r| r.instances == mids as u64));
    }
    assert_eq!(
        listed[0], listed[1],
        "the instances read grew with the mids: {listed:?}"
    );
    assert_eq!(listed[0], 8);
}

fn stage_two_open_pods() -> tempfile::TempDir {
    use std::fs;

    let source = tempfile::tempdir().unwrap();
    fs::copy(
        root().join("examples/designs/lane-shuffle-two-stage/components.v"),
        source.path().join("components.v"),
    )
    .unwrap();
    fs::copy(
        root().join("specifications/configured/lane-shuffle-two-stage.json"),
        source.path().join("specifications.json"),
    )
    .unwrap();
    fs::write(
        source.path().join("design.json"),
        r#"{
          "format":"computwin.design.v1", "top":"design",
          "sources":["design.v","components.v"],
          "specifications":["specifications.json"], "constraints":["constraints.tcl"]
        }"#,
    )
    .unwrap();
    fs::write(
        source.path().join("design.v"),
        r#"module pod(inout wire [1:0] up);
    ls_computer a(.nic(up[0]));
    ls_computer b(.nic(up[1]));
endmodule
module design;
    wire [1:0] short_up, long_up, short_down, near_down, far_down;
    wire [7:0] short_unused, near_unused, far_unused;
    pod a_short_pod(.up(short_up));
    pod long_pod(.up(long_up));
    ls_fiber #(.LENGTH_MM(1000)) short_a(.a(short_up[0]), .b(short_down[0]));
    ls_fiber #(.LENGTH_MM(1000)) short_b(.a(short_up[1]), .b(short_down[1]));
    ls_leaf short_leaf(.down(short_down), .up(short_unused));
    ls_fiber #(.LENGTH_MM(8000)) long_a(.a(long_up[0]), .b(near_down[0]));
    ls_fiber #(.LENGTH_MM(8000)) long_b(.a(long_up[1]), .b(far_down[1]));
    ls_fiber #(.LENGTH_MM(3000)) transit(.a(near_down[1]), .b(far_down[0]));
    ls_leaf near_leaf(.down(near_down), .up(near_unused));
    ls_leaf far_leaf(.down(far_down), .up(far_unused));
endmodule
"#,
    )
    .unwrap();
    source
}

#[test]
fn open_pod_bounds_follow_the_placed_path_after_detachment() {
    use fabric_engine::build::hop_bound::HopProof;
    use fabric_engine::{model_store, verilog};
    use fabric_model::{latency::LatencyState, optical::ConstraintMode};
    use std::fs;

    let source = stage_two_open_pods();
    let design = source.path().join("design.v");
    let write_bounds = |hops| {
        fs::write(
            source.path().join("constraints.tcl"),
            format!(
                r#"current_block pod {{
    create_network_domain fabric
    set_property RT_REACHABILITY_TERMINALS [list {{*}}[get_pins a/nic] {{*}}[get_pins b/nic]] [get_domains fabric]
    set_property RT_MAX_HOP_COUNT {hops} [get_domains fabric]
    set_property RT_MAX_LATENCY_PS 10000000 [get_domains fabric]
}}
"#
            ),
        )
        .unwrap();
    };
    let mode = ConstraintMode::Warn;
    for (cap, rejected, hops) in [(3, "a_short_pod", 4), (4, "long_pod", 7)] {
        write_bounds(cap);
        let flat = compile_archived_in(&design, mode).unwrap_err();
        let term = build_archived_terms_in(&design, mode).unwrap_err();
        let flat = format!("{flat:#}");
        assert_eq!(format!("{term:#}"), flat);
        assert!(
            flat.contains(&format!(
                "path {rejected}/a/nic0 -> {rejected}/b/nic0 is {hops} graph-edge hops, exceeding {cap}"
            )),
            "{flat}"
        );
    }

    write_bounds(7);
    let flat = compile_archived_in(&design, mode).unwrap();
    let term = build_archived_terms_in(&design, mode).unwrap();
    assert_eq!(
        term.checks.latency_bounds.as_ref(),
        Some(&flat.latency_bounds)
    );
    let archive = tempfile::tempdir().unwrap();
    let sealed =
        model_store::physical::build_archive(&design, archive.path(), mode, false).unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    let replay_seal =
        model_store::physical::rebuild_matching(&design, replay_dir.path(), mode, &sealed.seal)
            .unwrap();
    assert_eq!(
        (&replay_seal.model_id, &replay_seal.sha256),
        (&sealed.seal.model_id, &sealed.seal.sha256)
    );

    source.close().unwrap();
    assert!(!design.exists());
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    let pods: Vec<_> = saved.model.cells[&saved.model.root]
        .iter()
        .filter(|cell| cell.original_module == "pod")
        .collect();
    assert_eq!(pods.len(), 2);
    assert_eq!(pods[0].child, pods[1].child);
    let declaring_term = pods[0].child;

    let detached = saved.latency_bounds().unwrap().unwrap();
    assert_eq!(detached.domains.len(), 2, "one verdict per placed path");
    assert_eq!(detached, flat.latency_bounds);
    let scoped = saved
        .graph
        .term_fact(i64::from(declaring_term.0), "latency_bounds")
        .map(|t| serde_json::from_str::<fabric_model::latency::LatencyBounds>(t).unwrap())
        .expect("the declaring pod has a stored latency fact");
    assert_eq!(scoped, detached);
    assert!(saved
        .graph
        .term_fact(i64::from(saved.model.root.0), "latency_bounds")
        .is_none());
    assert_eq!(
        detached
            .domains
            .iter()
            .map(|d| (d.domain.as_str(), d.instances, d.worst_ps, d.state))
            .collect::<Vec<_>>(),
        [
            (
                "domain:a_short_pod%3Afabric",
                1,
                7_010_000,
                LatencyState::WithinBound
            ),
            (
                "domain:long_pod%3Afabric",
                1,
                14_095_000,
                LatencyState::OverBound
            ),
        ]
    );
    assert!(detached.domains.iter().all(|d| d.exact));

    let bounds = saved
        .graph
        .term_fact(i64::from(declaring_term.0), "hop_bounds")
        .map(|t| serde_json::from_str::<Vec<fabric_engine::build::hop_bound::HopFact>>(t).unwrap())
        .unwrap();
    assert_eq!(bounds.len(), 2, "one hop verdict per placed path");
    assert_eq!(
        bounds
            .iter()
            .map(|bound| (
                bound.scope.as_str(),
                bound.order,
                bound.max,
                bound.instances,
                bound.terminals
            ))
            .collect::<Vec<_>>(),
        [
            ("domain:a_short_pod%3Afabric", 0, 7, 1, 2),
            ("domain:long_pod%3Afabric", 1, 7, 1, 2)
        ]
    );
    assert_eq!(
        bounds[1].proof,
        HopProof::Measured {
            diameter: 7,
            endpoints: ["long_pod/a/nic0".into(), "long_pod/b/nic0".into()],
        }
    );
    assert!(saved
        .graph
        .term_fact(i64::from(saved.model.root.0), "hop_bounds")
        .is_none());
}

fn stage_two_pods_with_a_cell_scope() -> tempfile::TempDir {
    use std::fs;

    let source = stage_two_open_pods();
    let design = source.path().join("design.v");
    let text = fs::read_to_string(&design).unwrap();
    fs::write(
        &design,
        text.replace("module pod(", "module endpoints(").replace(
            "module design;",
            "module pod(inout wire [1:0] up); endpoints hosts(.up(up)); endmodule\nmodule design;",
        ),
    )
    .unwrap();
    source
}

#[test]
fn root_and_block_bounds_on_a_placed_cell_follow_the_flat_merge() {
    use fabric_engine::verilog;
    use fabric_model::optical::ConstraintMode;

    let source = stage_two_pods_with_a_cell_scope();
    let design = source.path().join("design.v");
    let mode = ConstraintMode::Warn;
    let write_caps = |block: &str, root: &str| {
        let script = format!(
            r#"current_block pod {{
    set_property RT_REACHABILITY_TERMINALS [list {{*}}[get_pins hosts/a/nic] {{*}}[get_pins hosts/b/nic]] [get_cells hosts]
    set_property RT_MAX_HOP_COUNT 7 [get_cells hosts]
    {block}
}}
{root}
"#
        );
        std::fs::write(source.path().join("constraints.tcl"), script).unwrap();
    };
    let local = "set_property RT_MAX_LATENCY_PS 10000000 [get_cells hosts]";
    let tighter = "set_property RT_MAX_LATENCY_PS 8000000 [get_cells {long_pod/hosts}]";
    write_caps(local, tighter);
    let flat = compile_archived_in(&design, mode).unwrap_err();
    let term = build_archived_terms_in(&design, mode).unwrap_err();
    let expected = format!("{flat:#}");
    assert!(
        expected.contains(concat!(
            "conflicting RT_MAX_LATENCY_PS on long_pod/hosts: ",
            "8000000 from constraints.tcl:6 (root) versus ",
            "10000000 from constraints.tcl:4 (block long_pod)"
        )),
        "{expected}"
    );
    assert_eq!(format!("{term:#}"), expected);

    for (block, root, caps) in [
        (
            local,
            "set_property RT_MAX_LATENCY_PS 10000000 [get_cells {long_pod/hosts}]".to_owned(),
            [10_000_000, 10_000_000],
        ),
        (
            "",
            format!("{tighter}\nset_property RT_MAX_LATENCY_PS 6500000 [get_cells {{a_short_pod/hosts}}]"),
            [6_500_000, 8_000_000],
        ),
    ] {
        write_caps(block, &root);
        let flat = compile_archived_in(&design, mode).unwrap();
        let term = build_archived_terms_in(&design, mode).unwrap();
        assert_eq!(term.checks.latency_bounds.as_ref(), Some(&flat.latency_bounds));
        let limits: Vec<_> = flat.latency_bounds.domains.iter()
            .map(|domain| (domain.domain.as_str(), domain.max_ps)).collect();
        assert_eq!(limits, [("a_short_pod/hosts", caps[0]), ("long_pod/hosts", caps[1])]);
    }
}

#[test]
fn cell_scoped_latency_stays_with_its_declaring_term() {
    use fabric_engine::{model_store, verilog};
    use fabric_model::optical::ConstraintMode;
    use std::fs;

    let source = stage_two_pods_with_a_cell_scope();
    let design = source.path().join("design.v");
    fs::write(
        source.path().join("constraints.tcl"),
        r#"current_block pod {
    set_property RT_REACHABILITY_TERMINALS [list {*}[get_pins hosts/a/nic] {*}[get_pins hosts/b/nic]] [get_cells hosts]
    set_property RT_MAX_HOP_COUNT 7 [get_cells hosts]
    set_property RT_MAX_LATENCY_PATH_SPREAD_PS 0 [get_cells hosts]
}
set_property RT_MAX_LATENCY_PS 8000000 [get_cells {long_pod/hosts}]
"#,
    )
    .unwrap();
    let mode = ConstraintMode::Warn;
    let flat = compile_archived_in(&design, mode).unwrap();
    let term = build_archived_terms_in(&design, mode).unwrap();
    assert_eq!(
        term.checks.latency_bounds.as_ref(),
        Some(&flat.latency_bounds)
    );
    let archive = tempfile::tempdir().unwrap();
    model_store::physical::build_archive(&design, archive.path(), mode, false).unwrap();
    source.close().unwrap();
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    let model = &saved.model;
    let declaring_term = model.cells[&model.root]
        .iter()
        .find(|cell| cell.name == "long_pod")
        .unwrap()
        .child;
    let target_term = model.cells[&declaring_term][0].child;
    let scoped = saved
        .graph
        .term_fact(i64::from(declaring_term.0), "latency_bounds")
        .map(|t| serde_json::from_str::<fabric_model::latency::LatencyBounds>(t).unwrap())
        .unwrap();
    assert_eq!(scoped, saved.latency_bounds().unwrap().unwrap());
    assert_eq!(scoped.domains.len(), 2);
    let long = scoped
        .domains
        .iter()
        .find(|d| d.domain == "long_pod/hosts")
        .unwrap();
    assert_eq!(long.max_ps, 8_000_000);
    assert!(long.origins.contains("constraints.tcl:6 RT_MAX_LATENCY_PS"));
    let short = scoped
        .domains
        .iter()
        .find(|d| d.domain == "a_short_pod/hosts")
        .unwrap();
    assert!(!short.bounded);
    assert!(saved
        .graph
        .term_fact(i64::from(target_term.0), "latency_bounds")
        .is_none());
    assert!(saved
        .graph
        .term_fact(i64::from(saved.model.root.0), "latency_bounds")
        .is_none());
}

#[test]
fn a_later_identical_export_checks_its_own_placed_net() {
    use fabric_engine::{
        build::{internal::universe_boundary_evidence, BuildCx},
        verilog::read_specifications,
    };

    for (three_chips, incompatible_connector, first_bad) in [
        (false, false, "later/p0"),
        (true, false, "first/p1"),
        (false, true, "first/p0"),
    ] {
        let fixture = stage_composite(three_chips);
        let design = fixture.path().join("design.v");
        let source = std::fs::read_to_string(&design).unwrap();
        // The parent repairs p0 in the first tray and leaves it split in the
        // later tray. With three chips the first tray still has an earlier
        // actual failure at p1, even though the isolated term encounters p0.
        let (source, placements) = if three_chips {
            (
                source
                    .replace("chip h0(.port(port[0]),", "chip h0(.port(port[1]),")
                    .replace("chip3 h1(.port(port[1]),", "chip3 h1(.port(port[2]),"),
                "wire a, b, x, y, z;
                 tray3 first(.port({b, a, a}));
                 tray3 later(.port({z, y, x}));",
            )
        } else {
            (
                source.replace(
                    ".port(port[0]), .peer(peer0)",
                    ".port(port[1]), .peer(peer0)",
                ),
                "wire shorted, separate0, separate1;
                 tray first(.port({shorted, shorted}));
                 tray later(.port({separate1, separate0}));",
            )
        };
        let (prefix, _) = source.rsplit_once("module design;").unwrap();
        std::fs::write(
            &design,
            format!(
                "{prefix}
module design;
{placements}
endmodule
"
            ),
        )
        .unwrap();
        std::fs::write(fixture.path().join("constraints.tcl"), "").unwrap();

        if incompatible_connector {
            let path = fixture.path().join("devices.json");
            let mut facts: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            let fixture_connectors =
                root().join("tests/fixtures/verilog/authored-copper/devices.json");
            let known: serde_json::Value =
                serde_json::from_slice(&std::fs::read(fixture_connectors).unwrap()).unwrap();
            let header = known["connectors"]
                .as_array()
                .unwrap()
                .iter()
                .find(|v| v["id"] == "Hdr2")
                .unwrap();
            facts["connectors"]
                .as_array_mut()
                .unwrap()
                .push(header.clone());
            let chip = facts["components"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|v| v["id"] == "composite.chip.v1")
                .unwrap();
            chip["terminals"][0]["connector"] = serde_json::json!("Hdr2");
            std::fs::write(path, facts.to_string()).unwrap();
        }

        let flat = compile_archived_in(&design, Default::default()).unwrap_err();
        let want = if incompatible_connector {
            "export first/p0 connector Jst3 disagrees with first/h0/port connector Hdr2".to_owned()
        } else {
            format!("export {first_bad} disagrees with HDL wiring")
        };
        assert_eq!(
            format!("{flat:#}")
                .lines()
                .last()
                .map(strip_internal_topology_scope),
            Some(want.as_str())
        );

        let project = Project::load(&design).unwrap();
        let (registry, _) = read_specifications(&project).unwrap();
        let blocks = elaborator()
            .elaborate_blocks(&project, &Default::default())
            .unwrap();
        let scoped = scoped_of(&project, &blocks).unwrap().unwrap();
        let cx = BuildCx::new(&blocks, &registry)
            .unwrap()
            .with_scoped(&scoped);
        let error = universe_boundary_evidence(&cx, cx.ids().root())
            .err()
            .unwrap();
        assert_eq!(format!("{error:#}").replace("RT_UNIVERSE/", ""), want);
        let error = build_archived_terms(&design).unwrap_err();
        let term = if three_chips { "tray3" } else { "tray" };
        assert_eq!(
            format!("{error:#}"),
            format!("{want} (internal topology of {term})")
        );
    }
}

#[test]
fn inherited_export_joins_reach_the_actual_physical_net_rejection() {
    for incompatible_mode in [false, true] {
        let fixture = stage_composite(false);
        let design = fixture.path().join("design.v");
        let original = std::fs::read_to_string(&design).unwrap();
        let source = original.replace(
            ".port(port[0]), .peer(peer0)",
            ".port(port[1]), .peer(peer0)",
        );
        let (prefix, _) = source.rsplit_once("module design;").unwrap();
        let (alternate, first) = if incompatible_mode {
            let (clean_prefix, _) = original.rsplit_once("module design;").unwrap();
            let marker = "(* rt_spec = \"composite.tray.v1\" *)";
            let module = &clean_prefix[clean_prefix.find(marker).unwrap()..];
            (
                module.replace("module tray(", "module zz_tray_ok("),
                "zz_tray_ok first(.port({b, a})); tray later(.port({c, c}));",
            )
        } else {
            (
                String::new(),
                "tray first(.port({a, a})); tray later(.port({b, b}));",
            )
        };
        std::fs::write(
            &design,
            format!(
                "{prefix}
{alternate}
module design;
wire a, b, c;
{first}
endmodule
"
            ),
        )
        .unwrap();
        std::fs::write(fixture.path().join("constraints.tcl"), "").unwrap();

        if incompatible_mode {
            let path = fixture.path().join("devices.json");
            let mut facts: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            let tray = facts["components"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|v| v["id"] == "composite.tray.v1")
                .unwrap();
            tray["modes"][0]["rate_bps"]["literal"] = serde_json::json!(10_000_000);
            std::fs::write(path, facts.to_string()).unwrap();
        }
        let flat = compile_archived_in(&design, Default::default()).unwrap_err();
        let terms = build_archived_terms(&design).unwrap_err();
        let want = if incompatible_mode {
            "export first/p0 has incompatible protocol mode"
        } else {
            "bare device-interface net requires an explicit physical realization policy"
        };
        assert_eq!(
            format!("{flat:#}")
                .lines()
                .last()
                .map(strip_internal_topology_scope),
            Some(want)
        );
        assert!(format!("{terms:#}").contains(want), "{terms:#}");
    }
}

#[test]
fn inherited_board_clock_exports_match_the_independent_owned_topology() {
    use fabric_engine::{build::expand::expand_rows, model_store};
    for joined in [true, false] {
        let original = root().join("examples/designs/site-to-die");
        let fixture = tempfile::tempdir().unwrap();
        let dir = fixture.path();
        std::fs::copy(original.join("package.json"), dir.join("package.json")).unwrap();
        std::fs::copy(original.join("rtl/st_core.v"), dir.join("core.v")).unwrap();
        let data: serde_json::Value =
            serde_json::from_slice(&std::fs::read(original.join("site-and-network.json")).unwrap())
                .unwrap();
        let mut board = data["components"]
            .as_array()
            .unwrap()
            .iter()
            .find(|spec| spec["id"] == "site-to-die.board.v1")
            .unwrap()
            .clone();
        board["interfaces"] = serde_json::json!({});
        board["terminals"] = serde_json::json!([]);
        let pkg: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join("package.json")).unwrap()).unwrap();
        let pkg = &pkg["components"][0];
        board["modes"] = pkg["modes"].clone();
        for name in ["rst_n", "rx", "tx", "tck", "tms", "tdi", "tdo", "vdd"] {
            let mut interface = pkg["interfaces"][name].clone();
            let pin = interface["binding"]["terminals"][0].as_str().unwrap();
            let mut terminal = pkg["terminals"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["id"] == pin)
                .unwrap()
                .clone();
            terminal["id"] = name.into();
            terminal["export"] = serde_json::json!({"instance":["pkg"],"interface":name,"bit":0});
            interface["binding"]["terminals"][0] = name.into();
            board["interfaces"][name] = interface;
            board["terminals"].as_array_mut().unwrap().push(terminal);
        }
        for (port, selector) in [
            ("clk_aux", serde_json::json!(["pkg", "die"])),
            ("ball_clk", serde_json::json!(["pkg"])),
        ] {
            board["interfaces"][port] = serde_json::json!({"direction":"inout","granularity":"pin","binding":{"kind":"fixed","terminals":[port]}});
            board["terminals"].as_array_mut().unwrap().push(serde_json::json!({
            "id":port,"modes":["clock"],"export":{"instance":selector,"interface":"clk","bit":0}
        }));
        }
        std::fs::write(
            dir.join("board.json"),
            serde_json::json!({
                "format":"computwin.specifications.v1", "components":[board]
            })
            .to_string(),
        )
        .unwrap();
        let manifest = serde_json::json!({
            "format":"computwin.design.v1", "top":"design", "sources":["design.v","core.v"],
            "library_dirs":[], "specifications":["board.json","package.json"],
            "constraints":[], "parameters":{}, "parameter_domains":{}, "objectives":[]
        });
        std::fs::write(dir.join("design.json"), manifest.to_string()).unwrap();
        let hdl = std::fs::read_to_string(original.join("die-rtl/design.v")).unwrap();
        let (prefix, _) = hdl.rsplit_once("module design;").unwrap();
        let design = dir.join("design.v");
        let later_input = if joined { "later_clk" } else { "open_clk" };
        std::fs::write(&design, format!(
        "{prefix}\n(* rt_spec = \"site-to-die.board.v1\" *)\n
         module alias_board(inout wire clk_aux, ball_clk, rst_n, rx, tx, tck, tms, tdi, tdo, input wire vdd);
             st_package pkg(.clk(ball_clk), .rst_n(rst_n), .rx(rx), .tx(tx),
                 .tck(tck), .tms(tms), .tdi(tdi), .tdo(tdo), .vdd(vdd));
         endmodule
         module design;
           wire first_clk, later_clk, open_clk;
           wire [1:0] rst_n, rx, tx, tck, tms, tdi, tdo, vdd;
           alias_board first(.clk_aux(first_clk), .ball_clk(first_clk),
              .rst_n(rst_n[0]), .rx(rx[0]), .tx(tx[0]), .tck(tck[0]),
              .tms(tms[0]), .tdi(tdi[0]), .tdo(tdo[0]), .vdd(vdd[0]));
           alias_board later(.clk_aux({later_input}), .ball_clk(later_clk),
              .rst_n(rst_n[1]), .rx(rx[1]), .tx(tx[1]), .tck(tck[1]),
              .tms(tms[1]), .tdi(tdi[1]), .tdo(tdo[1]), .vdd(vdd[1]));
         endmodule\n"
    )).unwrap();
        let independent = compile_archived_in(&design, Default::default());
        let ordinary = build_archived_terms(&design);
        if joined {
            let independent = independent.unwrap().fabric;
            assert_eq!(
                independent
                    .internal_topology
                    .as_ref()
                    .unwrap()
                    .instances
                    .len(),
                2
            );
            let _ordinary = ordinary.unwrap();
            let seal_dir = tempfile::tempdir().unwrap();
            model_store::physical::build_archive(
                &design,
                seal_dir.path(),
                Default::default(),
                false,
            )
            .unwrap();
            drop(fixture);
            let (_, db) = model_store::physical::open_archive(seal_dir.path()).unwrap();
            let stored = model_store::physical::load_primary(&db).unwrap().model;
            let saved = expand_rows(&stored).unwrap();
            assert_eq!(
                serde_json::to_value(&saved.internal_topology).unwrap(),
                serde_json::to_value(&independent.internal_topology).unwrap(),
            );
            assert_eq!(
                serde_json::to_value(&saved.connections).unwrap(),
                serde_json::to_value(&independent.connections).unwrap(),
            );
        } else {
            let independent = independent.unwrap_err();
            let ordinary = ordinary.unwrap_err();
            let want = "export later/clk_aux disagrees with HDL wiring";
            assert_eq!(
                format!("{independent:#}")
                    .lines()
                    .last()
                    .map(strip_internal_topology_scope),
                Some(want)
            );
            assert_eq!(
                format!("{ordinary:#}"),
                format!("{want} (internal topology of alias_board)")
            );
        }
    }
}

#[test]
fn same_type_boards_keep_distinct_inherited_trace_contacts_after_reopen() {
    for through_parent in [false, true] {
        check_distinct_inherited_trace_contacts(through_parent);
    }
}

fn stage_inherited_trace_contacts(
    dir: &Path,
    through_parent: bool,
) -> (&'static str, &'static str) {
    let original = root().join("examples/designs/site-to-die");
    std::fs::copy(original.join("package.json"), dir.join("package.json")).unwrap();
    std::fs::copy(original.join("rtl/st_core.v"), dir.join("core.v")).unwrap();
    let data: serde_json::Value =
        serde_json::from_slice(&std::fs::read(original.join("site-and-network.json")).unwrap())
            .unwrap();
    let mut board = data["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|spec| spec["id"] == "site-to-die.board.v1")
        .unwrap()
        .clone();
    board["interfaces"] = serde_json::json!({});
    board["terminals"] = serde_json::json!([]);
    // The illustrative JTAG path is an explicit two-ended internal link.
    // Declare the selectable connections at the link interface, so the
    // parent closure is not interpreted as bare pin-to-pin wiring.
    let mut pkg: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("package.json")).unwrap()).unwrap();
    for part in pkg["components"].as_array_mut().unwrap() {
        for pin in ["tck", "tms"] {
            part["interfaces"][pin]["granularity"] = "link".into();
        }
    }
    std::fs::write(dir.join("package.json"), pkg.to_string()).unwrap();
    let pkg = &pkg["components"][0];
    board["modes"] = pkg["modes"].clone();
    for name in ["rst_n", "rx", "tx", "tck", "tms", "tdi", "tdo", "vdd"] {
        let mut interface = pkg["interfaces"][name].clone();
        let pin = interface["binding"]["terminals"][0].as_str().unwrap();
        let mut terminal = pkg["terminals"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == pin)
            .unwrap()
            .clone();
        terminal["id"] = name.into();
        terminal["export"] = serde_json::json!({"instance":["pkg"],"interface":name,"bit":0});
        interface["binding"]["terminals"][0] = name.into();
        board["interfaces"][name] = interface;
        board["terminals"].as_array_mut().unwrap().push(terminal);
    }
    for (port, selector) in [
        ("clk_aux", serde_json::json!(["pkg", "die"])),
        ("ball_clk", serde_json::json!(["pkg"])),
    ] {
        board["interfaces"][port] = serde_json::json!({"direction":"inout","granularity":"pin","binding":{"kind":"fixed","terminals":[port]}});
        board["terminals"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "id":port,"modes":["clock"],"export":{"instance":selector,"interface":"clk","bit":0}
            }));
    }
    board["interfaces"]["link_peer"] = serde_json::json!({"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["link_peer"]}});
    board["terminals"].as_array_mut().unwrap().push(serde_json::json!({
        "id":"link_peer","modes":["jtag"],"export":{"instance":["trace"],"interface":"b","bit":0}
    }));
    let recovery: serde_json::Value =
        serde_json::from_slice(&std::fs::read(original.join("recovery.json")).unwrap()).unwrap();
    let trace = recovery["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|spec| spec["id"] == "site-to-die.trace-jtag.v1")
        .unwrap()
        .clone();
    std::fs::write(
        dir.join("board.json"),
        serde_json::json!({
            "format":"computwin.specifications.v1", "components":[board,trace]
        })
        .to_string(),
    )
    .unwrap();
    let manifest = serde_json::json!({
        "format":"computwin.design.v1", "top":"design", "sources":["design.v","core.v"],
        "library_dirs":[], "specifications":["board.json","package.json"],
        "constraints":[], "parameters":{}, "parameter_domains":{}, "objectives":[]
    });
    std::fs::write(dir.join("design.json"), manifest.to_string()).unwrap();
    let hdl = std::fs::read_to_string(original.join("die-rtl/design.v")).unwrap();
    let (prefix, _) = hdl.rsplit_once("module design;").unwrap();
    let design = dir.join("design.v");
    let (board_module, first, later) = if through_parent {
        ("board_slot", "first/board", "later/board")
    } else {
        ("alias_board", "first", "later")
    };
    std::fs::write(&design, format!(
        "{prefix}\n
         (* blackbox, rt_spec = \"site-to-die.trace-jtag.v1\" *)
         module st_trace_jtag(inout wire a, b); endmodule
         (* rt_spec = \"site-to-die.board.v1\" *)
         module alias_board(inout wire clk_aux, ball_clk, rst_n, rx, tx, tck, tms, tdi, tdo, link_peer, input wire vdd);
             st_trace_jtag trace(.a(tdi), .b(link_peer));
             st_package pkg(.clk(ball_clk), .rst_n(rst_n), .rx(rx), .tx(tx),
                 .tck(tck), .tms(tms), .tdi(tdi), .tdo(tdo), .vdd(vdd));
         endmodule
         module board_slot(inout wire clk_aux, ball_clk, rst_n, rx, tx, tck, tms, tdi, tdo, link_peer, input wire vdd);
             alias_board board(.clk_aux(clk_aux), .ball_clk(ball_clk),
                 .rst_n(rst_n), .rx(rx), .tx(tx), .tck(tck), .tms(tms),
                 .tdi(tdi), .tdo(tdo), .vdd(vdd), .link_peer(link_peer));
         endmodule
         module design;
           wire first_clk, later_clk, open_peer;
           wire [1:0] rst_n, rx, tx, tck, tms, tdi, tdo, vdd;
           {board_module} first(.clk_aux(first_clk), .ball_clk(first_clk),
              .rst_n(rst_n[0]), .rx(rx[0]), .tx(tx[0]), .tck(tck[0]),
              .tms(tms[0]), .tdi(tdi[0]), .tdo(tdo[0]), .vdd(vdd[0]), .link_peer(tck[0]));
           {board_module} later(.clk_aux(later_clk), .ball_clk(later_clk),
              .rst_n(rst_n[1]), .rx(rx[1]), .tx(tx[1]), .tck(tck[1]),
              .tms(tms[1]), .tdi(tdi[1]), .tdo(tdo[1]), .vdd(vdd[1]), .link_peer(tms[1]));
         endmodule\n"
    )).unwrap();
    (first, later)
}

fn repeated_board_boundary_source(
    authored: &str,
    through_parent: bool,
    copies: usize,
    peer: &str,
    clock: &str,
) -> String {
    let (prefix, _) = authored.rsplit_once("module design;").unwrap();
    let module = if through_parent {
        "board_slot"
    } else {
        "alias_board"
    };
    format!(
        "{prefix}\nmodule design;\nwire [{n}:0] clk, rst_n, rx, tx, tdi, tdo, vdd;\n\
         wire [{m}:0] chosen;\n\
         genvar i; for (i = 0; i < {copies}; i = i + 1) begin : places\n\
           {module} slot(.clk_aux({clock}), .ball_clk(clk[i]),\n\
             .rst_n(rst_n[i]), .rx(rx[i]), .tx(tx[i]),\n\
             .tck(chosen[2*i+(i%2)]), .tms(chosen[2*i+(1-i%2)]),\n\
             .tdi(tdi[i]), .tdo(tdo[i]), .vdd(vdd[i]),\n\
             .link_peer({peer}));\nend\nendmodule\n",
        n = copies - 1,
        m = 2 * copies - 1,
    )
}

#[test]
fn ordinary_bare_owner_uses_the_actual_child_board_partitions() {
    use fabric_engine::{
        build::{
            expand::expand_rows,
            internal::{topology_for_owners, InternalTopology},
        },
        model_store,
    };

    let mut work = Vec::new();
    for through_parent in [false, true] {
        for copies in [4, 8] {
            let fixture = tempfile::tempdir().unwrap();
            stage_inherited_trace_contacts(fixture.path(), through_parent);
            let hdl = fixture.path().join("design.v");
            let project = fixture.path().join("design.json");
            let authored = std::fs::read_to_string(&hdl).unwrap();
            let source = repeated_board_boundary_source(
                &authored,
                through_parent,
                copies,
                "chosen[2*i]",
                "clk[i]",
            );
            std::fs::write(&hdl, source).unwrap();
            let independent = compile_archived_in(&project, Default::default())
                .unwrap()
                .fabric;
            let expected = serde_json::to_value(independent.internal_topology).unwrap();
            assert_eq!(expected["instances"].as_array().unwrap().len(), copies);

            let checked = build(&project).unwrap();
            let cx = checked.cx();
            let (model, _, _) = term_lower_with_report(&cx).unwrap();
            let variants = &model.contexts.terms[cx
                .ids()
                .keys()
                .find(|term| cx.ids().name(*term) == "alias_board")
                .unwrap()
                .0 as usize];
            assert_eq!(variants.len(), 2);
            assert_eq!(variants[0].weight, (copies / 2) as u128);
            assert_eq!(variants[1].weight, (copies / 2) as u128);
            assert_ne!(variants[0].fact_texts, variants[1].fact_texts);
            let class = cx.internal_class(cx.ids().root());
            let owner = topology_for_owners(&cx, class).unwrap().unwrap();
            assert!(owner.owned.is_empty());
            let computes = || cx.counters()["InternalTopology"].computes;
            let before = computes();
            let whole = cx.get::<InternalTopology>(class).unwrap();
            assert_eq!(
                whole.universe_subtree_visits,
                1 + copies * if through_parent { 3 } else { 2 }
            );
            assert_eq!(
                whole
                    .islands
                    .as_ref()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .islands
                    .len(),
                8 * copies
            );
            work.push((owner.universe_subtree_visits, computes() - before));
            assert_eq!(
                serde_json::to_value(expand_rows(&model).unwrap().internal_topology).unwrap(),
                expected
            );

            let _ordinary = build_archived_terms(&project).unwrap();
            let archive = tempfile::tempdir().unwrap();
            let sealed = model_store::physical::build_archive(
                &project,
                archive.path(),
                Default::default(),
                false,
            )
            .unwrap();
            eprintln!(
                "RT1047 board archive wrapped={through_parent} copies={copies} {}",
                String::from_utf8(sealed.seal.to_json().unwrap())
                    .unwrap()
                    .trim_end()
            );
            drop(fixture);
            let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
            let model = model_store::physical::load_primary(&db).unwrap().model;
            assert_eq!(
                serde_json::to_value(expand_rows(&model).unwrap().internal_topology).unwrap(),
                expected
            );
        }
    }
    eprintln!("RT1047 board owner visits and explicit complete requests={work:?}");
    assert_eq!(
        work,
        [(0, 1); 4],
        "ordinary owner rows must use the checked board contexts"
    );
}

#[test]
fn ordinary_crossed_board_link_names_the_actual_foreign_owner() {
    for copies in [4, 8] {
        let fixture = tempfile::tempdir().unwrap();
        stage_inherited_trace_contacts(fixture.path(), true);
        let hdl = fixture.path().join("design.v");
        let project = fixture.path().join("design.json");
        let authored = std::fs::read_to_string(&hdl).unwrap();
        let crossing = format!("chosen[2*((i+1)%{copies})]");
        let input = |peer: &str, clock: &str| {
            repeated_board_boundary_source(&authored, true, copies, peer, clock)
        };
        let missing = input("unused_peer[i]", "clk[i]").replace(
            "module design;",
            &format!("module design;\nwire [{}:0] unused_peer;", copies - 1),
        );
        for (source, independent, suffix) in [
            (
                input(&crossing, "clk[i]"),
                "internal link endpoint crosses physical ownership at places[1]/slot/board/pkg/die",
                "",
            ),
            (
                missing,
                "internal link places[0]/slot/board/trace/b needs exactly one endpoint, got 0",
                " (internal topology of alias_board)",
            ),
            (
                input("chosen[2*i]", "clk[(i==2)?0:i]"),
                "export places[2]/slot/board/clk_aux disagrees with HDL wiring",
                " (internal topology of alias_board)",
            ),
        ] {
            std::fs::write(&hdl, source).unwrap();
            let flat = compile_archived_in(&project, Default::default()).unwrap_err();
            assert_eq!(
                strip_internal_topology_scope(&format!("{flat:#}")),
                independent
            );
            let ordinary = build_archived_terms(&project).unwrap_err();
            assert_eq!(format!("{ordinary:#}"), format!("{independent}{suffix}"));
        }
    }
}

#[test]
fn saved_planes_replay_alongside_distinct_inherited_trace_contacts() {
    check_saved_planes_alongside_inherited_trace_contacts(false);
}

#[test]
fn a_routed_cable_into_an_inherited_context_cannot_use_the_separation_proof() {
    check_saved_planes_alongside_inherited_trace_contacts(true);
}

fn check_saved_planes_alongside_inherited_trace_contacts(connected: bool) {
    use fabric_engine::{model_store, term_graph, verilog, verilog_isolation};
    use fabric_model::normalized::Table;
    use std::fs;

    let source = tempfile::tempdir().unwrap();
    let dir = source.path();
    let (first, later) = stage_inherited_trace_contacts(dir, true);
    let packet = root().join("tests/fixtures/verilog/composite-switch");
    fs::copy(packet.join("devices.json"), dir.join("devices.json")).unwrap();
    let packet = fs::read_to_string(packet.join("design.v")).unwrap();
    let (packet, _) = packet.split_once("module design;").unwrap();
    let design = fs::read_to_string(dir.join("design.v")).unwrap();
    let (board, top) = design.split_once("module design;").unwrap();
    let mut design = format!(
        "{board}{packet}
        module near(inout wire p);
            wire inside;
            host node(.nic(inside));
            lead uplink(.a(inside), .b(p));
        endmodule
        module design;
            wire [1:0] a, b;
            near near_a0(.p(a[0]));
            near near_a1(.p(a[1]));
            near near_b0(.p(b[0]));
            near near_b1(.p(b[1]));
            tray far_a(.port(a));
            tray far_b(.port(b));
            {top}"
    );
    let mut rules = String::from(
        r#"foreach side {a b} {
    create_network_domain $side
    set_property RT_REACHABILITY_TERMINALS [get_pins -regexp [format {^near_%s[01]/node/nic$} $side]] [get_domains $side]
    set_property RT_PLANE_FROM_DOMAIN [get_domains $side] [create_plane $side]
}
set c [create_contract separated]
set_property RT_CONTRACT_PLANES [get_planes -glob {*}] $c
set_property RT_CONTRACT_DISJOINT {switch cable} $c
"#,
    );
    if connected {
        let reference = root().join("examples/designs/site-to-die/site-and-network.json");
        let reference: serde_json::Value =
            serde_json::from_slice(&fs::read(reference).unwrap()).unwrap();
        let devices = dir.join("devices.json");
        let mut catalog: serde_json::Value =
            serde_json::from_slice(&fs::read(&devices).unwrap()).unwrap();
        catalog["components"].as_array_mut().unwrap().extend(
            reference["components"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|row| {
                    matches!(
                        row["id"].as_str(),
                        Some("site-to-die.tor.v1" | "site-to-die.fiber.v1")
                    )
                })
                .cloned(),
        );
        fs::write(devices, catalog.to_string()).unwrap();
        // The same receive terminal is selected through each exported interface.
        for name in ["board.json", "package.json"] {
            let path = dir.join(name);
            let mut catalog: serde_json::Value =
                serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            for row in catalog["components"].as_array_mut().unwrap() {
                if let Some(rx) = row["interfaces"].get_mut("rx") {
                    rx["granularity"] = "link".into();
                }
            }
            fs::write(path, catalog.to_string()).unwrap();
        }
        design = design.replace(
            "module design;",
            r#"(* blackbox, rt_spec = "site-to-die.tor.v1" *)
module st_tor(inout wire [2:0] p, input wire ac); endmodule
(* blackbox, rt_spec = "site-to-die.fiber.v1" *)
module st_fiber #(parameter LENGTH_MM = 2000)(inout wire a, b); endmodule
module design;
    wire [2:0] eth;
    wire ac;
    st_tor packet_peer(.p(eth), .ac(ac));
    st_fiber meets_board(.a(eth[0]), .b(rx[0]));"#,
        );
        rules.push_str("create_network_domain board_network\nset_property RT_REACHABILITY_TERMINALS [get_pins first/board/rx] [get_domains board_network]\n");
    }
    fs::write(dir.join("design.v"), design).unwrap();
    fs::write(dir.join("planes.tcl"), rules).unwrap();
    let manifest = dir.join("design.json");
    let mut input: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    input["specifications"]
        .as_array_mut()
        .unwrap()
        .push("devices.json".into());
    input["constraints"] = serde_json::json!(["planes.tcl"]);
    fs::write(&manifest, input.to_string()).unwrap();
    let independent = compile_archived_in(&manifest, Default::default()).unwrap();
    let topology = independent.fabric.internal_topology.as_ref().unwrap();
    let reaches_board = topology
        .instances
        .iter()
        .find(|instance| instance.owner_path == first)
        .unwrap()
        .fabric_terminals
        .iter()
        .any(|end| end.component == "pkg/die" && end.port.as_deref() == Some("rx"));
    assert_eq!(reaches_board, connected);
    if connected {
        let route = independent
            .fabric
            .connections
            .iter()
            .find(|route| {
                route
                    .segment_cable_ids
                    .iter()
                    .any(|name| name == "meets_board")
            })
            .unwrap();
        assert_eq!(route.segment_cable_ids, ["meets_board"]);
        assert!(
            [&route.src_path, &route.dst_path]
                .iter()
                .any(|path| path.starts_with("first/board/")),
            "{route:?}"
        );
        assert!(
            [&route.src_path, &route.dst_path]
                .iter()
                .any(|path| path.starts_with("packet_peer/")),
            "{route:?}"
        );
    }
    let contacts: Vec<_> = topology
        .instances
        .iter()
        .filter_map(|instance| {
            let contact = instance
                .topology
                .links
                .iter()
                .find(|link| link.id == "trace/attachment/b")?;
            Some((
                instance.owner_path.as_str(),
                contact.to.component.as_str(),
                contact.to.port.as_deref(),
            ))
        })
        .collect();
    assert_eq!(
        contacts,
        [
            (first, "pkg/die", Some("tck")),
            (later, "pkg/die", Some("tms"))
        ]
    );
    let degree_oracle = if connected {
        None
    } else {
        use fabric_graph::{EdgeRelation, NodeType};

        let scope = fabric_engine::native_reachability_scope_contract(&independent.fabric).unwrap();
        let (flat, _artifact) =
            fabric_verify::generators::build_graph_from_def_with_scope(&independent.fabric, scope)
                .unwrap();
        let ports = flat
            .vertices()
            .filter(|vertex| {
                vertex.node_type() == NodeType::LeafPort
                    && flat.edges_of(vertex.id()).any(|(edge, _)| {
                        flat.edge_by_id(edge)
                            .is_some_and(|edge| edge.relation() == EdgeRelation::PhysicalCable)
                    })
            })
            .map(|vertex| (vertex.path().to_string(), flat.degree(vertex.index())))
            .collect::<Vec<_>>();
        assert_eq!(ports.len(), 4);
        Some(ports)
    };

    if !connected {
        assert!(independent.fabric.end_faces.is_empty());
    }
    let power_oracle = (!connected).then(|| {
        use fabric_model::conductors::TerminalDirection;
        use std::collections::BTreeMap;

        // Both boards expose the same unsupplied VDD input through their own package. A rated
        // input with a known load still has no P1 budget until a source delivers a voltage.
        let network = &independent.fabric.power_network;
        assert!(network.parts.values().all(|part| !part.conductor));
        let exports: BTreeMap<_, _> = network
            .terminals()
            .map(|(reference, terminal)| {
                assert_eq!(terminal.direction, TerminalDirection::Input);
                assert!(terminal.meets.is_none());
                assert!(terminal
                    .modes
                    .iter()
                    .any(|mode| mode.current_limit_ma.is_some()));
                (
                    reference.path(),
                    terminal.exports.as_ref().map(|target| target.path()),
                )
            })
            .collect();
        let expected_exports: BTreeMap<_, _> = [first, later]
            .into_iter()
            .flat_map(|owner| {
                let die = format!("{owner}/pkg/die");
                assert_eq!(
                    network.parts[&die].power.and_then(|power| power.milliwatts),
                    Some(13_500)
                );
                let package_pin = format!("{owner}/pkg/D1");
                let die_pin = format!("{die}/vdd");
                [
                    (format!("{owner}/vdd"), Some(package_pin.clone())),
                    (package_pin, Some(die_pin.clone())),
                    (die_pin, None),
                ]
            })
            .collect();
        assert_eq!(exports, expected_exports);
        let checks = fabric_validate::conductor_checks::conductor_checks(&independent.fabric)
            .into_iter()
            .filter(|check| check.check_name().starts_with('P'))
            .collect::<Vec<_>>();
        assert_eq!(
            checks
                .iter()
                .map(|check| (check.check_name(), check.passed))
                .collect::<Vec<_>>(),
            [
                ("P2:PowerLinkCompatibility", true),
                ("P3:PowerLoadSourced", true)
            ]
        );
        checks
    });
    let expected = independent.isolation_constraints;
    assert!(expected.findings.is_empty());
    assert_eq!(expected.contracts[0].pairs, 6);
    assert_eq!(expected.contracts[0].classes, 2);
    assert_eq!(
        *expected.contracts[0]
            .plane_switches
            .keys()
            .collect::<Vec<_>>(),
        ["far_a", "far_b"]
    );

    fs::write(&manifest, input.to_string()).unwrap();
    let expansions = model_store::flat_expansions_on_this_thread();
    let built = build_archived_terms(&manifest).unwrap();
    assert_eq!(built.facts.disclosures.plane_contracts, expected.contracts);
    assert_eq!(
        built.facts.disclosures.isolation_findings,
        expected.findings
    );
    assert_eq!(
        built.stored.model.variant_contexts.len(),
        if connected { 4 } else { 2 }
    );
    let first = built.stored.model.chain_of_path(first).unwrap();
    let later = built.stored.model.chain_of_path(later).unwrap();
    assert_ne!(
        built.stored.model.context_of_chain(&first),
        built.stored.model.context_of_chain(&later)
    );

    let archive = tempfile::tempdir().unwrap();
    build_test_archive(&manifest, archive.path(), Default::default()).unwrap();
    let expansions = model_store::flat_expansions_on_this_thread();
    source.close().unwrap();
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let mut reopened = model_store::physical::load_for_graph(&db).unwrap();
    let physical_rows =
        term_graph::local_graph::rows_with_logical_incidence(&reopened.model, &reopened.graph)
            .unwrap();
    let mut physical = term_graph::local_graph::LocalGraphs::from_owned_rows(
        physical_rows,
        i64::from(reopened.model.root.0),
    )
    .unwrap();
    assert_eq!(
        verilog_isolation::saved_inherited_switch_layout_holds(&reopened, &mut physical).unwrap(),
        !connected
    );
    if let Some(ports) = degree_oracle {
        let degrees = physical.cabled_switch_port_degrees().unwrap().unwrap();
        let mut expected = std::collections::BTreeMap::new();
        for (path, degree) in ports {
            let (owner, pin) = path.rsplit_once('/').unwrap();
            let term = physical.resolve_scope(owner).unwrap().term;
            let slot = physical.info[term]
                .iter()
                .position(|info| info.pin_name.as_deref() == Some(pin))
                .unwrap();
            let counts = expected
                .entry((term, slot as u32))
                .or_insert_with(std::collections::BTreeMap::new);
            *counts.entry(degree as u64).or_insert(0) += 1;
        }
        assert_eq!(degrees, expected);
    }

    assert!(fabric_engine::build::power_budget::saved_power_conductors_absent(&reopened).unwrap());
    let mates = fabric_engine::build::power_budget::saved_mating_checks(&reopened).unwrap();
    if connected {
        assert!(mates.is_none());
    } else {
        assert!(mates
            .expect("the closed external faces are held")
            .is_empty());
    }
    if let Some(expected_power) = power_oracle {
        let actual = fabric_engine::build::power_budget::saved_export_power_checks(&reopened)
            .unwrap()
            .expect("the exposed power owners have exact saved exports");
        assert_eq!(
            serde_json::to_value(actual).unwrap(),
            serde_json::to_value(expected_power).unwrap()
        );
    }
    let replay = verilog_isolation::compose_saved_contracts(&reopened).unwrap();
    assert_eq!(model_store::flat_expansions_on_this_thread(), expansions);
    if connected {
        assert_eq!(replay, None);
        return;
    }
    assert_eq!(replay, Some(expected));

    // Changing an effective internal link while retaining its original derived
    // graph must fail the independent derivation check.
    let (_, row) = reopened
        .model
        .rows
        .iter_mut()
        .find(|(key, _)| {
            key.table == Table::TopoInstances
                && reopened.model.variant_contexts.contains_key(&key.term)
        })
        .unwrap();
    let links = row["topology"]["links"].as_array_mut().unwrap();
    let index = links
        .iter()
        .position(|link| link["id"] == "trace/attachment/b")
        .unwrap();
    links.remove(index);
    let error = verilog_isolation::compose_saved_contracts(&reopened).unwrap_err();
    assert!(
        error.to_string().contains("differs from the derivation"),
        "{error:#}"
    );
    assert!(term_graph::hold_to_derivation(&reopened).is_err());
}

fn check_distinct_inherited_trace_contacts(through_parent: bool) {
    use fabric_engine::{build::expand::expand_rows, model_store};

    let fixture = tempfile::tempdir().unwrap();
    let dir = fixture.path();
    let (first, later) = stage_inherited_trace_contacts(dir, through_parent);
    let design = dir.join("design.v");
    let independent = compile_archived_in(&design, Default::default())
        .unwrap()
        .fabric;
    let view = independent.internal_topology.as_ref().unwrap();
    let attached: Vec<_> = view
        .instances
        .iter()
        .map(|instance| {
            let link = instance
                .topology
                .links
                .iter()
                .find(|link| link.id == "trace/attachment/b")
                .unwrap();
            (
                instance.owner_path.as_str(),
                link.to.component.as_str(),
                link.to.port.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        attached,
        [
            (first, "pkg/die", Some("tck")),
            (later, "pkg/die", Some("tms")),
        ]
    );

    let source = std::fs::read_to_string(&design).unwrap();
    std::fs::write(
        &design,
        source.replace(".link_peer(tms[1])", ".link_peer(open_peer)"),
    )
    .unwrap();
    let want = format!("internal link {later}/trace/b needs exactly one endpoint, got 0");
    let rejected = compile_archived_in(&design, Default::default()).unwrap_err();
    assert_eq!(
        format!("{rejected:#}")
            .lines()
            .last()
            .map(strip_internal_topology_scope),
        Some(want.as_str())
    );

    // Qualify the ordinary constructor with the original positive source before
    // comparing the placement-specific physical refusal below.
    std::fs::write(&design, &source).unwrap();
    let ordinary = build_archived_terms(&design).unwrap();
    let lowered = &ordinary.stored.model;
    assert!(lowered.placements.is_empty());
    let boards = lowered.cells_of(lowered.root);
    assert_eq!(boards.len(), 2);
    assert_eq!(boards[0].child, boards[1].child);
    let placed = boards[0].child;
    let board = if through_parent {
        lowered.cells_of(placed)[0].child
    } else {
        placed
    };
    let local_contexts = &lowered.contexts.terms[board.0 as usize];
    assert_eq!(local_contexts.len(), 2);
    assert!(local_contexts.iter().all(|context| context.weight == 1));

    use fabric_engine::build::internal::ContextTopologies;
    let authored = build(&design).unwrap();
    let cx = authored.cx();
    let (native, _, _) = term_lower_with_report(&cx).unwrap();
    for (here, saved) in native
        .cells_of(native.root)
        .iter()
        .zip(lowered.cells_of(lowered.root))
    {
        assert_eq!((&here.name, here.child), (&saved.name, saved.child));
    }
    assert_eq!(native.cells_of(native.root).len(), 2);
    let computes = || cx.counters()["ContextTopologies"].computes;
    let before = computes();
    let contexts = cx.get::<ContextTopologies>(board).unwrap();
    assert_eq!(
        computes(),
        before,
        "ordinary lowering must populate both contexts"
    );
    assert_eq!(contexts.len(), 2);
    let visits: Vec<_> = contexts
        .iter()
        .map(|value| value.universe_subtree_visits)
        .collect();

    let seal_dir = tempfile::tempdir().unwrap();
    let sealed =
        model_store::physical::build_archive(&design, seal_dir.path(), Default::default(), false)
            .unwrap();
    std::fs::write(
        &design,
        source.replace(".link_peer(tms[1])", ".link_peer(open_peer)"),
    )
    .unwrap();
    let rejected = build_archived_terms(&design).unwrap_err();
    assert!(format!("{rejected:#}").contains(&want), "{rejected:#}");

    // The valid first placement and identical source type do not make the
    // later placement's distinct inherited export equation valid.
    let wrong = source.replace(".clk_aux(later_clk)", ".clk_aux(open_peer)");
    assert_ne!(wrong, source);
    std::fs::write(&design, wrong).unwrap();
    let want = format!("export {later}/clk_aux disagrees with HDL wiring");
    let independent_error = compile_archived_in(&design, Default::default()).unwrap_err();
    let normalized_error = build_archived_terms(&design).unwrap_err();
    eprintln!("RT1047 inherited alias failure={normalized_error:#}");
    assert_eq!(
        format!("{independent_error:#}")
            .lines()
            .last()
            .map(strip_internal_topology_scope),
        Some(want.as_str())
    );
    assert_eq!(
        format!("{normalized_error:#}"),
        format!("{want} (internal topology of alias_board)")
    );
    drop(fixture);
    let (_, db) = model_store::physical::open_archive(seal_dir.path()).unwrap();
    let saved_store = model_store::physical::load_for_graph(&db).unwrap();
    let model = &saved_store.model;
    let saved_boards = model.cells_of(model.root);
    let saved_placed = saved_boards[0].child;
    let saved_board = if through_parent {
        model.cells_of(saved_placed)[0].child
    } else {
        saved_placed
    };
    if through_parent {
        let later_parent = model
            .variant_term_at("later")
            .expect("the wrapper selects a different child graph");
        assert_eq!(model.terms[&later_parent].variant_of, Some(saved_placed));
    }
    let mut variants = std::collections::BTreeSet::new();
    for (owner, pin) in [(first, "tck"), (later, "tms")] {
        let term = model.variant_term_at(owner).unwrap_or(saved_board);
        assert!(
            variants.insert(term),
            "{owner} reused the other board’s rows"
        );
        let trace = saved_store
            .graph
            .packed("tg_internal_link")
            .iter()
            .filter(|row| row.int("term").unwrap() == i64::from(term.0))
            .flat_map(|row| row.internal_link_items().unwrap())
            .find(|link| link.id == "trace/attachment/b")
            .unwrap();
        assert_eq!(trace.a, "trace/b");
        assert_eq!(trace.b, format!("pkg/die/{pin}"));
    }
    let saved = expand_rows(model).unwrap();
    assert_eq!(
        serde_json::to_value(&saved.internal_topology).unwrap(),
        serde_json::to_value(&independent.internal_topology).unwrap(),
    );
    assert_eq!(
        serde_json::to_value(&saved.connections).unwrap(),
        serde_json::to_value(&independent.connections).unwrap()
    );
    eprintln!(
        "RT1047_INHERITED_CONTEXTS wrapper={through_parent} visits={visits:?} model={} sha={}",
        sealed.seal.model_id, sealed.seal.sha256,
    );
    assert!(visits[0] > 0);
    assert_eq!(
        visits[1], 0,
        "the second real partition must reuse the same placed backbone"
    );
    let first_export_work = contexts[0].export_hierarchy_probes + contexts[0].shared_export_targets;
    let later_export_work = contexts[1].export_hierarchy_probes + contexts[1].shared_export_targets;
    eprintln!(
        "RT1047 inherited export checks={first_export_work},{later_export_work} changed_root_pairs={}",
        contexts[1].replayed_export_net_pairs
    );
    assert!(first_export_work > 0);
    assert_eq!(
        later_export_work, 0,
        "the second bound context reuses checked export maps"
    );
    assert!(contexts[1].replayed_export_net_pairs > 0);
    for context in contexts.iter() {
        eprintln!(
            "RT1047 bound board frames={:?} raw={} net_bytes={} components={}",
            context.reference_net_shapes,
            context.raw_attachment_rows,
            context.raw_attachment_storage_bytes,
            context.placed_component_storage_bytes
        );
    }
    assert!(
        contexts.iter().all(|topology| {
            topology.reference_net_shapes.is_some() && topology.placed_component_storage_bytes == 0
        }),
        "complete bound board contexts must read their physical bodies by reference"
    );
}

#[test]
fn site_owner_projection_reuses_checked_board_interiors() {
    use fabric_engine::build::{
        expand::expand_rows,
        internal::{topology_for_owners, InternalTopology},
        uncomposed,
    };
    use fabric_engine::model_store;

    let fixture = stage_checked_owner_reference();
    let source = fixture.path().join("design.json");
    let built = build(&source).unwrap();
    let independently_compiled = compile_archived_in(&source, Default::default())
        .unwrap()
        .fabric;
    let cx = built.cx();
    let (model, _, _) = term_lower_with_report(&cx).unwrap();
    let rack = cx
        .ids()
        .keys()
        .find(|&term| cx.ids().name(term) == "st_rack")
        .unwrap();
    let node = cx
        .ids()
        .keys()
        .find(|&term| cx.ids().name(term) == "st_node")
        .unwrap();
    let class = cx.internal_class(rack);
    let project = Project::load(&source).unwrap();
    uncomposed::checks(
        &cx,
        &project,
        built.scoped.as_ref().unwrap(),
        &model,
        model.placement_counts.values().copied().sum(),
        Default::default(),
    )
    .unwrap();
    let before = cx.counters()["InternalTopology"].computes;
    let represented = topology_for_owners(&cx, class).unwrap().unwrap();
    let board = topology_for_owners(&cx, cx.internal_class(node))
        .unwrap()
        .unwrap();
    let whole = cx.get::<InternalTopology>(class).unwrap();
    assert_eq!(cx.counters()["InternalTopology"].computes, before + 1);
    assert_eq!(
        serde_json::to_value(
            represented
                .owned
                .iter()
                .map(|r| r.payload().unwrap())
                .collect::<Vec<_>>()
        )
        .unwrap(),
        serde_json::to_value(
            whole
                .owned
                .iter()
                .map(|r| r.payload().unwrap())
                .collect::<Vec<_>>()
        )
        .unwrap(),
    );
    assert_eq!(represented.attachments, whole.attachments);
    assert_eq!(represented.logical_links, whole.logical_links);
    assert_eq!(represented.required, whole.required);
    assert_eq!(represented.chips, whole.chips);
    assert_eq!(cx.ids().block(node).placements, 4);
    assert_eq!(board.universe_subtree_visits, 3);
    assert_eq!(whole.universe_subtree_visits, 7);
    eprintln!(
        "rack owner subtree={} peers={} names={} whole subtree={} peers={} names={} existing topology facts={before}",
        represented.universe_subtree_visits, represented.raw_attachment_rows, represented.terminal_net_owner_keys,
        whole.universe_subtree_visits, whole.raw_attachment_rows, whole.terminal_net_owner_keys
    );

    let graph = expand_rows(&model).unwrap();
    assert_eq!(
        serde_json::to_value(&graph.internal_topology).unwrap(),
        serde_json::to_value(&independently_compiled.internal_topology).unwrap()
    );
    assert_eq!(
        serde_json::to_value(&graph.connections).unwrap(),
        serde_json::to_value(&independently_compiled.connections).unwrap(),
    );
    let _built = build_archived_terms(&source).unwrap();
    let dir = tempfile::tempdir().unwrap();
    model_store::physical::build_archive(&source, dir.path(), Default::default(), false).unwrap();
    let hdl = fixture.path().join("design.v");
    let current = std::fs::read_to_string(&hdl).unwrap();
    let cable = "st_cord node_cord(.a(pdu_out[n]), .b(node_ac));";
    assert_eq!(current.matches(cable).count(), 1);
    std::fs::write(&hdl, current.replace(cable, "assign node_ac = pdu_out[n];")).unwrap();
    let independent = compile_archived_in(&source, Default::default()).unwrap_err();
    let ordinary = build_archived_terms(&source).unwrap_err();
    let expected = "bare device-interface net requires an explicit physical realization policy";
    assert_eq!(format!("{independent:#}").lines().last(), Some(expected));
    assert_eq!(format!("{ordinary:#}"), expected);
    drop(fixture);
    let (_, db) = model_store::physical::open_archive(dir.path()).unwrap();
    let reopened = model_store::physical::load_primary(&db).unwrap().model;
    let saved = expand_rows(&reopened).unwrap();
    assert_eq!(
        serde_json::to_value(&saved.internal_topology).unwrap(),
        serde_json::to_value(&independently_compiled.internal_topology).unwrap()
    );
    assert_eq!(
        serde_json::to_value(&saved.connections).unwrap(),
        serde_json::to_value(&independently_compiled.connections).unwrap(),
    );
    assert_eq!(represented.universe_subtree_visits, 1);
}

fn stage_checked_owner_reference() -> tempfile::TempDir {
    let stock = root().join("examples/designs/site-to-die");
    let fixture = tempfile::tempdir().unwrap();
    for name in [
        "design.v",
        "design.json",
        "constraints.tcl",
        "connectors.json",
        "site-and-network.json",
        "package.json",
        "power.json",
        "recovery.json",
        "rtl/st_core.v",
        "vendor/st-package-pins.csv",
    ] {
        let target = fixture.path().join(name);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::copy(stock.join(name), target).unwrap();
    }
    fixture
}

#[test]
fn inherited_device_wiring_keeps_its_actual_containing_owner_open() {
    use fabric_engine::{
        build::{expand::expand_rows, internal::topology_for_owners},
        model_store,
    };

    let fixture = stage_checked_owner_reference();
    let design = fixture.path().join("design.v");
    let mut source = std::fs::read_to_string(&design).unwrap();
    for (before, after) in [
        ("module st_board(input wire p12v, inout wire nic, inout wire usb);",
         "module st_board(input wire p12v, inout wire nic, usb, trace_tck, die_tck);"),
        ("st_trace_jtag tck_trace(.a(tck), .b(ball_tck));",
         "st_trace_jtag tck_trace(.a(tck), .b(trace_tck));"),
        (".tck(ball_tck), .tms(ball_tms)", ".tck(die_tck), .tms(ball_tms)"),
        ("module st_node(input wire ac, inout wire nic, inout wire usb);",
         "module st_node(input wire ac, inout wire nic, usb, trace_tck, die_tck);"),
        ("st_board board(.p12v(p12v), .nic(nic), .usb(usb));",
         "st_board board(.p12v(p12v), .nic(nic), .usb(usb), .trace_tck(trace_tck), .die_tck(die_tck));"),
        ("wire node_ac, node_nic;", "wire node_ac, node_nic, inherited_tck;"),
        ("st_node node(.ac(node_ac), .nic(node_nic), .usb(usb[n]));",
         "st_node node(.ac(node_ac), .nic(node_nic), .usb(usb[n]), .trace_tck(inherited_tck), .die_tck(inherited_tck));"),
    ] {
        assert_eq!(source.matches(before).count(), 1, "{before}");
        source = source.replace(before, after);
    }
    std::fs::write(&design, source).unwrap();

    // The existing board trace and die contact are still the two endpoints.
    // The illustrative fixture brings them out as link interfaces so that the
    // explicit trace realizes the connection closed by the enclosing rack.
    let package = fixture.path().join("package.json");
    let mut specs: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&package).unwrap()).unwrap();
    let jtag = specs["components"][0]["modes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|mode| mode["id"] == "jtag")
        .unwrap()
        .clone();
    for part in specs["components"].as_array_mut().unwrap() {
        part["interfaces"]["tck"]["granularity"] = "link".into();
    }
    std::fs::write(&package, specs.to_string()).unwrap();

    let site = fixture.path().join("site-and-network.json");
    let mut specs: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&site).unwrap()).unwrap();
    let children = specs["components"].as_array_mut().unwrap();
    for part in children {
        let exports = match part["id"].as_str() {
            Some("site-to-die.board.v1") => [("tck_trace", "b"), ("pkg", "tck")],
            Some("site-to-die.node.v1") => [("board", "die_tck"), ("board", "trace_tck")],
            _ => continue,
        };
        part["modes"].as_array_mut().unwrap().push(jtag.clone());
        for (terminal, (instance, interface)) in ["trace_tck", "die_tck"].into_iter().zip(exports) {
            part["interfaces"][terminal] = serde_json::json!({"direction":"inout","granularity":"link",
                "binding":{"kind":"fixed","terminals":[terminal]}});
            part["terminals"]
                .as_array_mut()
                .unwrap()
                .push(serde_json::json!({
                    "id":terminal,"modes":["jtag"],
                    "export":{"instance":[instance],"interface":interface,"bit":0}
                }));
        }
    }
    std::fs::write(&site, specs.to_string()).unwrap();

    let design = fixture.path().join("design.json");
    let independent = compile_archived_in(&design, Default::default())
        .unwrap()
        .fabric;
    let joined: Vec<_> = independent
        .internal_topology
        .as_ref()
        .unwrap()
        .instances
        .iter()
        .flat_map(|owner| {
            owner
                .topology
                .links
                .iter()
                .filter(|link| link.id.ends_with("/tck_trace/attachment/b"))
        })
        .collect();
    assert_eq!(joined.len(), 4);
    assert!(
        joined
            .iter()
            .all(|link| link.to.component == "board/pkg/die"
                && link.to.port.as_deref() == Some("tck"))
    );
    let authored = build(&design).unwrap();
    let cx = authored.cx();
    term_lower_with_report(&cx).unwrap();
    let rack = cx
        .ids()
        .keys()
        .find(|&term| cx.ids().name(term) == "st_rack")
        .unwrap();
    let owner = topology_for_owners(&cx, cx.internal_class(rack))
        .unwrap()
        .unwrap();
    assert_eq!(owner.universe_subtree_visits, 7);

    let _normalized = build_archived_terms(&design).unwrap();
    let detached = tempfile::tempdir().unwrap();
    model_store::physical::build_archive(&design, detached.path(), Default::default(), false)
        .unwrap();
    drop(fixture);
    let (_, db) = model_store::physical::open_archive(detached.path()).unwrap();
    let saved = expand_rows(&model_store::physical::load_primary(&db).unwrap().model).unwrap();
    assert_eq!(
        serde_json::to_value(&saved.internal_topology).unwrap(),
        serde_json::to_value(&independent.internal_topology).unwrap(),
    );
    assert_eq!(
        serde_json::to_value(&saved.connections).unwrap(),
        serde_json::to_value(&independent.connections).unwrap(),
    );
}

#[test]
fn repeated_closed_two_switch_owners_keep_complete_cut_totals_and_bounded_names() {
    use design_rows_law::{flat_rows, row_differences, word_rows};
    use fabric_engine::build::{design_rows::design_rows, term_lower};

    let dir = stage_pods(2, 6, 8);
    let design = dir.path().join("design.v");
    let source = std::fs::read_to_string(&design)
        .unwrap()
        .replace(".a(nb),.b(p[1])", ".a(nb),.b(q[0])")
        .replacen(
            "endmodule",
            "wire [15:0] q; rt_leaf16 other(.p(q));\n\
             rt_fiber #(.LENGTH_MM(1000)) ct(.a(p[1]),.b(q[1]));\n\
             endmodule",
            1,
        );
    std::fs::write(&design, source).unwrap();

    let built = build(&design).unwrap();
    let preparation = built.cx();
    let model = term_lower(&preparation).unwrap();
    let cx = built.cx();
    let rows = design_rows(&cx, &model).unwrap();
    let expected = flat_rows(&built.flat).unwrap();
    for (id, worded) in word_rows(&rows) {
        let worded = worded.unwrap_or_else(|why| panic!("{id}: {why}"));
        let differences = row_differences(expected.get(id), worded.as_ref());
        assert!(differences.is_empty(), "{id}: {differences:?}");
    }
    let fabric_analysis::check_summary::BridgeSummary::Assessed(cuts) = rows.bridges.unwrap()
    else {
        panic!("each closed pod has a real fabric bridge");
    };
    assert_eq!(
        (cuts.fabric_total, cuts.losing_total, cuts.attachment_total),
        (12, 12, 24)
    );
    assert_eq!(cuts.fabric_sample_lost_pairs, vec![1; 10]);
    assert!(cuts
        .fabric_sample
        .iter()
        .all(|cable| cable.ends_with("/ct")));
    assert_eq!(cx.claim_placement_listings(), 0);
    assert!(!cx.counters().contains_key("SkeletonAll"));
}

/// A declared pod's members reach two switch ports outside its scope. The
/// independently checked distances and memberships hold whether each pod
/// has its own outside route or all pods use different ports on one switch.
#[test]
fn repeated_open_domains_only_probe_their_possible_member_scopes() {
    use fabric_engine::build::{domain_reps::RepClaims, domains::Domains, skeleton::Skeleton};
    use skeleton_law::check_skeleton;

    const COPIES: usize = 6;
    for shared in [false, true] {
        let source = if shared {
            stage_open_pods(COPIES)
        } else {
            stage_stated_outside_pods(COPIES, true)
        };
        let design = source.path().join("design.v");
        if shared {
            std::fs::write(
                &design,
                format!(
                    "module pod(inout wire [1:0] up);\n\
                     wire na, nb; rt_server a(.uplink(na)); rt_server b(.uplink(nb));\n\
                     rt_fiber #(.LENGTH_MM(1000)) ca(.a(na),.b(up[0]));\n\
                     rt_fiber #(.LENGTH_MM(1500)) cb(.a(nb),.b(up[1]));\n\
                     endmodule\n\
                     module design; wire [15:0] bus; genvar i,j;\n\
                     for (i = 0; i < {COPIES}; i = i + 1) begin : pods\n\
                         pod p(.up(bus[2*i+:2])); end\n\
                     rt_leaf16 leaf(.p(bus));\n\
                     endmodule\n"
                ),
            )
            .unwrap();
            std::fs::write(
                source.path().join("constraints.tcl"),
                "current_block pod {\n\
                 create_network_domain fabric\n\
                 set_property RT_REACHABILITY_TERMINALS [list {*}\
                     [get_pins a/uplink] {*}[get_pins b/uplink]] [get_domains fabric]\n\
                 set_property RT_MAX_HOP_COUNT 8 [get_domains fabric]\n\
                 set_property RT_MAX_LATENCY_PS 1000000 [get_domains fabric]\n}\n",
            )
            .unwrap();
        }

        let built = build(&design).unwrap();
        let cx = built.cx();
        let classes = cx.get::<Domains>(Whole).unwrap();
        assert_eq!(classes.classes.len(), 1);
        assert_eq!(classes.classes[0].count, COPIES as u128);
        let reps = cx.get::<RepClaims>(Whole).unwrap();
        assert_eq!(reps.domains.len(), COPIES);
        let skeleton = cx.get::<Skeleton>(Whole).unwrap();
        let compared = check_skeleton(&cx, &built.flat).unwrap();
        assert!(
            compared.compared && compared.weights_compared,
            "shared={shared}"
        );
        assert_eq!(compared.components, COPIES);
        assert_eq!(compared.terminals, (2 * COPIES) as u64);
        eprintln!(
            "shared={shared}: {} candidate checks for {} terminal sites",
            skeleton.stats.domain_candidate_checks, skeleton.stats.terminals
        );
        assert!(
            skeleton.stats.domain_candidate_checks <= 2 * skeleton.stats.terminals,
            "each member only needs to search matching scope prefixes, shared={shared}: {:?}",
            skeleton.stats,
        );
    }
}

#[test]
fn open_cell_domains_keep_named_members_in_shared_relative_order() {
    use fabric_engine::build::{domain_reps::RepClaims, domains::Members};

    let source = stage_two_pods_with_a_cell_scope();
    let design = source.path().join("design.v");
    std::fs::write(
        source.path().join("constraints.tcl"),
        r#"current_block pod {
    set_property RT_REACHABILITY_TERMINALS [list {*}[get_pins hosts/a/nic] {*}[get_pins hosts/b/nic]] [get_cells hosts]
    set_property RT_MAX_HOP_COUNT 7 [get_cells hosts]
    set_property RT_MAX_LATENCY_PS 20000000 [get_cells hosts]
}
"#,
    )
    .unwrap();
    let built = build(&design).unwrap();
    let cx = built.cx();
    let claims = cx.get::<RepClaims>(Whole).unwrap();
    assert_eq!(claims.domains.len(), 2);
    let expected = &built.flat.required_reachability_domains;
    assert_eq!(&claims.expand().unwrap(), expected);

    for (index, domain) in claims.domains.iter().enumerate() {
        let members = &expected[&domain.key];
        assert_eq!(claims.len(index), members.len() as u128);
        for (position, member) in members.iter().enumerate() {
            assert_eq!(claims.member_at(index, position as u128).unwrap(), *member);
            assert_eq!(
                claims.position(index, member).unwrap(),
                Some(position as u128)
            );
        }
        let peer = &claims.domains[1 - index].key;
        assert_eq!(claims.position(index, &expected[peer][0]).unwrap(), None);
    }
    let absolute_paths: usize = claims
        .domains
        .iter()
        .filter_map(|domain| match &domain.members {
            Members::Listed(members) => Some(members.len()),
            _ => None,
        })
        .sum();
    assert_eq!(
        absolute_paths, 0,
        "repeat placements cannot prebuild absolute scoped terminal paths"
    );

    let [short, long] = claims.domains.as_slice() else {
        panic!("the two placed cell scopes must remain separate");
    };
    let (Members::Scoped { relative: a, .. }, Members::Scoped { relative: b, .. }) =
        (&short.members, &long.members)
    else {
        panic!("placed cell scopes must keep their ordered relative members");
    };
    assert!(std::sync::Arc::ptr_eq(a, b));

    let constraints = source.path().join("constraints.tcl");
    let script = std::fs::read_to_string(&constraints).unwrap();
    std::fs::write(
        &constraints,
        script.replace("RT_MAX_HOP_COUNT 7", "RT_MAX_HOP_COUNT 4"),
    )
    .unwrap();
    let flat = compile_archived(&design).unwrap_err();
    let native = build_archived_terms(&design).unwrap_err();
    let expected = format!("{flat:#}");
    assert_eq!(format!("{native:#}"), expected);
    assert!(
        expected.contains(concat!(
            "path long_pod/hosts/a/nic0 -> long_pod/hosts/b/nic0 ",
            "is 7 graph-edge hops, exceeding 4",
        )),
        "{expected}"
    );
}

fn stage_stated_outside_pods(pods: usize, split_final: bool) -> tempfile::TempDir {
    let source = stage_two_open_pods();
    let design = source.path().join("design.v");
    let simple = pods - usize::from(split_final);
    let last = simple * 2;
    let special = if split_final {
        format!(
            "wire [1:0] left_down, right_down;
             wire [7:0] left_unused, right_unused;
             assign left_down[0] = bus[{last}];
             assign right_down[0] = bus[{after}];
             ls_leaf left(.down(left_down), .up(left_unused));
             ls_leaf right(.down(right_down), .up(right_unused));
             ls_fiber #(.LENGTH_MM(1000)) transit(.a(left_down[1]), .b(right_down[1]));",
            after = last + 1,
        )
    } else {
        String::new()
    };
    std::fs::write(
        &design,
        format!(
            "module pod(inout wire [1:0] up);
               wire na, nb; ls_computer a(.nic(na)); ls_computer b(.nic(nb));
               ls_fiber #(.LENGTH_MM(1000)) ca(.a(na),.b(up[0]));
               ls_fiber #(.LENGTH_MM(1500)) cb(.a(nb),.b(up[1]));
             endmodule
             module design; wire [{last_bit}:0] bus; genvar i,j;
               for (i = 0; i < {pods}; i = i + 1) begin : pods
                 pod p(.up(bus[2*i+:2])); end
               for (j = 0; j < {simple}; j = j + 1) begin : hubs
                 wire [7:0] unused;
                 ls_leaf leaf(.down(bus[2*j+:2]), .up(unused)); end
               {special}
             endmodule",
            last_bit = 2 * pods - 1,
        ),
    )
    .unwrap();
    std::fs::write(
        source.path().join("constraints.tcl"),
        "current_block pod {
            create_network_domain fabric
            set_property RT_REACHABILITY_TERMINALS [list {*}[get_pins a/nic] {*}[get_pins b/nic]] [get_domains fabric]
            set_property RT_MAX_HOP_COUNT 8 [get_domains fabric]
            set_property RT_MAX_LATENCY_PS 20000000 [get_domains fabric]
        }\n",
    )
    .unwrap();
    source
}

#[test]
fn repeated_externally_closed_domains_share_the_checked_path_and_reports() {
    use design_rows_law::{flat_rows, row_differences};
    use fabric_engine::build::{design_rows::ROW_IDS, domains::Domains};
    use fabric_engine::{model_store, verilog};

    const COPIES: usize = 6;
    let source = stage_stated_outside_pods(COPIES, false);
    let design = source.path().join("design.v");
    let built = build(&design).unwrap();
    let cx = built.cx();
    let set = cx.get::<Domains>(Whole).unwrap();
    assert_eq!(set.classes.len(), 1);
    assert_eq!(set.classes[0].count, COPIES as u128);

    let independent = compile_archived(&design).unwrap();
    let build = build_archived_terms(&design).unwrap();
    let actual = fabric_verify::design_validation::composed_design_report(
        &build.checks.design,
        &build.facts.disclosures,
    )
    .unwrap()
    .into_display_report()
    .unwrap();
    let expected = flat_rows(&built.flat).unwrap();
    for id in ROW_IDS {
        let worded = actual.checks().iter().find(|row| row.check_name() == id);
        let differences = row_differences(expected.get(id), worded);
        assert!(differences.is_empty(), "{id}: {differences:?}");
    }
    let latency = build.checks.latency_bounds.as_ref().unwrap();
    let [representative] = latency.domains.as_slice() else {
        panic!("one weighted latency verdict represents all outside groups");
    };
    assert!(representative.exact && representative.worst_ps > 0);
    assert_eq!(representative.instances, COPIES as u64);
    let expected = &independent.latency_bounds.domains;
    assert_eq!(expected.len(), COPIES);
    for (ordinal, domain) in expected.iter().enumerate() {
        let mut expanded = serde_json::to_value(representative).unwrap();
        expanded["instances"] = serde_json::Value::from(1u64);
        let expanded = serde_json::to_string(&expanded)
            .unwrap()
            .replace("pods%5B0%5D%2F", &format!("pods%5B{ordinal}%5D%2F"))
            .replace("pods[0]/", &format!("pods[{ordinal}]/"))
            .replace("hubs[0]/", &format!("hubs[{ordinal}]/"));
        assert_eq!(
            serde_json::from_str::<fabric_model::latency::LatencyDomain>(&expanded).unwrap(),
            *domain
        );
    }

    let archive = tempfile::tempdir().unwrap();
    let sealed = model_store::physical::build_archive(
        &design,
        archive.path(),
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )
    .unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    let replay_seal = model_store::physical::rebuild_matching(
        &design,
        replay_dir.path(),
        fabric_model::optical::ConstraintMode::Strict,
        &sealed.seal,
    )
    .unwrap();
    assert_eq!(
        (&replay_seal.model_id, &replay_seal.sha256),
        (&sealed.seal.model_id, &sealed.seal.sha256)
    );
    source.close().unwrap();
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    let owner = saved.model.cells[&saved.model.root]
        .iter()
        .find(|cell| cell.name == "pods[0]/p")
        .unwrap()
        .child;
    let owner_latency = saved
        .graph
        .term_fact(i64::from(owner.0), "latency_bounds")
        .map(|t| serde_json::from_str::<fabric_model::latency::LatencyBounds>(t).unwrap());
    assert_eq!(owner_latency.as_ref(), Some(latency));
    let hops = saved
        .graph
        .term_fact(i64::from(owner.0), "hop_bounds")
        .map(|t| serde_json::from_str::<Vec<fabric_engine::build::hop_bound::HopFact>>(t).unwrap())
        .unwrap();
    assert_eq!(hops.len(), 1);
    assert_eq!(hops[0].instances, COPIES as u128);
    assert_eq!(hops[0].context.representative, 0);
    assert_eq!(hops[0].context.stride, 1);
}

#[test]
fn an_unequal_outside_group_keeps_its_named_strict_failure() {
    use fabric_engine::verilog;

    let source = stage_stated_outside_pods(6, true);
    let design = source.path().join("design.v");
    let constraints = source.path().join("constraints.tcl");
    let script = std::fs::read_to_string(&constraints).unwrap();
    std::fs::write(
        &constraints,
        script.replace("RT_MAX_HOP_COUNT 8", "RT_MAX_HOP_COUNT 4"),
    )
    .unwrap();
    let flat = compile_archived(&design).unwrap_err();
    let native = build_archived_terms(&design).unwrap_err();
    let expected = format!("{flat:#}");
    assert_eq!(format!("{native:#}"), expected);
    assert!(
        expected.contains(concat!(
            "path pods[5]/p/a/nic0 -> pods[5]/p/b/nic0 ",
            "is 7 graph-edge hops, exceeding 4",
        )),
        "{expected}"
    );
}

#[test]
fn equivalent_outside_groups_keep_every_named_latency_warning() {
    use fabric_engine::verilog;
    use fabric_model::optical::ConstraintMode;

    let source = stage_stated_outside_pods(6, false);
    let design = source.path().join("design.v");
    let constraints = source.path().join("constraints.tcl");
    let script = std::fs::read_to_string(&constraints).unwrap();
    std::fs::write(
        &constraints,
        script.replace("RT_MAX_LATENCY_PS 20000000", "RT_MAX_LATENCY_PS 7000000"),
    )
    .unwrap();

    let flat = compile_archived(&design).unwrap_err();
    let native = build_archived_terms(&design).unwrap_err();
    let expected = format!("{flat:#}");
    assert_eq!(format!("{native:#}"), expected);
    assert!(
        expected.contains("pods[0]/p/a/nic0 -> pods[0]/p/b/nic0 takes 7012500 ps"),
        "{expected}"
    );

    let flat = compile_archived_in(&design, ConstraintMode::Warn).unwrap();
    let native = build_archived_terms_in(&design, ConstraintMode::Warn).unwrap();
    let bounds = native.checks.latency_bounds.as_ref().unwrap();
    assert_eq!(bounds, &flat.latency_bounds);
    assert_eq!(bounds.messages().len(), 6);
    assert!(bounds.domains.iter().all(|bound| bound.instances == 1));
}
#[test]
fn repeated_domains_share_only_their_actual_physical_support() {
    use design_rows_law::{flat_rows, row_differences};
    use fabric_engine::build::{
        design_rows::ROW_IDS,
        skeleton::{Skeleton, SkeletonAll},
    };
    use fabric_engine::{model_store, verilog};
    use skeleton_law::check_skeleton;

    let source = stage_open_pods(6);
    let design = source.path().join("design.v");
    std::fs::write(
        &design,
        r#"module pod(inout wire [1:0] up);
    wire na, nb; rt_server a(.uplink(na)); rt_server b(.uplink(nb));
    rt_fiber #(.LENGTH_MM(1000)) ca(.a(na),.b(up[0]));
    rt_fiber #(.LENGTH_MM(1500)) cb(.a(nb),.b(up[1]));
endmodule
module design;
    wire [15:0] left_ports, right_ports, spare_ports;
    rt_leaf16 left(.p(left_ports)), right(.p(right_ports)), spare(.p(spare_ports));
    rt_fiber #(.LENGTH_MM(2000)) trunk(.a(left_ports[15]),.b(right_ports[15]));
    genvar i;
    for (i = 0; i < 4; i = i + 1) begin : pods
        pod p(.up({right_ports[i], left_ports[i]}));
    end
    pod short_pod(.up(left_ports[7:6]));
    pod separate_pod(.up(spare_ports[7:6]));
endmodule
"#,
    )
    .unwrap();
    std::fs::write(
        source.path().join("constraints.tcl"),
        r#"current_block pod {
    create_network_domain fabric
    set_property RT_REACHABILITY_TERMINALS [list {*}[get_pins a/uplink] {*}[get_pins b/uplink]] [get_domains fabric]
    set_property RT_MAX_HOP_COUNT 8 [get_domains fabric]
}
"#,
    )
    .unwrap();
    let built = build(&design).unwrap();
    let cx = built.cx();
    let compared = check_skeleton(&cx, &built.flat).unwrap();
    assert!(compared.compared, "{compared:?}");
    assert_eq!(compared.components, 6);
    assert_eq!(compared.terminals, 12);

    let selected = cx.get::<Skeleton>(Whole).unwrap();
    let whole = cx.get::<SkeletonAll>(Whole).unwrap();
    assert!(std::sync::Arc::ptr_eq(&selected, &whole));
    let shared: Vec<_> = whole
        .components
        .iter()
        .filter(|c| c.hubs.len() == 2)
        .collect();
    let separate: Vec<_> = whole
        .components
        .iter()
        .filter(|c| c.hubs.len() == 1)
        .collect();
    assert_eq!((shared.len(), separate.len()), (5, 1));
    assert_eq!(shared[0].edges.len(), 1);
    assert!(separate[0].edges.is_empty());
    for scope in &shared[1..] {
        assert_eq!(scope.hubs, shared[0].hubs);
        assert_eq!(scope.edges, shared[0].edges);
        assert_eq!(scope.edge_chains, shared[0].edge_chains);
        assert_eq!(
            scope.hubs.as_ptr(),
            shared[0].hubs.as_ptr(),
            "physical support is held once when the complete set of reached hubs and edges is equal",
        );
        assert_eq!(scope.edges.as_ptr(), shared[0].edges.as_ptr());
        assert_eq!(scope.edge_chains.as_ptr(), shared[0].edge_chains.as_ptr());
    }

    let native = build_archived_terms(&design).unwrap();
    let expected = flat_rows(&built.flat).unwrap();
    let report = fabric_verify::design_validation::composed_design_report(
        &native.checks.design,
        &native.facts.disclosures,
    )
    .unwrap()
    .into_display_report()
    .unwrap();
    for id in ROW_IDS {
        let worded = report.checks().iter().find(|row| row.check_name() == id);
        let differences = row_differences(expected.get(id), worded);
        assert!(differences.is_empty(), "{id}: {differences:?}");
    }

    let archive = tempfile::tempdir().unwrap();
    let sealed = build_test_archive(&design, archive.path(), ConstraintMode::Strict).unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    let replay_seal = model_store::physical::rebuild_matching_with(
        &design,
        replay_dir.path(),
        ConstraintMode::Strict,
        &sealed.seal,
        physical::ArchiveHooks {
            allow_failed_graph_checks: true,
            allow_failed_conductor_checks: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        (&replay_seal.model_id, &replay_seal.sha256),
        (&sealed.seal.model_id, &sealed.seal.sha256)
    );

    let constraints = source.path().join("constraints.tcl");
    let script = std::fs::read_to_string(&constraints).unwrap();
    std::fs::write(
        &constraints,
        script.replace("RT_MAX_HOP_COUNT 8", "RT_MAX_HOP_COUNT 4"),
    )
    .unwrap();
    let flat = compile_archived(&design).unwrap_err();
    let actual = build_archived_terms(&design).unwrap_err();
    assert_eq!(format!("{actual:#}"), format!("{flat:#}"));
    assert!(format!("{flat:#}").contains(concat!(
        "path pods[0]/p/a/nic0 -> pods[0]/p/b/nic0 ",
        "is 7 graph-edge hops, exceeding 4",
    )));
    source.close().unwrap();
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let reopened = model_store::physical::load_primary(&db).unwrap();
    assert_eq!(
        reopened.checks,
        report
            .checks()
            .iter()
            .map(|r| serde_json::to_value(r).unwrap())
            .collect::<Vec<_>>()
    );
}

fn stage_unequal_repeated_outside_groups() -> tempfile::TempDir {
    let source = stage_stated_outside_pods(8, false);
    let design = source.path().join("design.v");
    let old = std::fs::read_to_string(&design).unwrap();
    let (pod, _) = old.split_once("module design;").unwrap();
    std::fs::write(
        &design,
        format!(
            r#"{pod}module design;
    wire [15:0] bus;
    genvar i;
    for (i = 0; i < 8; i = i + 1) begin : pods
        pod p(.up(bus[2*i+:2]));
    end
    for (i = 0; i < 4; i = i + 1) begin : near
        wire [7:0] unused;
        ls_leaf leaf(.down(bus[2*i+:2]),.up(unused));
    end
    for (i = 4; i < 8; i = i + 1) begin : far
        wire [1:0] left_down, right_down;
        wire [7:0] left_up, right_up;
        assign left_down[0] = bus[2*i];
        assign right_down[0] = bus[2*i+1];
        ls_leaf left(.down(left_down),.up(left_up));
        ls_leaf right(.down(right_down),.up(right_up));
        ls_fiber #(.LENGTH_MM(1000)) transit(.a(left_down[1]),.b(right_down[1]));
    end
endmodule
"#,
        ),
    )
    .unwrap();
    source
}

#[test]
fn unequal_outside_routes_share_each_repeated_wiring_context() {
    use design_rows_law::{flat_rows, row_differences};
    use fabric_engine::build::{design_rows::ROW_IDS, domains::Domains, hop_bound::HopProof};
    use fabric_engine::{model_store, verilog};

    let source = stage_unequal_repeated_outside_groups();
    let design = source.path().join("design.v");
    let built = build(&design).unwrap();
    let cx = built.cx();
    let set = cx.get::<Domains>(Whole).unwrap();
    assert_eq!(set.classes.len(), 1);
    assert_eq!(set.classes[0].count, 8);

    let independent = compile_archived(&design).unwrap();
    let expected = &independent.latency_bounds.domains;
    assert_eq!(expected.len(), 8);
    assert!(expected[0].worst_ps > 0);
    assert_eq!(
        (expected[0].worst_ps, expected[4].worst_ps),
        (7_012_500, 14_017_500)
    );
    assert!(expected[..4]
        .iter()
        .all(|row| row.worst_ps == expected[0].worst_ps));
    assert!(expected[4..]
        .iter()
        .all(|row| row.worst_ps == expected[4].worst_ps));

    let native = build_archived_terms(&design).unwrap();
    let actual = fabric_verify::design_validation::composed_design_report(
        &native.checks.design,
        &native.facts.disclosures,
    )
    .unwrap()
    .into_display_report()
    .unwrap();
    let report = flat_rows(&built.flat).unwrap();
    for id in ROW_IDS {
        let worded = actual.checks().iter().find(|row| row.check_name() == id);
        let differences = row_differences(report.get(id), worded);
        assert!(differences.is_empty(), "{id}: {differences:?}");
    }
    let fabric_analysis::check_summary::BridgeSummary::Assessed(cuts) =
        &native.checks.design.bridges
    else {
        panic!("the independent report provides exact physical cuts");
    };
    assert_eq!(
        (cuts.fabric_total, cuts.losing_total, cuts.attachment_total),
        (4, 4, 16)
    );
    let bounds = native.checks.latency_bounds.as_ref().unwrap();
    assert_eq!(
        bounds
            .domains
            .iter()
            .map(|d| d.instances)
            .collect::<Vec<_>>(),
        [4, 4],
        "two measured parent wirings each stand for four placements",
    );
    for (index, expected) in expected.iter().enumerate() {
        let first = (index / 4) * 4;
        let group = if index < 4 { "near" } else { "far" };
        let mut row = bounds.domains[index / 4].clone();
        row.instances = 1;
        let row = serde_json::to_string(&row)
            .unwrap()
            .replace(
                &format!("pods%5B{first}%5D%2F"),
                &format!("pods%5B{index}%5D%2F"),
            )
            .replace(&format!("pods[{first}]/"), &format!("pods[{index}]/"))
            .replace(&format!("{group}[{first}]/"), &format!("{group}[{index}]/"));
        assert_eq!(
            serde_json::from_str::<fabric_model::latency::LatencyDomain>(&row).unwrap(),
            *expected
        );
    }

    let archive = tempfile::tempdir().unwrap();
    let sealed = model_store::physical::build_archive(
        &design,
        archive.path(),
        ConstraintMode::Strict,
        false,
    )
    .unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    let replay_seal = model_store::physical::rebuild_matching(
        &design,
        replay_dir.path(),
        ConstraintMode::Strict,
        &sealed.seal,
    )
    .unwrap();
    assert_eq!(
        (&replay_seal.model_id, &replay_seal.sha256),
        (&sealed.seal.model_id, &sealed.seal.sha256)
    );

    let constraints = source.path().join("constraints.tcl");
    let script = std::fs::read_to_string(&constraints).unwrap();
    for (cap, first, distance) in [(3, 0, 4), (4, 4, 7)] {
        std::fs::write(
            &constraints,
            script.replace("RT_MAX_HOP_COUNT 8", &format!("RT_MAX_HOP_COUNT {cap}")),
        )
        .unwrap();
        let rejected = compile_archived(&design).unwrap_err();
        let actual = build_archived_terms(&design).unwrap_err();
        let expected = format!("{rejected:#}");
        assert_eq!(format!("{actual:#}"), expected);
        assert!(expected.contains(&format!(
            "path pods[{first}]/p/a/nic0 -> pods[{first}]/p/b/nic0 is {distance} graph-edge hops, exceeding {cap}",
        )), "{expected}");
    }

    std::fs::write(
        &constraints,
        script.replace("RT_MAX_LATENCY_PS 20000000", "RT_MAX_LATENCY_PS 8000000"),
    )
    .unwrap();
    let expected = compile_archived_in(&design, ConstraintMode::Warn).unwrap();
    let warned = build_archived_terms_in(&design, ConstraintMode::Warn).unwrap();
    let warned = warned.checks.latency_bounds.unwrap();
    assert_eq!(warned, expected.latency_bounds);
    assert_eq!(warned.messages().len(), 4);

    source.close().unwrap();
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let reopened = model_store::physical::load_primary(&db).unwrap();
    let owner = reopened.model.cells[&reopened.model.root]
        .iter()
        .find(|cell| cell.name == "pods[0]/p")
        .unwrap()
        .child;
    assert_eq!(
        reopened.checks,
        actual
            .checks()
            .iter()
            .map(|r| serde_json::to_value(r).unwrap())
            .collect::<Vec<_>>()
    );
    let owner_latency = reopened
        .graph
        .term_fact(i64::from(owner.0), "latency_bounds")
        .map(|t| serde_json::from_str::<fabric_model::latency::LatencyBounds>(t).unwrap());
    assert_eq!(owner_latency.as_ref(), Some(bounds));
    let hop = reopened
        .graph
        .term_fact(i64::from(owner.0), "hop_bounds")
        .map(|t| serde_json::from_str::<Vec<fabric_engine::build::hop_bound::HopFact>>(t).unwrap())
        .unwrap();
    assert_eq!(
        hop.iter().map(|row| row.instances).collect::<Vec<_>>(),
        [4, 4]
    );
    for (index, fact) in hop.iter().enumerate() {
        let expected = if index == 0 { 4 } else { 7 };
        assert_eq!(fact.context.representative, 0);
        assert_eq!(fact.context.stride, 1);
        let [[_, start, end]] = fact.context.runs.as_slice() else {
            panic!("one root run per boundary context");
        };
        assert_eq!(end - start, 4);
        match fact.proof {
            HopProof::Measured { diameter, .. } => assert_eq!(diameter, expected),
            HopProof::CertifiedBound {
                observed_lower_bound,
                certified_upper_bound,
                ..
            } => {
                assert_eq!(observed_lower_bound, expected);
                assert!(certified_upper_bound >= expected && certified_upper_bound <= fact.max);
            }
            // The nearby case uses the same-switch certificate. The cap-3
            // control above establishes the exact named distance independently.
            HopProof::SkeletonCertificate {} => assert_eq!(index, 0),
            ref proof => panic!("a physical distance was expected, got {proof:?}"),
        }
    }
}

#[test]
fn an_outside_route_crossing_refuses_the_independent_first_scope() {
    use fabric_engine::verilog;

    let source = stage_unequal_repeated_outside_groups();
    let design = source.path().join("design.v");
    edit_text(
        source.path(),
        "design.v",
        &[(
            "assign right_down[0] = bus[2*i+1]",
            "assign right_down[0] = bus[2*(i ^ 1)+1]",
        )],
    );
    let independent = compile_archived(&design).unwrap_err();
    let native = build_archived_terms(&design).unwrap_err();
    let expected = format!("{independent:#}");
    assert_eq!(format!("{native:#}"), expected);
    assert!(
        expected.contains("pods[4]/p/a/nic0") && expected.contains("pods[4]/p/b/nic0"),
        "{expected}"
    );
}

fn stage_two_outside_banks() -> tempfile::TempDir {
    let source = stage_stated_outside_pods(3, false);
    let file = source.path().join("design.v");
    let old = std::fs::read_to_string(&file).unwrap();
    let (pod, _) = old.split_once("module design;").unwrap();
    let mut hdl = pod.replace("module pod(", "module red_pod(");
    hdl += &pod
        .replace("module pod(", "module blue_pod(")
        .replace("LENGTH_MM(1500)", "LENGTH_MM(2500)");
    hdl += "module design; genvar i;\n";
    for bank in ["red", "blue"] {
        hdl += &format!(
            "wire [5:0] {bank}_bus;
            for (i=0; i<3; i=i+1) begin : {bank}_pods
              {bank}_pod p(.up({bank}_bus[2*i+:2]));
            end
            for (i=0; i<3; i=i+1) begin : {bank}_hubs
              wire [7:0] unused; ls_leaf leaf(.down({bank}_bus[2*i+:2]), .up(unused));
            end\n"
        );
    }
    hdl += "endmodule\n";
    std::fs::write(&file, hdl).unwrap();
    let rules = source.path().join("constraints.tcl");
    let old = std::fs::read_to_string(&rules).unwrap();
    std::fs::write(
        rules,
        old.replace("current_block pod", "current_block red_pod")
            + &old.replace("current_block pod", "current_block blue_pod"),
    )
    .unwrap();
    source
}

#[test]
fn two_independent_banks_of_externally_closed_domains() {
    use fabric_engine::{model_store, verilog};
    use fabric_model::optical::ConstraintMode;

    let source = stage_two_outside_banks();
    let file = source.path().join("design.v");
    let independent = compile_archived_in(&file, ConstraintMode::Strict).unwrap();
    let native = build_archived_terms(&file).unwrap();
    let report = fabric_verify::design_validation::composed_design_report(
        &native.checks.design,
        &native.facts.disclosures,
    )
    .unwrap()
    .into_display_report()
    .unwrap();
    let rows = design_rows_law::flat_rows(&independent.fabric).unwrap();
    for id in fabric_engine::build::design_rows::ROW_IDS {
        let actual = report.checks().iter().find(|row| row.check_name() == id);
        let differences = design_rows_law::row_differences(rows.get(id), actual);
        assert!(differences.is_empty(), "{id}: {differences:?}");
    }
    let latency = native.checks.latency_bounds.as_ref().unwrap();
    assert_eq!(independent.latency_bounds.domains.len(), 6);
    assert_eq!(latency.domains.len(), 2);
    for (bank, rows) in latency
        .domains
        .iter()
        .zip(independent.latency_bounds.domains.chunks_exact(3))
    {
        assert_eq!(bank.instances, 3);
        assert_eq!(
            bank.worst_ps,
            if bank.domain.contains("blue_pods") {
                7_017_500
            } else {
                7_012_500
            }
        );
        for (ordinal, expected) in rows.iter().enumerate() {
            let mut expanded = serde_json::to_value(bank).unwrap();
            expanded["instances"] = 1.into();
            let expanded = expanded
                .to_string()
                .replace("_pods%5B0%5D", &format!("_pods%5B{ordinal}%5D"))
                .replace("_pods[0]", &format!("_pods[{ordinal}]"))
                .replace("_hubs[0]", &format!("_hubs[{ordinal}]"));
            assert_eq!(
                serde_json::from_str::<fabric_model::latency::LatencyDomain>(&expanded).unwrap(),
                *expected
            );
        }
    }
    let archive = tempfile::tempdir().unwrap();
    let sealed =
        model_store::physical::build_archive(&file, archive.path(), ConstraintMode::Strict, false)
            .unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    let replay_seal = model_store::physical::rebuild_matching(
        &file,
        replay_dir.path(),
        ConstraintMode::Strict,
        &sealed.seal,
    )
    .unwrap();
    assert_eq!(
        (&replay_seal.model_id, &replay_seal.sha256),
        (&sealed.seal.model_id, &sealed.seal.sha256)
    );
    source.close().unwrap();
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    assert_eq!(saved.latency_bounds().unwrap().as_ref(), Some(latency));
}

#[test]
fn crossing_two_outside_banks_preserves_the_named_failure() {
    use fabric_engine::verilog;
    use fabric_model::optical::ConstraintMode;

    let source = stage_two_outside_banks();
    let file = source.path().join("design.v");
    let hdl = std::fs::read_to_string(&file).unwrap();
    let crossed = hdl
        .replace(
            ".down(red_bus[2*i+:2])",
            ".down({blue_bus[2*i+1], red_bus[2*i]})",
        )
        .replace(
            ".down(blue_bus[2*i+:2])",
            ".down({red_bus[2*i+1], blue_bus[2*i]})",
        );
    assert_ne!(crossed, hdl);
    std::fs::write(&file, crossed).unwrap();
    let independent = compile_archived_in(&file, ConstraintMode::Strict).unwrap_err();
    let native = build_archived_terms(&file).unwrap_err();
    let expected = format!("{independent:#}");
    assert_eq!(format!("{native:#}"), expected);
    assert!(
        expected.contains("blue_pods[0]") || expected.contains("red_pods[0]"),
        "{expected}"
    );
}

#[path = "support/isolated.rs"]
mod bank_listing_isolation;

#[test]
fn separate_outside_banks_report_without_listing_domain_placements() {
    use fabric_engine::{build::domains::legacy_claims_built, model_store, verilog};
    use fabric_model::optical::ConstraintMode;

    bank_listing_isolation::run(
        "separate_outside_banks_report_without_listing_domain_placements",
        || {
            let source = stage_two_outside_banks();
            let file = source.path().join("design.v");
            let before = legacy_claims_built();
            let _native = build_archived_terms(&file).unwrap();
            assert_eq!(
                legacy_claims_built(),
                before,
                "source listed domain placements"
            );
            let archive = tempfile::tempdir().unwrap();
            let sealed = model_store::physical::build_archive(
                &file,
                archive.path(),
                ConstraintMode::Strict,
                false,
            )
            .unwrap();
            assert_eq!(
                legacy_claims_built(),
                before,
                "archive listed domain placements"
            );
            let replay_dir = tempfile::tempdir().unwrap();
            let replay_seal = model_store::physical::rebuild_matching(
                &file,
                replay_dir.path(),
                ConstraintMode::Strict,
                &sealed.seal,
            )
            .unwrap();
            assert_eq!(
                legacy_claims_built(),
                before,
                "replay listed domain placements"
            );
            assert_eq!(
                (&replay_seal.model_id, &replay_seal.sha256),
                (&sealed.seal.model_id, &sealed.seal.sha256)
            );
        },
    );
}

#[test]
fn separate_outside_banks_keep_singleton_and_pair_partition_names() {
    use fabric_engine::verilog;
    use fabric_model::optical::ConstraintMode;
    let source = stage_two_outside_banks();
    let file = source.path().join("design.v");
    let old = std::fs::read_to_string(&file).unwrap();
    let (red, blue) = old.split_once("module blue_pod(").unwrap();
    let (blue, top) = blue.split_once("module design;").unwrap();
    let blue = blue
        .replace("ls_computer b(.nic(nb));", "")
        .replace("ls_fiber #(.LENGTH_MM(2500)) cb(.a(nb),.b(up[1]));", "");
    let top = top
        .replace("[5:0] blue_bus", "[9:0] blue_bus")
        .replace("i<3; i=i+1) begin : blue_", "i<5; i=i+1) begin : blue_");
    std::fs::write(
        &file,
        format!("{red}module blue_pod({blue}module design;{top}"),
    )
    .unwrap();
    let rules = source.path().join("constraints.tcl");
    let script = std::fs::read_to_string(&rules).unwrap();
    let (red, blue) = script.split_once("current_block blue_pod").unwrap();
    std::fs::write(
        &rules,
        format!(
            "{red}current_block blue_pod{}",
            blue.replace(" {*}[get_pins b/nic]", "")
        ),
    )
    .unwrap();
    let independent = compile_archived_in(&file, ConstraintMode::Strict).unwrap();
    let classes = &independent.fabric.required_reachability_domains;
    assert_eq!(classes.values().filter(|pins| pins.len() == 1).count(), 5);
    assert_eq!(classes.values().filter(|pins| pins.len() == 2).count(), 3);
    let native = build_archived_terms(&file).unwrap();
    let report = fabric_verify::design_validation::composed_design_report(
        &native.checks.design,
        &native.facts.disclosures,
    )
    .unwrap()
    .into_display_report()
    .unwrap();
    let rows = design_rows_law::flat_rows(&independent.fabric).unwrap();
    for id in fabric_engine::build::design_rows::ROW_IDS {
        let actual = report.checks().iter().find(|row| row.check_name() == id);
        let differences = design_rows_law::row_differences(rows.get(id), actual);
        assert!(differences.is_empty(), "{id}: {differences:?}");
    }
}

fn stage_composite_with_idle_exports() -> tempfile::TempDir {
    let dir = stage_composite_optic_modes(true);
    let path = dir.path();
    edit_text(
        path,
        "design.v",
        &[
            (
                "(* rt_spec = \"composite.tray.v1\" *)\nmodule tray(inout wire [1:0] port);",
                r#"(* blackbox, rt_spec="composite.spare_chip.v1" *)
module chip_with_spare(inout wire port, peer, spare); endmodule
(* rt_spec = "composite.tray.v1" *)
module tray(inout wire [2:0] port);"#,
            ),
            (
                "chip h0(.port(port[0]), .peer(peer0));",
                "chip_with_spare h0(.port(port[0]), .peer(peer0), .spare(port[2]));",
            ),
            ("wire [1:0] t1, t2;", "wire [2:0] t1, t2;"),
        ],
    );
    let spec = path.join("devices.json");
    let mut specs: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&spec).unwrap()).unwrap();
    let parts = specs["components"].as_array_mut().unwrap();
    let mut spare_chip = parts
        .iter()
        .find(|part| part["id"] == "composite.chip.v1")
        .unwrap()
        .clone();
    spare_chip["id"] = "composite.spare_chip.v1".into();
    let mut spare = spare_chip["terminals"][0].clone();
    spare["id"] = "spare".into();
    spare["logical_index"] = 2.into();
    spare["modes"] = serde_json::json!(["ethernet"]);
    spare_chip["terminals"].as_array_mut().unwrap().push(spare);
    spare_chip["interfaces"]["spare"] = spare_chip["interfaces"]["port"].clone();
    spare_chip["interfaces"]["spare"]["binding"]["terminals"] = serde_json::json!(["spare"]);
    let tray = parts
        .iter_mut()
        .find(|part| part["id"] == "composite.tray.v1")
        .unwrap();
    let mut port = tray["terminals"][0].clone();
    port["id"] = "p2".into();
    port["logical_index"] = 2.into();
    port["export"]["interface"] = "spare".into();
    tray["terminals"].as_array_mut().unwrap().push(port);
    tray["interfaces"]["port"]["binding"]["terminals"]
        .as_array_mut()
        .unwrap()
        .push("p2".into());
    parts.push(spare_chip);
    std::fs::write(spec, specs.to_string()).unwrap();
    dir
}

#[test]
fn composite_idle_exports_preserve_placed_mode_latency() {
    use fabric_engine::{model_store, verilog};
    let baseline = stage_composite_optic_modes(true);
    let baseline = compile_archived_in(&baseline.path().join("design.v"), ConstraintMode::Warn)
        .unwrap()
        .latency_bounds;
    let dir = stage_composite_with_idle_exports();
    let source = dir.path().join("design.v");
    let flat = compile_archived_in(&source, ConstraintMode::Warn).unwrap();
    let expected = &flat.latency_bounds;
    let internal_gaps = |domain: &fabric_model::latency::LatencyDomain| {
        domain
            .unstated
            .iter()
            .find(|gap| gap.component == "<link inside a modelled device>")
            .unwrap()
            .instances
    };
    assert_eq!(expected.domains.len(), 2);
    for ((domain, baseline), (owner, mode, lower, verdict)) in
        expected.domains.iter().zip(&baseline.domains).zip([
            ("a_copy", "ethernet", 31_000, LatencyState::Unknown),
            ("z_copy", "alternate", 38_500, LatencyState::OverBound),
        ])
    {
        assert_eq!(
            flat.link_configurations[&format!("{owner}/first")].mode,
            mode
        );
        assert_eq!(domain.terminals, 3);
        assert_eq!(domain.state, verdict, "{domain:#?}");
        assert_eq!(domain.worst_ps, lower, "{domain:#?}");
        assert!(domain.furthest.0.starts_with(owner), "{domain:#?}");
        assert_eq!(internal_gaps(domain), internal_gaps(baseline) + 2);
    }
    let strict = compile_archived_in(&source, ConstraintMode::Strict).unwrap_err();

    let native = build_archived_terms_in(&source, ConstraintMode::Warn).unwrap();
    assert_eq!(native.checks.latency_bounds.as_ref(), Some(expected));
    let refused = build_archived_terms_in(&source, ConstraintMode::Strict).unwrap_err();
    assert_eq!(
        mask_rejection(&format!("{refused:#}")),
        mask_rejection(&format!("{strict:#}"))
    );
    assert!(format!("{strict:#}").contains("z_copy"));

    let detached = tempfile::tempdir().unwrap();
    let sealed =
        model_store::physical::build_archive(&source, detached.path(), ConstraintMode::Warn, false)
            .unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    let replay_seal = model_store::physical::rebuild_matching(
        &source,
        replay_dir.path(),
        ConstraintMode::Warn,
        &sealed.seal,
    )
    .unwrap();
    assert_eq!(
        (&replay_seal.model_id, &replay_seal.sha256),
        (&sealed.seal.model_id, &sealed.seal.sha256)
    );
    dir.close().unwrap();
    let (_, db) = model_store::physical::open_archive(detached.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    assert_eq!(saved.latency_bounds().unwrap().as_ref(), Some(expected));
}

#[test]
fn a_cabled_spare_composite_export_keeps_its_actual_terminal_paths() {
    use fabric_engine::verilog;

    let dir = stage_composite_with_idle_exports();
    let path = dir.path();
    edit_text(
        path,
        "design.v",
        &[(
            "wire [2:0] t1, t2;",
            "wire [2:0] t1, t2;\n    wire d_end;\n    host d(.nic(d_end));\n    lead spare_lead(.a(d_end), .b(t1[2]));",
        )],
    );
    edit_text(
        path,
        "constraints.tcl",
        &[(
            "{*}[get_pins c/nic]",
            "{*}[get_pins c/nic] {*}[get_pins d/nic]",
        )],
    );
    let source = path.join("design.v");
    let independent = compile_archived_in(&source, ConstraintMode::Warn).unwrap();
    assert_eq!(independent.latency_bounds.domains.len(), 2);
    for domain in &independent.latency_bounds.domains {
        assert_eq!(domain.terminals, 4);
        assert_eq!(
            domain.classes.iter().map(|class| class.pairs).sum::<u64>(),
            6
        );
    }

    let native = build_archived_terms_in(&source, ConstraintMode::Warn).unwrap();
    assert_eq!(
        native.checks.latency_bounds.as_ref(),
        Some(&independent.latency_bounds)
    );
}

#[test]
fn composite_interior_modes_keep_the_unknown_forwarding_gap() {
    use fabric_engine::{model_store, verilog};
    let dir = stage_composite_with_idle_exports();
    let source = dir.path().join("design.v");
    edit_text(dir.path(), "constraints.tcl", &[("33000", "24499")]);
    let specs = dir.path().join("devices.json");
    let mut body: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&specs).unwrap()).unwrap();
    for part in body["components"].as_array_mut().unwrap() {
        if part["kind"] != "network_asic" {
            continue;
        }
        let mut alternate = part["modes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|mode| mode["id"] == "link")
            .unwrap()
            .clone();
        alternate["id"] = "alternate_link".into();
        alternate["forwarding_latency"]["value"]["literal"] = 100_000.into();
        part["modes"].as_array_mut().unwrap().push(alternate);
        for terminal in part["terminals"].as_array_mut().unwrap() {
            if terminal["id"] == "link" {
                terminal["modes"] = serde_json::json!(["link", "alternate_link"]);
            }
        }
    }
    std::fs::write(specs, body.to_string()).unwrap();
    let flat = compile_archived_in(&source, ConstraintMode::Warn).unwrap();
    let expected = &flat.latency_bounds;
    assert_eq!(expected.domains.len(), 2);
    for (domain, (owner, mode, lower, state)) in expected.domains.iter().zip([
        ("a_copy", "ethernet", 17_000, LatencyState::Unknown),
        ("z_copy", "alternate", 24_500, LatencyState::OverBound),
    ]) {
        assert_eq!(
            flat.link_configurations[&format!("{owner}/first")].mode,
            mode
        );
        assert_eq!((domain.worst_ps, domain.state), (lower, state));
        assert_eq!(domain.terminals, 3);
        for (part, first) in [
            ("composite.chip.v1", "h1"),
            ("composite.spare_chip.v1", "h0"),
        ] {
            let gap = domain
                .unstated
                .iter()
                .find(|gap| {
                    gap.component == format!("{part} (mode not selected)")
                        && gap.term == "forwarding_latency"
                })
                .unwrap();
            assert_eq!(
                (gap.instances, gap.example.as_str()),
                (2, format!("{owner}/left/{first}").as_str())
            );
        }
    }
    let strict = compile_archived_in(&source, ConstraintMode::Strict).unwrap_err();

    let native = build_archived_terms_in(&source, ConstraintMode::Warn).unwrap();
    assert_eq!(native.checks.latency_bounds.as_ref(), Some(expected));
    let rejected = build_archived_terms_in(&source, ConstraintMode::Strict).unwrap_err();
    assert_eq!(
        mask_rejection(&format!("{rejected:#}")),
        mask_rejection(&format!("{strict:#}"))
    );
    assert!(format!("{strict:#}").contains("z_copy"));

    let detached = tempfile::tempdir().unwrap();
    let sealed =
        model_store::physical::build_archive(&source, detached.path(), ConstraintMode::Warn, false)
            .unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    let replay_seal = model_store::physical::rebuild_matching(
        &source,
        replay_dir.path(),
        ConstraintMode::Warn,
        &sealed.seal,
    )
    .unwrap();
    assert_eq!(
        (&replay_seal.model_id, &replay_seal.sha256),
        (&sealed.seal.model_id, &sealed.seal.sha256)
    );
    dir.close().unwrap();
    let (_, db) = model_store::physical::open_archive(detached.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    assert_eq!(saved.latency_bounds().unwrap().as_ref(), Some(expected));
}
fn stage_parallel_composite_links() -> tempfile::TempDir {
    let dir = stage_composite_with_idle_exports();
    let path = dir.path();
    edit_text(path, "design.v", &[
        ("module chip(inout wire port, inout wire peer);", "module chip(inout wire port, inout wire peer, inout wire peer2);"),
        ("module chip_with_spare(inout wire port, peer, spare);", "module chip_with_spare(inout wire port, peer, spare, peer2);"),
        ("module chip_link(inout wire a, b); endmodule", "module chip_link(inout wire a, b); endmodule\n(* blackbox, rt_spec = \"composite.fast_link.v1\" *) module fast_link(inout wire a, b); endmodule"),
        ("wire peer0, peer1;", "wire peer0, peer1, next0, next1;"),
        (".spare(port[2]));", ".spare(port[2]), .peer2(next0));"),
        (".peer(peer1));", ".peer(peer1), .peer2(next1));"),
        ("chip_link link(.a(peer0), .b(peer1));", "chip_link link(.a(peer0), .b(peer1));\n    fast_link backup(.a(next0), .b(next1));"),
    ]);
    let spec = path.join("devices.json");
    let mut catalog: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&spec).unwrap()).unwrap();
    let parts = catalog["components"].as_array_mut().unwrap();
    for part in parts
        .iter_mut()
        .filter(|part| part["kind"] == "network_asic")
    {
        let mut terminal = part["terminals"][1].clone();
        terminal["id"] = "peer2".into();
        terminal["logical_index"] = part["terminals"].as_array().unwrap().len().into();
        part["terminals"].as_array_mut().unwrap().push(terminal);
        part["interfaces"]["peer2"] = part["interfaces"]["peer"].clone();
        part["interfaces"]["peer2"]["binding"]["terminals"] = serde_json::json!(["peer2"]);
    }
    let mut fast = parts
        .iter()
        .find(|p| p["id"] == "composite.link.v1")
        .unwrap()
        .clone();
    fast["id"] = "composite.fast_link.v1".into();
    fast["modes"][0]["forwarding_latency"]["value"]["literal"] = 1000.into();
    parts.push(fast);
    std::fs::write(spec, catalog.to_string()).unwrap();
    dir
}

fn place_passive_panel_on_composite_transit(path: &Path) {
    let part = root().join("tests/fixtures/verilog/single-panel-route/devices.json");
    let stock: serde_json::Value = serde_json::from_slice(&std::fs::read(part).unwrap()).unwrap();
    let mut panel = stock["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|part| part["id"] == "spr.panel.v1")
        .unwrap()
        .clone();
    panel["source"]["title"] = "Configured fixture figure".into();
    panel["panel"]["internal_latency"] = serde_json::json!({
        "value":{"literal":413}, "unit":"picoseconds"
    });
    let spec = path.join("devices.json");
    let mut catalog: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&spec).unwrap()).unwrap();
    let rack = stock["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|part| part["id"] == "spr.src_rack.v1")
        .unwrap()
        .clone();
    catalog["components"]
        .as_array_mut()
        .unwrap()
        .extend([panel, rack]);
    std::fs::write(spec, catalog.to_string()).unwrap();
    edit_text(path, "design.v", &[
        ("module island;", "(* blackbox, rt_spec=\"spr.panel.v1\" *) module transit_panel(inout wire front, back); endmodule\n(* rt_spec=\"spr.src_rack.v1\" *) module transit_panel_rack(inout wire front, back); transit_panel pp(.front(front), .back(back)); endmodule\nmodule island;"),
        ("lead last(.a(h_port[1]),.b(t2[0]));", r#"wire transit_front, transit_back;
    transit_panel_rack patchbay(.front(transit_front), .back(transit_back));
    lead last_left(.a(h_port[1]), .b(transit_front));
    lead last_right(.a(transit_back), .b(t2[0]));"#),
    ]);
}

#[test]
fn parallel_internal_links_and_a_compound_transit_share_each_checked_context() {
    use fabric_engine::{model_store, verilog};

    let dir = stage_parallel_composite_links();
    place_passive_panel_on_composite_transit(dir.path());
    let path = dir.path();
    edit_text(
        path,
        "constraints.tcl",
        &[(
            "current_block island {",
            "current_block island {\n    set_property RT_RACK_U 1 [get_cells patchbay/pp]",
        )],
    );
    edit_text(
        path,
        "design.v",
        &[(
            "island a_copy(); island z_copy();",
            "island a_copy(); island a_replica(); island z_copy();",
        )],
    );
    edit_text(path, "constraints.tcl", &[("33000", "26000")]);
    use std::io::Write;
    writeln!(
        std::fs::OpenOptions::new()
            .append(true)
            .open(path.join("constraints.tcl"))
            .unwrap(),
        "set_property RT_REQUIRE_MODE ethernet [get_nets a_replica/first_hub]"
    )
    .unwrap();
    let source = path.join("design.v");
    let flat = compile_archived_in(&source, ConstraintMode::Warn).unwrap();
    let expected = &flat.latency_bounds;
    assert_eq!(expected.domains.len(), 3);
    for (domain, (owner, lower, cap_state)) in expected.domains.iter().zip([
        ("a_copy", 19_413, LatencyState::Unknown),
        ("a_replica", 19_413, LatencyState::Unknown),
        ("z_copy", 26_913, LatencyState::OverBound),
    ]) {
        assert_eq!(
            (domain.worst_ps, domain.state),
            (lower, cap_state),
            "{domain:#?}"
        );
        assert!(domain.furthest.0.starts_with(owner));
        assert_eq!(
            domain.classes.iter().map(|class| class.pairs).sum::<u64>(),
            3
        );
        let worst = &domain.classes[0];
        assert_eq!(
            worst
                .contributions
                .iter()
                .filter(
                    |c| c.component == "composite.fast_link.v1" && c.term == "forwarding_latency"
                )
                .map(|c| c.latency_ps)
                .sum::<u64>(),
            2000
        );
        assert_eq!(
            worst
                .contributions
                .iter()
                .find(|c| c.instance == format!("{owner}/patchbay/pp"))
                .unwrap()
                .latency_ps,
            413
        );
        assert!(domain
            .path_spread
            .as_ref()
            .unwrap()
            .slow_path
            .iter()
            .any(|step| step.specification == "composite.link.v1"));
    }
    let flat_error = compile_archived_in(&source, ConstraintMode::Strict).unwrap_err();

    let native = build_archived_terms_in(&source, ConstraintMode::Warn).unwrap();
    let actual = native.checks.latency_bounds.as_ref().unwrap();
    let mut held = expected.clone();
    held.domains.remove(1);
    held.domains[0].instances = 2;
    assert_eq!(actual, &held);
    let native_error = build_archived_terms_in(&source, ConstraintMode::Strict).unwrap_err();
    assert_eq!(
        mask_rejection(&format!("{native_error:#}")),
        mask_rejection(&format!("{flat_error:#}"))
    );
    let detached = tempfile::tempdir().unwrap();
    let sealed =
        model_store::physical::build_archive(&source, detached.path(), ConstraintMode::Warn, false)
            .unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    let replay_seal = model_store::physical::rebuild_matching(
        &source,
        replay_dir.path(),
        ConstraintMode::Warn,
        &sealed.seal,
    )
    .unwrap();
    assert_eq!(
        (&replay_seal.model_id, &replay_seal.sha256),
        (&sealed.seal.model_id, &sealed.seal.sha256)
    );
    dir.close().unwrap();
    let (_, db) = model_store::physical::open_archive(detached.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    assert_eq!(saved.latency_bounds().unwrap(), Some(held));
}

#[test]
fn parallel_internal_links_select_actual_forwarding_figures() {
    use fabric_engine::verilog;

    for (delay, lower, preferred) in [
        (1_000, [19_000, 26_500], Some("composite.fast_link.v1")),
        (8_000, [31_000, 38_500], Some("composite.link.v1")),
        (7_000, [31_000, 38_500], None),
    ] {
        let dir = stage_parallel_composite_links();
        let path = dir.path();
        let spec = path.join("devices.json");
        let mut catalog: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&spec).unwrap()).unwrap();
        let alternative = catalog["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|part| part["id"] == "composite.fast_link.v1")
            .unwrap();
        alternative["modes"][0]["forwarding_latency"]["value"]["literal"] = delay.into();
        std::fs::write(spec, catalog.to_string()).unwrap();
        let source = path.join("design.v");
        let flat = compile_archived_in(&source, ConstraintMode::Warn)
            .unwrap()
            .latency_bounds;
        assert_eq!(flat.domains.len(), 2);
        for (domain, lower) in flat.domains.iter().zip(lower) {
            assert_eq!(domain.worst_ps, lower);
            if let Some(preferred) = preferred {
                assert_eq!(
                    domain.classes[0]
                        .path
                        .iter()
                        .filter(|step| step.specification == preferred)
                        .count(),
                    2
                );
            }
        }

        let native = build_archived_terms_in(&source, ConstraintMode::Warn).unwrap();
        assert_eq!(native.checks.latency_bounds.as_ref(), Some(&flat));
    }
}

#[path = "support/mixed_panel_domain.rs"]
mod mixed_panel_domain;

#[test]
fn mixed_domain_source_reports_separate_physical_and_nic_members() {
    use design_rows_law::flat_rows;
    use fabric_engine::verilog;
    let dir = mixed_panel_domain::stage_placed_panel_latency(&root());
    let source = dir.path().join("design.v");
    let expected = compile_archived_in(&source, ConstraintMode::Warn).unwrap();
    let rows = flat_rows(&expected.fabric).unwrap();
    assert_eq!(
        expected
            .latency_bounds
            .domains
            .iter()
            .map(|domain| domain.worst_ps)
            .collect::<Vec<_>>(),
        [28_200, 48_200]
    );

    let built = build_archived_terms_in(&source, ConstraintMode::Warn).unwrap();
    assert_eq!(
        built.checks.latency_bounds.as_ref(),
        Some(&expected.latency_bounds)
    );
    let report = fabric_verify::design_validation::composed_design_report_with_conductors(
        &built.checks.design,
        &built.facts.disclosures,
        &[],
        &built.checks.conductor_checks,
    )
    .unwrap()
    .into_display_report()
    .unwrap();
    for id in fabric_engine::build::design_rows::ROW_IDS {
        let actual = report
            .checks()
            .iter()
            .find(|check| check.check_name() == id);
        let differences = design_rows_law::row_differences(rows.get(id), actual);
        assert!(differences.is_empty(), "{id}: {differences:?}");
    }
}

#[test]
fn mixed_domain_checks_two_nics_via_the_actual_switch() {
    use design_rows_law::{flat_rows, row_differences};
    use fabric_engine::verilog;
    let dir = mixed_panel_domain::stage_panel_with_peer(&root(), false);
    let path = dir.path();
    let manifest = path.join("design.json");
    let expected = compile_archived_in(&manifest, ConstraintMode::Warn).unwrap();
    let rows = flat_rows(&expected.fabric).unwrap();
    eprintln!(
        "two NIC independent report: {}",
        serde_json::to_string(&rows["graph.fabric_only_reachability"]).unwrap()
    );
    assert!(rows["graph.fabric_only_reachability"]
        .message
        .contains("2 NICs"));

    let built = build_archived_terms_in(&manifest, ConstraintMode::Warn).unwrap();
    let report = fabric_verify::design_validation::composed_design_report_with_conductors(
        &built.checks.design,
        &built.facts.disclosures,
        &[],
        &built.checks.conductor_checks,
    )
    .unwrap()
    .into_display_report()
    .unwrap();
    for id in fabric_engine::build::design_rows::ROW_IDS {
        let actual = report
            .checks()
            .iter()
            .find(|check| check.check_name() == id);
        let differences = row_differences(rows.get(id), actual);
        assert!(differences.is_empty(), "{id}: {differences:?}");
    }
}

#[test]
fn compound_mixed_terminal_component_keeps_exact_latency() {
    use fabric_engine::{model_store, verilog};

    let dir = stage_parallel_composite_links();
    let path = dir.path();
    place_passive_panel_on_composite_transit(path);
    edit_text(
        path,
        "constraints.tcl",
        &[
            (
                "current_block island {",
                "current_block island {\n    set_property RT_RACK_U 1 [get_cells patchbay/pp]",
            ),
            (
                "{*}[get_pins c/nic]",
                "{*}[get_pins c/nic] {*}[get_pins {transit/port[1]}]",
            ),
            ("33000", "22000"),
        ],
    );
    let source = path.join("design.v");
    let flat = compile_archived_in(&source, ConstraintMode::Warn).unwrap();
    let strict = compile_archived_in(&source, ConstraintMode::Strict).unwrap_err();
    let expected = &flat.latency_bounds;
    assert_eq!(expected.domains.len(), 2);
    for (row, (owner, worst)) in expected
        .domains
        .iter()
        .zip([("a_copy", 19_413), ("z_copy", 26_913)])
    {
        assert_eq!(row.worst_ps, worst);
        assert_eq!(row.terminals, 4);
        assert_eq!(row.classes.iter().map(|class| class.pairs).sum::<u64>(), 6);
        assert!(row
            .classes
            .iter()
            .any(|class| class.worst_pair.0 == format!("{owner}/transit/p1")
                || class.worst_pair.1 == format!("{owner}/transit/p1")));
        assert_eq!(
            row.classes[0]
                .contributions
                .iter()
                .find(|c| c.instance == format!("{owner}/patchbay/pp"))
                .unwrap()
                .latency_ps,
            413
        );
    }
    assert!(format!("{strict:#}").contains("z_copy"));

    let rules = path.join("constraints.tcl");
    let authored = std::fs::read_to_string(&rules).unwrap();
    let unconstrained = authored
        .lines()
        .filter(|line| !line.contains("RT_MAX_LATENCY_PS"))
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(&rules, unconstrained).unwrap();
    let ordinary = build_archived_terms_in(&source, ConstraintMode::Warn).unwrap();
    assert_eq!(ordinary.stored.instances, 46);
    assert!(ordinary.checks.latency_bounds.is_none());
    std::fs::write(&rules, authored).unwrap();

    let native = build_archived_terms_in(&source, ConstraintMode::Warn).unwrap();
    assert_eq!(native.checks.latency_bounds.as_ref(), Some(expected));
    let refused = build_archived_terms_in(&source, ConstraintMode::Strict).unwrap_err();
    assert_eq!(
        mask_rejection(&format!("{refused:#}")),
        mask_rejection(&format!("{strict:#}"))
    );

    let archive = tempfile::tempdir().unwrap();
    let sealed =
        model_store::physical::build_archive(&source, archive.path(), ConstraintMode::Warn, false)
            .unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    let replay_seal = model_store::physical::rebuild_matching(
        &source,
        replay_dir.path(),
        ConstraintMode::Warn,
        &sealed.seal,
    )
    .unwrap();
    assert_eq!(
        (&replay_seal.model_id, &replay_seal.sha256),
        (&sealed.seal.model_id, &sealed.seal.sha256)
    );
    dir.close().unwrap();
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    assert_eq!(saved.latency_bounds().unwrap().as_ref(), Some(expected));
}

#[test]
fn physical_latency_layout_shares_proved_placed_contexts() {
    use fabric_engine::verilog;
    let dir = stage_parallel_composite_links();
    let path = dir.path();
    place_passive_panel_on_composite_transit(path);
    edit_text(
        path,
        "constraints.tcl",
        &[
            (
                "current_block island {",
                "current_block island {\n    set_property RT_RACK_U 1 [get_cells patchbay/pp]",
            ),
            (
                "{*}[get_pins c/nic]",
                "{*}[get_pins c/nic] {*}[get_pins {transit/port[1]}]",
            ),
        ],
    );
    edit_text(
        path,
        "design.v",
        &[(
            "island a_copy(); island z_copy();",
            "island a_copy(); island a_replica(); island z_copy();",
        )],
    );
    let rules = path.join("constraints.tcl");
    let authored = std::fs::read_to_string(&rules).unwrap()
        + "\nset_property RT_REQUIRE_MODE ethernet [get_nets a_replica/first_hub]\n";
    std::fs::write(&rules, &authored).unwrap();
    let source = path.join("design.v");
    let flat = compile_archived_in(&source, ConstraintMode::Warn).unwrap();
    let reference = design_rows_law::flat_rows(&flat.fabric).unwrap();
    let mut expected = flat.latency_bounds;
    assert_eq!(
        expected
            .domains
            .iter()
            .map(|d| d.worst_ps)
            .collect::<Vec<_>>(),
        [19_413, 19_413, 26_913]
    );
    let manifest = path.join("design.json");
    let original_manifest = std::fs::read(&manifest).unwrap();
    let mut body: serde_json::Value = serde_json::from_slice(&original_manifest).unwrap();

    std::fs::write(&manifest, body.to_string()).unwrap();

    let without_cap = authored
        .lines()
        .filter(|line| !line.contains("RT_MAX_LATENCY_PS"))
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(&rules, without_cap).unwrap();
    build_archived_terms_in(&source, ConstraintMode::Warn).unwrap();
    std::fs::write(&rules, authored).unwrap();
    let native = build_archived_terms_in(&source, ConstraintMode::Warn).unwrap();
    let report = fabric_verify::design_validation::composed_design_report_with_conductors(
        &native.checks.design,
        &native.facts.disclosures,
        &[],
        &native.checks.conductor_checks,
    )
    .unwrap()
    .into_display_report()
    .unwrap();
    for id in fabric_engine::build::design_rows::ROW_IDS {
        let actual = report.checks().iter().find(|row| row.check_name() == id);
        let diff = design_rows_law::row_differences(reference.get(id), actual);
        assert!(diff.is_empty(), "{id}: {diff:?}");
    }
    expected.domains.remove(1);
    expected.domains[0].instances = 2;
    assert_eq!(native.checks.latency_bounds.as_ref(), Some(&expected));

    // Opening the cable before the passive panel breaks the real path.
    edit_text(
        path,
        "design.v",
        &[("lead last_left(.a(h_port[1]), .b(transit_front));", "")],
    );
    std::fs::write(&manifest, original_manifest).unwrap();
    let flat_error = compile_archived_in(&source, ConstraintMode::Warn).unwrap_err();
    let expected = format!("{flat_error:#}");
    assert_eq!(
        expected,
        "dangling passive cable path at a_copy/patchbay/pp/f0; connect the mapped panel face"
    );
    std::fs::write(&manifest, body.to_string()).unwrap();
    let stored_error = build_archived_terms_in(&source, ConstraintMode::Warn).unwrap_err();
    assert_eq!(format!("{stored_error:#}"), expected);
}
#[test]
fn a_shared_multilane_panel_has_exact_physical_latency_routes() {
    use fabric_engine::{model_store, verilog};
    use serde_json::{json, Value};
    use std::fs;
    let donor = root().join("examples/designs/lane-shuffle-800g");
    let inputs = tempfile::tempdir().unwrap();
    let path = inputs.path();
    for f in ["design.v", "components.v", "design.json", "constraints.tcl"] {
        fs::copy(donor.join(f), path.join(f)).unwrap();
    }
    fs::copy(
        root().join("specifications/configured/lane-shuffle-800g.json"),
        path.join("devices.json"),
    )
    .unwrap();
    let manifest = path.join("design.json");
    let mut body: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    body["specifications"] = json!(["devices.json"]);
    fs::write(&manifest, body.to_string()).unwrap();
    edit_text(path, "constraints.tcl", &[(
        "    create_network_domain fabric",
        "    lappend pins {*}[get_pins {leaves[0]/leaf/down[0]}]\n    create_network_domain fabric",
    )]);
    let independent = compile_archived_in(&manifest, ConstraintMode::Warn).unwrap();
    let cases = &independent.latency_bounds.domains;
    assert_eq!(cases.len(), 1);
    assert_eq!(cases[0].terminals, 17);
    assert_eq!(cases[0].worst_ps, 23_330_000);
    assert_eq!(
        cases[0]
            .classes
            .iter()
            .map(|class| class.pairs)
            .sum::<u64>(),
        136
    );
    let rows = design_rows_law::flat_rows(&independent.fabric).unwrap();
    let expected_bridges = &rows["graph.no_bridges"];
    assert_eq!(
        expected_bridges.details.as_ref().unwrap()["shared_risk_segments"],
        48
    );

    fs::write(&manifest, body.to_string()).unwrap();
    let rules = path.join("constraints.tcl");
    let authored = fs::read_to_string(&rules).unwrap();
    fs::write(
        &rules,
        authored
            .lines()
            .filter(|line| !line.contains("RT_MAX_LATENCY_PS"))
            .collect::<Vec<_>>()
            .join("\n"),
    )
    .unwrap();
    let uncapped = build_archived_terms_in(&manifest, ConstraintMode::Warn).unwrap();
    assert_eq!(uncapped.stored.instances, 110);
    fs::write(&rules, &authored).unwrap();
    let bounded = build_archived_terms_in(&manifest, ConstraintMode::Warn).unwrap();
    assert_eq!(
        bounded.checks.latency_bounds.as_ref(),
        Some(&independent.latency_bounds)
    );
    let report = fabric_verify::design_validation::composed_design_report_with_conductors(
        &bounded.checks.design,
        &bounded.facts.disclosures,
        &[],
        &bounded.checks.conductor_checks,
    )
    .unwrap()
    .into_display_report()
    .unwrap();
    let actual_bridges = report
        .checks()
        .iter()
        .find(|row| row.check_name() == "graph.no_bridges")
        .unwrap();
    assert_eq!(
        serde_json::to_value(actual_bridges).unwrap(),
        serde_json::to_value(expected_bridges).unwrap()
    );

    let archive = tempfile::tempdir().unwrap();
    let sealed = model_store::physical::build_archive(
        &manifest,
        archive.path(),
        ConstraintMode::Warn,
        false,
    )
    .unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    let replay_seal = model_store::physical::rebuild_matching(
        &manifest,
        replay_dir.path(),
        ConstraintMode::Warn,
        &sealed.seal,
    )
    .unwrap();
    assert_eq!(
        (&replay_seal.model_id, &replay_seal.sha256),
        (&sealed.seal.model_id, &sealed.seal.sha256)
    );
    inputs.close().unwrap();
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    assert_eq!(
        saved.latency_bounds().unwrap(),
        Some(independent.latency_bounds)
    );
}

#[test]
fn c04_mixed_packet_latency_preserves_physical_nvlink_islands() {
    use fabric_engine::{model_store, verilog};
    use serde_json::{json, Value};
    use std::fs;
    let donor = root().join("tests/fixtures/verilog/progression/C04");
    let inputs = tempfile::tempdir().unwrap();
    let path = inputs.path();
    for f in [
        "design.v",
        "specifications.json",
        "design.json",
        "constraints.tcl",
    ] {
        fs::copy(donor.join(f), path.join(f)).unwrap();
    }
    fs::copy(
        root().join("libraries/topologies/full_bipartite.v"),
        path.join("full_bipartite.v"),
    )
    .unwrap();
    let manifest = path.join("design.json");
    let mut body: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    body["sources"][0] = json!("full_bipartite.v");
    fs::write(&manifest, body.to_string()).unwrap();
    edit_text(path, "constraints.tcl", &[(
        "set_property RT_REACHABILITY_TERMINALS [get_pins -regexp {^DC/HALL/COMPUTE_ROW/COMPUTE_RACK[01]/node[0-3]/p\\[0\\]$}] [get_domains plane0]",
        "set_property RT_REACHABILITY_TERMINALS [list {*}[get_pins -regexp {^DC/HALL/COMPUTE_ROW/COMPUTE_RACK[01]/node[0-3]/p\\[0\\]$}] {*}[get_pins {DC/HALL/LEAF_ROW0/PLANE0/LEAF_RACK/sw/p[0]}]] [get_domains plane0]",
    )]);
    let rules = path.join("constraints.tcl");
    let uncapped_rules = fs::read_to_string(&rules).unwrap();
    let capped_rules = format!(
        "{uncapped_rules}\nset_property RT_MAX_LATENCY_PS 3000000000 [get_domains plane0]\n"
    );
    fs::write(&rules, &capped_rules).unwrap();
    let independent = compile_archived_in(&manifest, ConstraintMode::Warn).unwrap();
    assert_eq!(independent.latency_bounds.domains.len(), 1);
    let summary = &independent.latency_bounds.domains[0];
    assert_eq!(summary.terminals, 9);
    assert_eq!(summary.worst_ps, 0);
    assert!(!summary.exact);
    assert!(!summary.unstated.is_empty());

    fs::write(&manifest, body.to_string()).unwrap();
    fs::write(&rules, &uncapped_rules).unwrap();
    let uncapped = build_archived_terms_in(&manifest, ConstraintMode::Warn).unwrap();
    assert_eq!(uncapped.stored.instances, 304);
    assert!(uncapped.checks.latency_bounds.is_none());
    fs::write(&rules, &capped_rules).unwrap();
    let bounded = build_archived_terms_in(&manifest, ConstraintMode::Warn).unwrap();
    assert_eq!(
        bounded.checks.latency_bounds.as_ref(),
        Some(&independent.latency_bounds)
    );
    let rows = design_rows_law::flat_rows(&independent.fabric).unwrap();
    let report = fabric_verify::design_validation::composed_design_report_with_conductors(
        &bounded.checks.design,
        &bounded.facts.disclosures,
        &[],
        &bounded.checks.conductor_checks,
    )
    .unwrap()
    .into_display_report()
    .unwrap();
    for id in fabric_engine::build::design_rows::ROW_IDS {
        let actual = report
            .checks()
            .iter()
            .find(|check| check.check_name() == id);
        let differences = design_rows_law::row_differences(rows.get(id), actual);
        assert!(differences.is_empty(), "{id}: {differences:?}");
    }

    let archive = tempfile::tempdir().unwrap();
    let sealed = model_store::physical::build_archive(
        &manifest,
        archive.path(),
        ConstraintMode::Warn,
        false,
    )
    .unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    let replay_seal = model_store::physical::rebuild_matching(
        &manifest,
        replay_dir.path(),
        ConstraintMode::Warn,
        &sealed.seal,
    )
    .unwrap();
    assert_eq!(
        (&replay_seal.model_id, &replay_seal.sha256),
        (&sealed.seal.model_id, &sealed.seal.sha256)
    );

    // The matching port in the other plane is real too, but cannot join plane0.
    let crossed = capped_rules.replace(
        "LEAF_ROW0/PLANE0/LEAF_RACK/sw/p[0]",
        "LEAF_ROW0/PLANE1/LEAF_RACK/sw/p[0]",
    );
    assert_ne!(crossed, capped_rules);
    fs::write(&rules, crossed).unwrap();
    let mode = ConstraintMode::Warn;
    body.as_object_mut().unwrap().remove("resource_budgets");
    fs::write(&manifest, body.to_string()).unwrap();
    let independent_error = compile_archived_in(&manifest, mode).unwrap_err();
    let independent_error = format!("{independent_error:#}");
    assert!(
        independent_error.contains("unreachable"),
        "{independent_error}"
    );

    fs::write(&manifest, body.to_string()).unwrap();
    let term_error = build_archived_terms_in(&manifest, mode).unwrap_err();
    assert_eq!(format!("{term_error:#}"), independent_error);

    inputs.close().unwrap();
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    assert_eq!(
        saved.latency_bounds().unwrap(),
        Some(independent.latency_bounds)
    );

    // Test-only projection of the verified archive for exact physical inventory parity.
    let archived = serde_json::to_value(saved.fabric().unwrap()).unwrap();
    let oracle = serde_json::to_value(&independent.fabric).unwrap();
    let copper = |fabric: &Value, table: &str, key: &str| {
        fabric[table]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["medium"] == "copper")
            .map(|row| (row[key].as_str().unwrap().to_owned(), row.clone()))
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    for (table, key, count) in [("connections", "cable_name", 64), ("connectors", "id", 128)] {
        let expected = copper(&oracle, table, key);
        assert_eq!(expected.len(), count);
        assert_eq!(copper(&archived, table, key), expected);
    }
}

#[test]
fn closed_tray_peers_share_local_wiring_inside_a_unique_crossed_feeder_group() {
    use fabric_engine::{
        build::{
            expand::expand_rows,
            internal::{topology_for_owners, universe_boundary_evidence, InternalTopology},
            unit_graph::universe_islands,
        },
        model_store,
    };
    use std::collections::BTreeMap;

    let mut work = Vec::new();
    let mut mates = Vec::new();
    let mut owner_universe_work = Vec::new();
    for (copies, reverse) in [(4, false), (8, true)] {
        let fixture = stage_crossing_composite_child();
        let design = fixture.path().join("design.v");
        let first = std::fs::read_to_string(&design).unwrap();
        let (prefix, _) = first.rsplit_once("module design;").unwrap();
        let step = if reverse { copies - 1 } else { 1 };
        let peer = format!("(i + {step}) % {copies}");
        std::fs::write(&design, repeated_joined_source(prefix, copies, &peer)).unwrap();
        std::fs::write(fixture.path().join("constraints.tcl"), "").unwrap();

        let independent = build(&design).unwrap();
        let cx = independent.cx();
        let (model, _, _) = term_lower_with_report(&cx).unwrap();
        let root = cx.ids().root();
        let class = cx.internal_class(root);
        let owner_computes = || cx.counters()["OwnerTopology"].computes;
        let before_owner = owner_computes();
        let owner = topology_for_owners(&cx, class).unwrap().unwrap();
        assert_eq!(
            owner_computes(),
            before_owner,
            "ordinary lowering populated the owner fact"
        );
        let computed = || {
            cx.counters()
                .get("InternalTopology")
                .map_or(0, |count| count.computes)
        };
        let before_whole = computed();
        let whole = cx.get::<InternalTopology>(class).unwrap();
        let explicit_universes = computed() - before_whole;
        eprintln!("RT1047 producer copies={copies} reverse={reverse} owner_visits={} explicit_universes={explicit_universes}",owner.universe_subtree_visits);
        owner_universe_work.push((owner.universe_subtree_visits, explicit_universes));
        assert_eq!(whole.universe_subtree_visits, 1 + 2 * copies);
        let expected_islands = universe_islands(&independent.flat, "", "crossed feeders").unwrap();
        let actual_islands = whole.islands.as_ref().unwrap().as_ref().unwrap();
        let expected_islands = expected_islands.as_ref().unwrap();
        assert_eq!(actual_islands.at, "RT_UNIVERSE");
        assert_eq!(expected_islands.at, "");
        assert_eq!(
            actual_islands.non_device_vertices,
            expected_islands.non_device_vertices
        );
        assert_eq!(actual_islands.islands, expected_islands.islands);

        let compare = |got: &fabric_model::FabricDef| {
            assert_eq!(
                serde_json::to_value(&got.internal_topology).unwrap(),
                serde_json::to_value(&independent.flat.internal_topology).unwrap()
            );
            let routes = |fabric: &fabric_model::FabricDef| {
                let mut result = fabric
                    .connections
                    .iter()
                    .map(|row| {
                        let mut ends = [&row.src_path, &row.dst_path].map(String::as_str);
                        ends.sort_unstable();
                        (ends.map(str::to_owned), row.segment_cable_ids.clone())
                    })
                    .collect::<Vec<_>>();
                result.sort();
                result
            };
            assert_eq!(routes(got), routes(&independent.flat));
            for i in 0..copies {
                let peer = (i + step) % copies;
                let part = format!("pairs[{i}]/f/lead_a");
                let expected = [format!("pairs[{i}]/p/a/"), format!("pairs[{peer}]/p/t/")];
                let placed = got
                    .connections
                    .iter()
                    .find(|row| row.segment_cable_ids.contains(&part))
                    .unwrap();
                for prefix in expected {
                    assert!(
                        placed.src_path.starts_with(&prefix)
                            || placed.dst_path.starts_with(&prefix)
                    );
                }
            }
        };
        compare(&expand_rows(&model).unwrap());
        let boundary = universe_boundary_evidence(&cx, root).unwrap();
        assert!(!boundary.external.is_empty() && boundary.external.len() % copies == 0);
        assert!(!boundary.aliases.is_empty() && boundary.aliases.len() % copies == 0);
        assert!(boundary
            .terminal_nets
            .keys()
            .all(|(path, _)| !path.ends_with("/lead_a") && !path.ends_with("/lead_b")));
        let partition = |mapped: &BTreeMap<(String, String), usize>| {
            let mut grouped = BTreeMap::<_, Vec<_>>::new();
            for (port, net) in mapped {
                grouped.entry(net).or_default().push(port.clone());
            }
            let mut partitions = grouped.into_values().collect::<Vec<_>>();
            partitions.sort();
            partitions
        };
        let parts = partition(&boundary.terminal_nets);
        assert!(!parts.is_empty() && parts.len() % copies == 0);

        let public = build_archived_terms(&design).unwrap();
        let saved = tempfile::tempdir().unwrap();
        let reopened = match model_store::physical::build_archive(
            &design,
            saved.path(),
            Default::default(),
            false,
        ) {
            Ok(_) => {
                drop(fixture);
                let (_, db) = model_store::physical::open_archive(saved.path()).unwrap();
                model_store::physical::load_primary(&db).unwrap().model
            }
            Err(_) => {
                drop(fixture);
                public.stored.model
            }
        };
        compare(&expand_rows(&reopened).unwrap());

        eprintln!(
            "closed tray peers copies={copies} reverse={reverse} ordinary={:?} whole={:?} raw={}",
            owner.closed_peer_work, whole.closed_peer_work, owner.raw_attachment_rows
        );
        eprintln!(
            "RT1047 internal attachment admission copies={copies}: {:?}",
            whole.internal_mate_work,
        );
        work.push((owner.closed_peer_work, whole.closed_peer_work));
        mates.push(whole.internal_mate_work);
    }
    assert_eq!(mates, [(2, 6), (2, 14)]);
    assert_eq!(
        work, [((0, 0), (0, 0)), ((0, 0), (0, 0))],
        "closed internal-link checks should read their shared admission, without rebuilding raw peer rows"
    );
    assert_eq!(owner_universe_work, [(0, 1), (0, 1)],
        "ordinary lowering and the owner consumer need only each checked child; the explicit whole graph stays available");
}

#[test]
fn exported_private_peer_keeps_the_actual_parent_failure() {
    let fixture = stage_crossing_composite_child();
    let design = fixture.path().join("design.v");
    let original = std::fs::read_to_string(&design).unwrap();
    let (prefix, _) = original.rsplit_once("module design;").unwrap();
    let mut source = repeated_joined_source(prefix, 4, "(i + 1) % 4");
    for (from, to) in [
        (
            "module tray(inout wire [1:0] port);",
            "module tray(inout wire [1:0] port, inout wire open_peer);",
        ),
        ("wire peer0, peer1;", "wire peer1;"),
        (".peer(peer0)", ".peer(open_peer)"),
        (".a(peer0)", ".a(open_peer)"),
        (
            "module pod(inout wire a_end, tray_end);",
            "module pod(inout wire a_end, tray_end, open_peer);",
        ),
        (
            "tray t(.port({tray_port[1], tray_end}));",
            "tray t(.port({tray_port[1], tray_end}), .open_peer(open_peer));",
        ),
        (
            "wire [4-1:0] a, b;",
            "wire [4-1:0] a, b; wire joined_peers;",
        ),
        (
            "pod p(.a_end(a[i]), .tray_end(b[i]));",
            "pod p(.a_end(a[i]), .tray_end(b[i]), .open_peer(joined_peers));",
        ),
    ] {
        assert_eq!(source.matches(from).count(), 1, "{from}");
        source = source.replace(from, to);
    }
    std::fs::write(&design, source).unwrap();
    std::fs::write(fixture.path().join("constraints.tcl"), "").unwrap();

    let devices = fixture.path().join("devices.json");
    let mut library: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&devices).unwrap()).unwrap();
    let parts = library["components"].as_array_mut().unwrap();
    let chip = parts
        .iter()
        .find(|part| part["id"] == "composite.chip.v1")
        .unwrap();
    let mode = chip["modes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|mode| mode["id"] == "link")
        .unwrap()
        .clone();
    let mut interface = chip["interfaces"]["peer"].clone();
    interface["binding"]["terminals"] = serde_json::json!(["peer"]);
    let tray = parts
        .iter_mut()
        .find(|part| part["id"] == "composite.tray.v1")
        .unwrap();
    tray["modes"].as_array_mut().unwrap().push(mode);
    tray["interfaces"]["open_peer"] = interface;
    tray["terminals"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "id":"peer", "modes":["link"], "logical_index":2,
            "export":{"instance":["h0"], "interface":"peer", "bit":0}
        }));
    std::fs::write(devices, library.to_string()).unwrap();

    let independent = compile_archived_in(&design, Default::default()).unwrap_err();
    let ordinary = build_archived_terms(&design).unwrap_err();
    let expected = "internal link pairs[0]/p/t/link/a needs exactly one endpoint, got 4";
    eprintln!("RT1047 private crossing oracle={independent:#}; ordinary={ordinary:#}");
    assert_eq!(
        strip_internal_topology_scope(&format!("{independent:#}")),
        expected
    );
    assert_eq!(
        format!("{ordinary:#}"),
        format!("{expected} (internal topology of design)")
    );
}

#[test]
fn open_domains_keep_separate_physical_components_inside_repeated_banks() {
    use design_rows_law::{flat_rows, row_differences, word_rows};
    use fabric_engine::{
        build::{design_rows::design_rows, domain_reps::RepClaims, term_lower, BuildCx},
        model_store::{self, StoredModel},
        term_graph::{
            self,
            connectivity::KIND_ENDPOINT,
            folds,
            local_graph::{rows_from_model, LocalGraphs},
            physical_cuts::separated_repeated_domain_scopes,
        },
        verilog,
    };
    use fabric_model::optical::ConstraintMode;

    let source = stage_stated_outside_pods(3, true);
    let design = source.path().join("design.v");
    let prior = std::fs::read_to_string(&design).unwrap();
    let banks = prior.replace("module design;", "module bank;");
    assert_ne!(prior, banks);
    let banks = format!("{banks}\nmodule design; bank west(); bank east(); endmodule\n");
    std::fs::write(&design, &banks).unwrap();

    let independent = build(&design).unwrap();
    let preparation = independent.cx();
    let model = term_lower(&preparation).unwrap();
    let cx = independent.cx();
    let reps = cx.get::<RepClaims>(Whole).unwrap();
    assert_eq!(reps.domain_weights, [2, 2, 2]);
    assert_eq!(cx.claim_placement_listings(), 0);
    let actual = design_rows(&cx, &model).unwrap();
    let expected = flat_rows(&independent.flat).unwrap();
    for (id, row) in word_rows(&actual) {
        let row = row.unwrap_or_else(|why| panic!("{id}: {why}"));
        let differences = row_differences(expected.get(id), row.as_ref());
        assert!(differences.is_empty(), "{id}: {differences:?}");
    }
    assert_eq!(cx.claim_placement_listings(), 0, "{:?}", cx.counters());
    assert!(!cx.counters().contains_key("SkeletonAll"));
    let _checked = build_archived_terms(&design).unwrap();
    let archive = tempfile::tempdir().unwrap();
    let sealed = model_store::physical::build_archive(
        &design,
        archive.path(),
        ConstraintMode::Strict,
        false,
    )
    .unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    let replay_seal = model_store::physical::rebuild_matching(
        &design,
        replay_dir.path(),
        ConstraintMode::Strict,
        &sealed.seal,
    )
    .unwrap();
    assert_eq!(
        (&replay_seal.model_id, &replay_seal.sha256),
        (&sealed.seal.model_id, &sealed.seal.sha256)
    );

    let crossed = banks.replace(
        "pod p(.up(bus[2*i+:2]));",
        "pod p(.up({bus[i < 2 ? (2*(1-i)+1) : (2*i+1)], bus[2*i]}));",
    );
    assert_ne!(crossed, banks);
    std::fs::write(&design, crossed).unwrap();
    let expected = compile_archived_in(&design, ConstraintMode::Strict).unwrap_err();
    let expected = format!("{expected:#}");
    assert!(expected.contains("east/pods[0]/p"), "{expected}");
    assert!(expected.contains("are unreachable"), "{expected}");
    let actual = build_archived_terms(&design).unwrap_err();
    assert_eq!(format!("{actual:#}"), expected);

    // Reuse the placed topology before checking bounds. Both the separated and
    // crossed models hold two class-marked endpoints in each of six components.
    // Only the declaring copies associated with those markers have changed.
    let project = Project::load(&design).unwrap();
    let (registry, _) = verilog::read_specifications(&project).unwrap();
    let mut blocks = elaborator()
        .elaborate_blocks(&project, &Default::default())
        .unwrap();
    blocks.order_term_cells().unwrap();
    let scoped = scoped_of(&project, &blocks).unwrap().unwrap();
    let cx = BuildCx::new(&blocks, &registry)
        .unwrap()
        .with_scoped(&scoped);
    let model = term_lower(&cx).unwrap();
    let mut crossed = StoredModel::new(model).unwrap();
    crossed.bindings = fabric_engine::build::term_build::term_bindings(&cx).unwrap();
    let mut graph = term_graph::derive(&crossed).unwrap();
    folds::add_fold_tables(&cx, &crossed.model, &mut graph).unwrap();
    crossed.graph = graph;
    source.close().unwrap();
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let stored = model_store::physical::load_for_graph(&db).unwrap();
    for (expected, model) in [(true, stored), (false, crossed)] {
        let rows = rows_from_model(&model.model, &model.graph).unwrap();
        let root = i64::from(model.model.root.0);
        let graph = LocalGraphs::from_rows(&rows, root).unwrap();
        let summary = graph.physical_components();
        assert_eq!(
            summary.closed_components.get(&(KIND_ENDPOINT, 0, 2)),
            Some(&6),
            "separated={expected}: {summary:?}"
        );
        assert_eq!(
            separated_repeated_domain_scopes(&model.model, &graph, &rows)
                .unwrap()
                .is_some(),
            expected
        );
    }
}

#[test]
fn stock_rack_frontier_uses_the_actual_swapped_asic_ports() {
    use fabric_engine::{
        build::{expand::expand_rows, internal::topology_for_owners, LocalCell},
        model_store,
    };

    let stock = root().join("examples/designs/nvl72-gb200");
    let fixture = corpus_checks::minimal::stage(&stock, &Default::default());
    let manifest = fixture.design.with_file_name("design.json");
    let original = compile_archived_in(&manifest, Default::default()).unwrap();
    let original = original.fabric.internal_topology.unwrap();
    let two_ports = |view: &fabric_model::internal_topology::InternalTopologyView| {
        [0, 1].map(|gpu| {
            let path = format!("rack0/gpus[{gpu}]/asics[0]/incidence");
            view.logical_links
                .iter()
                .find(|link| link.id.as_cow() == path)
                .unwrap()
                .to_port
                .as_cow()
                .into_owned()
        })
    };
    let original_ports = two_ports(&original);
    assert_ne!(original_ports[0], original_ports[1]);

    let mut project: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    let sources = project["sources"].as_array_mut().unwrap();
    let library = sources
        .iter_mut()
        .find(|value| {
            value
                .as_str()
                .is_some_and(|path| path.ends_with("/nvidia_nvl72_logical.v"))
        })
        .unwrap();
    let parent = fixture.design.parent().unwrap();
    let original_scene = std::fs::read_to_string(parent.join(library.as_str().unwrap())).unwrap();
    *library = serde_json::json!("logical.v");
    std::fs::write(&manifest, serde_json::to_vec(&project).unwrap()).unwrap();
    let landing = "asic_ports[(a/2)*144+(a%2)*72+g]";
    assert_eq!(original_scene.matches(landing).count(), 1);
    let staged = parent.join("logical.v");
    std::fs::write(
        &staged,
        original_scene.replace(
            landing,
            "asic_ports[(a/2)*144+(a%2)*72+((a == 0 && g < 2) ? (1 - g) : g)]",
        ),
    )
    .unwrap();
    let wanted = compile_archived_in(&manifest, Default::default()).unwrap();
    let wanted = wanted.fabric.internal_topology.unwrap();
    let [first, second] = original_ports;
    assert_eq!(two_ports(&wanted), [second, first]);
    let source = build(&manifest).unwrap();
    let cx = source.cx();
    term_lower_with_report(&cx).unwrap();
    let rack = cx.ids().child(cx.ids().root(), LocalCell(0));
    let projected = topology_for_owners(&cx, cx.internal_class(rack))
        .unwrap()
        .unwrap();
    assert_eq!(projected.universe_subtree_visits, 0);
    assert_eq!(projected.logical_links.len(), 1296);

    let _actual = build_archived_terms(&manifest).unwrap();
    let archive = tempfile::tempdir().unwrap();
    build_test_archive(&manifest, archive.path(), Default::default()).unwrap();

    std::fs::write(
        &staged,
        original_scene.replace(
            landing,
            "asic_ports[(a/2)*144+(a%2)*72+((a == 0 && g == 0) ? 1 : g)]",
        ),
    )
    .unwrap();
    let independent = compile_archived_in(&manifest, Default::default()).unwrap_err();
    let ordinary = build_archived_terms(&manifest).unwrap_err();
    let expected = "duplicate rack internal link endpoint occupancy";
    eprintln!("RT1047 rack occupancy oracle={independent:#}; ordinary={ordinary:#}");
    assert!(format!("{independent:#}").contains(expected));
    assert!(format!("{ordinary:#}").contains(expected));

    drop(fixture);
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let stored = model_store::physical::load_primary(&db).unwrap().model;
    let saved = expand_rows(&stored).unwrap().internal_topology.unwrap();
    assert_eq!(
        serde_json::to_value(saved).unwrap(),
        serde_json::to_value(wanted).unwrap()
    );
}

#[test]
fn a_shared_switch_inside_each_repeated_bank_keeps_exact_domain_shorts() {
    use design_rows_law::{flat_rows, row_differences, word_rows};
    use fabric_analysis::check_summary::PartitionSummary;
    use fabric_engine::build::{design_rows::design_rows, domain_reps::RepClaims, term_lower};

    for copies in [2, 12] {
        let source = stage_mids_sharing_a_leaf(copies, 8);
        let design = source.path().join("design.v");
        let independent = build(&design).unwrap();
        let model = term_lower(&independent.cx()).unwrap();
        let cx = independent.cx();
        let reps = cx.get::<RepClaims>(Whole).unwrap();
        assert_eq!(reps.domain_weights, [copies as u128; 8]);
        assert_eq!(cx.claim_placement_listings(), 0);
        let actual = design_rows(&cx, &model).unwrap();
        let expected = flat_rows(&independent.flat).unwrap();
        for (id, row) in word_rows(&actual) {
            let row = row.unwrap_or_else(|why| panic!("{id}: {why}"));
            let differences = row_differences(expected.get(id), row.as_ref());
            assert!(differences.is_empty(), "{id}: {differences:?}");
        }
        let PartitionSummary::Shorts {
            num_components,
            declared_domains,
            shorts,
        } = actual.partitions.unwrap()
        else {
            panic!("both physical groups contain several authored domains");
        };
        assert_eq!(
            (num_components, declared_domains, shorts.len()),
            (copies, 8 * copies, copies)
        );
        let mut bank_names = (0..copies)
            .map(|bank| format!("mids[{bank}]/m"))
            .collect::<Vec<_>>();
        bank_names.sort_unstable();
        for (bank, short) in bank_names.iter().zip(&shorts) {
            assert_eq!(short.vertices, 33);
            assert_eq!(short.domains.len(), 8);
            for (pod, (_, member)) in short.domains.iter().enumerate() {
                assert_eq!(member, &format!("{bank}/pods[{pod}]/p/a/nic0"));
            }
        }
        assert_eq!(cx.claim_placement_listings(), 0, "{:?}", cx.counters());
        assert!(!cx.counters().contains_key("SkeletonAll"));
        let build = build_archived_terms(&design).unwrap();
        assert_eq!(
            build.checks.design.partitions,
            PartitionSummary::Shorts {
                num_components,
                declared_domains,
                shorts
            }
        );
    }

    // A genuine cable now joins the two banks. Each keeps its local reachable
    // domains, but the shared prototype cannot stand for the joined graph.
    let source = stage_mids_sharing_a_leaf(2, 8);
    let design = source.path().join("design.v");
    let joined = std::fs::read_to_string(&design)
        .unwrap()
        .replace("module mid;", "module mid(inout wire exterior);")
        .replace("wire [15:0] lp;", "wire [15:0] lp; assign lp[15] = exterior;")
        .replace("j < 8", "j < 7")
        .replace("module design;", "module design; wire [1:0] outside; rt_fiber #(.LENGTH_MM(1000)) trunk(.a(outside[0]), .b(outside[1]));")
        .replace("mid m();", "mid m(.exterior(outside[i]));");
    std::fs::write(&design, joined).unwrap();
    let independent = build(&design).unwrap();
    let expected = flat_rows(&independent.flat).unwrap();
    let build = build_archived_terms(&design).unwrap();
    let rows = fabric_engine::term_graph::local_graph::rows_from_model(
        &build.stored.model,
        &build.stored.graph,
    )
    .unwrap();
    let graph = fabric_engine::term_graph::local_graph::LocalGraphs::from_rows(
        &rows,
        i64::from(build.stored.model.root.0),
    )
    .unwrap();
    assert!(
        fabric_engine::build::domains::SharedIsland::prove(&build.stored.model, &graph)
            .unwrap()
            .is_none()
    );
    let partition = build.checks.design.partitions;
    let worded = fabric_validate::graph::word_no_partitions(&partition);
    let differences = row_differences(expected.get("graph.no_partitions"), Some(&worded));
    assert!(differences.is_empty(), "{differences:?}");
    assert!(
        matches!(
            partition,
            PartitionSummary::Shorts {
                num_components: 1,
                declared_domains: 14,
                ..
            }
        ),
        "{partition:?}"
    );
}

#[test]
fn two_closed_bank_types_do_not_list_their_placed_domain_claims() {
    use design_rows_law::{flat_rows, row_differences, word_rows};
    use fabric_analysis::check_summary::PartitionSummary;
    use fabric_engine::build::{design_rows::design_rows, domain_reps::RepClaims, term_lower};

    let source = stage_mids_sharing_a_leaf(2, 8);
    let design = source.path().join("design.v");
    let original = std::fs::read_to_string(&design).unwrap();
    let (prototypes, root) = original.split_once("module design;").unwrap();
    let (_, bank) = prototypes.split_once("module mid;").unwrap();
    let second = bank.replace("j < 8", "j < 6");
    let first = root.strip_suffix("endmodule\n").unwrap();
    let design_text = format!(
        "{prototypes}module east;{second}module design;{first}
         genvar e;
         for (e = 0; e < 3; e = e + 1) begin : east
             east m();
         end
         endmodule\n"
    );
    std::fs::write(&design, &design_text).unwrap();

    let independent = build(&design).unwrap();
    let model = term_lower(&independent.cx()).unwrap();
    let cx = independent.cx();
    let reps = cx.get::<RepClaims>(Whole).unwrap();
    let mut weights = reps.domain_weights.clone();
    weights.sort_unstable();
    assert_eq!(weights, [vec![2; 8], vec![3; 6]].concat());
    assert_eq!(cx.claim_placement_listings(), 0);
    let actual = design_rows(&cx, &model).unwrap();
    let expected = flat_rows(&independent.flat).unwrap();
    for (id, row) in word_rows(&actual) {
        let row = row.unwrap_or_else(|why| panic!("{id}: {why}"));
        let differences = row_differences(expected.get(id), row.as_ref());
        assert!(differences.is_empty(), "{id}: {differences:?}");
    }
    let PartitionSummary::Shorts {
        num_components,
        declared_domains,
        shorts,
    } = actual.partitions.unwrap()
    else {
        panic!("both bank types have authored shorts");
    };
    assert_eq!((num_components, declared_domains, shorts.len()), (5, 34, 5));
    assert_eq!(
        shorts
            .iter()
            .map(|short| short.domains.len())
            .collect::<Vec<_>>(),
        [6, 6, 6, 8, 8]
    );
    assert_eq!(cx.claim_placement_listings(), 0, "{:?}", cx.counters());
    assert!(!cx.counters().contains_key("SkeletonAll"));

    let joined = design_text
        .replace("module mid;", "module mid(inout wire exterior);")
        .replace("module east;", "module east(inout wire exterior);")
        .replace(
            "wire [15:0] lp;",
            "wire [15:0] lp; assign lp[15] = exterior;",
        )
        .replace("j < 8", "j < 7")
        .replace(
            "module design;",
            "module design; wire [1:0] left; wire [2:0] right;
             rt_fiber #(.LENGTH_MM(1000)) join_banks(.a(left[0]), .b(right[0]));",
        )
        .replace("mid m();", "mid m(.exterior(left[i]));")
        .replace("east m();", "east m(.exterior(right[e]));");
    std::fs::write(&design, joined).unwrap();
    let independent = build(&design).unwrap();
    let comparison = flat_rows(&independent.flat).unwrap();
    let build = build_archived_terms(&design).unwrap();
    let summary = build.checks.design.partitions;
    let actual = fabric_validate::graph::word_no_partitions(&summary);
    assert!(row_differences(comparison.get("graph.no_partitions"), Some(&actual)).is_empty());
    let PartitionSummary::Shorts {
        num_components,
        declared_domains,
        shorts,
    } = summary
    else {
        panic!("the cable must join the two cohorts");
    };
    assert_eq!((num_components, declared_domains), (4, 32));
    assert!(shorts.iter().any(|short| short.domains.len() == 13));
    let rows = fabric_engine::term_graph::local_graph::rows_from_model(
        &build.stored.model,
        &build.stored.graph,
    )
    .unwrap();
    let graph = fabric_engine::term_graph::local_graph::LocalGraphs::from_rows(
        &rows,
        i64::from(build.stored.model.root.0),
    )
    .unwrap();
    assert!(
        fabric_engine::build::domains::SharedIsland::prove(&build.stored.model, &graph)
            .unwrap()
            .is_none()
    );
}

#[test]
fn nested_closed_bank_types_keep_the_first_authored_tier_for_each_short() {
    use design_rows_law::{flat_rows, row_differences, word_rows};
    use fabric_analysis::check_summary::PartitionSummary;
    use fabric_engine::build::{design_rows::design_rows, term_lower};

    let source = stage_mids_sharing_a_leaf(2, 8);
    let path = source.path().join("design.v");
    let source_text = std::fs::read_to_string(&path).unwrap();
    let (prototypes, _) = source_text.split_once("module design;").unwrap();
    let (_, bank) = prototypes.split_once("module mid;").unwrap();
    let smaller = bank
        .replace("j < 8", "j < 6")
        .replace("rt_leaf16", "rt_spine16");
    std::fs::write(
        &path,
        format!(
            "{prototypes}module smaller;{smaller}
             module pair;
             smaller a();
             mid z();
             endmodule
             module design;
             genvar i;
             for (i = 0; i < 2; i = i + 1) begin : banks
                 pair bank();
             end
             endmodule"
        ),
    )
    .unwrap();
    let independent = build(&path).unwrap();
    let model = term_lower(&independent.cx()).unwrap();
    let cx = independent.cx();
    let actual = design_rows(&cx, &model).unwrap();
    let expected = flat_rows(&independent.flat).unwrap();
    for (id, row) in word_rows(&actual) {
        let row = row.unwrap_or_else(|why| panic!("{id}: {why}"));
        let differences = row_differences(expected.get(id), row.as_ref());
        assert!(differences.is_empty(), "{id}: {differences:?}");
    }
    let PartitionSummary::Shorts {
        num_components,
        declared_domains,
        shorts,
    } = actual.partitions.unwrap()
    else {
        panic!("each placed bank contains a shared component");
    };
    assert_eq!((num_components, declared_domains, shorts.len()), (4, 28, 4));
    assert_eq!(
        shorts
            .iter()
            .map(|short| short.domains[0].1.as_str())
            .collect::<Vec<_>>(),
        [
            "banks[0]/bank/a/pods[0]/p/a/nic0",
            "banks[1]/bank/a/pods[0]/p/a/nic0",
            "banks[0]/bank/z/pods[0]/p/a/nic0",
            "banks[1]/bank/z/pods[0]/p/a/nic0",
        ]
    );
    assert_eq!(cx.claim_placement_listings(), 0, "{:?}", cx.counters());

    let build = build_archived_terms(&path).unwrap();
    let PartitionSummary::Shorts { shorts: held, .. } = build.checks.design.partitions else {
        panic!("the ordinary source entry must hold the same four shorts");
    };
    assert_eq!(held, shorts);
}

#[test]
fn placed_jtag_through_a_bound_owner_retains_each_live_contact() {
    use fabric_engine::{build::expand::expand_rows, model_store};

    let fixture = stage_checked_owner_reference();
    let design = fixture.path().join("design.v");
    let mut source = std::fs::read_to_string(&design).unwrap();
    for (before, after) in [
        ("module st_board(input wire p12v, inout wire nic, inout wire usb);",
         "module st_board(input wire p12v, inout wire nic, usb, trace_tck, die_tck, die_tms);"),
        ("st_trace_jtag tck_trace(.a(tck), .b(ball_tck));",
         "st_trace_jtag tck_trace(.a(tck), .b(trace_tck));"),
        (".tck(ball_tck), .tms(ball_tms)", ".tck(die_tck), .tms(die_tms)"),
        ("st_trace_jtag tms_trace(.a(tms), .b(ball_tms));", ""),
        ("module st_node(input wire ac, inout wire nic, inout wire usb);",
         "module st_node(input wire ac, inout wire nic, usb, trace_tck, die_tck, die_tms);"),
        ("st_board board(.p12v(p12v), .nic(nic), .usb(usb));",
         "st_board board(.p12v(p12v), .nic(nic), .usb(usb), .trace_tck(trace_tck), .die_tck(die_tck), .die_tms(die_tms));"),
        ("wire node_ac, node_nic;", "wire node_ac, node_nic; wire [2:0] inherited_jtag;"),
        ("st_node node(.ac(node_ac), .nic(node_nic), .usb(usb[n]));",
         "st_node node(.ac(node_ac), .nic(node_nic), .usb(usb[n]), .trace_tck(inherited_jtag[1]), .die_tck(inherited_jtag[n+1]), .die_tms(inherited_jtag[n]));"),
    ] {
        assert_eq!(source.matches(before).count(), 1, "{before}");
        source = source.replace(before, after);
    }
    std::fs::write(&design, source).unwrap();

    // The existing board trace and die contact are still the two endpoints.
    // The illustrative fixture brings them out as link interfaces so that the
    // explicit trace realizes the connection closed by the enclosing rack.
    let package = fixture.path().join("package.json");
    let mut specs: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&package).unwrap()).unwrap();
    let jtag = specs["components"][0]["modes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|mode| mode["id"] == "jtag")
        .unwrap()
        .clone();
    for part in specs["components"].as_array_mut().unwrap() {
        for iface in ["tck", "tms"] {
            part["interfaces"][iface]["granularity"] = "link".into();
        }
    }
    std::fs::write(&package, specs.to_string()).unwrap();

    let site = fixture.path().join("site-and-network.json");
    let mut specs: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&site).unwrap()).unwrap();
    let children = specs["components"].as_array_mut().unwrap();
    for part in children {
        let exports = match part["id"].as_str() {
            Some("site-to-die.board.v1") => [("tck_trace", "b"), ("pkg", "tck"), ("pkg", "tms")],
            Some("site-to-die.node.v1") => [
                ("board", "trace_tck"),
                ("board", "die_tck"),
                ("board", "die_tms"),
            ],
            _ => continue,
        };
        part["modes"].as_array_mut().unwrap().push(jtag.clone());
        for (terminal, (instance, interface)) in
            ["trace_tck", "die_tck", "die_tms"].into_iter().zip(exports)
        {
            part["interfaces"][terminal] = serde_json::json!({"direction":"inout","granularity":"link",
                "binding":{"kind":"fixed","terminals":[terminal]}});
            part["terminals"]
                .as_array_mut()
                .unwrap()
                .push(serde_json::json!({
                    "id":terminal,"modes":["jtag"],
                    "export":{"instance":[instance],"interface":interface,"bit":0}
                }));
        }
    }
    std::fs::write(&site, specs.to_string()).unwrap();

    let design = fixture.path().join("design.json");
    let script = fixture.path().join("constraints.tcl");
    let mut rules = std::fs::read_to_string(&script).unwrap().replace(
        "foreach pin {tck tms tdi tdo} {",
        "if {$n == 0} {set live_jtag {tck tdi tdo}} else {set live_jtag {tms tdi tdo}}\n        foreach pin $live_jtag {",
    );
    let existing_rules = rules.clone();
    rules.push_str(
        r#"
set_property RT_NO_CONNECT true [get_pins -regexp {.*nodes\[0\]/node/board/pkg/die/tms$}]
set_property RT_NO_CONNECT true [get_pins -regexp {.*nodes\[1\]/node/board/pkg/die/tck$}]
"#,
    );
    std::fs::write(&script, &rules).unwrap();
    let independent = compile_archived_in(&design, Default::default()).unwrap();
    let result = build_archived_terms(&design);
    eprintln!(
        "RT1047 no-connect ordinary={:?}",
        result.as_ref().map(|_| ())
    );
    let physical = independent
        .fabric
        .internal_topology
        .as_ref()
        .unwrap()
        .instances
        .iter()
        .flat_map(|instance| {
            instance
                .topology
                .links
                .iter()
                .filter(|link| link.id.ends_with("/tck_trace/attachment/b"))
                .map(move |link| {
                    (
                        instance.owner_path.as_str(),
                        link.to.port.as_deref().unwrap(),
                    )
                })
        })
        .collect::<Vec<_>>();
    assert_eq!(physical.len(), 4, "{physical:?}");
    for &(owner, port) in &physical {
        assert_eq!(
            port,
            if owner.contains("nodes[0]") {
                "tck"
            } else {
                "tms"
            },
            "{owner}"
        );
    }
    std::fs::write(&script, &existing_rules).unwrap();
    let plain_reference = compile_archived_in(&design, Default::default()).unwrap();
    let plain = build_archived_terms(&design);
    eprintln!("RT1047 no-connect absent={:?}", plain.as_ref().map(|_| ()));
    std::fs::write(&script, &rules).unwrap();
    use fabric_engine::build::internal::{topology_for_owners, ContextTopologies};
    for authored_no_connect in [true, false] {
        if !authored_no_connect {
            std::fs::write(
                &script,
                rules
                    .lines()
                    .filter(|line| !line.contains("RT_NO_CONNECT"))
                    .collect::<Vec<_>>()
                    .join("\n"),
            )
            .unwrap();
        }
        let built = build(&design).unwrap();
        let cx = built.cx();
        term_lower_with_report(&cx).unwrap();
        fabric_engine::build::board_check::check(&cx).unwrap();
        for label in ["st_node", "st_rack"] {
            let term = cx
                .ids()
                .keys()
                .find(|&term| cx.ids().name(term) == label)
                .unwrap();
            let ordinary = topology_for_owners(&cx, cx.internal_class(term))
                .unwrap()
                .unwrap();
            let before = cx.counters()["ContextTopologies"].computes;
            let contexts = cx.get::<ContextTopologies>(term).unwrap();
            let derived = cx.counters()["ContextTopologies"].computes - before;
            eprintln!("RT1047 B4 {label} noconn={authored_no_connect} owner_visits={} owner_raw={} ctx_visits={:?} ctx_added={derived}",
                ordinary.universe_subtree_visits, ordinary.raw_attachment_rows,
                contexts.iter().map(|ctx| ctx.universe_subtree_visits).collect::<Vec<_>>());
            if label == "st_rack" {
                assert_eq!(
                    ordinary.universe_subtree_visits, 1,
                    "ordinary rack rows reuse both checked node contexts"
                );
                assert_eq!(
                    derived, 1,
                    "the explicit placed rack stays cold after ordinary lowering"
                );
                assert_eq!(contexts[0].universe_subtree_visits, 7);
            }
        }
    }
    std::fs::write(&script, &rules).unwrap();
    let actual = result.unwrap();
    assert!(actual.stored.model.placements.is_empty());
    let _plain = plain.unwrap();
    let model = &actual.stored.model;
    let (&node, _) = model
        .terms
        .iter()
        .find(|(_, term)| term.variant_of.is_none() && term.label == "st_node")
        .unwrap();
    let mut partitions = std::collections::BTreeMap::new();
    for context in &model.contexts.terms[node.0 as usize] {
        let inherited = context
            .fact_texts
            .iter()
            .filter(|fact| fact.starts_with("inherited net "))
            .collect::<Vec<_>>();
        assert!(!inherited.is_empty());
        *partitions.entry(inherited).or_insert(0) += context.weight;
    }
    let weights = partitions.values().copied().collect::<Vec<_>>();
    assert_eq!(weights, [2, 2]);
    let archive = tempfile::tempdir().unwrap();
    let sealed =
        model_store::physical::build_archive(&design, archive.path(), Default::default(), false)
            .unwrap();
    std::fs::write(&script, &existing_rules).unwrap();
    let plain_archive = tempfile::tempdir().unwrap();
    let plain_sealed = model_store::physical::build_archive(
        &design,
        plain_archive.path(),
        Default::default(),
        false,
    )
    .unwrap();
    std::fs::write(&script, &rules).unwrap();
    eprintln!(
        "RT1047 contextual rack plain archive={} model={}",
        plain_sealed.seal.sha256, plain_sealed.seal.model_id
    );
    eprintln!(
        "RT1836 node partitions={partitions:?} archive={} model={}",
        sealed.seal.sha256, sealed.seal.model_id
    );

    let wrong = rules.replace(
        r"nodes\[1\]/node/board/pkg/die/tck$",
        r"nodes\[1\]/node/board/pkg/die/tms$",
    );
    assert_ne!(wrong, rules);
    std::fs::write(&script, wrong).unwrap();
    let expected = compile_archived_in(&design, Default::default()).unwrap_err();
    let actual = build_archived_terms(&design).unwrap_err();
    let expected = format!("{expected:#}");
    assert!(
        expected.contains("board no-connect check failed, 2 finding(s)")
            && expected.contains("terminal tms of SITE/hall/row/racks[0]/rack/nodes[1]/"),
        "{expected}"
    );
    assert_eq!(format!("{actual:#}"), expected);

    // The rack owns the node's exported boundary terminal. Its existing
    // peer makes this declaration a real failure at the enclosing owner.
    let wrong_owner = format!(
        "{rules}\nset_property RT_NO_CONNECT true [get_pins -regexp {{.*nodes\\[0\\]/node/trace_tck$}}]\n"
    );
    std::fs::write(&script, wrong_owner).unwrap();
    let expected = compile_archived_in(&design, Default::default()).unwrap_err();
    let actual = build_archived_terms(&design)
        .err()
        .expect("the enclosing owner still checks the connected boundary pin");
    let expected = format!("{expected:#}");
    assert!(
        expected.contains("board no-connect check failed, 2 finding(s)")
            && expected.contains("terminal trace_tck of SITE/hall/row/racks[0]/rack/nodes[0]/node"),
        "{expected}"
    );
    assert_eq!(format!("{actual:#}"), expected);

    std::fs::write(&script, &rules).unwrap();
    let hdl = design.with_file_name("design.v");
    let source = std::fs::read_to_string(&hdl).unwrap();
    let before = ".die_tms(inherited_jtag[n])";
    assert_eq!(source.matches(before).count(), 1);
    std::fs::write(&hdl, source.replace(before, ".die_tms(inherited_jtag[0])")).unwrap();
    let expected = compile_archived_in(&design, Default::default()).unwrap_err();
    let actual = build_archived_terms(&design).unwrap_err();
    let expected = format!("{expected:#}");
    assert!(
        expected.contains("nodes[1]/node/board/tck_trace/b needs exactly one endpoint, got 0"),
        "{expected}"
    );
    assert!(format!("{actual:#}").contains(&expected), "{actual:#}");

    let plain_rules = rules
        .lines()
        .filter(|line| !line.contains("RT_NO_CONNECT"))
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(&script, plain_rules).unwrap();
    let rack_net = "wire [2:0] pdu_out, p;";
    let loop_net = "wire [2:0] inherited_jtag;";
    assert_eq!(source.matches(rack_net).count(), 1);
    assert_eq!(source.matches(loop_net).count(), 1);
    let cross = source
        .replace(rack_net, "wire [2:0] pdu_out, p; wire cross_peer;")
        .replace(
            loop_net,
            "wire [2:0] inherited_jtag;
            if (n == 0) begin : first_cross
                assign cross_peer = inherited_jtag[1];
            end else begin : later_cross
                assign cross_peer = inherited_jtag[2];
            end",
        );
    std::fs::write(&hdl, cross).unwrap();
    let expected = compile_archived_in(&design, Default::default()).unwrap_err();
    let actual = build_archived_terms(&design).unwrap_err();
    let expected_raw = format!("{expected:#}");
    let expected = strip_internal_topology_scope(&expected_raw);
    assert!(
        expected.contains("nodes[0]/node/board/tck_trace/b needs exactly one endpoint, got 2"),
        "{expected}"
    );
    assert_eq!(
        format!("{actual:#}"),
        format!("{expected} (internal topology of st_rack)")
    );

    drop(fixture);
    for (archive_dir, reference) in [
        (archive.path(), &independent.fabric),
        (plain_archive.path(), &plain_reference.fabric),
    ] {
        let (_, db) = model_store::physical::open_archive(archive_dir).unwrap();
        let saved_store = model_store::physical::load_for_graph(&db).unwrap();
        let reopened = &saved_store.model;
        let replayed = expand_rows(reopened).unwrap();
        assert_eq!(
            serde_json::to_value(replayed.internal_topology).unwrap(),
            serde_json::to_value(&reference.internal_topology).unwrap()
        );
        assert_eq!(
            serde_json::to_value(replayed.connections).unwrap(),
            serde_json::to_value(&reference.connections).unwrap()
        );
        for &(owner, port) in &physical {
            let placed_term = reopened.variant_term_at(owner).unwrap_or_else(|| {
                reopened
                    .chain_of_path(owner)
                    .unwrap()
                    .into_iter()
                    .fold(reopened.root, |cur, ord| {
                        reopened.cells_of(cur)[ord as usize].child
                    })
            });
            let link = saved_store
                .graph
                .packed("tg_internal_link")
                .iter()
                .filter(|row| row.int("term").unwrap() == i64::from(placed_term.0))
                .flat_map(|row| row.internal_link_items().unwrap())
                .find(|link| link.id.ends_with("/tck_trace/attachment/b"))
                .unwrap();
            assert!(link.a.ends_with("/tck_trace/b"), "{link:?}");
            assert_eq!(link.b, format!("board/pkg/die/{port}"), "{owner}");
            // A matching trace alone is insufficient if the saved domain has
            // silently moved its member to the node's boundary signal.
            let contact = format!("{owner}/{}", link.b);
            assert!(
                replayed.required_reachability_domains["domain:recovery"].contains(&contact),
                "missing recovery contact {contact}"
            );
        }
    }
}

#[test]
fn two_component_shapes_in_one_repeated_owner_use_facts() {
    use design_rows_law::{flat_rows, row_differences, word_rows};
    use fabric_analysis::check_summary::PartitionSummary;
    use fabric_engine::build::{design_rows::design_rows, term_lower};

    let source = stage_mids_sharing_a_leaf(2, 8);
    let path = source.path().join("design.v");
    let original = std::fs::read_to_string(&path).unwrap();
    let (pod, remainder) = original.split_once("module mid;").unwrap();
    let through_spine = pod.replace("module pod(", "module side(");
    let with_both = remainder
        .replace(
            "wire [15:0] lp;",
            "wire [15:0] lp; wire [15:0] sp; rt_spine16 spine(.p(sp));",
        )
        .replace(
            "end endgenerate\nendmodule\nmodule design;",
            "end endgenerate
             genvar k;
             for (k = 0; k < 6; k = k + 1) begin : smaller
                 side p(.up(sp[2*k+1:2*k]));
             end
             endmodule
             module design;",
        );
    let different_tiers = format!("{pod}{through_spine}module mid;{with_both}");
    let constraint_path = source.path().join("constraints.tcl");
    let original = std::fs::read_to_string(&constraint_path).unwrap();
    let on_spine = original.replace("current_block pod", "current_block side");
    std::fs::write(&constraint_path, format!("{original}\n{on_spine}")).unwrap();

    let same_tier = different_tiers
        .replace("rt_leaf16 leaf", "rt_leaf16 z_later")
        .replace("rt_spine16 spine", "rt_leaf16 a_first");
    for (source, expected_sizes) in [(&different_tiers, [8, 8, 6, 6]), (&same_tier, [6, 8, 6, 8])] {
        std::fs::write(&path, source).unwrap();
        let independent = build(&path).unwrap();
        let model = term_lower(&independent.cx()).unwrap();
        let cx = independent.cx();
        let actual = design_rows(&cx, &model).unwrap();
        let expected = flat_rows(&independent.flat).unwrap();
        for (id, row) in word_rows(&actual) {
            let row = row.unwrap_or_else(|why| panic!("{id}: {why}"));
            let differences = row_differences(expected.get(id), row.as_ref());
            assert!(differences.is_empty(), "{id}: {differences:?}");
        }
        let PartitionSummary::Shorts {
            num_components,
            declared_domains,
            shorts,
        } = actual.partitions.unwrap()
        else {
            panic!("two independent components in each of two physical owners");
        };
        assert_eq!((num_components, declared_domains, shorts.len()), (4, 28, 4));
        assert_eq!(
            shorts
                .iter()
                .map(|short| short.domains.len())
                .collect::<Vec<_>>(),
            expected_sizes
        );
        assert_eq!(cx.claim_placement_listings(), 0, "{:?}", cx.counters());

        let held = build_archived_terms(&path).unwrap();
        let PartitionSummary::Shorts { shorts: saved, .. } = held.checks.design.partitions else {
            panic!("the ordinary source entry must preserve the weighted finding order");
        };
        assert_eq!(saved, shorts);
    }

    // Exchanging one terminal from each group keeps the two component
    // sizes, but their required pair memberships no longer stay inside.
    let crossed = different_tiers
        .replace(
            "rt_leaf16 leaf(.p(lp));",
            "rt_leaf16 leaf(.p({lp[15:1], sp[0]}));",
        )
        .replace(
            "rt_spine16 spine(.p(sp));",
            "rt_spine16 spine(.p({sp[15:1], lp[0]}));",
        );
    assert_ne!(crossed, different_tiers);
    std::fs::write(&path, crossed).unwrap();
    let expected =
        compile_archived_in(&path, fabric_model::optical::ConstraintMode::Strict).unwrap_err();
    let expected = format!("{expected:#}");
    assert!(expected.contains("are unreachable"), "{expected}");
    let actual = build_archived_terms(&path).unwrap_err();
    assert_eq!(format!("{actual:#}"), expected);
}

#[test]
fn an_existing_component_samples_its_exact_placed_domain_without_claims() {
    use fabric_engine::build::graph_fabric::{fabric_components, least_members};
    let source = stage_mids_sharing_a_leaf(12, 8);
    let path = source.path().join("design.v");
    let independent = build(&path).unwrap();
    let prior = independent.cx();
    let components = fabric_components(&prior).unwrap();
    assert!(
        components.unsupported.is_none(),
        "{:?}",
        components.unsupported
    );
    assert_eq!(components.domains.len(), 96);
    assert_eq!(
        prior.claim_placement_listings(),
        0,
        "{:?}",
        prior.counters()
    );
    let reader = independent.cx();
    for copy in [2, 10] {
        let branch = format!("mids[{copy}]/m/pods[3]/p");
        let key = format!(
            "domain:{}",
            fabric_model::identifier_escape::escape(&format!("{branch}:fabric"))
        );
        let (index, domain) = components
            .domains
            .iter()
            .enumerate()
            .find(|(_, row)| row.name == key)
            .unwrap();
        assert!(domain.declared);
        assert_eq!(domain.members, 2);
        let component = domain.components[0];
        let expected = [format!("{branch}/a/nic0"), format!("{branch}/b/nic0")];
        let mut oracle = independent.flat.required_reachability_domains[&key].clone();
        oracle.sort_by(|a, b| fabric_model::path_order::compare_paths(a, b));
        assert_eq!(oracle, expected);

        assert_eq!(
            least_members(&reader, &components, component, index, 0).unwrap(),
            [] as [String; 0]
        );
        assert_eq!(
            least_members(&reader, &components, component, index, 1).unwrap(),
            [expected[0].clone()]
        );
        assert_eq!(
            least_members(&reader, &components, component, index, 2).unwrap(),
            expected
        );
    }
    assert_eq!(
        reader.claim_placement_listings(),
        0,
        "{:?}",
        reader.counters()
    );
}

#[test]
fn a_repeated_attachment_sampler_keeps_the_complete_graph_order() {
    use design_rows_law::flat_rows;
    use fabric_engine::build::graph_bridges::sample_attachment_bridges;
    let source = stage_mids_sharing_a_leaf(12, 8);
    let path = source.path().join("design.v");
    let independent = build(&path).unwrap();
    let row = flat_rows(&independent.flat)
        .unwrap()
        .remove("graph.no_bridges")
        .unwrap();
    let row = serde_json::to_value(row).unwrap();
    assert_eq!(row["details"]["endpoint_attachment_cable_bridges"], 192);
    let expected =
        serde_json::from_value::<Vec<String>>(row["details"]["sample_attachment_bridges"].clone())
            .unwrap();
    assert_eq!(
        expected.len(),
        fabric_analysis::check_summary::BRIDGE_SAMPLE
    );
    let cx = independent.cx();
    assert!(sample_attachment_bridges(&cx, 0).unwrap().is_empty());
    assert_eq!(sample_attachment_bridges(&cx, 1).unwrap(), &expected[..1]);
    assert_eq!(
        sample_attachment_bridges(&cx, expected.len()).unwrap(),
        expected
    );
    assert_eq!(cx.claim_placement_listings(), 0, "{:?}", cx.counters());
}

#[test]
fn repeated_skeleton_preserves_actual_named_and_cell_scope_ordinals() {
    use fabric_engine::build::skeleton::SkeletonAll;
    let scoped = stage_two_pods_with_a_cell_scope();
    std::fs::write(
        scoped.path().join("constraints.tcl"),
        r#"current_block pod {
    set_property RT_REACHABILITY_TERMINALS [list {*}[get_pins hosts/a/nic] {*}[get_pins hosts/b/nic]] [get_cells hosts]
    set_property RT_MAX_HOP_COUNT 7 [get_cells hosts]
}"#,
    ).unwrap();
    for source in [stage_mids_sharing_a_leaf(12, 8), scoped] {
        let input = source.path().join("design.v");
        let independent = build(&input).unwrap();
        let cx = independent.cx();
        let skeleton = cx.get::<SkeletonAll>(Whole).unwrap();
        assert!(skeleton.unsupported.is_none(), "{:?}", skeleton.unsupported);
        let expected = independent
            .flat
            .required_reachability_domains
            .keys()
            .collect::<Vec<_>>();
        assert_eq!(skeleton.components.len(), expected.len());
        for (rank, (component, key)) in skeleton.components.iter().zip(&expected).enumerate() {
            assert!(
                component.unsupported.is_none(),
                "{:?}",
                component.unsupported
            );
            assert_eq!((component.domain, &component.key), (rank, *key));
            let members = &independent.flat.required_reachability_domains[*key];
            let mut positions = component
                .groups
                .iter()
                .flat_map(|group| group.intervals.iter())
                .flat_map(|(lo, hi)| *lo..=*hi)
                .collect::<Vec<_>>();
            positions.sort_unstable();
            assert_eq!(
                positions,
                (0..members.len() as u64).collect::<Vec<_>>(),
                "{key}"
            );
        }
        assert_eq!(cx.claim_placement_listings(), 0, "{:?}", cx.counters());
    }
}

#[test]
fn repeated_skeleton_keeps_the_forwarding_port_membership_path() {
    use fabric_engine::build::skeleton::SkeletonAll;
    let source = stage_mids_sharing_a_leaf(2, 8);
    let rules = source.path().join("constraints.tcl");
    let authored = std::fs::read_to_string(&rules).unwrap();
    std::fs::write(&rules, format!(r#"{authored}
current_block mid {{
    create_network_domain forwarding
    set_property RT_REACHABILITY_TERMINALS [list {{*}}[get_pins {{leaf/p[0]}}]] [get_domains forwarding]
    set_property RT_MAX_HOP_COUNT 8 [get_domains forwarding]
}}
"#)).unwrap();
    let path = source.path().join("design.v");
    let independent = build(&path).unwrap();
    let cx = independent.cx();
    let current = cx.get::<SkeletonAll>(Whole).unwrap();
    assert!(current.unsupported.is_none(), "{:?}", current.unsupported);
    assert_eq!(
        current
            .components
            .iter()
            .map(|component| &component.key)
            .collect::<Vec<_>>(),
        independent
            .flat
            .required_reachability_domains
            .keys()
            .collect::<Vec<_>>(),
    );
    let forwarding = current
        .components
        .iter()
        .filter(|component| component.key.ends_with("%3Aforwarding"))
        .collect::<Vec<_>>();
    assert_eq!(forwarding.len(), 2);
    for component in forwarding {
        assert_eq!(
            independent.flat.required_reachability_domains[&component.key].len(),
            1
        );
        assert!(!component.port_groups.is_empty(), "{:?}", component.key);
    }
    assert_eq!(cx.claim_placement_listings(), 0, "{:?}", cx.counters());
}

fn stage_shared_switch_domains(copies: usize, split: bool) -> tempfile::TempDir {
    let source = stage_open_pods(copies);
    let dir = source.path();
    for (name, upstream) in [
        (
            "modeled.v",
            "examples/designs/lane-shuffle-two-stage/components.v",
        ),
        (
            "modeled.json",
            "specifications/configured/lane-shuffle-two-stage.json",
        ),
    ] {
        std::fs::copy(root().join(upstream), dir.join(name)).unwrap();
    }
    let manifest = dir.join("design.json");
    let mut config: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    config["sources"] = serde_json::json!(["design.v", "modeled.v"]);
    config["specifications"] = serde_json::json!(["illustrative.json", "modeled.json"]);
    std::fs::write(manifest, config.to_string()).unwrap();
    let cables = 2 * copies;
    let switches = if split {
        format!(
            "wire near, far;
             ls_spine #(.PORTS({near_ports})) leaf(.p({{near,bus[{copies}:0]}}));
             ls_spine #(.PORTS({far_ports})) second(.p({{far,bus[{last}:{far_start}]}}));
             rt_fiber #(.LENGTH_MM(1000)) transit(.a(near),.b(far));",
            near_ports = copies + 2,
            far_ports = copies,
            last = cables - 1,
            far_start = copies + 1
        )
    } else {
        format!("ls_spine #(.PORTS({cables})) leaf(.p(bus));")
    };
    std::fs::write(
        dir.join("design.v"),
        format!(
            "module pod(inout wire [1:0] up);
                 wire na, nb;
                 rt_server a(.uplink(na)); rt_server b(.uplink(nb));
                 rt_fiber #(.LENGTH_MM(1000)) ca(.a(na),.b(up[0]));
                 rt_fiber #(.LENGTH_MM(1500)) cb(.a(nb),.b(up[1]));
             endmodule
             module design;
                 wire [{last}:0] bus; genvar i;
                 for (i=0; i<{copies}; i=i+1) begin : pods
                     pod p(.up(bus[2*i+:2]));
                 end
                 {switches}
             endmodule",
            last = cables - 1
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("constraints.tcl"),
        "current_block pod {
            create_network_domain fabric
            set_property RT_REACHABILITY_TERMINALS [list {*}[get_pins a/uplink] {*}[get_pins b/uplink]] [get_domains fabric]
            set_property RT_MAX_HOP_COUNT 8 [get_domains fabric]
            set_property RT_MAX_LATENCY_PS 20000000 [get_domains fabric]
         }",
    )
    .unwrap();
    source
}

fn with_accepted_domain_shorts<T>(
    constraints_file: &std::path::Path,
    domains: &[String],
    f: impl FnOnce() -> T,
) -> T {
    let original = std::fs::read_to_string(constraints_file).unwrap();
    let mut script = original.clone();
    script.push('\n');
    for i in 0..domains.len() {
        script.push_str(&format!("create_plane shared_p{i}\n"));
    }
    script.push_str("current_block design {\n");
    for (i, domain) in domains.iter().enumerate() {
        script.push_str(&format!(
            "  set_property RT_PLANE_FROM_DOMAIN [get_domains {{{domain}}}] [get_planes shared_p{i}]\n"
        ));
    }
    script.push_str("}\n");
    script.push_str(
        "set shared_c [create_contract shared_ok]\n\
         set_property RT_CONTRACT_PLANES [get_planes -glob {shared_p*}] $shared_c\n\
         set_property RT_CONTRACT_DISJOINT {switch} $shared_c\n\
         set_property RT_CONTRACT_SEVERITY warning $shared_c\n",
    );
    std::fs::write(constraints_file, script).unwrap();
    let out = f();
    std::fs::write(constraints_file, original).unwrap();
    out
}

fn assert_physical_latency_bounds(
    path: &std::path::Path,
    expected: &fabric_model::latency::LatencyBounds,
) {
    use fabric_engine::{build::hop_bound::HopFact, model_store::physical, term_graph::Val};
    use std::collections::BTreeMap;

    let archive = tempfile::tempdir().unwrap();
    let (bounds, saved_opt) =
        match physical::build_archive(path, archive.path(), expected.constraints, false) {
            Ok(sealed) => {
                let (_, db) = physical::open_archive(archive.path()).unwrap();
                let saved = physical::load_primary(&db).unwrap();
                let bounds = saved.latency_bounds().unwrap().unwrap();
                assert_eq!(sealed.checks.latency.as_ref(), Some(&bounds));
                (bounds, Some(saved))
            }
            Err(error) => {
                let failed = error
                    .downcast::<physical::FailedChecks>()
                    .unwrap_or_else(|e| panic!("unexpected build_archive error: {e:#}"));
                (failed.checks.latency.unwrap(), None)
            }
        };
    assert_eq!(bounds.constraints, expected.constraints);
    assert_eq!(
        bounds.domains.iter().map(|d| d.instances).sum::<u64>(),
        expected.domains.len() as u64
    );
    let mut folded_figures = BTreeMap::<_, u64>::new();
    for rep in &bounds.domains {
        let mut single = rep.clone();
        single.instances = 1;
        assert!(
            expected.domains.contains(&single),
            "representative {:?} missing from flat domains",
            single.domain
        );
        *folded_figures
            .entry((
                rep.bounded,
                rep.max_ps,
                rep.worst_ps,
                format!("{:?}", rep.state),
                rep.terminals,
                rep.classes.len(),
                rep.unstated.len(),
                rep.path_spread.is_some(),
            ))
            .or_default() += rep.instances;
    }
    let mut flat_figures = BTreeMap::<_, u64>::new();
    for d in &expected.domains {
        *flat_figures
            .entry((
                d.bounded,
                d.max_ps,
                d.worst_ps,
                format!("{:?}", d.state),
                d.terminals,
                d.classes.len(),
                d.unstated.len(),
                d.path_spread.is_some(),
            ))
            .or_default() += d.instances;
    }
    assert_eq!(folded_figures, flat_figures);

    if let Some(saved) = saved_opt {
        let mut hop_instances = 0u128;
        for row in saved.graph.rows("term_fact") {
            let [Val::Int(_), Val::Text(name), Val::Text(text)] = row.as_slice() else {
                continue;
            };
            if name == "hop_bounds" {
                let facts: Vec<HopFact> = serde_json::from_str(text).unwrap();
                for fact in &facts {
                    for rank in 0..fact.instances {
                        assert!(fact.covered_ordinal(rank).is_some());
                    }
                    hop_instances += fact.instances;
                }
            }
        }
        assert_eq!(hop_instances, expected.domains.len() as u128);
    }
}

#[test]
fn repeated_open_domains_with_one_shared_switch_use_one_bound() {
    use design_rows_law::{flat_rows, row_differences};
    use fabric_engine::{
        build::{
            design_rows::ROW_IDS,
            domains::{legacy_claims_built, Domains},
        },
        model_store, verilog,
    };
    use fabric_model::optical::ConstraintMode;
    bank_listing_isolation::run(
        "repeated_open_domains_with_one_shared_switch_use_one_bound",
        || {
            for (copies, split) in [(4, false), (12, false), (4, true)] {
                let source = stage_shared_switch_domains(copies, split);
                let design = source.path().join("design.v");
                let independent = compile_archived_in(&design, Default::default()).unwrap();
                let expected = &independent.latency_bounds;
                assert_eq!(expected.domains.len(), copies);
                assert_eq!(expected.domains[0].worst_ps, 7_000_000);
                assert!(expected.domains.iter().all(|row| row.terminals == 2));
                assert!(expected.domains.iter().all(|row| !row.exact));
                let built = build(&design).unwrap();
                let cx = built.cx();
                let domains = cx.get::<Domains>(Whole).unwrap();
                assert_eq!(domains.classes.len(), 1);
                assert_eq!(domains.classes[0].count, copies as u128);
                assert_eq!(domains.len(0), 2);
                let before = legacy_claims_built();
                let native = build_archived_terms(&design).unwrap();
                let listed = legacy_claims_built() - before;
                let latency = native.checks.latency_bounds.as_ref().unwrap();
                let mut compact = expected.clone();
                compact.domains[0].instances = if split { 2 } else { copies as u64 };
                if split {
                    compact.domains.remove(1);
                } else {
                    compact.domains.truncate(1);
                }
                assert_eq!(latency, &compact);
                assert_physical_latency_bounds(&design, expected);
                if split {
                    assert_eq!(expected.domains[copies / 2].worst_ps, 14_000_000);
                }
                let rows = flat_rows(&independent.fabric).unwrap();
                let actual =
                    fabric_verify::design_validation::composed_design_report_with_conductors(
                        &native.checks.design,
                        &native.facts.disclosures,
                        &[],
                        &native.checks.conductor_checks,
                    )
                    .unwrap()
                    .into_display_report()
                    .unwrap();
                for id in ROW_IDS {
                    let actual = actual.checks().iter().find(|row| row.check_name() == id);
                    let differences = row_differences(rows.get(id), actual);
                    assert!(differences.is_empty(), "{id}: {differences:?}");
                }
                assert_eq!(listed, 0, "the ordinary bound producer listed placements");
                let weights = if split {
                    vec![2, 1, 1]
                } else {
                    vec![copies as u128]
                };
                assert_eq!(
                    latency
                        .domains
                        .iter()
                        .map(|row| u128::from(row.instances))
                        .collect::<Vec<_>>(),
                    weights
                );

                let uncontracted_dir = tempfile::tempdir().unwrap();
                let before = legacy_claims_built();
                let failed = model_store::physical::build_archive(
                    &design,
                    uncontracted_dir.path(),
                    ConstraintMode::Strict,
                    false,
                )
                .err()
                .unwrap()
                .downcast::<model_store::physical::FailedChecks>()
                .unwrap();
                assert_eq!(legacy_claims_built() - before, 0);
                assert_eq!(failed.checks.latency.as_ref(), Some(latency));
                let native_owner = native.stored.model.cells[&native.stored.model.root]
                    .iter()
                    .find(|cell| cell.name == "pods[0]/p")
                    .unwrap()
                    .child;
                let native_hops: Vec<fabric_engine::build::hop_bound::HopFact> =
                    serde_json::from_str(
                        native
                            .stored
                            .graph
                            .term_fact(i64::from(native_owner.0), "hop_bounds")
                            .unwrap(),
                    )
                    .unwrap();
                assert_eq!(
                    native_hops
                        .iter()
                        .map(|row| row.instances)
                        .collect::<Vec<_>>(),
                    weights
                );

                let archive = tempfile::tempdir().unwrap();
                let short_domains: Vec<_> =
                    (0..copies).map(|i| format!("pods[{i}]/p:fabric")).collect();
                with_accepted_domain_shorts(
                    &source.path().join("constraints.tcl"),
                    &short_domains,
                    || {
                        let sealed = model_store::physical::build_archive(
                            &design,
                            archive.path(),
                            ConstraintMode::Strict,
                            false,
                        )
                        .unwrap();
                        let replay_dir = tempfile::tempdir().unwrap();
                        let replay_seal = model_store::physical::rebuild_matching(
                            &design,
                            replay_dir.path(),
                            ConstraintMode::Strict,
                            &sealed.seal,
                        )
                        .unwrap();
                        assert_eq!(
                            (&replay_seal.model_id, &replay_seal.sha256),
                            (&sealed.seal.model_id, &sealed.seal.sha256)
                        );
                    },
                );

                let constraints = source.path().join("constraints.tcl");
                let script = std::fs::read_to_string(&constraints).unwrap();
                let (cap, first, distance) = if split { (4, copies / 2, 7) } else { (3, 0, 4) };
                std::fs::write(
                    &constraints,
                    script.replace("RT_MAX_HOP_COUNT 8", &format!("RT_MAX_HOP_COUNT {cap}")),
                )
                .unwrap();
                let rejected = compile_archived_in(&design, Default::default()).unwrap_err();
                let actual = build_archived_terms(&design).unwrap_err();
                let words = format!("{rejected:#}");
                assert_eq!(format!("{actual:#}"), words);
                assert!(words.contains(&format!("path pods[{first}]/p/a/nic0 -> pods[{first}]/p/b/nic0 is {distance} graph-edge hops, exceeding {cap}")), "{words}");
                source.close().unwrap();
                assert!(!design.exists());
                let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
                let saved = model_store::physical::load_primary(&db).unwrap();
                let expected_saved = if split { expected } else { latency };
                assert_eq!(
                    saved.latency_bounds().unwrap().as_ref(),
                    Some(expected_saved)
                );
                let owner = saved.model.cells[&saved.model.root]
                    .iter()
                    .find(|cell| cell.name == "pods[0]/p")
                    .unwrap()
                    .child;
                let owner_latency = saved
                    .graph
                    .term_fact(i64::from(owner.0), "latency_bounds")
                    .map(|t| {
                        serde_json::from_str::<fabric_model::latency::LatencyBounds>(t).unwrap()
                    });
                assert_eq!(owner_latency.as_ref(), Some(expected_saved));
                let hops = saved
                    .graph
                    .term_fact(i64::from(owner.0), "hop_bounds")
                    .map(|t| {
                        serde_json::from_str::<Vec<fabric_engine::build::hop_bound::HopFact>>(t)
                            .unwrap()
                    })
                    .unwrap();
                assert_eq!(
                    hops.iter().map(|row| row.instances).sum::<u128>(),
                    copies as u128
                );
            }
        },
    );
}

fn stage_shared_switch_cohorts(first: usize, second: usize) -> tempfile::TempDir {
    let source = stage_shared_switch_domains(first + second, false);
    let file = source.path().join("design.v");
    let before = std::fs::read_to_string(&file).unwrap();
    let original = format!(
        "ls_spine #(.PORTS({})) leaf(.p(bus));",
        2 * (first + second)
    );
    let after = format!(
        "ls_spine #(.PORTS({})) leaf(.p(bus[{}:0]));
         ls_spine #(.PORTS({})) second(.p(bus[{}:{}]));",
        2 * first,
        2 * first - 1,
        2 * second,
        2 * (first + second) - 1,
        2 * first
    );
    assert_eq!(before.matches(&original).count(), 1);
    std::fs::write(file, before.replace(&original, &after)).unwrap();
    source
}

#[test]
fn repeated_open_domains_use_their_actual_shared_switch_range() {
    use design_rows_law::{flat_rows, row_differences};
    use fabric_engine::{
        build::{
            design_rows::ROW_IDS,
            domains::{legacy_claims_built, Domains},
        },
        model_store, verilog,
    };
    use fabric_model::optical::ConstraintMode;

    bank_listing_isolation::run(
        "repeated_open_domains_use_their_actual_shared_switch_range",
        || {
            let source = stage_shared_switch_cohorts(3, 5);
            let design = source.path().join("design.v");
            let independent = compile_archived_in(&design, Default::default()).unwrap();
            let expected = &independent.latency_bounds;
            assert_eq!(expected.domains.len(), 8);
            for (at, domain) in expected.domains.iter().enumerate() {
                let first = at < 3;
                assert_eq!(domain.worst_ps, 7_000_000);
                assert_eq!(domain.unstated[0].instances, if first { 6 } else { 10 });
                assert_eq!(
                    domain.unstated[0].example,
                    if first {
                        "pods[0]/p/a/nic0 -> leaf/p0"
                    } else {
                        "pods[3]/p/a/nic0 -> second/p0"
                    },
                );
            }
            let built = build(&design).unwrap();
            let cx = built.cx();
            let domains = cx.get::<Domains>(Whole).unwrap();
            assert_eq!(domains.classes.len(), 1);
            assert_eq!(domains.classes[0].count, 8);
            let before = legacy_claims_built();
            let native = build_archived_terms(&design).unwrap();
            let listed = legacy_claims_built() - before;
            let compact = native.checks.latency_bounds.as_ref().unwrap();
            assert_physical_latency_bounds(&design, expected);
            let rows = flat_rows(&independent.fabric).unwrap();
            let actual = fabric_verify::design_validation::composed_design_report_with_conductors(
                &native.checks.design,
                &native.facts.disclosures,
                &[],
                &native.checks.conductor_checks,
            )
            .unwrap()
            .into_display_report()
            .unwrap();
            for id in ROW_IDS {
                let row = actual.checks().iter().find(|row| row.check_name() == id);
                let differences = row_differences(rows.get(id), row);
                assert!(differences.is_empty(), "{id}: {differences:?}");
            }
            assert_eq!(
                listed, 0,
                "the normal source build listed its repeated claims"
            );
            assert_eq!(
                compact
                    .domains
                    .iter()
                    .map(|d| d.instances)
                    .collect::<Vec<_>>(),
                [3, 5]
            );
            for (entry, independent) in compact
                .domains
                .iter()
                .zip([&expected.domains[0], &expected.domains[3]])
            {
                let mut actual = entry.clone();
                actual.instances = 1;
                assert_eq!(&actual, independent);
            }

            let archive = tempfile::tempdir().unwrap();
            let short_domains: Vec<_> = (0..8).map(|i| format!("pods[{i}]/p:fabric")).collect();
            with_accepted_domain_shorts(
                &source.path().join("constraints.tcl"),
                &short_domains,
                || {
                    let sealed = model_store::physical::build_archive(
                        &design,
                        archive.path(),
                        ConstraintMode::Strict,
                        false,
                    )
                    .unwrap();
                    let replay_dir = tempfile::tempdir().unwrap();
                    let replay_seal = model_store::physical::rebuild_matching(
                        &design,
                        replay_dir.path(),
                        ConstraintMode::Strict,
                        &sealed.seal,
                    )
                    .unwrap();
                    assert_eq!(
                        (&replay_seal.model_id, &replay_seal.sha256),
                        (&sealed.seal.model_id, &sealed.seal.sha256)
                    );
                },
            );
            let rules = source.path().join("constraints.tcl");
            let authored = std::fs::read_to_string(&rules).unwrap();
            std::fs::write(
                &rules,
                authored.replace("RT_MAX_HOP_COUNT 8", "RT_MAX_HOP_COUNT 3"),
            )
            .unwrap();
            let flat = compile_archived_in(&design, Default::default()).unwrap_err();
            let term = build_archived_terms(&design).unwrap_err();
            assert_eq!(format!("{term:#}"), format!("{flat:#}"));
            assert!(format!("{flat:#}").contains(
                "path pods[0]/p/a/nic0 -> pods[0]/p/b/nic0 is 4 graph-edge hops, exceeding 3"
            ));
            source.close().unwrap();
            let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
            let saved = model_store::physical::load_primary(&db).unwrap();
            assert_eq!(saved.latency_bounds().unwrap().as_ref(), Some(compact));
            let owner = saved.model.cells[&saved.model.root]
                .iter()
                .find(|cell| cell.name == "pods[0]/p")
                .unwrap()
                .child;
            let hops = saved
                .graph
                .term_fact(i64::from(owner.0), "hop_bounds")
                .map(|t| {
                    serde_json::from_str::<Vec<fabric_engine::build::hop_bound::HopFact>>(t)
                        .unwrap()
                })
                .unwrap();
            assert_eq!(
                hops.iter().map(|entry| entry.instances).collect::<Vec<_>>(),
                [3, 5]
            );
        },
    );
}

#[test]
fn shared_switch_ranges_keep_the_first_stated_latency_failure() {
    use fabric_engine::verilog;

    for (later, first_rejected) in [(5, 3), (9, 10)] {
        let source = stage_shared_switch_cohorts(3, later);
        let design = source.path().join("design.v");
        let hdl = std::fs::read_to_string(&design).unwrap();
        let original = "ls_spine #(.PORTS(6)) leaf(.p(bus[5:0]));";
        assert_eq!(hdl.matches(original).count(), 1);
        std::fs::write(
            &design,
            hdl.replace(
                original,
                "wire [9:0] unused; rt_leaf16 leaf(.p({unused,bus[5:0]}));",
            ),
        )
        .unwrap();

        let cold = compile_archived_in(&design, Default::default()).unwrap();
        let weighted = build_archived_terms(&design).unwrap();
        let compact = weighted.checks.latency_bounds.as_ref().unwrap();
        let expected = &cold.latency_bounds.domains;
        let first = &expected[0];
        let first_long = expected
            .iter()
            .find(|row| row.worst_ps == 7_000_000)
            .unwrap();
        assert_eq!(first.worst_ps, 0);
        assert_eq!(
            first_long.furthest.0,
            format!("pods[{first_rejected}]/p/a/nic0")
        );
        let mut expected = cold.latency_bounds.clone();
        expected.domains = vec![first.clone(), first_long.clone()];
        expected.domains[0].instances = 3;
        expected.domains[1].instances = later as u64;
        assert_eq!(compact, &expected);
        assert_physical_latency_bounds(&design, &cold.latency_bounds);

        let rules = source.path().join("constraints.tcl");
        let authored = std::fs::read_to_string(&rules).unwrap();
        std::fs::write(
            &rules,
            authored.replace("RT_MAX_LATENCY_PS 20000000", "RT_MAX_LATENCY_PS 6000000"),
        )
        .unwrap();
        let flat = compile_archived_in(&design, Default::default()).unwrap_err();
        let term = build_archived_terms(&design).unwrap_err();
        let words = format!("{flat:#}");
        assert_eq!(format!("{term:#}"), words);
        assert!(
            words.contains(&format!(
                "pods[{first_rejected}]/p/a/nic0 -> pods[{first_rejected}]/p/b/nic0"
            )) && words.contains("7000000"),
            "{words}"
        );
    }
}

fn stage_two_shared_switch_classes(copies: usize, distinct: bool) -> tempfile::TempDir {
    let source = stage_shared_switch_domains(copies, false);
    let file = source.path().join("design.v");
    let hdl = std::fs::read_to_string(&file).unwrap();
    let top = hdl.split_once("module design;").unwrap().1;
    let top = top
        .replace(
            &format!("wire [{}:0] bus", 2 * copies - 1),
            &format!("wire [{}:0] bus", 4 * copies - 1),
        )
        .replace("up(bus[2*i+:2])", "up(bus[4*i+:4])")
        .replace(
            &format!(".PORTS({})", 2 * copies),
            &format!(".PORTS({})", 4 * copies),
        );
    let top = if distinct {
        let original = format!("ls_spine #(.PORTS({})) leaf(.p(bus));", 4 * copies);
        let separate = format!(
            "wire [{end}:0] alpha_ports, beta_ports;
             genvar g;
             for (g=0; g<{copies}; g=g+1) begin : edges
                 assign alpha_ports[2*g+:2] = bus[4*g+:2];
                 assign beta_ports[2*g+:2] = bus[4*g+2+:2];
             end
             ls_spine #(.PORTS({width})) leaf(.p(alpha_ports));
             ls_spine #(.PORTS({width})) second(.p(beta_ports));",
            width = 2 * copies,
            end = 2 * copies - 1,
        );
        assert_eq!(top.matches(&original).count(), 1);
        top.replace(&original, &separate)
    } else {
        top
    };
    std::fs::write(
        file,
        format!(
            "module pod(inout wire [3:0] up);
                wire na, nb, nc, nd;
                rt_server a(.uplink(na)); rt_server b(.uplink(nb));
                rt_server c(.uplink(nc)); rt_server d(.uplink(nd));
                rt_fiber #(.LENGTH_MM(1000)) ca(.a(na),.b(up[0]));
                rt_fiber #(.LENGTH_MM(1500)) cb(.a(nb),.b(up[1]));
                rt_fiber #(.LENGTH_MM(2000)) cc(.a(nc),.b(up[2]));
                rt_fiber #(.LENGTH_MM(2500)) cd(.a(nd),.b(up[3]));
             endmodule
             module design;{top}"
        ),
    )
    .unwrap();
    std::fs::write(
        source.path().join("constraints.tcl"),
        "current_block pod {
            create_network_domain alpha
            create_network_domain beta
            set_property RT_REACHABILITY_TERMINALS [list {*}[get_pins a/uplink] {*}[get_pins b/uplink]] [get_domains alpha]
            set_property RT_REACHABILITY_TERMINALS [list {*}[get_pins c/uplink] {*}[get_pins d/uplink]] [get_domains beta]
            set_property RT_MAX_HOP_COUNT 8 [get_domains alpha]
            set_property RT_MAX_HOP_COUNT 8 [get_domains beta]
            set_property RT_MAX_LATENCY_PS 20000000 [get_domains alpha]
            set_property RT_MAX_LATENCY_PS 20000000 [get_domains beta]
         }",
    )
    .unwrap();
    source
}

#[test]
fn distinct_repeated_declarations_share_one_physical_switch() {
    use design_rows_law::{flat_rows, row_differences};
    use fabric_engine::{
        build::{
            design_rows::ROW_IDS,
            domains::{legacy_claims_built, Domains},
        },
        model_store, verilog,
    };
    use fabric_model::optical::ConstraintMode;
    bank_listing_isolation::run(
        "distinct_repeated_declarations_share_one_physical_switch",
        || {
            for distinct in [false, true] {
                let source = stage_two_shared_switch_classes(4, distinct);
                let design = source.path().join("design.v");
                let independent = compile_archived_in(&design, Default::default()).unwrap();
                let expected = &independent.latency_bounds;
                assert_eq!(expected.domains.len(), 8);
                assert!(expected
                    .domains
                    .iter()
                    .all(|row| row.terminals == 2 && row.worst_ps == 7_000_000));
                assert!(expected
                    .domains
                    .iter()
                    .all(|row| row.unstated[0].instances == if distinct { 8 } else { 16 }));
                let built = build(&design).unwrap();
                let cx = built.cx();
                let classes = cx.get::<Domains>(Whole).unwrap();
                assert_eq!(
                    classes
                        .classes
                        .iter()
                        .map(|class| class.count)
                        .collect::<Vec<_>>(),
                    [4, 4]
                );
                let before = legacy_claims_built();
                let native = build_archived_terms(&design).unwrap();
                let listed = legacy_claims_built() - before;
                let compact = native.checks.latency_bounds.as_ref().unwrap();
                let rows = flat_rows(&independent.fabric).unwrap();
                let actual =
                    fabric_verify::design_validation::composed_design_report_with_conductors(
                        &native.checks.design,
                        &native.facts.disclosures,
                        &[],
                        &native.checks.conductor_checks,
                    )
                    .unwrap()
                    .into_display_report()
                    .unwrap();
                for id in ROW_IDS {
                    let row = actual.checks().iter().find(|row| row.check_name() == id);
                    assert!(row_differences(rows.get(id), row).is_empty(), "{id}");
                }
                assert_physical_latency_bounds(&design, expected);
                assert_eq!(
                    listed, 0,
                    "the complete mixed declaring class proof listed placements"
                );
                assert_eq!(
                    compact
                        .domains
                        .iter()
                        .map(|row| row.instances)
                        .collect::<Vec<_>>(),
                    [4, 4]
                );
                let archive = tempfile::tempdir().unwrap();
                let short_domains: Vec<_> = (0..4)
                    .flat_map(|i| [format!("pods[{i}]/p:alpha"), format!("pods[{i}]/p:beta")])
                    .collect();
                with_accepted_domain_shorts(
                    &source.path().join("constraints.tcl"),
                    &short_domains,
                    || {
                        let sealed = model_store::physical::build_archive(
                            &design,
                            archive.path(),
                            ConstraintMode::Strict,
                            false,
                        )
                        .unwrap();
                        let replay_dir = tempfile::tempdir().unwrap();
                        let replay_seal = model_store::physical::rebuild_matching(
                            &design,
                            replay_dir.path(),
                            ConstraintMode::Strict,
                            &sealed.seal,
                        )
                        .unwrap();
                        assert_eq!(
                            (&replay_seal.model_id, &replay_seal.sha256),
                            (&sealed.seal.model_id, &sealed.seal.sha256)
                        );
                    },
                );
                source.close().unwrap();
                let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
                let saved = model_store::physical::load_primary(&db).unwrap();
                assert_eq!(saved.latency_bounds().unwrap().as_ref(), Some(compact));
                let owner = saved.model.cells[&saved.model.root]
                    .iter()
                    .find(|cell| cell.name == "pods[0]/p")
                    .unwrap()
                    .child;
                let hops = saved
                    .graph
                    .term_fact(i64::from(owner.0), "hop_bounds")
                    .map(|t| {
                        serde_json::from_str::<Vec<fabric_engine::build::hop_bound::HopFact>>(t)
                            .unwrap()
                    })
                    .unwrap();
                assert_eq!(
                    hops.iter().map(|row| row.instances).collect::<Vec<_>>(),
                    [4, 4]
                );
            }
        },
    );
}

fn stage_open_panel_domains(copies: usize, exterior_cable: bool) -> tempfile::TempDir {
    let dir = stage_spr_weighted_island();
    let path = dir.path();
    let spec = path.join("devices.json");
    let mut specs: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&spec).unwrap()).unwrap();
    let switch = specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|part| part["id"] == "spr.switch.v1")
        .unwrap();
    let pin = switch["terminals"][0].clone();
    let pins = (0..2 * copies)
        .map(|index| format!("p{index}"))
        .collect::<Vec<_>>();
    switch["terminals"] = pins
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let mut pin = pin.clone();
            pin["id"] = name.clone().into();
            pin["logical_index"] = index.into();
            pin
        })
        .collect::<Vec<_>>()
        .into();
    switch["interfaces"]["p"]["binding"]["terminals"] = pins.into();
    let patch = specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|part| part["id"] == "spr.patch.v1")
        .unwrap();
    patch["source"]["title"] = "Configured fixture figure".into();
    patch["cable"]["propagation_delay"] = serde_json::json!({
        "value":{"literal":5000}, "unit":"picoseconds_per_meter"
    });
    std::fs::write(spec, specs.to_string()).unwrap();
    let source = path.join("design.v");
    let authored = r#"
(* blackbox, rt_spec="spr.computer.v1" *) module host(inout wire p); endmodule
(* blackbox, rt_spec="spr.switch.v1" *) module switch(inout wire [PORT_COUNT:0] p); endmodule
(* blackbox, rt_spec="spr.panel.v1" *) module panel(inout wire front,back); endmodule
(* blackbox, rt_spec="spr.patch.v1" *) module patch(inout wire a,b); endmodule
(* rt_spec="spr.src_rack.v1" *)
module pod(inout wire [1:0] out);
    wire a_nic, z_nic, af, ab, zf, zb;
    host a(.p(a_nic)), z(.p(z_nic));
    panel ap(.front(af),.back(ab)), zp(.front(zf),.back(zb));
    patch ai(.a(a_nic),.b(af)), zi(.a(z_nic),.b(zf));
    patch ao(.a(ab),.b(out[0])), zo(.a(zb),.b(out[1]));
endmodule
module design;
    wire [PORT_COUNT:0] ports;
    genvar i;
    for (i=0; i<COPIES; i=i+1) begin : pods
        pod p(.out(ports[2*i+:2]));
    end
    switch leaf(.p(ports));
endmodule
"#;
    let authored = if exterior_cable {
        authored
            .replace("ao(.a(ab),.b(out[0])), zo", "zo")
            .replace(
                "    patch zo",
                "    assign out[0] = ab;
    patch zo",
            )
            .replace(
                "    wire [PORT_COUNT:0] ports;",
                "    wire [PORT_COUNT:0] ports, exports;",
            )
            .replace("genvar i;", "genvar i,j;")
            .replace(
                "        pod p(.out(ports[2*i+:2]));",
                "        pod p(.out(exports[2*i+:2]));",
            )
            .replace(
                "    switch leaf",
                "    for (j=0; j<COPIES; j=j+1) begin : exterior
        patch ao(.a(exports[2*j]),.b(ports[2*j]));
        assign ports[2*j+1] = exports[2*j+1];
    end
    switch leaf",
            )
    } else {
        authored.to_owned()
    };
    std::fs::write(
        source,
        authored
            .replace("PORT_COUNT", &(2 * copies - 1).to_string())
            .replace("COPIES", &copies.to_string()),
    )
    .unwrap();
    std::fs::write(
        path.join("constraints.tcl"),
        r#"
current_block pod {
    set_property RT_RACK_U 1 [get_cells ap]
    set_property RT_RACK_U 2 [get_cells zp]
    create_network_domain fabric
    set_property RT_REACHABILITY_TERMINALS [list {*}[get_pins a/p] {*}[get_pins z/p]] [get_domains fabric]
    set_property RT_MAX_HOP_COUNT 12 [get_domains fabric]
    set_property RT_MAX_LATENCY_PS 1000000 [get_domains fabric]
}
"#,
    ).unwrap();
    dir
}

#[test]
fn local_panel_routes_share_their_open_domain_bound() {
    use fabric_engine::{build::domains::legacy_claims_built, model_store, verilog};
    use fabric_model::optical::ConstraintMode;
    bank_listing_isolation::run("local_panel_routes_share_their_open_domain_bound", || {
        for (copies, exterior_cable) in [(4, false), (12, false), (4, true), (12, true)] {
            let source = stage_open_panel_domains(copies, exterior_cable);
            let manifest = source.path().join("design.json");
            let flat = compile_archived_in(&manifest, ConstraintMode::Strict).unwrap();
            let expected = &flat.latency_bounds;
            assert_eq!(expected.domains.len(), copies);
            for row in &expected.domains {
                assert_eq!(row.worst_ps, 27_000);
                assert_eq!(row.state, LatencyState::Unknown);
                assert_eq!(
                    row.classes[0]
                        .path
                        .iter()
                        .filter(|step| step.specification == "spr.panel.v1")
                        .count(),
                    2
                );
            }
            let whole = &expected.domains[0].unstated;
            assert_eq!(whole[0].instances, (2 * copies) as u64);
            for row in &expected.domains {
                assert_eq!(&row.unstated, whole);
                assert_eq!(&row.pair_spread.as_ref().unwrap().unstated, whole);
                assert_eq!(row.path_spread.as_ref().unwrap().unstated[0].instances, 2);
            }
            if exterior_cable {
                for row in &expected.domains {
                    let (_, path) = row.furthest.0.split_once("pods[").unwrap();
                    let (slot, _) = path.split_once(']').unwrap();
                    let expected_cable = format!("exterior[{slot}]/ao");
                    assert!(row.classes[0]
                        .contributions
                        .iter()
                        .any(|part| part.instance == expected_cable));
                }
            }

            let prior = legacy_claims_built();
            let native = build_archived_terms(&manifest).unwrap();
            let listed = legacy_claims_built() - prior;
            assert_physical_latency_bounds(&manifest, expected);
            let compact = native.checks.latency_bounds.as_ref().unwrap();
            let mut independent = expected.clone();
            independent.domains.truncate(1);
            independent.domains[0].instances = copies as u64;
            assert_eq!(
                listed, 0,
                "{copies} placements with exterior cable {exterior_cable}"
            );
            assert_eq!(compact, &independent);
            let native_owner = native.stored.model.cells[&native.stored.model.root]
                .iter()
                .find(|cell| cell.name == "pods[0]/p")
                .unwrap()
                .child;
            let native_hops: Vec<fabric_engine::build::hop_bound::HopFact> = serde_json::from_str(
                native
                    .stored
                    .graph
                    .term_fact(i64::from(native_owner.0), "hop_bounds")
                    .unwrap(),
            )
            .unwrap();
            assert_eq!(
                native_hops
                    .iter()
                    .map(|row| row.instances)
                    .collect::<Vec<_>>(),
                vec![copies as u128],
            );
            let archive = tempfile::tempdir().unwrap();
            let short_domains: Vec<_> =
                (0..copies).map(|i| format!("pods[{i}]/p:fabric")).collect();
            with_accepted_domain_shorts(
                &source.path().join("constraints.tcl"),
                &short_domains,
                || {
                    let sealed = model_store::physical::build_archive(
                        &manifest,
                        archive.path(),
                        ConstraintMode::Strict,
                        false,
                    )
                    .unwrap();
                    let replay_dir = tempfile::tempdir().unwrap();
                    let replay_seal = model_store::physical::rebuild_matching(
                        &manifest,
                        replay_dir.path(),
                        ConstraintMode::Strict,
                        &sealed.seal,
                    )
                    .unwrap();
                    assert_eq!(
                        (&replay_seal.model_id, &replay_seal.sha256),
                        (&sealed.seal.model_id, &sealed.seal.sha256)
                    );
                },
            );
            source.close().unwrap();
            let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
            let detached = model_store::physical::load_primary(&db).unwrap();
            let owner = detached.model.cells[&detached.model.root]
                .iter()
                .find(|cell| cell.name == "pods[0]/p")
                .unwrap()
                .child;
            let hops = detached
                .graph
                .term_fact(i64::from(owner.0), "hop_bounds")
                .map(|t| {
                    serde_json::from_str::<Vec<fabric_engine::build::hop_bound::HopFact>>(t)
                        .unwrap()
                })
                .unwrap();
            assert_eq!(
                hops.iter().map(|row| row.instances).sum::<u128>(),
                copies as u128,
            );
            let expected_saved = if exterior_cable {
                expected
            } else {
                &independent
            };
            let owner_latency = detached
                .graph
                .term_fact(i64::from(owner.0), "latency_bounds")
                .map(|t| serde_json::from_str::<fabric_model::latency::LatencyBounds>(t).unwrap());
            assert_eq!(owner_latency.as_ref(), Some(expected_saved));
            assert_eq!(
                detached.latency_bounds().unwrap().as_ref(),
                Some(expected_saved)
            );
        }
    });
}

#[test]
fn connected_region_preserves_competing_paths_and_rejects_foreign_owners() {
    bank_listing_isolation::run(
        "connected_region_preserves_competing_paths_and_rejects_foreign_owners",
        check_competing_paths_and_foreign_owners,
    );
}

fn check_competing_paths_and_foreign_owners() {
    use fabric_engine::{build::domains::legacy_claims_built, model_store, verilog};
    use fabric_model::optical::ConstraintMode;
    use serde_json::{json, Value};
    use std::fs;

    for foreign in [false, true] {
        let source = stage_open_panel_domains(4, true);
        let dir = source.path();
        let design = dir.join("design.v");
        let mut hdl = fs::read_to_string(&design).unwrap();
        if foreign {
            hdl = hdl
                .replace("module pod(inout wire [1:0] out);", "module pod(inout wire [1:0] out, inout wire in_foreign, out_foreign);\n    patch through(.a(in_foreign),.b(out_foreign));")
                .replace("pod p(.out(exports[2*i+:2]));", "pod p(.out(exports[2*i+:2]),.in_foreign(exports[2*((i+3)%4)]),.out_foreign(ports[2*((i+3)%4)]));")
                .replace("        patch ao(.a(exports[2*j]),.b(ports[2*j]));\n", "");
        } else {
            hdl = hdl
                .replace("module design;", "(* blackbox, rt_spec=\"spr.long_patch.fixture.v1\" *) module long_patch(inout wire a,b); endmodule\nmodule design;")
                .replace("wire [7:0] ports, exports;", "wire [7:0] ports, exports, right, middle;")
                .replace(".b(ports[2*j])", ".b(ports[j])")
                .replace("assign ports[2*j+1]", "assign right[j]")
                .replace("switch leaf(.p(ports));", "switch leaf(.p(ports)), remote(.p(right)), relay(.p(middle));\n    long_patch direct(.a(ports[6]),.b(right[6]));\n    patch via_left(.a(ports[7]),.b(middle[0])), via_right(.a(middle[1]),.b(right[7]));");
            let catalog = dir.join("devices.json");
            let mut specs: Value = serde_json::from_slice(&fs::read(&catalog).unwrap()).unwrap();
            let parts = specs["components"].as_array_mut().unwrap();
            let mut long = parts
                .iter()
                .find(|part| part["id"] == "spr.patch.v1")
                .unwrap()
                .clone();
            long["id"] = "spr.long_patch.fixture.v1".into();
            long["facts"]["length"]["value"]["literal"] = 10_000.into();
            // This physical lane has two strands and competes with the distinct via route.
            assert_eq!(long["cable"]["positions"]["literal"], 2);
            parts.push(long);
            fs::write(catalog, specs.to_string()).unwrap();
        }
        fs::write(&design, hdl).unwrap();
        let manifest = dir.join("design.json");
        let flat = compile_archived_in(&manifest, ConstraintMode::Strict).unwrap();
        let expected = &flat.latency_bounds;
        assert_eq!(expected.domains.len(), 4);
        for (at, row) in expected.domains.iter().enumerate() {
            let names = row.classes[0]
                .contributions
                .iter()
                .map(|item| item.instance.as_str())
                .collect::<Vec<_>>();
            if foreign {
                assert!(
                    names.contains(&format!("pods[{}]/p/through", (at + 1) % 4).as_str()),
                    "{at}: {names:?}"
                );
                assert_eq!(row.worst_ps, 27_000);
            } else {
                assert!(
                    names.contains(&"via_left")
                        && names.contains(&"via_right")
                        && !names.contains(&"direct"),
                    "{names:?}"
                );
                assert_eq!(row.worst_ps, 51_000);
                let spread = row.path_spread.as_ref().unwrap();
                assert!(spread
                    .fast_path
                    .iter()
                    .any(|step| step.specification == "spr.patch.v1"));
                assert!(spread
                    .slow_path
                    .iter()
                    .any(|step| step.specification == "spr.long_patch.fixture.v1"));
            }
        }
        let mut config: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();

        fs::write(&manifest, config.to_string()).unwrap();
        let before = legacy_claims_built();
        let native = build_archived_terms(&manifest).unwrap();
        let listings = legacy_claims_built() - before;
        let compact = native.checks.latency_bounds.as_ref().unwrap();
        assert_physical_latency_bounds(&manifest, expected);
        let weights = compact
            .domains
            .iter()
            .map(|row| row.instances)
            .collect::<Vec<_>>();
        assert_eq!(weights, if foreign { vec![1; 4] } else { vec![4] });
        assert_eq!(listings, usize::from(foreign));
        let archive = tempfile::tempdir().unwrap();
        let sealed = build_test_archive(&manifest, archive.path(), ConstraintMode::Strict).unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        let replay_seal = model_store::physical::rebuild_matching_with(
            &manifest,
            replay_dir.path(),
            ConstraintMode::Strict,
            &sealed.seal,
            physical::ArchiveHooks {
                allow_failed_graph_checks: true,
                allow_failed_conductor_checks: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            (&replay_seal.model_id, &replay_seal.sha256),
            (&sealed.seal.model_id, &sealed.seal.sha256)
        );
        if !foreign {
            let rules = dir.join("constraints.tcl");
            let authored = fs::read_to_string(&rules).unwrap();
            fs::write(&rules, authored.replace("1000000", "50000")).unwrap();
            config.as_object_mut().unwrap().remove("resource_budgets");
            fs::write(&manifest, config.to_string()).unwrap();
            let independent = compile_archived_in(&manifest, ConstraintMode::Strict).unwrap_err();

            fs::write(&manifest, config.to_string()).unwrap();
            let native = build_archived_terms(&manifest).unwrap_err();
            let expected = format!("{independent:#}");
            assert!(
                expected.contains("pods[0]/p/a/nic0 -> pods[0]/p/z/nic0")
                    && expected.contains("51000"),
                "{expected}"
            );
            assert_eq!(format!("{native:#}"), expected);
        }
        source.close().unwrap();
        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(saved.latency_bounds().unwrap().as_ref(), Some(compact));
    }
}

fn stage_observed_panel_domains(stated: bool) -> tempfile::TempDir {
    use serde_json::Value;
    use std::fs;

    let source = stage_open_panel_domains(4, true);
    let dir = source.path();
    edit_text(
        dir,
        "design.v",
        &[
            (
                "module switch(inout wire [7:0]",
                "module switch(inout wire [2:0]",
            ),
            (
                "module design;",
                r#"(* blackbox, rt_spec="spr.observer_lead.fixture.v1" *)
module observer_lead(inout wire a,b); endmodule
module design;"#,
            ),
            (
                "    switch leaf(.p(ports));",
                r#"
genvar k;
for (k=0; k<4; k=k+1) begin: leaves
    wire aux, tap;
    wire [1:0] unused;
    switch leaf(.p({aux, ports[2*k+:2]}));
    switch observer(.p({unused,tap}));
    if (k==2) begin: altered_lead observer_lead cable(.a(aux),.b(tap)); end
    else begin: ordinary_lead patch cable(.a(aux),.b(tap)); end
end
"#,
            ),
        ],
    );
    let catalog = dir.join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&catalog).unwrap()).unwrap();
    let parts = specs["components"].as_array_mut().unwrap();
    let switch = parts
        .iter_mut()
        .find(|part| part["id"] == "spr.switch.v1")
        .unwrap();
    switch["terminals"].as_array_mut().unwrap().truncate(3);
    switch["interfaces"]["p"]["binding"]["terminals"]
        .as_array_mut()
        .unwrap()
        .truncate(3);
    let mut cable = parts
        .iter()
        .find(|part| part["id"] == "spr.patch.v1")
        .unwrap()
        .clone();
    cable["id"] = "spr.observer_lead.fixture.v1".into();
    cable["facts"]["length"]["value"]["literal"] = 10_000.into();
    if !stated {
        cable["cable"]
            .as_object_mut()
            .unwrap()
            .remove("propagation_delay");
    }
    parts.push(cable);
    fs::write(catalog, specs.to_string()).unwrap();

    source
}

#[test]
fn disjoint_member_regions_share_only_when_offpath_figures_are_stated() {
    use fabric_engine::{model_store, verilog};
    use fabric_model::optical::ConstraintMode;
    use serde_json::{json, Value};
    use std::fs;

    for stated in [true, false] {
        let source = stage_observed_panel_domains(stated);
        let dir = source.path();
        let manifest = dir.join("design.json");
        let flat = compile_archived_in(&manifest, ConstraintMode::Strict).unwrap();
        let rows = design_rows_law::flat_rows(&flat.fabric).unwrap();
        assert!(rows["graph.no_partitions"].passed);
        let expected = &flat.latency_bounds;
        assert_eq!(expected.domains.len(), 4);
        for (at, domain) in expected.domains.iter().enumerate() {
            assert_eq!(domain.worst_ps, 27_000);
            assert!(domain.classes[0]
                .contributions
                .iter()
                .all(|part| part.component != "spr.observer_lead.fixture.v1"));
            assert_eq!(
                domain
                    .unstated
                    .iter()
                    .any(|gap| gap.component == "spr.observer_lead.fixture.v1"
                        && gap.term == "propagation_delay"),
                !stated && at == 2
            );
        }

        let build = build_archived_terms(&manifest).unwrap();
        let bounds = build.checks.latency_bounds.as_ref().unwrap();
        // The adverse part lies on a held but unselected branch. Its gap is
        // still globally reachable and distinguishes its actual component.
        let mut compact = expected.clone();
        compact.domains.truncate(1);
        compact.domains[0].instances = if stated { 4 } else { 3 };
        if !stated {
            compact.domains.push(expected.domains[2].clone());
        }
        assert_eq!(bounds, &compact);
        assert_physical_latency_bounds(&manifest, expected);

        let archive = tempfile::tempdir().unwrap();
        let sealed = model_store::physical::build_archive(
            &manifest,
            archive.path(),
            ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        let replay_seal = model_store::physical::rebuild_matching(
            &manifest,
            replay_dir.path(),
            ConstraintMode::Strict,
            &sealed.seal,
        )
        .unwrap();
        assert_eq!(
            (&replay_seal.model_id, &replay_seal.sha256),
            (&sealed.seal.model_id, &sealed.seal.sha256)
        );
        source.close().unwrap();
        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(saved.latency_bounds().unwrap(), Some(compact));
    }
}

#[test]
fn closed_and_open_domain_regions_keep_their_independent_proofs() {
    use fabric_engine::{model_store, verilog};
    use fabric_model::{latency::LatencyBounds, optical::ConstraintMode};
    use serde_json::{json, Value};
    use std::fs;

    for stated in [true, false] {
        let source = stage_observed_panel_domains(stated);
        let dir = source.path();
        edit_text(
            dir,
            "design.v",
            &[(
                "module design;",
                r#"module standalone;
    wire left_nic, right_nic;
    wire [2:0] ports;
    host a(.p(left_nic)), z(.p(right_nic));
    patch a_lead(.a(left_nic),.b(ports[0])), z_lead(.a(right_nic),.b(ports[1]));
    switch leaf(.p(ports));
endmodule
module design;
    standalone fixed_scope();"#,
            )],
        );
        let constraints = dir.join("constraints.tcl");
        let original = fs::read_to_string(&constraints).unwrap();
        fs::write(&constraints, format!(r#"{original}
current_block standalone {{
    create_network_domain closed
    set_property RT_REACHABILITY_TERMINALS [list {{*}}[get_pins a/p] {{*}}[get_pins z/p]] [get_domains closed]
    set_property RT_MAX_LATENCY_PS 1000000 [get_domains closed]
}}
"#)).unwrap();
        let manifest = dir.join("design.json");
        let oracle = compile_archived_in(&manifest, ConstraintMode::Strict).unwrap();
        let expected = &oracle.latency_bounds;
        assert_eq!(expected.domains.len(), 5);
        assert_eq!(expected.domains[0].worst_ps, 17_000);
        assert_eq!(expected.domains[0].terminals, 2);
        assert!(expected.domains[0].unstated.is_empty());
        for bound in &expected.domains[1..] {
            assert_eq!(bound.worst_ps, 27_000);
            assert_eq!(bound.terminals, 2);
            assert!(!bound.unstated.is_empty());
        }
        let checks = design_rows_law::flat_rows(&oracle.fabric).unwrap();
        assert!(checks["graph.no_partitions"].passed);

        let native = build_archived_terms(&manifest).unwrap();
        let actual = native.checks.latency_bounds.as_ref().unwrap();
        assert_physical_latency_bounds(&manifest, expected);
        let mut compact = expected.clone();
        compact.domains.truncate(2);
        compact.domains[1].instances = if stated { 4 } else { 3 };
        if !stated {
            compact.domains.push(expected.domains[3].clone());
        }
        let weights = |result: &LatencyBounds| {
            result
                .domains
                .iter()
                .map(|row| row.instances)
                .collect::<Vec<_>>()
        };
        assert_eq!(weights(actual), weights(&compact));
        assert_eq!(actual, &compact);

        let archive = tempfile::tempdir().unwrap();
        let sealed = model_store::physical::build_archive(
            &manifest,
            archive.path(),
            ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        let replay_seal = model_store::physical::rebuild_matching(
            &manifest,
            replay_dir.path(),
            ConstraintMode::Strict,
            &sealed.seal,
        )
        .unwrap();
        assert_eq!(
            (&replay_seal.model_id, &replay_seal.sha256),
            (&sealed.seal.model_id, &sealed.seal.sha256)
        );
        source.close().unwrap();
        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(saved.latency_bounds().unwrap(), Some(compact));
    }
}

#[test]
fn independently_unequal_open_banks_keep_qualified_region_runs() {
    use fabric_engine::{model_store, verilog};
    use fabric_model::optical::ConstraintMode;
    use serde_json::{json, Value};
    use std::fs;

    for stated in [true, false] {
        let source = stage_observed_panel_domains(stated);
        let dir = source.path();
        let catalog = dir.join("devices.json");
        let mut specs: Value = serde_json::from_slice(&fs::read(&catalog).unwrap()).unwrap();
        let parts = specs["components"].as_array_mut().unwrap();
        let mut long = parts
            .iter()
            .find(|part| part["id"] == "spr.patch.v1")
            .unwrap()
            .clone();
        long["id"] = "spr.extra_long.fixture.v1".into();
        long["facts"]["length"]["value"]["literal"] = 10_000.into();
        parts.push(long);
        fs::write(&catalog, specs.to_string()).unwrap();
        edit_text(
            dir,
            "design.v",
            &[(
                "module design;",
                r#"(* blackbox, rt_spec="spr.extra_long.fixture.v1" *)
module extra_long(inout wire a,b); endmodule
module add_pod(inout wire [1:0] out);
    wire z_nic;
    host a(.p(out[0])), z(.p(z_nic));
    patch z_end(.a(z_nic),.b(out[1]));
endmodule
module design;
    wire [3:0] additional_exports, additional_ports;
    genvar q,jp,e;
    for(q=0; q<2; q=q+1) begin: added
        add_pod p(.out(additional_exports[2*q+:2]));
    end
    for(jp=0; jp<2; jp=jp+1) begin: added_anchors
        wire unused;
        switch anchor(.p({unused,additional_ports[2*jp+:2]}));
    end
    for(e=0; e<2; e=e+1) begin: added_cables
        if(e==0) begin: route
            patch a_end(.a(additional_exports[2*e]),.b(additional_ports[2*e]));
        end else begin: route
            extra_long a_end(.a(additional_exports[2*e]),.b(additional_ports[2*e]));
        end
        assign additional_ports[2*e+1] = additional_exports[2*e+1];
    end"#,
            )],
        );
        let constraints = dir.join("constraints.tcl");
        let first = fs::read_to_string(&constraints).unwrap();
        fs::write(&constraints, format!(r#"{first}
current_block add_pod {{
    create_network_domain extra
    set_property RT_REACHABILITY_TERMINALS [list {{*}}[get_pins a/p] {{*}}[get_pins z/p]] [get_domains extra]
    set_property RT_MAX_LATENCY_PS 1000000 [get_domains extra]
}}
"#)).unwrap();
        let manifest = dir.join("design.json");
        let flat = compile_archived_in(&manifest, ConstraintMode::Strict).unwrap();
        let expected = &flat.latency_bounds;
        assert_eq!(
            expected
                .domains
                .iter()
                .map(|row| row.worst_ps)
                .collect::<Vec<_>>(),
            [17_000, 62_000, 27_000, 27_000, 27_000, 27_000]
        );
        assert!(expected.domains[0].exact && expected.domains[1].exact);
        assert!(expected.domains[1].classes[0]
            .contributions
            .iter()
            .any(
                |item| item.instance == "added_cables[1]/route/a_end" && item.latency_ps == 50_000
            ));
        for (at, row) in expected.domains.iter().enumerate() {
            assert_eq!(
                row.unstated
                    .iter()
                    .any(|gap| gap.component == "spr.observer_lead.fixture.v1"),
                !stated && at == 4
            );
        }
        let oracle = design_rows_law::flat_rows(&flat.fabric).unwrap();
        assert!(oracle["graph.no_partitions"].passed);

        let build = build_archived_terms(&manifest).unwrap();
        assert_physical_latency_bounds(&manifest, expected);
        let actual = build.checks.latency_bounds.as_ref().unwrap();
        let mut compact = expected.clone();
        compact.domains.truncate(3);
        compact.domains[2].instances = if stated { 4 } else { 3 };
        if !stated {
            compact.domains.push(expected.domains[4].clone());
        }
        assert_eq!(actual, &compact);

        let archive = tempfile::tempdir().unwrap();
        let sealed = model_store::physical::build_archive(
            &manifest,
            archive.path(),
            ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        let replay_seal = model_store::physical::rebuild_matching(
            &manifest,
            replay_dir.path(),
            ConstraintMode::Strict,
            &sealed.seal,
        )
        .unwrap();
        assert_eq!(
            (&replay_seal.model_id, &replay_seal.sha256),
            (&sealed.seal.model_id, &sealed.seal.sha256)
        );
        source.close().unwrap();
        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(saved.latency_bounds().unwrap(), Some(compact));
    }
}

fn stage_indexed_member_regions(copies: usize) -> tempfile::TempDir {
    let source = stage_observed_panel_domains(true);
    edit_text(
        source.path(),
        "design.v",
        &[
            (
                "wire [7:0] ports, exports;",
                &format!("wire [{}:0] ports, exports;", 2 * copies - 1),
            ),
            ("i<4;", &format!("i<{copies};")),
            ("j<4;", &format!("j<{copies};")),
            ("k<4;", &format!("k<{copies};")),
        ],
    );
    source
}

fn stage_sparse_hop_regions() -> tempfile::TempDir {
    let source = stage_indexed_member_regions(32);
    edit_text(
        source.path(),
        "design.v",
        &[(
            "switch leaf(.p({aux, ports[2*k+:2]}));",
            r#"wire a_input;
        if (k==2 || k==4 || k==30) begin: loop_span
            wire unused_relay, far;
            switch relay(.p({unused_relay, far, ports[2*k]}));
            patch span(.a(far),.b(a_input));
        end else begin: regular_span
            assign a_input=ports[2*k];
        end
        switch leaf(.p({aux, ports[2*k+1], a_input}));"#,
        )],
    );
    source
}

#[test]
fn sparse_hop_failure_never_selects_a_shorter_path_in_an_envelope_hole() {
    use fabric_engine::verilog;
    use fabric_model::optical::ConstraintMode;
    use serde_json::{json, Value};
    use std::fs;

    let source = stage_sparse_hop_regions();
    let manifest = source.path().join("design.json");
    let mut cfg: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    let rules = source.path().join("constraints.tcl");
    let hold = fs::read_to_string(&rules)
        .unwrap()
        .replace("RT_MAX_HOP_COUNT 6", "RT_MAX_HOP_COUNT 12");
    fs::write(&rules, &hold).unwrap();
    cfg.as_object_mut().unwrap().remove("resource_budgets");
    fs::write(&manifest, cfg.to_string()).unwrap();
    let flat = compile_archived_in(&manifest, ConstraintMode::Strict).unwrap();
    assert_eq!(flat.latency_bounds.domains.len(), 32);
    let long = flat
        .latency_bounds
        .domains
        .iter()
        .filter(|row| row.worst_ps == 39_000)
        .map(|row| row.furthest.0.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        long,
        ["pods[2]/p/a/nic0", "pods[30]/p/a/nic0", "pods[4]/p/a/nic0"]
    );
    assert!(flat
        .latency_bounds
        .domains
        .iter()
        .any(|row| row.furthest.0 == "pods[10]/p/a/nic0" && row.worst_ps == 27_000));

    fs::write(&manifest, cfg.to_string()).unwrap();
    let native = build_archived_terms(&manifest).unwrap();
    assert_eq!(
        native
            .checks
            .latency_bounds
            .as_ref()
            .unwrap()
            .domains
            .iter()
            .map(|row| row.instances)
            .collect::<Vec<_>>(),
        [29, 3]
    );
    assert_physical_latency_bounds(&manifest, &flat.latency_bounds);

    fs::write(
        &rules,
        hold.replace("RT_MAX_HOP_COUNT 12", "RT_MAX_HOP_COUNT 6"),
    )
    .unwrap();
    let result = build_archived_terms(&manifest).unwrap_err();
    cfg.as_object_mut().unwrap().remove("resource_budgets");
    fs::write(&manifest, cfg.to_string()).unwrap();
    let oracle = compile_archived_in(&manifest, ConstraintMode::Strict).unwrap_err();
    let words = format!("{oracle:#}");
    assert!(
        words.contains("pods[2]/p/a/nic0 -> pods[2]/p/z/nic0 is 7 graph-edge hops, exceeding 6"),
        "{words}"
    );
    assert_eq!(format!("{result:#}"), words);
}

#[test]
fn saved_hop_fact_names_only_the_actual_sparse_placements() {
    use fabric_engine::build::hop_bound::{HopFact, HopProof, HopRootSlots};
    use fabric_engine::{model_store, verilog};
    use fabric_model::optical::ConstraintMode;
    use serde_json::{json, Value};
    use std::{collections::BTreeSet, fs};

    let source = stage_sparse_hop_regions();
    let manifest = source.path().join("design.json");
    let mut config: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    assert!(fs::read_to_string(source.path().join("constraints.tcl"))
        .unwrap()
        .contains("RT_MAX_HOP_COUNT 12"));
    config.as_object_mut().unwrap().remove("resource_budgets");
    fs::write(&manifest, config.to_string()).unwrap();
    let flat = compile_archived_in(&manifest, ConstraintMode::Strict).unwrap();

    fs::write(&manifest, config.to_string()).unwrap();
    let _native = build_archived_terms(&manifest).unwrap();
    let archive = tempfile::tempdir().unwrap();
    let sealed = model_store::physical::build_archive(
        &manifest,
        archive.path(),
        ConstraintMode::Strict,
        false,
    )
    .unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    let replay_seal = model_store::physical::rebuild_matching(
        &manifest,
        replay_dir.path(),
        ConstraintMode::Strict,
        &sealed.seal,
    )
    .unwrap();
    assert_eq!(
        (&replay_seal.model_id, &replay_seal.sha256),
        (&sealed.seal.model_id, &sealed.seal.sha256)
    );
    source.close().unwrap();
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    let model = &saved.model;
    let cells = &model.cells[&model.root];
    let owner = cells
        .iter()
        .find(|cell| cell.name == "pods[2]/p")
        .unwrap()
        .child;
    let mut facts: Vec<HopFact> = saved
        .graph
        .term_fact(i64::from(owner.0), "hop_bounds")
        .map(|t| serde_json::from_str::<Vec<HopFact>>(t).unwrap())
        .unwrap();
    assert_eq!(facts.len(), 2);
    let mut all_names = BTreeSet::new();
    for fact in &facts {
        let expected_latency = match &fact.proof {
            HopProof::SkeletonCertificate {} => 27_000,
            HopProof::Measured {
                diameter: 7,
                endpoints,
            } => {
                assert_eq!(endpoints, &["pods[2]/p/a/nic0", "pods[2]/p/z/nic0"]);
                39_000
            }
            other => panic!("unexpected proof {other:?}"),
        };
        let expected: BTreeSet<_> = flat
            .latency_bounds
            .domains
            .iter()
            .filter(|row| row.worst_ps == expected_latency)
            .map(|row| row.furthest.0.strip_suffix("/a/nic0").unwrap())
            .collect();
        assert_eq!(fact.instances as usize, expected.len());
        let [[parent, first, end]] = fact.context.runs.as_slice() else {
            panic!("one declared root run");
        };
        assert_eq!(model.root.0, *parent);
        let physical = &cells[*first as usize..*end as usize];
        let actual: BTreeSet<_> = (0..fact.instances)
            .map(|rank| {
                physical[fact.covered_ordinal(rank).unwrap() as usize]
                    .name
                    .as_str()
            })
            .collect();
        assert_eq!(actual, expected);
        assert_eq!(fact.covered_ordinal(fact.instances), None);
        assert!(actual.iter().all(|name| all_names.insert(*name)));
    }
    assert_eq!(all_names.len(), 32);
    let at = facts.iter().position(|fact| fact.instances == 3).unwrap();
    assert!(facts[at].scope.contains("pods%5B2%5D"));
    assert_eq!(
        facts[at].context.root_slots,
        [
            HopRootSlots {
                first: 0,
                step: 2,
                end_rank: 2
            },
            HopRootSlots {
                first: 28,
                step: 1,
                end_rank: 3
            }
        ]
    );

    for fact in &mut facts {
        fact.context.root_slots.clear();
    }
    assert!(facts
        .iter()
        .all(|fact| (0..fact.instances).all(|rank| fact.covered_ordinal(rank).is_none())));
}

#[test]
fn root_placement_facts_preserve_the_effective_physical_latency_cohorts() {
    use fabric_engine::{model_store, verilog};
    use fabric_model::{
        normalized::{ChangeKind, Table},
        optical::ConstraintMode,
    };
    use serde_json::{json, Value};
    use std::{collections::BTreeSet, fmt::Write, fs};

    for (placement, label) in [(Some(1), false), (Some(3), false), (None, true)] {
        let source = stage_sparse_hop_regions();
        let manifest = source.path().join("design.json");
        let rules = source.path().join("constraints.tcl");
        let mut authored = fs::read_to_string(&rules).unwrap();
        if let Some(moved) = placement {
            let local = "    set_property RT_RACK_U 1 [get_cells ap]\n";
            assert!(authored.contains(local));
            authored = authored.replace(local, "");
            for i in 0..32 {
                let start = if i == 2 { moved } else { 1 };
                writeln!(
                    authored,
                    "set_property RT_RACK_U {start} [get_cells {{pods[{i}]/p/ap}}]"
                )
                .unwrap();
            }
        }
        if label {
            authored.push_str(
                "\nset_property RT_REFERENCE_DESIGNATOR AP1 [get_cells {pods[2]/p/ap}]\n",
            );
        }
        fs::write(&rules, &authored).unwrap();
        let mut unrestricted: Value =
            serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        unrestricted
            .as_object_mut()
            .unwrap()
            .remove("resource_budgets");
        fs::write(&manifest, unrestricted.to_string()).unwrap();
        let independent = compile_archived_in(&manifest, ConstraintMode::Strict).unwrap();

        let mut bounded = unrestricted.clone();

        fs::write(&manifest, bounded.to_string()).unwrap();
        let native = build_archived_terms_in(&manifest, ConstraintMode::Strict).unwrap();

        let model = &native.stored.model;
        assert!(model.placement_overrides.is_empty());
        if placement == Some(3) {
            let [changed] = model.context_overrides.as_slice() else {
                panic!("one effective rack-unit override");
            };
            assert_eq!(changed.table, Table::DeviceRackPlacements);
            assert_eq!(changed.kind, ChangeKind::RackU);
            assert_eq!(changed.value, 3);
        } else {
            assert!(model.context_overrides.is_empty());
        }
        if label {
            let declared = model
                .rows
                .keys()
                .find(|key| key.table == Table::ReferenceDesignators)
                .expect("the independently admitted part label");
            let base = model.terms[&declared.term]
                .variant_of
                .expect("the actual inherited owner");
            assert!(model
                .rows
                .keys()
                .any(|key| key.term == base && key.table == Table::Cables));
            assert!(!model
                .rows
                .keys()
                .any(|key| key.term == declared.term && key.table == Table::Cables));
        }
        let independent = independent.latency_bounds;
        assert_eq!(independent.domains.len(), 32);
        // Warn mode holds one explicit normalized report per placement.
        let every = build_archived_terms_in(&manifest, ConstraintMode::Warn)
            .unwrap()
            .checks
            .latency_bounds
            .unwrap();
        assert_eq!(every.domains, independent.domains);
        let report = native.checks.latency_bounds.as_ref().unwrap();
        let mut compact = independent.clone();
        compact.domains = vec![
            independent.domains[0].clone(),
            independent
                .domains
                .iter()
                .find(|d| d.worst_ps == 39_000)
                .unwrap()
                .clone(),
        ];
        compact.domains[0].instances = 29;
        compact.domains[1].instances = 3;
        assert_eq!(
            report
                .domains
                .iter()
                .map(|row| row.instances)
                .collect::<Vec<_>>(),
            [29, 3],
            "root panel position {placement:?}, placed part label {label}",
        );
        assert_eq!(report, &compact);

        let archive = tempfile::tempdir().unwrap();
        let sealed = model_store::physical::build_archive(
            &manifest,
            archive.path(),
            ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        let replay_seal = model_store::physical::rebuild_matching(
            &manifest,
            replay_dir.path(),
            ConstraintMode::Strict,
            &sealed.seal,
        )
        .unwrap();
        assert_eq!(
            (&replay_seal.model_id, &replay_seal.sha256),
            (&sealed.seal.model_id, &sealed.seal.sha256)
        );

        assert!(authored.contains("RT_MAX_HOP_COUNT 12"));
        fs::write(
            &rules,
            authored.replace("RT_MAX_HOP_COUNT 12", "RT_MAX_HOP_COUNT 6"),
        )
        .unwrap();
        let source_rejection =
            build_archived_terms_in(&manifest, ConstraintMode::Strict).unwrap_err();
        fs::write(&manifest, unrestricted.to_string()).unwrap();
        let reference = compile_archived_in(&manifest, ConstraintMode::Strict).unwrap_err();
        let words = format!("{reference:#}");
        assert!(
            words
                .contains("pods[2]/p/a/nic0 -> pods[2]/p/z/nic0 is 7 graph-edge hops, exceeding 6"),
            "{words}"
        );
        assert_eq!(format!("{source_rejection:#}"), words);

        source.close().unwrap();
        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let retired = model_store::physical::load_primary(&db).unwrap();
        let retired_cells = retired.model.cells_of(retired.model.root);
        let owner = retired_cells
            .iter()
            .find(|cell| cell.name == "pods[0]/p")
            .unwrap()
            .child;
        let hop = retired
            .graph
            .term_fact(i64::from(owner.0), "hop_bounds")
            .map(|t| {
                serde_json::from_str::<Vec<fabric_engine::build::hop_bound::HopFact>>(t).unwrap()
            })
            .unwrap();
        assert_eq!(hop.len(), 2);
        for fact in hop {
            let figure = compact
                .domains
                .iter()
                .find(|row| row.domain == fact.scope)
                .unwrap();
            let [[parent, first, end]] = fact.context.runs.as_slice() else {
                panic!("one root owner run");
            };
            assert_eq!(*parent, retired.model.root.0);
            let physical = &retired_cells[*first as usize..*end as usize];
            let actual: BTreeSet<_> = (0..fact.instances)
                .map(|rank| {
                    physical[fact.covered_ordinal(rank).unwrap() as usize]
                        .name
                        .as_str()
                })
                .collect();
            let expected = independent
                .domains
                .iter()
                .filter(|row| row.worst_ps == figure.worst_ps)
                .map(|row| row.furthest.0.strip_suffix("/a/nic0").unwrap())
                .collect();
            assert_eq!(actual, expected);
        }
        assert_eq!(retired.latency_bounds().unwrap(), Some(compact));
    }
}

#[test]
fn ranked_dense_region_names_the_actual_first_authored_path() {
    use fabric_engine::{model_store, verilog};
    use fabric_model::optical::ConstraintMode;
    use serde_json::{json, Value};
    use std::fs;

    let source = stage_indexed_member_regions(12);
    let dir = source.path();
    edit_text(
        dir,
        "design.v",
        &[(
            "        patch ao(.a(exports[2*j]),.b(ports[2*j]));",
            r#"        if (j<2) begin: chosen
            observer_lead ao(.a(exports[2*j]),.b(ports[2*j]));
        end else begin: chosen
            patch ao(.a(exports[2*j]),.b(ports[2*j]));
        end"#,
        )],
    );
    let manifest = dir.join("design.json");
    let reference = compile_archived_in(&manifest, ConstraintMode::Strict).unwrap();
    let expected = &reference.latency_bounds;
    assert_eq!(expected.domains.len(), 12);
    assert_eq!(
        expected
            .domains
            .iter()
            .filter(|row| row.worst_ps == 72_000)
            .count(),
        2
    );
    let first_short = expected
        .domains
        .iter()
        .find(|row| row.worst_ps == 27_000)
        .unwrap();
    assert_eq!(first_short.furthest.0, "pods[10]/p/a/nic0");

    let mut cfg: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();

    fs::write(&manifest, cfg.to_string()).unwrap();
    let build = build_archived_terms(&manifest).unwrap();
    assert_physical_latency_bounds(&manifest, expected);
    let mut compact = expected.clone();
    compact.domains = vec![expected.domains[0].clone(), first_short.clone()];
    compact.domains[0].instances = 2;
    compact.domains[1].instances = 10;
    assert_eq!(build.checks.latency_bounds.as_ref(), Some(&compact));

    let archive = tempfile::tempdir().unwrap();
    let sealed = model_store::physical::build_archive(
        &manifest,
        archive.path(),
        ConstraintMode::Strict,
        false,
    )
    .unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    let replay_seal = model_store::physical::rebuild_matching(
        &manifest,
        replay_dir.path(),
        ConstraintMode::Strict,
        &sealed.seal,
    )
    .unwrap();
    assert_eq!(
        (&replay_seal.model_id, &replay_seal.sha256),
        (&sealed.seal.model_id, &sealed.seal.sha256)
    );

    let rules = dir.join("constraints.tcl");
    fs::write(
        &rules,
        fs::read_to_string(&rules)
            .unwrap()
            .replace("1000000", "70000"),
    )
    .unwrap();
    let hdl = dir.join("design.v");
    fs::write(
        &hdl,
        fs::read_to_string(&hdl)
            .unwrap()
            .replace("j<2) begin: chosen", "j>=2) begin: chosen"),
    )
    .unwrap();
    let actual = build_archived_terms(&manifest).unwrap_err();
    cfg.as_object_mut().unwrap().remove("resource_budgets");
    fs::write(&manifest, cfg.to_string()).unwrap();
    let flat = compile_archived_in(&manifest, ConstraintMode::Strict).unwrap_err();
    let words = format!("{flat:#}");
    assert!(
        words.contains("pods[10]/p/a/nic0 -> pods[10]/p/z/nic0") && words.contains("72000"),
        "{words}"
    );
    assert_eq!(format!("{actual:#}"), words);

    source.close().unwrap();
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    let model = &saved.model;
    let cells = &model.cells[&model.root];
    let declaring = cells
        .iter()
        .find(|cell| cell.name == "pods[10]/p")
        .unwrap()
        .child;
    let hops = saved
        .graph
        .term_fact(i64::from(declaring.0), "hop_bounds")
        .map(|t| serde_json::from_str::<Vec<fabric_engine::build::hop_bound::HopFact>>(t).unwrap())
        .unwrap();
    assert_eq!(
        hops.iter().map(|row| row.instances).collect::<Vec<_>>(),
        [2, 10]
    );
    let selected = &hops[1];
    assert_eq!(&selected.scope, &first_short.domain);
    assert_eq!(selected.context.representative, 0);
    assert_eq!(selected.context.stride, 1);
    assert!(selected.context.root_slots.is_empty());
    assert_eq!(
        (0..selected.instances)
            .map(|rank| selected.covered_ordinal(rank).unwrap())
            .collect::<Vec<_>>(),
        (0..10).collect::<Vec<_>>()
    );
    let [[parent, first, end]] = selected.context.runs.as_slice() else {
        panic!("one exact covered root range")
    };
    assert_eq!(*parent, model.root.0);
    let actual = cells[*first as usize..*end as usize]
        .iter()
        .map(|cell| cell.name.as_str())
        .collect::<Vec<_>>();
    let wanted = (2..12)
        .map(|index| format!("pods[{index}]/p"))
        .collect::<Vec<_>>();
    assert_eq!(actual, wanted);
    assert_eq!(saved.latency_bounds().unwrap(), Some(compact));
}

#[test]
fn sparse_groups_select_the_first_authored_actual_witness() {
    use fabric_engine::{model_store, verilog};
    use fabric_model::optical::ConstraintMode;
    use serde_json::{json, Value};
    use std::{collections::BTreeSet, fs};

    for (condition, first_long, counts, ranked) in [
        ("k==2 || k==4 || k==30", "2", [29, 3], false),
        ("k==4 || k==30", "30", [30, 2], true),
        ("k!=4 && k!=30", "0", [30, 2], true),
        ("k>=4 && (k%2)==0", "10", [18, 14], true),
    ] {
        let source = stage_sparse_hop_regions();
        edit_text(
            source.path(),
            "design.v",
            &[("k==2 || k==4 || k==30", condition)],
        );
        let manifest = source.path().join("design.json");
        let mut config: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        config.as_object_mut().unwrap().remove("resource_budgets");
        fs::write(&manifest, config.to_string()).unwrap();
        let reference = compile_archived_in(&manifest, ConstraintMode::Strict)
            .unwrap()
            .latency_bounds;
        assert_eq!(reference.domains.len(), 32);
        let long = reference
            .domains
            .iter()
            .find(|row| row.worst_ps == 39_000)
            .unwrap();
        assert_eq!(long.furthest.0, format!("pods[{first_long}]/p/a/nic0"));
        let mut expected = reference.clone();
        expected.domains.clear();
        for placed in &reference.domains {
            if let Some(leader) = expected
                .domains
                .iter_mut()
                .find(|row| row.worst_ps == placed.worst_ps)
            {
                leader.instances += 1;
            } else {
                expected.domains.push(placed.clone());
            }
        }
        assert_eq!(
            expected
                .domains
                .iter()
                .map(|row| row.instances)
                .collect::<Vec<_>>(),
            counts
        );

        let mut bounded = config.clone();

        fs::write(&manifest, bounded.to_string()).unwrap();
        let built = build_archived_terms(&manifest).unwrap();

        assert_eq!(
            built
                .checks
                .latency_bounds
                .as_ref()
                .unwrap()
                .domains
                .iter()
                .map(|row| row.instances)
                .collect::<Vec<_>>(),
            counts,
            "{condition}"
        );
        assert_eq!(built.checks.latency_bounds.as_ref(), Some(&expected));
        assert_physical_latency_bounds(&manifest, &reference);

        let archive = tempfile::tempdir().unwrap();
        let sealed = model_store::physical::build_archive(
            &manifest,
            archive.path(),
            ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        let replay_seal = model_store::physical::rebuild_matching(
            &manifest,
            replay_dir.path(),
            ConstraintMode::Strict,
            &sealed.seal,
        )
        .unwrap();
        assert_eq!(
            (&replay_seal.model_id, &replay_seal.sha256),
            (&sealed.seal.model_id, &sealed.seal.sha256)
        );

        let rules = source.path().join("constraints.tcl");
        let authored = fs::read_to_string(&rules).unwrap();
        assert!(authored.contains("RT_MAX_HOP_COUNT 12"));
        fs::write(
            &rules,
            authored.replace("RT_MAX_HOP_COUNT 12", "RT_MAX_HOP_COUNT 6"),
        )
        .unwrap();
        let actual = build_archived_terms(&manifest).unwrap_err();
        fs::write(&manifest, config.to_string()).unwrap();
        let independent = compile_archived_in(&manifest, ConstraintMode::Strict).unwrap_err();
        let words = format!("{independent:#}");
        assert!(words.contains(&format!("pods[{first_long}]/p/a/nic0 -> pods[{first_long}]/p/z/nic0 is 7 graph-edge hops, exceeding 6")), "{words}");
        assert_eq!(format!("{actual:#}"), words);

        source.close().unwrap();
        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let retired = model_store::physical::load_primary(&db).unwrap();
        let retired_cells = retired.model.cells_of(retired.model.root);
        let domain_owner = retired_cells
            .iter()
            .find(|cell| cell.name == "pods[0]/p")
            .unwrap()
            .child;
        let hop_facts = retired
            .graph
            .term_fact(i64::from(domain_owner.0), "hop_bounds")
            .map(|t| {
                serde_json::from_str::<Vec<fabric_engine::build::hop_bound::HopFact>>(t).unwrap()
            })
            .unwrap();
        assert_eq!(hop_facts.len(), 2);
        for fact in hop_facts {
            let figure = expected
                .domains
                .iter()
                .find(|row| row.domain == fact.scope)
                .unwrap();
            let [[parent, from, to]] = fact.context.runs.as_slice() else {
                panic!("one exact occupied run");
            };
            assert_eq!(*parent, retired.model.root.0);
            let physical = &retired_cells[*from as usize..*to as usize];
            let got: BTreeSet<_> = (0..fact.instances)
                .map(|rank| {
                    physical[fact.covered_ordinal(rank).unwrap() as usize]
                        .name
                        .as_str()
                })
                .collect();
            let wanted = reference
                .domains
                .iter()
                .filter(|row| row.worst_ps == figure.worst_ps)
                .map(|row| row.furthest.0.strip_suffix("/a/nic0").unwrap())
                .collect();
            assert_eq!(got, wanted);
        }
        assert_eq!(retired.latency_bounds().unwrap(), Some(expected));
    }
}

#[test]
fn a_ranked_sparse_root_preserves_both_declaring_suffix_ordinals() {
    use fabric_engine::{model_store, verilog};
    use fabric_model::optical::ConstraintMode;
    use serde_json::{json, Value};
    use std::{collections::BTreeSet, fs};

    let source = stage_sparse_hop_regions();
    edit_text(
        source.path(),
        "design.v",
        &[
            (
                "module design;",
                r#"module pod_shell(inout wire [3:0] out);
                genvar c;
                for (c=0; c<2; c=c+1) begin : inner
                    pod p(.out(out[2*c+:2]));
                end
            endmodule
            module design;"#,
            ),
            ("wire [63:0] ports, exports;", "wire [47:0] ports, exports;"),
            ("i<32;", "i<12;"),
            ("j<32;", "j<24;"),
            ("k<32;", "k<24;"),
            (
                "pod p(.out(exports[2*i+:2]));",
                "pod_shell w(.out(exports[4*i+:4]));",
            ),
            ("k==2 || k==4 || k==30", "(k/2)==2 || (k/2)==10"),
        ],
    );
    let manifest = source.path().join("design.json");
    let mut config: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    config.as_object_mut().unwrap().remove("resource_budgets");
    fs::write(&manifest, config.to_string()).unwrap();
    let independent = compile_archived_in(&manifest, ConstraintMode::Strict)
        .unwrap()
        .latency_bounds;
    assert_eq!(independent.domains.len(), 24);

    fs::write(&manifest, config.to_string()).unwrap();

    let native = build_archived_terms(&manifest).unwrap();
    let actual = native.checks.latency_bounds.as_ref().unwrap();
    assert_eq!(
        actual
            .domains
            .iter()
            .map(|row| (row.worst_ps, row.instances))
            .collect::<Vec<_>>(),
        [(27_000, 10), (27_000, 10), (39_000, 2), (39_000, 2)]
    );
    assert_physical_latency_bounds(&manifest, &independent);

    let archive = tempfile::tempdir().unwrap();
    model_store::physical::build_archive(&manifest, archive.path(), ConstraintMode::Strict, false)
        .unwrap();
    source.close().unwrap();
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    let model = &saved.model;
    let root = model.root;
    let root_cells = model.cells_of(root);
    let inner = model.cells_of(
        root_cells
            .iter()
            .find(|cell| cell.name == "pods[0]/w")
            .unwrap()
            .child,
    );
    let owner = inner[0].child;
    let facts = saved
        .graph
        .term_fact(i64::from(owner.0), "hop_bounds")
        .map(|t| serde_json::from_str::<Vec<fabric_engine::build::hop_bound::HopFact>>(t).unwrap())
        .unwrap();
    assert_eq!(facts.len(), 4);
    let mut occupied = BTreeSet::new();
    for fact in facts {
        let [[parent, first, end], [suffix_term, inner_first, inner_end]] =
            fact.context.runs.as_slice()
        else {
            panic!("one outer run and two declaring suffix ranks");
        };
        assert_eq!(*parent, root.0);
        assert_eq!(*suffix_term, root_cells[*first as usize].child.0);
        assert_eq!(inner_end - inner_first, 2);
        assert_eq!(fact.context.stride, 2);
        let figure = actual
            .domains
            .iter()
            .find(|bound| bound.domain == fact.scope)
            .unwrap();
        let suffix = figure.furthest.0.split_once("/w/").unwrap().1;
        let expected: BTreeSet<_> = independent
            .domains
            .iter()
            .filter(|row| row.worst_ps == figure.worst_ps && row.furthest.0.ends_with(suffix))
            .map(|row| row.furthest.0.trim_end_matches("/a/nic0").to_string())
            .collect();
        let outer = &root_cells[*first as usize..*end as usize];
        let selected: BTreeSet<_> = (0..fact.instances)
            .map(|rank| {
                let ordinal = fact.covered_ordinal(rank).unwrap() as usize;
                let path = format!(
                    "{}/{}",
                    outer[ordinal / 2].name,
                    inner[*inner_first as usize + ordinal % 2].name
                );
                assert!(occupied.insert(path.clone()));
                path
            })
            .collect();
        assert_eq!(selected, expected);
    }
    assert_eq!(occupied.len(), 24);
}

fn stage_separate_open_panel_domains(copies: usize, leaf_rank: &str) -> tempfile::TempDir {
    let dir = stage_open_panel_domains(copies, false);
    let catalog = dir.path().join("devices.json");
    let mut data: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&catalog).unwrap()).unwrap();
    let switch = data["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|part| part["id"] == "spr.switch.v1")
        .unwrap();
    switch["terminals"].as_array_mut().unwrap().truncate(3);
    switch["interfaces"]["p"]["binding"]["terminals"]
        .as_array_mut()
        .unwrap()
        .truncate(3);
    std::fs::write(catalog, data.to_string()).unwrap();
    let design = dir.path().join("design.v");
    let source = std::fs::read_to_string(&design).unwrap();
    let port_range = format!("[{}:0] p); endmodule", 2 * copies - 1);
    assert_eq!(source.matches(&port_range).count(), 1);
    assert_eq!(source.matches("switch leaf(.p(ports));").count(), 1);
    std::fs::write(
        design,
        source.replace(&port_range, "[2:0] p); endmodule").replace(
            "switch leaf(.p(ports));",
            &format!(
                "genvar j;
                     for (j=0; j<{copies}; j=j+1) begin : leaves
                         wire spare;
                         switch leaf(.p({{spare,ports[2*({leaf_rank})+:2]}}));
                     end",
            ),
        ),
    )
    .unwrap();
    dir
}

fn stage_distinct_outer_panel_leaves(path: &Path) {
    let catalog = path.join("devices.json");
    let mut data: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&catalog).unwrap()).unwrap();
    let parts = data["components"].as_array_mut().unwrap();
    let mut alternate = parts
        .iter()
        .find(|part| part["id"] == "spr.switch.v1")
        .unwrap()
        .clone();
    alternate["id"] = "spr.alternate_leaf.v1".into();
    alternate["modes"][0]["forwarding_latency"]["value"]["literal"] = 17_000.into();
    parts.push(alternate);
    std::fs::write(catalog, data.to_string()).unwrap();
    let design = path.join("design.v");
    let source = std::fs::read_to_string(&design).unwrap();
    let source = source
        .replace(
            "module design;",
            r#"(* blackbox, rt_spec="spr.alternate_leaf.v1" *)
module alternate_leaf(inout wire [2:0] p); endmodule
module design;"#,
        )
        .replace("for (j=0; j<8;", "for (j=0; j<4;");
    let at = source.rfind("endmodule").unwrap();
    let alternate = "genvar k;
        for (k=4; k<8; k=k+1) begin : slow_leaves
            wire spare;
            alternate_leaf leaf(.p({spare,ports[2*k+:2]}));
        end
    ";
    std::fs::write(
        design,
        format!("{}{alternate}{}", &source[..at], &source[at..]),
    )
    .unwrap();
}

#[test]
fn closed_compound_domain_roles_keep_the_actual_outer_leaf_witness() {
    use design_rows_law::{flat_rows, row_differences};
    use fabric_engine::{
        build::{design_rows::ROW_IDS, domains::legacy_claims_built},
        model_store, verilog,
    };
    use fabric_model::optical::ConstraintMode;

    bank_listing_isolation::run(
        "closed_compound_domain_roles_keep_the_actual_outer_leaf_witness",
        || {
            for (copies, leaf_rank, first_leaf, split) in [
                (12, "j", 0, false),
                (12, "11-j", 11, false),
                (12, "(5*j)%12", 0, false),
                (8, "j", 0, true),
            ] {
                let source = stage_separate_open_panel_domains(copies, leaf_rank);
                if split {
                    stage_distinct_outer_panel_leaves(source.path());
                }
                let manifest = source.path().join("design.json");
                let flat = compile_archived_in(&manifest, ConstraintMode::Strict).unwrap();
                let expected = flat.latency_bounds;
                assert_eq!(expected.domains.len(), copies);
                for (at, domain) in expected.domains.iter().enumerate() {
                    assert_eq!(
                        domain.worst_ps,
                        if split && at >= 4 { 37_000 } else { 27_000 }
                    );
                }
                let leaf = format!("leaves[{first_leaf}]/leaf");
                assert!(expected.domains[0].classes[0]
                    .contributions
                    .iter()
                    .any(|part| part.instance.starts_with(&leaf)));

                let mut config: serde_json::Value =
                    serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();

                std::fs::write(&manifest, config.to_string()).unwrap();
                let before = legacy_claims_built();
                let native = build_archived_terms(&manifest).unwrap();
                let listed = legacy_claims_built() - before;
                let rows = flat_rows(&flat.fabric).unwrap();
                let report =
                    fabric_verify::design_validation::composed_design_report_with_conductors(
                        &native.checks.design,
                        &native.facts.disclosures,
                        &[],
                        &native.checks.conductor_checks,
                    )
                    .unwrap()
                    .into_display_report()
                    .unwrap();
                for id in ROW_IDS {
                    let actual = report.checks().iter().find(|row| row.check_name() == id);
                    let diff = row_differences(rows.get(id), actual);
                    assert!(diff.is_empty(), "{id}: {diff:?}");
                }
                assert_physical_latency_bounds(&manifest, &expected);
                assert_eq!(
                    listed, 0,
                    "closed compound groups listed their placed declarations"
                );
                let mut representative = expected;
                if split {
                    representative.domains.truncate(5);
                    representative.domains.drain(1..4);
                    representative.domains[1].instances = 4;
                } else {
                    representative.domains.truncate(1);
                }
                representative.domains[0].instances = if split { 4 } else { copies as u64 };
                assert_eq!(native.checks.latency_bounds.as_ref(), Some(&representative));

                let archive = tempfile::tempdir().unwrap();
                let sealed = model_store::physical::build_archive(
                    &manifest,
                    archive.path(),
                    ConstraintMode::Strict,
                    false,
                )
                .unwrap();
                let replay_dir = tempfile::tempdir().unwrap();
                let replay_seal = model_store::physical::rebuild_matching(
                    &manifest,
                    replay_dir.path(),
                    ConstraintMode::Strict,
                    &sealed.seal,
                )
                .unwrap();
                assert_eq!(
                    (&replay_seal.model_id, &replay_seal.sha256),
                    (&sealed.seal.model_id, &sealed.seal.sha256)
                );
                if split {
                    let cap = source.path().join("constraints.tcl");
                    let rules = std::fs::read_to_string(&cap).unwrap();
                    std::fs::write(&cap, rules.replace("1000000", "35000")).unwrap();
                    config.as_object_mut().unwrap().remove("resource_budgets");
                    std::fs::write(&manifest, config.to_string()).unwrap();
                    let flat = compile_archived_in(&manifest, ConstraintMode::Strict).unwrap_err();

                    std::fs::write(&manifest, config.to_string()).unwrap();
                    let native = build_archived_terms(&manifest).unwrap_err();
                    let wanted = format!("{flat:#}");
                    assert_eq!(format!("{native:#}"), wanted);
                    assert!(wanted.contains("pods[4]/p/"), "{wanted}");
                }
                source.close().unwrap();
                let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
                let saved = model_store::physical::load_primary(&db).unwrap();
                assert_eq!(saved.latency_bounds().unwrap(), Some(representative));
            }
        },
    );
}

fn stage_two_port_packet_domains(copies: usize, idle: bool) -> tempfile::TempDir {
    let source = stage_separate_open_panel_domains(copies, "j");
    let catalog = source.path().join("devices.json");
    let mut data: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&catalog).unwrap()).unwrap();
    let parts = data["components"].as_array_mut().unwrap();
    let switch = parts
        .iter_mut()
        .find(|part| part["id"] == "spr.switch.v1")
        .unwrap();
    switch["terminals"].as_array_mut().unwrap().truncate(2);
    switch["interfaces"]["p"]["binding"]["terminals"]
        .as_array_mut()
        .unwrap()
        .truncate(2);
    std::fs::write(catalog, data.to_string()).unwrap();
    let design = source.path().join("design.v");
    let mut hdl = std::fs::read_to_string(&design).unwrap();
    hdl = hdl.replace(
        "module switch(inout wire [2:0] p)",
        "module switch(inout wire [1:0] p)",
    );
    hdl = hdl.replace("{spare,ports[2*(j)+:2]}", "ports[2*(j)+:2]");
    if idle {
        let at = hdl.rfind("endmodule").unwrap();
        hdl.insert_str(
            at,
            "wire [1:0] unused;
    switch spare_leaf(.p(unused));
",
        );
    }
    std::fs::write(design, hdl).unwrap();
    source
}

fn check_two_port_packet_domains(idle: bool) {
    use design_rows_law::{flat_rows, row_differences};
    use fabric_engine::{build::design_rows::ROW_IDS, model_store, verilog};
    use fabric_model::optical::ConstraintMode;

    let copies = if idle { 3 } else { 4 };
    let source = stage_two_port_packet_domains(copies, idle);
    let manifest = source.path().join("design.json");
    let flat = compile_archived_in(&manifest, ConstraintMode::Strict).unwrap();
    let expected = flat_rows(&flat.fabric).unwrap();
    let partitions = &expected["graph.no_partitions"];
    let details = partitions.details.as_ref().unwrap();
    assert_eq!(details["num_components"], copies + usize::from(idle));
    assert_eq!(
        details["component_sizes"],
        if idle {
            serde_json::json!([5, 5, 5, 3])
        } else {
            serde_json::json!([5, 5, 5, 5])
        },
    );
    if idle {
        let last = details["cut"]["listed"].as_array().unwrap().last().unwrap();
        assert_eq!(last["devices"], serde_json::json!(["spare_leaf"]));
        assert_eq!(last["member_count"], 0);
    }
    eprintln!(
        "RT1868 independent idle {idle}: {}",
        serde_json::to_value(partitions).unwrap()
    );

    let native = build_archived_terms(&manifest)
        .unwrap_or_else(|error| panic!("ordinary two-port model idle {idle}: {error:#}"));
    let report = fabric_verify::design_validation::composed_design_report_with_conductors(
        &native.checks.design,
        &native.facts.disclosures,
        &[],
        &native.checks.conductor_checks,
    )
    .unwrap()
    .into_display_report()
    .unwrap();
    for id in ROW_IDS {
        let actual = report.checks().iter().find(|row| row.check_name() == id);
        let diff = row_differences(expected.get(id), actual);
        assert!(diff.is_empty(), "{id}: {diff:?}");
    }
    let latency = native.checks.latency_bounds.as_ref().unwrap();
    assert!(latency.domains.iter().all(|bound| bound.worst_ps == 27_000));
    assert_eq!(
        latency
            .domains
            .iter()
            .map(|row| row.instances)
            .collect::<Vec<_>>(),
        [copies as u64]
    );
    let archive = tempfile::tempdir().unwrap();
    let sealed = model_store::physical::build_archive(
        &manifest,
        archive.path(),
        ConstraintMode::Strict,
        false,
    )
    .unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    let replay_seal = model_store::physical::rebuild_matching(
        &manifest,
        replay_dir.path(),
        ConstraintMode::Strict,
        &sealed.seal,
    )
    .unwrap();
    assert_eq!(
        (&replay_seal.model_id, &replay_seal.sha256),
        (&sealed.seal.model_id, &sealed.seal.sha256)
    );
    source.close().unwrap();
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    assert_eq!(saved.latency_bounds().unwrap().as_ref(), Some(latency));
}

#[test]
fn active_two_port_packet_switches_match_the_independent_domain_oracle() {
    check_two_port_packet_domains(false);
}

#[test]
fn idle_two_port_packet_switches_remain_named_partition_components() {
    check_two_port_packet_domains(true);
}

#[test]
fn crossed_two_port_packet_switches_preserve_the_disconnected_domain_error() {
    use fabric_engine::verilog;
    use fabric_model::optical::ConstraintMode;

    let source = stage_two_port_packet_domains(4, false);
    let design = source.path().join("design.v");
    let raw = std::fs::read_to_string(&design).unwrap();
    assert_eq!(raw.matches("ports[2*(j)+:2]").count(), 1);
    std::fs::write(
        &design,
        raw.replace("ports[2*(j)+:2]", "{ports[2*j+1],ports[2*((j+1)%4)]}"),
    )
    .unwrap();
    let manifest = source.path().join("design.json");
    let independent = compile_archived_in(&manifest, ConstraintMode::Strict).unwrap_err();
    let want = format!("{independent:#}");
    assert!(
        want.contains("pods[0]/p") && want.contains("unreachable"),
        "{want}"
    );

    let actual = build_archived_terms(&manifest).unwrap_err();
    assert_eq!(format!("{actual:#}"), want);
}

#[test]
fn shared_two_port_packet_switches_preserve_the_declared_shorts() {
    use design_rows_law::{flat_rows, row_differences};
    use fabric_engine::{build::design_rows::ROW_IDS, verilog};

    let source = stage_two_port_packet_domains(4, false);
    std::fs::write(
        source.path().join("constraints.tcl"),
        r#"current_block pod {
            set_property RT_RACK_U 1 [get_cells ap]
            set_property RT_RACK_U 2 [get_cells zp]
            create_network_domain left
            create_network_domain right
            set_property RT_REACHABILITY_TERMINALS [get_pins a/p] [get_domains left]
            set_property RT_REACHABILITY_TERMINALS [get_pins z/p] [get_domains right]
        }"#,
    )
    .unwrap();
    let manifest = source.path().join("design.json");
    let independent = compile_archived_in(&manifest, Default::default()).unwrap();
    let expected = flat_rows(&independent.fabric).unwrap();
    let shorts = expected["graph.no_partitions"].details.as_ref().unwrap()["shorts"]
        .as_array()
        .unwrap();
    assert_eq!(shorts.len(), 4);
    assert!(shorts.iter().all(|row| row["vertex_count"] == 5));

    let native = build_archived_terms(&manifest).unwrap();
    let report = fabric_verify::design_validation::composed_design_report_with_conductors(
        &native.checks.design,
        &native.facts.disclosures,
        &[],
        &native.checks.conductor_checks,
    )
    .unwrap()
    .into_display_report()
    .unwrap();
    for id in ROW_IDS {
        let actual = report.checks().iter().find(|row| row.check_name() == id);
        let diff = row_differences(expected.get(id), actual);
        assert!(diff.is_empty(), "{id}: {diff:?}");
    }
}

#[test]
fn a_different_closed_frame_keeps_the_first_bad_physical_mate() {
    use fabric_engine::{
        build::{internal::InternalTopology, BuildCx},
        verilog::read_specifications,
    };

    for (wire_order, count) in [("peer0), .b(peer1", 2), ("peer1), .b(peer0", 0)] {
        let fixture = stage_composite(false);
        let source = fixture.path().join("design.v");
        let hdl = std::fs::read_to_string(&source).unwrap();
        let (prefix, _) = hdl.rsplit_once("module design;").unwrap();
        let marker = "(* rt_spec = \"composite.tray.v1\" *)";
        let (_, tray) = prefix.split_once(marker).unwrap();
        let adverse = tray
            .replace("module tray(", "module bad_tray(")
            .replace(".peer(peer1)", ".peer(peer0)")
            .replace(".a(peer0), .b(peer1)", &format!(".a({wire_order})"));
        std::fs::write(
            &source,
            format!(
                "{prefix}{marker}{adverse}
                 module design;
                 wire [1:0] first_port, next_port, last_port, extra_port;
                 tray good_first(.port(first_port));
                 tray good_next(.port(next_port));
                 bad_tray wrong_first(.port(last_port));
                 bad_tray wrong_next(.port(extra_port));
                 endmodule\n"
            ),
        )
        .unwrap();
        std::fs::write(fixture.path().join("constraints.tcl"), "").unwrap();

        let expected = compile_archived_in(&source, Default::default()).unwrap_err();
        let expected = format!("{expected:#}");
        let project = Project::load(&source).unwrap();
        let (registry, _) = read_specifications(&project).unwrap();
        let mut blocks = elaborator()
            .elaborate_blocks(&project, &Default::default())
            .unwrap();
        blocks.order_term_cells().unwrap();
        let cx = BuildCx::new(&blocks, &registry).unwrap();
        let actual = cx
            .get::<InternalTopology>(cx.internal_class(cx.ids().root()))
            .unwrap_err();
        let actual = format!("{actual:#}");
        let named =
            format!("internal link wrong_first/link/a needs exactly one endpoint, got {count}");
        eprintln!("RT1047 closed mate adverse expected={expected}; actual={actual}");
        assert_eq!(
            expected.lines().last().map(strip_internal_topology_scope),
            Some(named.as_str())
        );
        assert_eq!(actual, format!("{named} (internal topology of design)"));
    }
}

#[test]
fn normal_connected_bare_owner_reuses_locally_closed_physical_mates() {
    use fabric_engine::{
        build::{
            expand::expand_rows,
            internal::{topology_for_owners, InternalTopology},
        },
        model_store,
    };

    let mut peers = Vec::new();
    let mut drafts = Vec::new();
    let mut ordinary_work = Vec::new();
    for copies in [4, 8] {
        let fixture = stage_crossing_composite_child();
        let source = fixture.path().join("design.v");
        let authored = std::fs::read_to_string(&source).unwrap();
        let (prefix, _) = authored.rsplit_once("module design;").unwrap();
        let step = if copies == 4 { 1 } else { copies - 1 };
        let peer = format!("(i + {step}) % {copies}");
        // Author the same cross-owner cable in the enclosing scope. The
        // normalized owner must check that scope instead of using the
        // relation-free projection for pure, context-independent children.
        let authored =
            repeated_joined_source(prefix, copies, &peer).replace("feeder f(", "lead f(");
        std::fs::write(&source, authored).unwrap();
        std::fs::write(fixture.path().join("constraints.tcl"), "").unwrap();

        let independent = compile_archived_in(&source, Default::default())
            .unwrap()
            .fabric;
        let built = build(&source).unwrap();
        let cx = built.cx();
        let (model, _, _) = term_lower_with_report(&cx).unwrap();
        let root = cx.internal_class(cx.ids().root());
        let computes = || cx.counters()["InternalTopology"].computes;
        let before = computes();
        let owner = topology_for_owners(&cx, root).unwrap().unwrap();
        let whole = cx.get::<InternalTopology>(root).unwrap();
        ordinary_work.push((owner.universe_subtree_visits, computes() - before));
        assert_eq!(whole.universe_subtree_visits, 1 + 2 * copies);

        let compare = |actual: fabric_model::FabricDef| {
            assert_eq!(
                serde_json::to_value(&actual.internal_topology).unwrap(),
                serde_json::to_value(&independent.internal_topology).unwrap()
            );
            let wiring = |fabric: &fabric_model::FabricDef| {
                let mut rows = fabric
                    .connections
                    .iter()
                    .map(|row| {
                        let mut pair = [row.src_path.clone(), row.dst_path.clone()];
                        pair.sort_unstable();
                        (pair, row.segment_cable_ids.clone())
                    })
                    .collect::<Vec<_>>();
                rows.sort_unstable();
                rows
            };
            assert_eq!(wiring(&actual), wiring(&independent));
            assert_eq!(
                actual.internal_topology.as_ref().unwrap().instances.len(),
                copies
            );
        };
        compare(expand_rows(&model).unwrap());
        let public = build_archived_terms(&source).unwrap();
        let saved = tempfile::tempdir().unwrap();
        let saved_model = match model_store::physical::build_archive(
            &source,
            saved.path(),
            Default::default(),
            false,
        ) {
            Ok(sealed) => {
                eprintln!(
                    "RT1047 direct feeder copies={copies} sqlite={} model={}",
                    sealed.seal.sha256, sealed.seal.model_id
                );
                drop(fixture);
                let (_, db) = model_store::physical::open_archive(saved.path()).unwrap();
                model_store::physical::load_primary(&db).unwrap().model
            }
            Err(_) => {
                drop(fixture);
                public.stored.model
            }
        };
        compare(expand_rows(&saved_model).unwrap());

        // Close only the local mate computation. The ordered per-owner
        // physical rows and the cross-owner cable keep their placed identity.
        eprintln!(
            "RT1047 direct feeder copies={copies}: raw={:?} realized={:?}",
            whole.closed_peer_work, whole.template_observation
        );
        peers.push(whole.closed_peer_work);
        drafts.push(whole.template_observation.2);
        assert_eq!(whole.draft_link_work, (2, 2 * copies));
        assert_eq!(whole.internal_mate_work, (2, 2 * copies - 2));
    }
    eprintln!("RT1047 ordinary owner body visits and new complete reads={ordinary_work:?}");
    assert_eq!(
        ordinary_work,
        [(0, 1), (0, 1)],
        "ordinary bound conductors outside the physical topology must not force a placed body walk"
    );
    assert_eq!(
        drafts,
        [2, 2],
        "ordinary lowering should build each exact owner-local link draft once"
    );
    assert_eq!(
        peers,
        [(0, 0), (0, 0)],
        "normal connected owner should use shared mate admission"
    );
}

fn stage_multimode_two_port_packet_domains() -> tempfile::TempDir {
    let source = stage_two_port_packet_domains(4, false);
    let catalog = source.path().join("devices.json");
    let mut data: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&catalog).unwrap()).unwrap();
    for part in data["components"].as_array_mut().unwrap() {
        let id = part["id"].as_str().unwrap();
        let optic = matches!(id, "spr.computer.v1" | "spr.switch.v1");
        if !optic && !matches!(id, "spr.panel.v1" | "spr.patch.v1") {
            continue;
        }
        if optic {
            part["source"]["title"] = "Configured fixture figures".into();
        }
        let modes = part["modes"].as_array_mut().unwrap();
        if optic {
            modes[0]["optic_latency"] =
                serde_json::json!({"value":{"literal":1500},"unit":"picoseconds"});
        }
        let mut alternate = modes[0].clone();
        alternate["id"] = "alternate".into();
        alternate["rate_bps"]["literal"] = 200_000_000_000u64.into();
        if optic {
            alternate["optic_latency"]["value"]["literal"] = 9000.into();
        }
        modes.push(alternate);
        for terminal in part["terminals"].as_array_mut().unwrap() {
            terminal["modes"]
                .as_array_mut()
                .unwrap()
                .push("alternate".into());
        }
    }
    std::fs::write(catalog, data.to_string()).unwrap();
    source
}

fn assert_compound_forwarding_figures(
    flat: &ArchivedDesign,
    pod: usize,
    leaf: usize,
    [a_mode, z_mode]: [&str; 2],
    alternate_forwarding_ps: u64,
) -> u64 {
    use fabric_model::latency::{LatencyState, LatencyStepKind::*};

    let pod_path = format!("pods[{pod}]/p");
    let leaf_path = format!("leaves[{leaf}]/leaf");
    let rate = |mode| match mode {
        "ethernet" => 100_000_000_000,
        "alternate" => 200_000_000_000,
        _ => panic!("unexpected fixture mode {mode}"),
    };
    for (segments, mode) in [(["ai", "ao"], a_mode), (["zi", "zo"], z_mode)] {
        for id in segments {
            let cable = &flat.link_configurations[&format!("{pod_path}/{id}")];
            assert_eq!(
                (cable.mode.as_str(), cable.rate_bps, cable.length_nm),
                (mode, Some(rate(mode)), Some(1_000_000_000)),
                "{pod_path}/{id}"
            );
        }
    }

    let optic = |mode| if mode == "ethernet" { 3_000 } else { 18_000 };
    let spoke = |mode| {
        if mode == "ethernet" {
            7_000
        } else {
            alternate_forwarding_ps
        }
    };
    // One meter per patch at 5,000 ps/m, and an optic at each end of each
    // compound arm. Each switch spoke contributes half its selected mode's
    // forwarding latency. Panel latency is unstated in this fixture.
    let expected = [
        (
            "spr.computer.v1",
            format!("{pod_path}/a"),
            "optic_latency",
            optic(a_mode),
        ),
        (
            "spr.patch.v1",
            format!("{pod_path}/ai"),
            "propagation_delay",
            10_000,
        ),
        (
            "spr.patch.v1",
            format!("{pod_path}/ao"),
            "propagation_delay",
            10_000,
        ),
        (
            "spr.switch.v1",
            leaf_path.clone(),
            "optic_latency",
            optic(a_mode),
        ),
        (
            "spr.switch.v1",
            leaf_path.clone(),
            "forwarding_latency",
            spoke(a_mode) + spoke(z_mode),
        ),
        ("spr.switch.v1", leaf_path, "optic_latency", optic(z_mode)),
        (
            "spr.patch.v1",
            format!("{pod_path}/zo"),
            "propagation_delay",
            10_000,
        ),
        (
            "spr.patch.v1",
            format!("{pod_path}/zi"),
            "propagation_delay",
            10_000,
        ),
        (
            "spr.computer.v1",
            format!("{pod_path}/z"),
            "optic_latency",
            optic(z_mode),
        ),
    ];
    let domain = &flat.latency_bounds.domains[pod];
    assert_eq!(domain.state, LatencyState::Unknown);
    assert_eq!(domain.terminals, 2);
    assert_eq!(domain.classes.len(), 1);
    let class = &domain.classes[0];
    assert_eq!(class.pairs, 1);
    assert_eq!(
        class.worst_pair,
        (format!("{pod_path}/a/nic0"), format!("{pod_path}/z/nic0"))
    );
    assert_eq!(
        class
            .path
            .iter()
            .map(|step| (step.kind, step.specification.as_str()))
            .collect::<Vec<_>>(),
        [
            (End, "spr.computer.v1"),
            (Cable, "spr.patch.v1"),
            (Panel, "spr.panel.v1"),
            (Cable, "spr.patch.v1"),
            (Device, "spr.switch.v1"),
            (Cable, "spr.patch.v1"),
            (Panel, "spr.panel.v1"),
            (Cable, "spr.patch.v1"),
            (End, "spr.computer.v1"),
        ]
    );
    assert_eq!(
        class
            .contributions
            .iter()
            .map(|row| {
                (
                    row.component.as_str(),
                    row.instance.clone(),
                    row.term.as_str(),
                    row.latency_half_ps,
                )
            })
            .collect::<Vec<_>>(),
        expected
    );
    assert_eq!(domain.unstated.len(), 1);
    assert_eq!(
        (
            domain.unstated[0].component.as_str(),
            domain.unstated[0].term.as_str()
        ),
        ("spr.panel.v1", "internal_latency")
    );
    let known_half_ps: u64 = expected.iter().map(|row| row.3).sum();
    assert_eq!(domain.worst_half_ps, known_half_ps);
    assert_eq!(class.worst_half_ps, known_half_ps);
    assert_eq!(domain.worst_ps, known_half_ps.div_ceil(2));
    domain.worst_ps
}

#[test]
fn ranked_exterior_modes_keep_independent_scoped_bounds() {
    use fabric_engine::{model_store, term_graph, verilog};
    use fabric_model::optical::ConstraintMode;
    use std::fmt::Write;

    let mut cases = Vec::new();
    for (preferred, other, worst_ps, rate_bps) in [
        ("alternate", "ethernet", 63_000, 200_000_000_000u64),
        ("ethernet", "alternate", 33_000, 100_000_000_000u64),
    ] {
        let source = stage_multimode_two_port_packet_domains();
        let script = source.path().join("constraints.tcl");
        let mut tcl = std::fs::read_to_string(&script).unwrap();
        for pod in 0..4 {
            for net in ["a_nic", "z_nic"] {
                writeln!(
                    tcl,
                    "set_property RT_PREFERRED_MODE {{{preferred} {other}}} [get_nets {{pods[{pod}]/p/{net}}}]"
                ).unwrap();
            }
        }
        std::fs::write(&script, tcl).unwrap();
        let manifest = source.path().join("design.json");
        let mut options: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
        options["objectives"] = serde_json::json!(["RT_PREFERRED_MODE"]);
        std::fs::write(&manifest, options.to_string()).unwrap();
        let flat = compile_archived_in(&manifest, ConstraintMode::Strict).unwrap();
        assert_eq!(flat.link_configurations.len(), 16);
        assert!(flat.link_configurations.values().all(|cable| {
            cable.mode == preferred
                && cable.rate_bps == Some(rate_bps)
                && cable.length_nm == Some(1_000_000_000)
        }));
        assert_eq!(flat.preference_assessments.len(), 8);
        assert!(flat.preference_assessments.iter().all(|row| row.rank == 0));
        assert_eq!(flat.latency_bounds.domains.len(), 4);
        for pod in 0..4 {
            assert_eq!(
                assert_compound_forwarding_figures(&flat, pod, pod, [preferred; 2], 7_000),
                worst_ps
            );
        }
        eprintln!("independent first preference {preferred}: 16 cables at {rate_bps}, four {worst_ps} ps domains");

        std::fs::write(&manifest, options.to_string()).unwrap();
        cases.push((source, manifest, preferred, other, rate_bps, flat));
    }
    for (source, manifest, preferred, _other, rate_bps, flat) in cases {
        let mut expansion_start = model_store::flat_expansions_on_this_thread();
        let built = build_archived_terms(&manifest)
            .unwrap_or_else(|error| panic!("ranked exterior mode {preferred}: {error:#}"));
        let configurations = term_graph::link_configurations(&built.stored).unwrap();
        assert_eq!(configurations.len(), 1, "{preferred}");
        let mode = &configurations[0];
        assert_eq!(
            (
                mode.mode.as_str(),
                mode.rate_bps,
                mode.length_nm,
                mode.cables
            ),
            (preferred, Some(rate_bps), Some(1_000_000_000), 16),
        );
        let expected = flat.latency_bounds;
        assert_eq!(
            built.checks.latency_bounds,
            Some(expected.clone()),
            "{preferred}"
        );
        let sealed_dir = tempfile::tempdir().unwrap();
        let sealed = model_store::physical::build_archive(
            &manifest,
            sealed_dir.path(),
            ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        let replay_seal = model_store::physical::rebuild_matching(
            &manifest,
            replay_dir.path(),
            ConstraintMode::Strict,
            &sealed.seal,
        )
        .unwrap();
        assert_eq!(
            (&replay_seal.model_id, &replay_seal.sha256),
            (&sealed.seal.model_id, &sealed.seal.sha256)
        );
        if preferred == "alternate" {
            let script = source.path().join("constraints.tcl");
            let tcl = std::fs::read_to_string(&script).unwrap();
            let capped = tcl.replace("RT_MAX_LATENCY_PS 1000000", "RT_MAX_LATENCY_PS 62999");
            assert_ne!(tcl, capped);
            std::fs::write(&script, capped).unwrap();
            let mut options: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
            options.as_object_mut().unwrap().remove("resource_budgets");
            std::fs::write(&manifest, options.to_string()).unwrap();
            assert_eq!(
                model_store::flat_expansions_on_this_thread(),
                expansion_start
            );
            let reference = compile_archived_in(&manifest, ConstraintMode::Strict).unwrap_err();
            expansion_start = model_store::flat_expansions_on_this_thread();

            std::fs::write(&manifest, options.to_string()).unwrap();
            let actual = build_archived_terms(&manifest).unwrap_err();
            assert_eq!(
                fabric_engine::verilog_diagnostics::cause_and_context(&actual),
                fabric_engine::verilog_diagnostics::cause_and_context(&reference),
            );
            assert!(format!("{actual:#}").contains(
                "pods[0]/p/a/nic0 -> pods[0]/p/z/nic0 takes at least 63000 ps, over the bound of 62999 ps by 1 ps"
            ));
        }
        source.close().unwrap();
        let (_, db) = model_store::physical::open_archive(sealed_dir.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(saved.latency_bounds().unwrap(), Some(expected));
        assert_eq!(saved.optical_budgets().unwrap(), flat.optical_budgets);
        assert_eq!(
            saved.producer["preference_assessments"],
            serde_json::json!(flat.preference_assessments),
        );
        assert_eq!(
            saved.producer["resolution"],
            serde_json::json!(flat.resolution)
        );
        assert_eq!(
            model_store::flat_expansions_on_this_thread(),
            expansion_start
        );
    }
}

#[test]
fn scoped_latency_uses_actual_unmentioned_compound_modes() {
    use design_rows_law::flat_rows;
    use fabric_engine::{model_store, term_graph, verilog};
    use fabric_model::optical::ConstraintMode;
    use std::{collections::BTreeMap, fmt::Write};

    let source = stage_multimode_two_port_packet_domains();
    let manifest = source.path().join("design.json");
    let hdl = source.path().join("design.v");
    let ordinary_wiring = std::fs::read_to_string(&hdl).unwrap();
    let reversed_wiring = ordinary_wiring.replace("ports[2*(j)+:2]", "ports[2*(3-j)+:2]");
    assert_ne!(ordinary_wiring, reversed_wiring);
    let rules = source.path().join("constraints.tcl");
    let original = std::fs::read_to_string(&rules).unwrap();
    let catalog = source.path().join("devices.json");
    let ordinary_catalog = std::fs::read_to_string(&catalog).unwrap();
    let config: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    let archive = tempfile::tempdir().unwrap();
    let mut sealed = Vec::new();
    let mut alternate_independent = None;
    for (case, target_mode, all_explicit, expected, representatives) in [
        (
            "partial-ethernet",
            "ethernet",
            false,
            [63_000, 63_000, 48_000, 48_000],
            &[(0, 2), (2, 2)][..],
        ),
        (
            "reversed-ethernet",
            "ethernet",
            false,
            [63_000, 63_000, 48_000, 48_000],
            &[(0, 2), (2, 2)][..],
        ),
        (
            "partial-alternate",
            "alternate",
            false,
            [63_000; 4],
            &[(0, 4)][..],
        ),
        (
            "all-alternate",
            "alternate",
            true,
            [63_000; 4],
            &[(0, 4)][..],
        ),
        (
            "all-mixed",
            "ethernet",
            true,
            [63_000, 63_000, 48_000, 48_000],
            &[(0, 2), (2, 2)][..],
        ),
        (
            "split-forwarding",
            "ethernet",
            true,
            [50_001; 4],
            &[(0, 4)][..],
        ),
        (
            "block-alternate",
            "alternate",
            true,
            [63_000; 4],
            &[(0, 4)][..],
        ),
        (
            "block-ethernet",
            "ethernet",
            true,
            [48_000; 4],
            &[(0, 4)][..],
        ),
    ] {
        std::fs::write(
            &hdl,
            if case == "reversed-ethernet" {
                &reversed_wiring
            } else {
                &ordinary_wiring
            },
        )
        .unwrap();
        let alternate_forwarding = if case == "split-forwarding" {
            let mut specs: serde_json::Value = serde_json::from_str(&ordinary_catalog).unwrap();
            let switch = specs["components"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|part| part["id"] == "spr.switch.v1")
                .unwrap();
            assert_eq!(switch["modes"][1]["id"], "alternate");
            switch["modes"][1]["forwarding_latency"]["value"]["literal"] = 11_002.into();
            std::fs::write(&catalog, specs.to_string()).unwrap();
            11_002
        } else {
            std::fs::write(&catalog, &ordinary_catalog).unwrap();
            7_000
        };
        let mut tcl = original.clone();
        if case.starts_with("block-") {
            writeln!(
                tcl,
                "current_block pod {{ set_property RT_REQUIRE_MODE {target_mode} [get_nets a_nic]; set_property RT_REQUIRE_MODE alternate [get_nets z_nic] }}"
            )
            .unwrap();
        } else {
            for pod in if all_explicit { 0..4 } else { 2..4 } {
                let selected = if case == "all-mixed" && pod < 2 {
                    "alternate"
                } else {
                    target_mode
                };
                writeln!(
                    tcl,
                    "set_property RT_REQUIRE_MODE {selected} [get_nets {{pods[{pod}]/p/a_nic}}]"
                )
                .unwrap();
            }
            if all_explicit {
                for pod in 0..4 {
                    writeln!(
                        tcl,
                        "set_property RT_REQUIRE_MODE alternate [get_nets {{pods[{pod}]/p/z_nic}}]"
                    )
                    .unwrap();
                }
            }
        }
        std::fs::write(&rules, tcl).unwrap();
        std::fs::write(&manifest, config.to_string()).unwrap();
        let flat = compile_archived_in(&manifest, ConstraintMode::Strict).unwrap();
        assert!(flat_rows(&flat.fabric).unwrap()["graph.no_partitions"].passed);
        assert_eq!(flat.latency_bounds.domains.len(), expected.len());
        for (pod, worst_ps) in expected.into_iter().enumerate() {
            let a_mode = match case {
                "partial-ethernet" | "reversed-ethernet" | "all-mixed" if pod < 2 => "alternate",
                _ => target_mode,
            };
            let leaf = if case == "reversed-ethernet" {
                3 - pod
            } else {
                pod
            };
            assert_eq!(
                assert_compound_forwarding_figures(
                    &flat,
                    pod,
                    leaf,
                    [a_mode, "alternate"],
                    alternate_forwarding
                ),
                worst_ps,
                "{case}"
            );
        }
        let expansions = model_store::flat_expansions_on_this_thread();
        let built = build_archived_terms(&manifest).unwrap_or_else(|error| {
            panic!("scoped compound latency with {target_mode}: {error:#}")
        });
        assert_eq!(model_store::flat_expansions_on_this_thread(), expansions);
        let mut independent_modes = BTreeMap::<_, u128>::new();
        for cable in flat.link_configurations.values() {
            *independent_modes
                .entry((cable.mode.clone(), cable.rate_bps, cable.length_nm))
                .or_default() += 1;
        }
        let mut installed_modes = BTreeMap::<_, u128>::new();
        for cable in term_graph::link_configurations(&built.stored).unwrap() {
            *installed_modes
                .entry((cable.mode, cable.rate_bps, cable.length_nm))
                .or_default() += cable.cables;
        }
        assert_eq!(installed_modes, independent_modes, "{case}");
        let latency = built.checks.latency_bounds.unwrap();
        if case == "reversed-ethernet" {
            for (position, leaf) in [(0, "leaves[3]/leaf"), (2, "leaves[1]/leaf")] {
                assert!(flat.latency_bounds.domains[position].classes[0]
                    .contributions
                    .iter()
                    .any(|figure| figure.instance == leaf));
            }
        }
        let mut compact = flat.latency_bounds.clone();
        compact.domains = representatives
            .iter()
            .map(|&(position, count)| {
                let mut expected = flat.latency_bounds.domains[position].clone();
                expected.instances = count;
                expected
            })
            .collect();
        assert_eq!(latency, compact, "{case}");
        assert!(built
            .stored
            .producer
            .get("preference_assessments")
            .is_none());
        if target_mode == "alternate" {
            if let Some(previous) = &alternate_independent {
                assert_eq!(&flat.latency_bounds, previous);
            } else {
                alternate_independent = Some(flat.latency_bounds.clone());
            }
        }
        let case_dir = archive.path().join(case);
        let built_archive = model_store::physical::build_archive(
            &manifest,
            &case_dir,
            ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let replay_dir = archive.path().join(format!("{case}-replay"));
        let replay_seal = model_store::physical::rebuild_matching(
            &manifest,
            &replay_dir,
            ConstraintMode::Strict,
            &built_archive.seal,
        )
        .unwrap();
        assert_eq!(
            (&replay_seal.model_id, &replay_seal.sha256),
            (&built_archive.seal.model_id, &built_archive.seal.sha256)
        );
        sealed.push((case_dir, latency, independent_modes));
    }
    std::fs::write(&hdl, ordinary_wiring).unwrap();
    for kind in ["partial", "all", "block"] {
        let mut tcl = original.clone();
        if kind == "block" {
            writeln!(tcl,
                "current_block pod {{ set_property RT_REQUIRE_MODE alternate [get_nets a_nic]; set_property RT_REQUIRE_MODE alternate [get_nets z_nic] }}"
            ).unwrap();
        } else if kind == "all" {
            for pod in 0..4 {
                for endpoint in ["a_nic", "z_nic"] {
                    writeln!(
                        tcl,
                        "set_property RT_REQUIRE_MODE alternate [get_nets {{pods[{pod}]/p/{endpoint}}}]"
                    )
                    .unwrap();
                }
            }
        } else {
            writeln!(
                tcl,
                "set_property RT_REQUIRE_MODE alternate [get_nets {{pods[2]/p/a_nic}}]"
            )
            .unwrap();
        }
        std::fs::write(&manifest, config.to_string()).unwrap();
        let cap = |limit| {
            let capped = tcl.replace(
                "RT_MAX_LATENCY_PS 1000000",
                &format!("RT_MAX_LATENCY_PS {limit}"),
            );
            assert_ne!(capped, tcl);
            std::fs::write(&rules, capped).unwrap();
        };
        cap(63_000);
        let at_bound = compile_archived_in(&manifest, ConstraintMode::Strict).unwrap();
        assert_eq!(at_bound.latency_bounds.domains[0].worst_ps, 63_000);
        let normalized = build_archived_terms(&manifest).unwrap();
        assert_eq!(
            normalized.checks.latency_bounds.unwrap().domains[0].worst_ps,
            63_000
        );
        cap(62_999);
        let independent = compile_archived_in(&manifest, ConstraintMode::Strict).unwrap_err();
        let native = build_archived_terms(&manifest).unwrap_err();
        assert_eq!(format!("{native:#}"), format!("{independent:#}"));
        assert!(format!("{native:#}").contains(
            "pods[0]/p/a/nic0 -> pods[0]/p/z/nic0 takes at least 63000 ps, over the bound of 62999 ps by 1 ps"
        ));
    }
    let conflicting = format!(
        "{original}
current_block pod {{set_property RT_REQUIRE_MODE alternate [get_nets a_nic]; set_property RT_REQUIRE_RATE_BPS 100000000000 [get_nets a_nic]}}
"
    );
    std::fs::write(&rules, conflicting).unwrap();
    std::fs::write(&manifest, config.to_string()).unwrap();
    let independent = compile_archived_in(&manifest, ConstraintMode::Strict).unwrap_err();
    let native = build_archived_terms(&manifest).unwrap_err();
    assert_eq!(
        fabric_engine::verilog_diagnostics::cause_and_context(&native),
        fabric_engine::verilog_diagnostics::cause_and_context(&independent)
    );
    assert!(format!("{native:#}").contains("pods[0]/p/ai"));

    source.close().unwrap();
    for (case_dir, latency, independent_modes) in sealed {
        let (_, db) = model_store::physical::open_archive(&case_dir).unwrap();
        let held = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(held.latency_bounds().unwrap(), Some(latency));
        let mut saved_modes = BTreeMap::<_, u128>::new();
        for cable in term_graph::link_configurations(&held).unwrap() {
            *saved_modes
                .entry((cable.mode, cable.rate_bps, cable.length_nm))
                .or_default() += cable.cables;
        }
        assert_eq!(saved_modes, independent_modes);
    }
}

/// Each declaring pod has its own root-owned two-port leaf and exterior cable.
/// The authored leaves connect in reverse placement order. Optionally two
/// groups use different exterior stock, or the exterior cables are plain
/// root cells with distinct local names.
fn stage_outside_owner_layout(
    unequal: bool,
    scalar: bool,
    reversed_pin: bool,
) -> tempfile::TempDir {
    let source = stage_open_panel_domains(4, true);
    let design = source.path().join("design.v");
    let catalog = source.path().join("devices.json");
    let mut spec: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&catalog).unwrap()).unwrap();
    let parts = spec["components"].as_array_mut().unwrap();
    let switch = parts
        .iter_mut()
        .find(|part| part["id"] == "spr.switch.v1")
        .unwrap();
    switch["terminals"].as_array_mut().unwrap().truncate(2);
    switch["interfaces"]["p"]["binding"]["terminals"]
        .as_array_mut()
        .unwrap()
        .truncate(2);
    let mut hdl = std::fs::read_to_string(&design)
        .unwrap()
        .replace("module switch(inout wire [7:0] p)", "module switch(inout wire [1:0] p)")
        .replace(
            "    switch leaf(.p(ports));",
            "    genvar k; for (k=0;k<4;k=k+1) begin: leaves\n        switch leaf(.p(ports[2*(3-k)+:2]));\n    end",
        );
    if reversed_pin {
        hdl = hdl.replace(
            "        switch leaf(.p(ports[2*(3-k)+:2]));",
            "        if (k == 0) begin : flipped switch leaf(.p({ports[6], ports[7]})); end
        else begin : straight switch leaf(.p(ports[2*(3-k)+:2])); end",
        );
    }
    if scalar {
        let start = hdl.find("    for (j=0;").unwrap();
        let end = hdl[start..].find("    end\n").unwrap() + start + "    end\n".len();
        let scalar = (0..4)
            .map(|n| {
                format!(
                    "    patch root_{n}(.a(exports[{}]),.b(ports[{}]));\n    assign ports[{}] = exports[{}];\n",
                    2 * n,
                    2 * n,
                    2 * n + 1,
                    2 * n + 1
                )
            })
            .collect::<String>();
        hdl.replace_range(start..end, &scalar);
    }
    if unequal {
        let mut longer = parts
            .iter()
            .find(|part| part["id"] == "spr.patch.v1")
            .unwrap()
            .clone();
        longer["id"] = "spr.long_patch.v1".into();
        longer["facts"]["length"]["value"]["literal"] = 3000.into();
        parts.push(longer);
        hdl = hdl
            .replace(
                "module design;",
                "(* blackbox, rt_spec=\"spr.long_patch.v1\" *) module long_patch(inout wire a,b); endmodule\nmodule design;",
            )
            .replace(
                "        patch ao(.a(exports[2*j]),.b(ports[2*j]));",
                "        if (j >= 2) begin : longer long_patch ao(.a(exports[2*j]),.b(ports[2*j])); end\n        else begin : shorter patch ao(.a(exports[2*j]),.b(ports[2*j])); end",
            );
    }
    std::fs::write(&catalog, spec.to_string()).unwrap();
    std::fs::write(&design, hdl).unwrap();
    source
}

#[test]
fn outside_owner_latency_folds_electrical_contacts_and_keeps_placed_witnesses() {
    use design_rows_law::flat_rows;
    use fabric_engine::{model_store, verilog};
    use fabric_model::optical::ConstraintMode;

    for (unequal, scalar, reversed_pin) in [
        (false, false, false),
        (true, false, false),
        (false, true, false),
        (false, false, true),
    ] {
        let source = stage_outside_owner_layout(unequal, scalar, reversed_pin);
        let manifest = source.path().join("design.json");
        let flat = compile_archived_in(&manifest, ConstraintMode::Strict).unwrap();
        let rows = flat_rows(&flat.fabric).unwrap();
        assert!(rows["graph.no_partitions"].passed);
        let expected = &flat.latency_bounds;
        assert_eq!(
            expected
                .domains
                .iter()
                .map(|row| row.worst_ps)
                .collect::<Vec<_>>(),
            if unequal {
                [27_000, 27_000, 37_000, 37_000]
            } else {
                [27_000; 4]
            },
        );
        for (n, row) in expected.domains.iter().enumerate() {
            let cable = if scalar {
                format!("root_{n}")
            } else if unequal {
                let scope = if n < 2 { "shorter" } else { "longer" };
                format!("exterior[{n}]/{scope}/ao")
            } else {
                format!("exterior[{n}]/ao")
            };
            let scope = if !reversed_pin {
                ""
            } else if n == 3 {
                "flipped/"
            } else {
                "straight/"
            };
            let leaf = format!("leaves[{}]/{scope}leaf", 3 - n);
            assert!(row.classes[0]
                .contributions
                .iter()
                .any(|part| part.instance == cable));
            assert!(row.classes[0]
                .contributions
                .iter()
                .any(|part| part.instance == leaf));
        }

        let mut config: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();

        std::fs::write(&manifest, config.to_string()).unwrap();
        let native = build_archived_terms(&manifest).unwrap();
        let mut compact = expected.clone();
        compact.domains.truncate(1);
        compact.domains[0].instances = if unequal {
            2
        } else if reversed_pin {
            3
        } else {
            4
        };
        if reversed_pin {
            compact.domains.push(expected.domains[3].clone());
            assert!(expected.domains[3].unstated[0].example.contains("/p1"));
        }
        if unequal {
            let mut longer = expected.domains[2].clone();
            longer.instances = 2;
            compact.domains.push(longer);
        }
        assert_eq!(native.checks.latency_bounds.as_ref().unwrap(), &compact);
        assert_physical_latency_bounds(&manifest, expected);

        let archive = tempfile::tempdir().unwrap();
        let sealed = model_store::physical::build_archive(
            &manifest,
            archive.path(),
            ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        let replay_seal = model_store::physical::rebuild_matching(
            &manifest,
            replay_dir.path(),
            ConstraintMode::Strict,
            &sealed.seal,
        )
        .unwrap();
        assert_eq!(
            (&replay_seal.model_id, &replay_seal.sha256),
            (&sealed.seal.model_id, &sealed.seal.sha256)
        );
        if unequal {
            let cap = source.path().join("constraints.tcl");
            let rules = std::fs::read_to_string(&cap).unwrap();
            std::fs::write(&cap, rules.replace("1000000", "35000")).unwrap();
            config.as_object_mut().unwrap().remove("resource_budgets");
            std::fs::write(&manifest, config.to_string()).unwrap();
            let flat = compile_archived_in(&manifest, ConstraintMode::Strict).unwrap_err();

            std::fs::write(&manifest, config.to_string()).unwrap();
            let native = build_archived_terms(&manifest).unwrap_err();
            let wanted = format!("{flat:#}");
            assert!(wanted.contains("pods[2]/p/"), "{wanted}");
            assert_eq!(format!("{native:#}"), wanted);
        }
        source.close().unwrap();
        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(saved.latency_bounds().unwrap(), Some(compact));
    }
}

#[test]
fn outside_owner_latency_shares_root_layouts_across_the_complete_declaring_suffix() {
    for (unequal, separate_decls) in [(false, false), (true, false), (false, true)] {
        check_nested_outside_owner_layout(unequal, separate_decls);
    }
}

fn check_nested_outside_owner_layout(unequal: bool, separate_decls: bool) {
    use design_rows_law::flat_rows;
    use fabric_engine::{model_store, verilog};
    use fabric_model::optical::ConstraintMode;

    let source = stage_outside_owner_layout(unequal, false, false);
    let file = source.path().join("design.v");
    let nested = r#"
module shell(inout wire [3:0] out);
    genvar j; for (j=0;j<2;j=j+1) begin: pods
        pod child(.out(out[2*j+:2]));
    end
endmodule
module branch(inout wire [3:0] out);
    shell child(.out(out));
endmodule
module design;"#;
    let mut hdl = std::fs::read_to_string(&file)
        .unwrap()
        .replace("module design;", nested)
        .replace("wire [7:0] ports, exports;", "wire [15:0] ports, exports;")
        .replace(
            "pod p(.out(exports[2*i+:2]));",
            "branch p(.out(exports[4*i+:4]));",
        )
        .replace("j<4", "j<8")
        .replace("k<4", "k<8")
        .replace("2*(3-k)", "2*(7-k)")
        .replace("j >= 2", "j == 7");
    if separate_decls {
        let first = hdl.find("(* rt_spec=\"spr.src_rack.v1\" *)").unwrap();
        let last = hdl[first..].find("endmodule").unwrap() + first + "endmodule".len();
        let other = hdl[first..last].replace("module pod(", "module other_pod(");
        hdl.insert_str(last, &format!("\n{other}\n"));
        hdl = hdl.replace(
            "    genvar j; for (j=0;j<2;j=j+1) begin: pods\n        pod child(.out(out[2*j+:2]));\n    end",
            "    pod north(.out(out[1:0]));\n    other_pod south(.out(out[3:2]));",
        );
        let cap = source.path().join("constraints.tcl");
        let rules = std::fs::read_to_string(&cap).unwrap();
        std::fs::write(
            cap,
            format!(
                "{rules}\n{}",
                rules.replace("current_block pod", "current_block other_pod")
            ),
        )
        .unwrap();
    }
    std::fs::write(file, hdl).unwrap();
    let manifest = source.path().join("design.json");
    let flat = compile_archived_in(&manifest, ConstraintMode::Strict).unwrap();
    let independent = flat_rows(&flat.fabric).unwrap();
    assert!(independent["graph.no_partitions"].passed);
    let expected = &flat.latency_bounds;
    assert_eq!(expected.domains.len(), 8);
    for (n, row) in expected.domains.iter().enumerate() {
        let scope = if !unequal {
            ""
        } else if n == 7 {
            "longer/"
        } else {
            "shorter/"
        };
        let cable = format!("exterior[{n}]/{scope}ao");
        let leaf = format!("leaves[{}]/leaf", 7 - n);
        assert_eq!(
            row.worst_ps,
            if unequal && n == 7 { 37_000 } else { 27_000 }
        );
        assert!(row.classes[0]
            .contributions
            .iter()
            .any(|part| part.instance == cable));
        assert!(row.classes[0]
            .contributions
            .iter()
            .any(|part| part.instance == leaf));
    }
    let mut config: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();

    std::fs::write(&manifest, config.to_string()).unwrap();
    let native = build_archived_terms(&manifest).unwrap();
    let mut compact = expected.clone();
    compact.domains.truncate(2);
    for row in &mut compact.domains {
        row.instances = if unequal { 3 } else { 4 };
    }
    if unequal {
        compact.domains.extend_from_slice(&expected.domains[6..]);
    }
    assert_eq!(
        native
            .checks
            .latency_bounds
            .as_ref()
            .unwrap()
            .domains
            .iter()
            .map(|row| row.instances)
            .collect::<Vec<_>>(),
        if unequal {
            vec![3, 3, 1, 1]
        } else {
            vec![4, 4]
        },
        "each exact ordinal inside the owner suffix has one root representative"
    );
    assert_eq!(native.checks.latency_bounds.as_ref().unwrap(), &compact);
    assert_physical_latency_bounds(&manifest, expected);
    let archive = tempfile::tempdir().unwrap();
    let sealed = model_store::physical::build_archive(
        &manifest,
        archive.path(),
        ConstraintMode::Strict,
        false,
    )
    .unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    let replay_seal = model_store::physical::rebuild_matching(
        &manifest,
        replay_dir.path(),
        ConstraintMode::Strict,
        &sealed.seal,
    )
    .unwrap();
    assert_eq!(
        (&replay_seal.model_id, &replay_seal.sha256),
        (&sealed.seal.model_id, &sealed.seal.sha256)
    );
    if unequal {
        let cap = source.path().join("constraints.tcl");
        let rules = std::fs::read_to_string(&cap).unwrap();
        std::fs::write(&cap, rules.replace("1000000", "35000")).unwrap();
        config.as_object_mut().unwrap().remove("resource_budgets");
        std::fs::write(&manifest, config.to_string()).unwrap();
        let flat = compile_archived_in(&manifest, ConstraintMode::Strict).unwrap_err();

        std::fs::write(&manifest, config.to_string()).unwrap();
        let native = build_archived_terms(&manifest).unwrap_err();
        let wanted = format!("{flat:#}");
        assert!(
            wanted.contains("pods[3]/p/child/pods[1]/child/"),
            "{wanted}"
        );
        assert_eq!(format!("{native:#}"), wanted);
    }
    source.close().unwrap();
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    assert_eq!(saved.latency_bounds().unwrap(), Some(compact));
}

/// The panel is one mounted part, but each mapped lane stays electrically
/// independent. Passing all four declarations through this one owner must
/// keep every real cable, switch terminal and ordered path.
fn stage_shared_routed_components(unequal: bool, reversed_pin: bool) -> tempfile::TempDir {
    let source = stage_outside_owner_layout(unequal, false, reversed_pin);
    let directory = source.path();
    let design = directory.join("design.v");
    let devices = directory.join("devices.json");
    let rules = directory.join("constraints.tcl");
    let mut hdl = std::fs::read_to_string(&design)
        .unwrap()
        .replace(
            "module pod",
            r#"module panel_bank(inout wire [3:0] front,back); endmodule
(* rt_spec="spr.src_rack.v1" *)
module bank_rack(inout wire [3:0] front,back);
    panel_bank p(.front(front),.back(back));
endmodule
(* rt_spec="spr.src_rack.v1" *)
module pod"#,
        )
        .replace(
            r#"(* rt_spec="spr.src_rack.v1" *)
module panel_bank"#,
            r#"(* blackbox, rt_spec="spr.bank_fixture.v1" *)
module panel_bank"#,
        )
        .replace(
            "wire a_nic, z_nic, af, ab, zf, zb;",
            "wire a_nic, z_nic, zf, zb;",
        )
        .replace(
            "panel ap(.front(af),.back(ab)), zp(.front(zf),.back(zb));",
            "panel zp(.front(zf),.back(zb));",
        )
        .replace(
            "patch ai(.a(a_nic),.b(af)), zi(.a(z_nic),.b(zf));\n    assign out[0] = ab;",
            "patch ai(.a(a_nic),.b(out[0])), zi(.a(z_nic),.b(zf));",
        )
        .replace(
            "    genvar i,j;",
            "    wire [3:0] pf, pb;\n    bank_rack shared(.front(pf), .back(pb));\n    genvar i,j;",
        )
        .replace(
            "    for (j=0; j<4; j=j+1) begin : exterior",
            "    for (j=0; j<4; j=j+1) begin : exterior\n        assign pf[j] = exports[2*j];",
        )
        .replace(".a(exports[2*j])", ".a(pb[j])");
    if unequal {
        hdl = hdl.replace("j >= 2", "j == 3");
    }
    std::fs::write(design, hdl).unwrap();

    let mut specs: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&devices).unwrap()).unwrap();
    let parts = specs["components"].as_array_mut().unwrap();
    let mut panel = parts
        .iter()
        .find(|part| part["id"] == "spr.panel.v1")
        .unwrap()
        .clone();
    panel["id"] = "spr.bank_fixture.v1".into();
    let pins = panel["terminals"].as_array().unwrap();
    let mut terminals = Vec::new();
    for (at, prefix) in ["f", "b"].into_iter().enumerate() {
        for position in 0..4 {
            let mut pin = pins[at].clone();
            pin["id"] = format!("{prefix}{position}").into();
            pin["logical_index"] = (4 * at + position).into();
            terminals.push(pin);
        }
    }
    panel["terminals"] = terminals.into();
    for (face, prefix) in [("front", "f"), ("back", "b")] {
        let names: serde_json::Value = (0..4)
            .map(|i| format!("{prefix}{i}"))
            .collect::<Vec<_>>()
            .into();
        panel["panel"][face] = names.clone();
        panel["interfaces"][face]["binding"]["terminals"] = names;
    }
    parts.push(panel);
    std::fs::write(devices, specs.to_string()).unwrap();
    let authored = std::fs::read_to_string(&rules)
        .unwrap()
        .replace("    set_property RT_RACK_U 1 [get_cells ap]\n", "");
    std::fs::write(
        rules,
        format!(
            "{authored}\ncurrent_block bank_rack {{ set_property RT_RACK_U 1 [get_cells p] }}\n"
        ),
    )
    .unwrap();
    source
}

#[test]
fn shared_routed_component_profiles_follow_complete_ordered_lanes() {
    use design_rows_law::flat_rows;
    use fabric_engine::{model_store, verilog};
    use fabric_model::optical::ConstraintMode;

    for (unequal, reversed_pin) in [(false, false), (true, false), (false, true)] {
        let source = stage_shared_routed_components(unequal, reversed_pin);
        let manifest = source.path().join("design.json");
        let flat = compile_archived_in(&manifest, ConstraintMode::Strict).unwrap();
        assert!(flat_rows(&flat.fabric).unwrap()["graph.no_partitions"].passed);
        let expected = &flat.latency_bounds;
        assert_eq!(expected.domains.len(), 4);
        for (ordinal, domain) in expected.domains.iter().enumerate() {
            assert_eq!(
                domain.worst_ps,
                if unequal && ordinal == 3 {
                    37_000
                } else {
                    27_000
                }
            );
            assert_eq!(
                domain.classes[0]
                    .path
                    .iter()
                    .filter(|step| step.specification == "spr.bank_fixture.v1")
                    .count(),
                1
            );
            let scope = if !reversed_pin {
                ""
            } else if ordinal == 3 {
                "flipped/"
            } else {
                "straight/"
            };
            let leaf = format!("leaves[{}]/{scope}leaf", 3 - ordinal);
            assert!(domain.classes[0]
                .contributions
                .iter()
                .any(|part| part.instance == leaf));
        }
        let mut config: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();

        std::fs::write(&manifest, config.to_string()).unwrap();
        let native = build_archived_terms(&manifest).unwrap();
        let mut compact = expected.clone();
        compact.domains.truncate(1);
        compact.domains[0].instances = if unequal || reversed_pin { 3 } else { 4 };
        if unequal || reversed_pin {
            compact.domains.push(expected.domains[3].clone());
        }
        assert_eq!(native.checks.latency_bounds.as_ref(), Some(&compact));
        assert_physical_latency_bounds(&manifest, expected);

        let archive = tempfile::tempdir().unwrap();
        let sealed = model_store::physical::build_archive(
            &manifest,
            archive.path(),
            ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        let replay_seal = model_store::physical::rebuild_matching(
            &manifest,
            replay_dir.path(),
            ConstraintMode::Strict,
            &sealed.seal,
        )
        .unwrap();
        assert_eq!(
            (&replay_seal.model_id, &replay_seal.sha256),
            (&sealed.seal.model_id, &sealed.seal.sha256)
        );
        if unequal {
            let cap = source.path().join("constraints.tcl");
            let rules = std::fs::read_to_string(&cap).unwrap();
            std::fs::write(&cap, rules.replace("1000000", "35000")).unwrap();
            config.as_object_mut().unwrap().remove("resource_budgets");
            std::fs::write(&manifest, config.to_string()).unwrap();
            let flat = compile_archived_in(&manifest, ConstraintMode::Strict).unwrap_err();

            std::fs::write(&manifest, config.to_string()).unwrap();
            let native = build_archived_terms(&manifest).unwrap_err();
            let wanted = format!("{flat:#}");
            assert!(wanted.contains("pods[3]/p/"), "{wanted}");
            assert_eq!(format!("{native:#}"), wanted);
        }
        source.close().unwrap();
        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(saved.latency_bounds().unwrap(), Some(compact));
    }
}

fn stage_composite_owners_in_a_shared_bank(unequal: bool) -> tempfile::TempDir {
    let source = stage_composite(false);
    let file = source.path().join("design.v");
    let mut hdl = std::fs::read_to_string(&file).unwrap();
    hdl.truncate(hdl.find("module design;").unwrap());
    if unequal {
        let path = source.path().join("devices.json");
        let mut devices: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let components = devices["components"].as_array_mut().unwrap();
        let part = |id| {
            components
                .iter()
                .find(|part| part["id"] == id)
                .unwrap()
                .clone()
        };
        let mut link = part("composite.link.v1");
        link["id"] = "composite.stated_link.fixture".into();
        link["source"]["title"] = "Configured fixture figure".into();
        for mode in link["modes"].as_array_mut().unwrap() {
            mode["forwarding_latency"] =
                serde_json::json!({"value": {"literal": 7000}, "unit": "picoseconds"});
        }
        let mut tray = part("composite.tray.v1");
        tray["id"] = "composite.stated_tray.fixture".into();
        components.extend([link, tray]);
        std::fs::write(path, devices.to_string()).unwrap();
        hdl.push_str(
            r#"
(* blackbox, rt_spec = "composite.stated_link.fixture" *)
module stated_link(inout wire a, b); endmodule
(* rt_spec = "composite.stated_tray.fixture" *)
module stated_tray(inout wire [1:0] port);
    wire peer0, peer1;
    chip h0(.port(port[0]), .peer(peer0));
    chip h1(.port(port[1]), .peer(peer1));
    stated_link link(.a(peer0), .b(peer1));
endmodule
"#,
        );
    }
    hdl.push_str(
        r#"
module pod(inout wire [1:0] out);
    wire a_end,z_end;
    host a(.nic(a_end));
    host z(.nic(z_end));
    lead la(.a(a_end),.b(out[0]));
    lead lz(.a(z_end),.b(out[1]));
endmodule
module bank(inout wire [7:0] ports);
    genvar j; for (j=0;j<4;j=j+1) begin: trays
        tray t(.port(ports[2*(3-j)+:2]));
    end
endmodule
module design;
    wire [7:0] ports;
    genvar i; for (i=0;i<4;i=i+1) begin: pods
        pod p(.out(ports[2*i+:2]));
    end
    bank shared(.ports(ports));
endmodule
"#,
    );
    if unequal {
        hdl = hdl.replace(
            "        tray t(.port(ports[2*(3-j)+:2]));",
            "        if (j == 0) begin: stated stated_tray t(.port(ports[2*(3-j)+:2])); end\n        else begin: ordinary tray t(.port(ports[2*(3-j)+:2])); end",
        );
    }
    std::fs::write(file, hdl).unwrap();
    let path = source.path().join("constraints.tcl");
    let tcl = std::fs::read_to_string(&path)
        .unwrap()
        .replace("current_block design", "current_block pod")
        .replace("get_pins b/nic", "get_pins z/nic");
    std::fs::write(path, tcl).unwrap();
    source
}

#[test]
fn nested_forwarding_roles_follow_each_physically_selected_tray() {
    use design_rows_law::flat_rows;
    use fabric_engine::{model_store, verilog};
    use fabric_model::optical::ConstraintMode;

    for unequal in [false, true] {
        let source = stage_composite_owners_in_a_shared_bank(unequal);
        let manifest = source.path().join("design.json");
        let flat = compile_archived_in(&manifest, ConstraintMode::Strict).unwrap();
        assert!(flat_rows(&flat.fabric).unwrap()["graph.no_partitions"].passed);
        let expected = &flat.latency_bounds;
        assert_eq!(expected.domains.len(), 4);
        for (ordinal, row) in expected.domains.iter().enumerate() {
            let scope = if !unequal {
                ""
            } else if ordinal == 3 {
                "stated/"
            } else {
                "ordinary/"
            };
            let tray = format!("shared/trays[{}]/{scope}t", 3 - ordinal);
            assert_eq!(row.worst_ps, if unequal && ordinal == 3 { 7000 } else { 0 });
            let contributions = &row.classes[0].contributions;
            for part in ["h0", "h1", "link"] {
                assert!(contributions
                    .iter()
                    .any(|item| item.instance == format!("{tray}/{part}")));
            }
            assert!(row
                .unstated
                .iter()
                .any(|item| item.example.starts_with(&tray)));
        }
        let mut config: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();

        std::fs::write(&manifest, config.to_string()).unwrap();
        let native = build_archived_terms(&manifest).unwrap();
        let mut compact = expected.clone();
        compact.domains.truncate(1);
        compact.domains[0].instances = if unequal { 3 } else { 4 };
        if unequal {
            compact.domains.push(expected.domains[3].clone());
        }
        assert_eq!(native.checks.latency_bounds.as_ref(), Some(&compact));
        assert_physical_latency_bounds(&manifest, expected);

        let archive = tempfile::tempdir().unwrap();
        let sealed = model_store::physical::build_archive(
            &manifest,
            archive.path(),
            ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        let replay_seal = model_store::physical::rebuild_matching(
            &manifest,
            replay_dir.path(),
            ConstraintMode::Strict,
            &sealed.seal,
        )
        .unwrap();
        assert_eq!(
            (&replay_seal.model_id, &replay_seal.sha256),
            (&sealed.seal.model_id, &sealed.seal.sha256)
        );
        if unequal {
            let cap = source.path().join("constraints.tcl");
            let rules = std::fs::read_to_string(&cap).unwrap();
            std::fs::write(&cap, rules.replace("1000000", "5000")).unwrap();
            config.as_object_mut().unwrap().remove("resource_budgets");
            std::fs::write(&manifest, config.to_string()).unwrap();
            let flat = compile_archived_in(&manifest, ConstraintMode::Strict).unwrap_err();

            std::fs::write(&manifest, config.to_string()).unwrap();
            let native = build_archived_terms(&manifest).unwrap_err();
            let wanted = format!("{flat:#}");
            assert!(wanted.contains("pods[3]/p/"), "{wanted}");
            assert_eq!(format!("{native:#}"), wanted);
        }
        source.close().unwrap();
        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(saved.latency_bounds().unwrap(), Some(compact));
    }
}

#[test]
fn rack_to_chip_reuses_checked_physical_child_owners() {
    use fabric_engine::{
        build::{expand::expand_rows, internal::topology_for_owners},
        model_store,
    };

    let stock = root().join("examples/designs/rack-to-chip/design.json");
    for copies in [8, 4] {
        let source = stage_rack_to_chip(copies);
        let staged = source.path().join("design.json");
        let design = if copies == 8 { &stock } else { &staged };
        let independent = build(design).unwrap();
        let cx = independent.cx();
        let (model, _, _) = term_lower_with_report(&cx).unwrap();
        let compare = |actual: fabric_model::FabricDef| {
            assert_eq!(
                serde_json::to_value(&actual.internal_topology).unwrap(),
                serde_json::to_value(&independent.flat.internal_topology).unwrap(),
            );
            assert_eq!(
                serde_json::to_value(&actual.connections).unwrap(),
                serde_json::to_value(&independent.flat.connections).unwrap(),
            );
        };
        compare(expand_rows(&model).unwrap());
        let rack = cx
            .ids()
            .keys()
            .find(|&term| cx.ids().name(term).ends_with("rt_computer_rack"))
            .unwrap();
        let before = cx.counters()["OwnerTopology"].computes;
        let owner = topology_for_owners(&cx, cx.internal_class(rack))
            .unwrap()
            .unwrap();
        assert_eq!(before, cx.counters()["OwnerTopology"].computes);
        eprintln!(
            "RT1895 ordinary rack servers={copies} visits={} peers={}",
            owner.universe_subtree_visits, owner.raw_attachment_rows
        );
        assert_eq!(
            owner.universe_subtree_visits, 1,
            "the rack reopens its checked children's topology"
        );
        assert_eq!(owner.raw_attachment_rows, 64 + 2 * copies);

        let _produced = build_archived_terms(&staged).unwrap();
        let archive = tempfile::tempdir().unwrap();
        let sealed = model_store::physical::build_archive(
            &staged,
            archive.path(),
            Default::default(),
            false,
        )
        .unwrap();
        drop(source);
        let (reopened_seal, db) = model_store::physical::open_archive(archive.path()).unwrap();
        assert_eq!(reopened_seal.model_id, sealed.seal.model_id);
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(
            saved.checks,
            sealed
                .checks
                .report
                .checks()
                .iter()
                .map(|r| serde_json::to_value(r).unwrap())
                .collect::<Vec<_>>()
        );
        compare(saved.fabric().unwrap());
    }
}

fn stage_rack_to_chip(copies: usize) -> tempfile::TempDir {
    use serde_json::{json, Value};
    use std::fs;

    let original = root().join("examples/designs/rack-to-chip");
    let temp = tempfile::tempdir().unwrap();
    let at = temp.path();
    fs::copy(original.join("design.v"), at.join("design.v")).unwrap();
    let tcl = fs::read_to_string(original.join("constraints.tcl"))
        .unwrap()
        .replace("{$i < 8}", &format!("{{$i < {copies}}}"));
    fs::write(at.join("constraints.tcl"), tcl).unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();
    for (index, library) in manifest["library_dirs"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .enumerate()
    {
        let source = original.join(library.as_str().unwrap());
        let name = format!("library{index}");
        let target = at.join(&name);
        fs::create_dir(&target).unwrap();
        for file in fs::read_dir(source).unwrap() {
            let file = file.unwrap();
            if file.file_type().unwrap().is_file() {
                fs::copy(file.path(), target.join(file.file_name())).unwrap();
            }
        }
        *library = json!(name);
    }
    let specification = original.join(manifest["specifications"][0].as_str().unwrap());
    fs::copy(specification, at.join("specifications.json")).unwrap();
    manifest["specifications"] = json!(["specifications.json"]);
    manifest["parameters"] = json!({"SERVER_COUNT": copies, "GPU_SERVER_COUNT": copies / 2});
    fs::write(at.join("design.json"), manifest.to_string()).unwrap();
    temp
}

#[test]
fn rack_to_chip_keeps_checked_numa_and_inventory_errors() {
    use serde_json::{json, Value};
    use std::fs;

    for missing_socket in [true, false] {
        let fixture = stage_rack_to_chip(8);
        let spec = fixture.path().join("specifications.json");
        let mut catalog: Value = serde_json::from_slice(&fs::read(&spec).unwrap()).unwrap();
        let host = catalog["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|row| row["id"] == "illustrative.computer.v1")
            .unwrap();
        if missing_socket {
            host["numa"]["sockets"][0]["path"][1] = json!("sockets[63]");
        } else {
            host["facts"]["core_count"] = json!({"value": {"literal": 24}, "unit": "count"});
        }
        fs::write(&spec, catalog.to_string()).unwrap();
        let design = fixture.path().join("design.json");
        let expected = compile_archived_in(&design, Default::default()).unwrap_err();
        let actual = build_archived_terms(&design).unwrap_err();
        let expected_raw = format!("{expected:#}");
        let expected = strip_internal_topology_scope(&expected_raw);
        let want = if missing_socket {
            "missing or ambiguous component reference rack/servers[0]/host/hardware/sockets[63]/socket"
        } else {
            "core_count contradicts authored chip inventory at rack/servers[0]/host: declared 24, found 16"
        };
        assert_eq!(expected, want);
        assert_eq!(
            format!("{actual:#}"),
            format!("{want} (internal topology of $paramod\\rt_computer\\GPU_COUNT=s32'00000000000000000000000000000000)")
        );
    }
}

#[test]
fn independent_board_contexts_leave_the_stock_nvlink_rack_checked() {
    use fabric_engine::build::{
        expand::expand_rows,
        internal::topology_for_owners,
        terminal_ends::terminal_end_contexts,
        unit_graph::{unit_parts, universe_islands},
    };
    let (fixture, mut manifest) = stage_packet_and_nvlink_sources();
    let design = fixture.design.with_file_name("design.json");
    let dir = design.parent().unwrap();
    let source = std::fs::read_to_string(&fixture.design).unwrap();
    let (top, end) = source.rsplit_once("endmodule").unwrap();

    let board = tempfile::tempdir().unwrap();
    stage_inherited_trace_contacts(board.path(), false);
    let changes = std::fs::read_to_string(board.path().join("design.v")).unwrap();
    let changes = changes.replace("module design;", "module placed_boards;");
    std::fs::write(dir.join("boards.v"), changes).unwrap();
    for name in ["core.v", "package.json", "board.json"] {
        std::fs::copy(board.path().join(name), dir.join(name)).unwrap();
    }
    drop(board);
    manifest["sources"]
        .as_array_mut()
        .unwrap()
        .extend(["boards.v".into(), "core.v".into()]);
    manifest["specifications"]
        .as_array_mut()
        .unwrap()
        .extend(["package.json".into(), "board.json".into()]);
    std::fs::write(&design, manifest.to_string()).unwrap();
    let rack_source = format!("{top} rt_nvl72_logical_rack #(.PRODUCT(200)) rack0();");
    std::fs::write(
        &fixture.design,
        format!("{rack_source} placed_boards boards();\nendmodule{end}"),
    )
    .unwrap();

    let independent = compile_archived_in(&design, Default::default()).unwrap();
    let native = build_archived_terms(&design).unwrap();
    let built = build(&design).unwrap();
    let cx = built.cx();
    let (model, _, _) = term_lower_with_report(&cx).unwrap();
    let same = |actual: fabric_model::FabricDef| {
        assert_eq!(
            serde_json::to_value(&actual.internal_topology).unwrap(),
            serde_json::to_value(&independent.fabric.internal_topology).unwrap()
        );
        assert_eq!(
            serde_json::to_value(&actual.connections).unwrap(),
            serde_json::to_value(&independent.fabric.connections).unwrap()
        );
    };
    same(expand_rows(&native.stored.model).unwrap());
    same(expand_rows(&model).unwrap());
    let find = |path| {
        let resolved = fabric_engine::build::constraints::resolve(&cx, path)
            .unwrap()
            .unwrap();
        let &(parent, cell) = resolved.chain.last().unwrap();
        cx.ids().child(parent, cell)
    };
    let rack = find("rack0");
    let board = find("boards/first");
    let contexts = terminal_end_contexts(&cx).unwrap().unwrap();
    assert_eq!(contexts.contexts(board).unwrap().len(), 2);
    let rack_contexts = contexts.contexts(rack).unwrap();
    assert_eq!(rack_contexts.len(), 1);
    assert!(rack_contexts[0].ends.is_empty());
    let owner = topology_for_owners(&cx, cx.internal_class(rack))
        .unwrap()
        .unwrap();
    assert_eq!(owner.logical_links.len(), 1296);
    eprintln!(
        "RT1047 independent board contexts {}; rack work visits={} peers={}",
        contexts.contexts(board).unwrap().len(),
        owner.universe_subtree_visits,
        owner.raw_attachment_rows
    );
    assert_eq!(owner.universe_subtree_visits, 0, "an unrelated sibling's actual terminal variation must keep this rack's checked physical owner");
    assert_eq!(owner.raw_attachment_rows, 0);

    let before = cx
        .counters()
        .get("ContextTopologies")
        .map_or(0, |count| count.computes);
    let units = unit_parts(&cx, &model).unwrap().unwrap();
    let actual = units.units.iter().find(|row| row.term == rack).unwrap();
    let mut placed = actual.islands.clone();
    for island in &mut placed {
        for name in &mut island.switch_nodes {
            *name = format!("rack0/{name}");
        }
        for name in &mut island.bridges {
            *name = name.replacen(&actual.at, "rack0", 1);
        }
    }
    let after = cx
        .counters()
        .get("ContextTopologies")
        .map_or(0, |count| count.computes);
    assert_eq!(
        before, after,
        "the island consumer must reuse its checked rack census"
    );
    assert_eq!(actual.placements, 1);
    assert!(cx.counters()["RackIslands"].computes >= 1);

    let archive = tempfile::tempdir().unwrap();
    let sealed = fabric_engine::model_store::physical::build_archive(
        &design,
        archive.path(),
        Default::default(),
        false,
    )
    .unwrap();
    eprintln!(
        "RT1899 archive sqlite={} model={}",
        sealed.seal.sha256, sealed.seal.model_id
    );
    // Keep the exact stock rack and packet source as the island reference.
    // The independent physical comparison above includes both changed boards.
    std::fs::write(&fixture.design, format!("{rack_source}\nendmodule{end}")).unwrap();
    let rack_flat = compile_archived_in(&design, Default::default()).unwrap();
    let expected = universe_islands(&rack_flat.fabric, "", "independent stock rack")
        .unwrap()
        .unwrap();
    assert_eq!(expected.islands.len(), 18);
    assert_eq!(placed, expected.islands);
    assert_eq!(actual.non_device_vertices, expected.non_device_vertices);
    drop(fixture);
    let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    let model = fabric_engine::model_store::physical::load_primary(&db).unwrap();
    same(model.fabric().unwrap());
}

#[test]
fn rt1047_variant_design_composes_plain_subtrees_and_boundary_scoped_no_connect() {
    use design_rows_law::{flat_rows, row_differences, word_rows};
    use fabric_engine::{
        build::{
            board_check,
            design_rows::{design_rows, ROW_IDS},
            expand::expand_rows,
            term_lower,
        },
        model_store,
    };

    let fixture = tempfile::tempdir().unwrap();
    let dir = fixture.path();
    stage_inherited_trace_contacts(dir, false);
    let bp = root().join("examples/designs/board-pads");
    let bp_specs: serde_json::Value =
        serde_json::from_slice(&std::fs::read(bp.join("specifications.json")).unwrap()).unwrap();
    let mut pkg_spec = bp_specs["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "bp.fp.qfn_8_1ep_3x3mm_p0_5mm.v1")
        .unwrap()
        .clone();
    pkg_spec["id"] = "rt1047.plain_pkg.v1".into();
    let copper_spec = bp_specs["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "bp.copper.v1")
        .unwrap()
        .clone();
    std::fs::write(
        dir.join("extra_specs.json"),
        serde_json::json!({
            "format": "computwin.specifications.v1",
            "components": [
                pkg_spec,
                copper_spec,
                {
                    "id": "rt1047.plain_node.v1",
                    "revision": "1",
                    "kind": "computer",
                    "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                    "interfaces": {},
                    "terminals": [],
                    "modes": []
                },
                {
                    "id": "rt1047.plain_rack.v1",
                    "revision": "1",
                    "kind": "rack",
                    "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                    "interfaces": {},
                    "terminals": [],
                    "modes": []
                }
            ]
        })
        .to_string(),
    )
    .unwrap();
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("design.json")).unwrap()).unwrap();
    manifest["specifications"]
        .as_array_mut()
        .unwrap()
        .push("extra_specs.json".into());
    manifest["constraints"] = serde_json::json!(["constraints.tcl"]);
    std::fs::write(dir.join("design.json"), manifest.to_string()).unwrap();

    let src = std::fs::read_to_string(dir.join("design.v")).unwrap();
    let (prefix, design_body) = src.rsplit_once("module design;").unwrap();
    let design_body = design_body.replacen("endmodule", "    plain_rack pr();\nendmodule", 1);
    std::fs::write(
        dir.join("design.v"),
        format!(
            "{prefix}
(* blackbox, rt_spec = \"rt1047.plain_pkg.v1\" *) module plain_pkg(inout wire p1, p2, p3, p4, p5, pEP); endmodule
(* blackbox, rt_spec = \"bp.copper.v1\" *) module bp_copper(inout wire a, b); endmodule
(* rt_spec = \"rt1047.plain_node.v1\" *)
module plain_node;
    wire w1, w2;
    plain_pkg u(.p1(w1), .p2(w2), .p3(), .p4(), .p5(), .pEP());
    bp_copper c(.a(w1), .b(w2));
endmodule
(* rt_spec = \"rt1047.plain_rack.v1\" *)
module plain_rack;
    plain_node n0();
    plain_node n1();
endmodule
module design;{design_body}"
        ),
    )
    .unwrap();

    let valid_tcl = "current_block plain_node {\n\
        set_property RT_NO_CONNECT true [list [get_pins u/p3] [get_pins u/p4] [get_pins u/p5] [get_pins u/pEP]]\n\
    }\n";
    std::fs::write(dir.join("constraints.tcl"), valid_tcl).unwrap();

    let design = dir.join("design.json");
    let indep = compile_archived_in(&design, Default::default()).unwrap();
    let native = build_archived_terms(&design).unwrap();
    let built = build(&design).unwrap();
    let cx = built.cx();
    let model = term_lower(&cx).unwrap();
    let before_internal = cx
        .counters()
        .get("InternalTopology")
        .map_or(0, |c| c.computes);
    let before_context = cx
        .counters()
        .get("ContextTopologies")
        .map_or(0, |c| c.computes);
    board_check::check(&cx).unwrap();
    for path in ["pr", "pr/n0"] {
        let resolved = fabric_engine::build::constraints::resolve(&cx, path)
            .unwrap()
            .unwrap();
        let &(p, c) = resolved.chain.last().unwrap();
        let term = cx.ids().child(p, c);
        assert!(
            fabric_engine::build::internal::topology_for_owners(&cx, cx.internal_class(term))
                .unwrap()
                .is_some()
        );
    }
    assert_eq!(
        cx.counters()
            .get("InternalTopology")
            .map_or(0, |c| c.computes),
        before_internal,
        "plain subtrees inside variant design must compose without InternalTopology"
    );
    assert_eq!(
        cx.counters()
            .get("ContextTopologies")
            .map_or(0, |c| c.computes),
        before_context,
        "plain subtrees inside variant design must not force ContextTopologies"
    );

    let rows = design_rows(&cx, &model).unwrap();
    let expected_rows = flat_rows(&indep.fabric).unwrap();
    for ((id, actual), expected_id) in word_rows(&rows).into_iter().zip(ROW_IDS) {
        assert_eq!(id, expected_id);
        let actual = actual.unwrap();
        let diff = row_differences(expected_rows.get(id), actual.as_ref());
        assert!(diff.is_empty(), "{id}: {diff:?}");
    }

    let _ = native;
    let archive = tempfile::tempdir().unwrap();
    model_store::physical::build_archive(&design, archive.path(), Default::default(), false)
        .unwrap();

    std::fs::write(
        dir.join("constraints.tcl"),
        format!("{valid_tcl}\ncurrent_block design {{\n    set_property RT_NO_CONNECT true [get_pins pr/n0/u/p1]\n}}\n"),
    )
    .unwrap();
    let expected_err = format!(
        "{:#}",
        compile_archived_in(&design, Default::default()).unwrap_err()
    );
    let actual_err = format!("{:#}", build_archived_terms(&design).unwrap_err());
    assert!(expected_err.contains("board no-connect check failed"));
    assert_eq!(actual_err, expected_err);

    drop(fixture);
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap().model;
    assert_eq!(
        serde_json::to_value(expand_rows(&saved).unwrap().internal_topology).unwrap(),
        serde_json::to_value(&indep.fabric.internal_topology).unwrap()
    );
}

#[test]
fn rt1047_coupled_bare_cohorts_and_portful_children_compose_by_reference() {
    use design_rows_law::{flat_rows, row_differences, word_rows};
    use fabric_engine::{
        build::{
            board_check,
            design_rows::{design_rows, ROW_IDS},
            expand::expand_rows,
            term_lower,
        },
        model_store,
    };

    let fixture = stage_crossing_composite_child();
    let dir = fixture.path();
    let mut specs: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("devices.json")).unwrap()).unwrap();
    let nv_mode = serde_json::json!({
        "id": "nv",
        "protocol": "nvlink",
        "lanes": {"literal": 1},
        "rate_bps": {"literal": 40000000}
    });
    let jtag_mode = serde_json::json!({"id": "jtag", "protocol": "jtag"});
    let iface = |name: &str| {
        serde_json::json!({
            "direction": "inout",
            "granularity": "link",
            "binding": {"kind": "fixed", "terminals": [name]},
            "required": false
        })
    };
    specs["components"].as_array_mut().unwrap().extend([
        serde_json::json!({
            "id": "rt1047.c_ep.v1",
            "revision": "1",
            "kind": "component",
            "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
            "interfaces": {"p0": iface("p0")},
            "terminals": [{"id": "p0", "modes": ["jtag"]}],
            "modes": [jtag_mode.clone()]
        }),
        serde_json::json!({
            "id": "rt1047.c_jtag.v1",
            "revision": "1",
            "kind": "internal_link",
            "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
            "interfaces": {"a": iface("a"), "b": iface("b")},
            "terminals": [{"id": "a", "modes": ["jtag"]}, {"id": "b", "modes": ["jtag"]}],
            "modes": [jtag_mode.clone()],
            "internal_link": {
                "protocol": "jtag",
                "mode": "jtag",
                "topology": "point_to_point",
                "bidirectional": true
            }
        }),
        serde_json::json!({
            "id": "rt1047.c_nv_sw.v1",
            "revision": "1",
            "kind": "switch",
            "switch_tier": "nvlink",
            "forwarding": "all_ports",
            "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
            "interfaces": {"p0": iface("p0"), "p1": iface("p1"), "p2": iface("p2")},
            "terminals": [
                {"id": "p0", "modes": ["nv"], "logical_index": 0},
                {"id": "p1", "modes": ["nv"], "logical_index": 1},
                {"id": "p2", "modes": ["nv"], "logical_index": 2}
            ],
            "modes": [nv_mode.clone()]
        }),
        serde_json::json!({
            "id": "rt1047.c_nv_link.v1",
            "revision": "1",
            "kind": "internal_link",
            "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
            "interfaces": {"a": iface("a"), "b": iface("b")},
            "terminals": [{"id": "a", "modes": ["nv"]}, {"id": "b", "modes": ["nv"]}],
            "modes": [nv_mode],
            "internal_link": {
                "protocol": "nvlink",
                "mode": "nv",
                "topology": "point_to_point",
                "bidirectional": true
            }
        }),
        serde_json::json!({
            "id": "rt1047.c_port_node.v1",
            "revision": "1",
            "kind": "computer",
            "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
            "interfaces": {"p0": iface("p0")},
            "terminals": [{
                "id": "p0",
                "modes": ["jtag"],
                "export": {"instance": ["ep"], "interface": "p0", "bit": 0}
            }],
            "modes": [jtag_mode]
        }),
        serde_json::json!({
            "id": "rt1047.c_rack.v1",
            "revision": "1",
            "kind": "rack",
            "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
            "interfaces": {},
            "terminals": [],
            "modes": []
        }),
    ]);
    std::fs::write(dir.join("devices.json"), specs.to_string()).unwrap();

    let src = std::fs::read_to_string(dir.join("design.v")).unwrap();
    let (prefix, _) = src.rsplit_once("module design;").unwrap();
    std::fs::write(
        dir.join("design.v"),
        format!(
            "{prefix}
(* blackbox, rt_spec = \"rt1047.c_ep.v1\" *) module c_ep(inout wire p0); endmodule
(* blackbox, rt_spec = \"rt1047.c_jtag.v1\" *) module c_jtag(inout wire a, b); endmodule
(* blackbox, rt_spec = \"rt1047.c_nv_sw.v1\" *) module c_nv_sw(inout wire p0, p1, p2); endmodule
(* blackbox, rt_spec = \"rt1047.c_nv_link.v1\" *) module c_nv_link(inout wire a, b); endmodule
(* rt_spec = \"rt1047.c_port_node.v1\" *)
module c_port_node(inout wire p0);
    c_ep ep(.p0(p0));
endmodule
module bare_sw_wrap;
    wire w0, w1, w2, w3, w4, w5;
    c_nv_sw s0(.p0(w0), .p1(w2), .p2(w4));
    c_nv_sw s1(.p0(w1), .p1(w3), .p2(w5));
    c_nv_link l0(.a(w0), .b(w1));
    c_nv_link l1(.a(w2), .b(w3));
    c_nv_link l2(.a(w4), .b(w5));
endmodule
(* rt_spec = \"rt1047.c_rack.v1\" *)
module c_rack;
    wire jp0, jp1;
    bare_sw_wrap nested_sw();
    c_port_node pn(.p0(jp0));
    c_ep ep_r(.p0(jp1));
    c_jtag jlink(.a(jp0), .b(jp1));
endmodule
module design;
    wire a0, b0, a1, b1, ha, hb;
    pod pod0(.a_end(a0), .tray_end(b0));
    feeder f0(.a(a0), .b(b0));
    pod pod1(.a_end(a1), .tray_end(b1));
    feeder f1(.a(a1), .b(b1));
    host h0(.nic(ha));
    host h1(.nic(hb));
    lead hc(.a(ha), .b(hb));
    c_rack rk();
endmodule\n"
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("constraints.tcl"),
        "current_block pod {\n\
         create_network_domain fabric_pod\n\
         set_property RT_REACHABILITY_TERMINALS [list [get_pins a/nic] [get_pins b/nic]] [get_domains fabric_pod]\n\
         set_property RT_MAX_HOP_COUNT 20 [get_domains fabric_pod]\n\
         set_property RT_MAX_LATENCY_PS 1000000 [get_domains fabric_pod]\n\
         }\n\
         current_block design {\n\
         create_network_domain fabric0\n\
         set_property RT_REACHABILITY_TERMINALS [list [get_pins h0/nic] [get_pins h1/nic]] [get_domains fabric0]\n\
         set_property RT_MAX_HOP_COUNT 20 [get_domains fabric0]\n\
         set_property RT_MAX_LATENCY_PS 1000000 [get_domains fabric0]\n\
         }\n",
    )
    .unwrap();

    let design = dir.join("design.json");
    let indep = compile_archived_in(&design, Default::default()).unwrap();
    let native = build_archived_terms(&design).unwrap();
    let built = build(&design).unwrap();
    let cx = built.cx();
    let model = term_lower(&cx).unwrap();
    board_check::check(&cx).unwrap();

    let rows = design_rows(&cx, &model).unwrap();
    let expected_rows = flat_rows(&indep.fabric).unwrap();
    for ((id, actual), expected_id) in word_rows(&rows).into_iter().zip(ROW_IDS) {
        assert_eq!(id, expected_id);
        let actual = actual.unwrap();
        let diff = row_differences(expected_rows.get(id), actual.as_ref());
        assert!(diff.is_empty(), "{id}: {diff:?}");
    }
    let _ = native;
    let archive = tempfile::tempdir().unwrap();
    model_store::physical::build_archive(&design, archive.path(), Default::default(), false)
        .unwrap();
    drop(fixture);
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap().model;
    assert_eq!(
        serde_json::to_value(expand_rows(&saved).unwrap().internal_topology).unwrap(),
        serde_json::to_value(&indep.fabric.internal_topology).unwrap()
    );
}

#[test]
fn rt1047_unit_parts_composes_separated_owners_and_repeated_named_islands_without_internal_topology(
) {
    use design_rows_law::{flat_rows, row_differences, word_rows};
    use fabric_engine::{
        build::{
            board_check,
            design_rows::{design_rows, ROW_IDS},
            expand::expand_rows,
            term_lower,
            unit_graph::{unit_parts, universe_islands},
        },
        model_store,
    };

    let fixture = stage_crossing_composite_child();
    let dir = fixture.path();
    let mut specs: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("devices.json")).unwrap()).unwrap();
    let nv_mode = serde_json::json!({
        "id": "nv",
        "protocol": "nvlink",
        "lanes": {"literal": 1},
        "rate_bps": {"literal": 40000000}
    });
    let iface = |name: &str| {
        serde_json::json!({
            "direction": "inout",
            "granularity": "link",
            "binding": {"kind": "fixed", "terminals": [name]},
            "required": false
        })
    };
    specs["components"].as_array_mut().unwrap().extend([
        serde_json::json!({
            "id": "rt1047.u_nv_sw.v1",
            "revision": "1",
            "kind": "switch",
            "switch_tier": "nvlink",
            "forwarding": "all_ports",
            "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
            "interfaces": {"p0": iface("p0"), "p1": iface("p1"), "p2": iface("p2")},
            "terminals": [
                {"id": "p0", "modes": ["nv"], "logical_index": 0},
                {"id": "p1", "modes": ["nv"], "logical_index": 1},
                {"id": "p2", "modes": ["nv"], "logical_index": 2}
            ],
            "modes": [nv_mode.clone()]
        }),
        serde_json::json!({
            "id": "rt1047.u_nv_link.v1",
            "revision": "1",
            "kind": "internal_link",
            "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
            "interfaces": {"a": iface("a"), "b": iface("b")},
            "terminals": [{"id": "a", "modes": ["nv"]}, {"id": "b", "modes": ["nv"]}],
            "modes": [nv_mode],
            "internal_link": {
                "protocol": "nvlink",
                "mode": "nv",
                "topology": "point_to_point",
                "bidirectional": true
            }
        }),
        serde_json::json!({
            "id": "rt1047.u_comp.v1",
            "revision": "1",
            "kind": "computer",
            "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
            "interfaces": {},
            "terminals": [],
            "modes": []
        }),
        serde_json::json!({
            "id": "rt1047.u_rack.v1",
            "revision": "1",
            "kind": "rack",
            "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
            "interfaces": {},
            "terminals": [],
            "modes": []
        }),
    ]);
    std::fs::write(dir.join("devices.json"), specs.to_string()).unwrap();

    let src = std::fs::read_to_string(dir.join("design.v")).unwrap();
    let (prefix, _) = src.rsplit_once("module design;").unwrap();
    std::fs::write(
        dir.join("design.v"),
        format!(
            "{prefix}
(* blackbox, rt_spec = \"rt1047.u_nv_sw.v1\" *) module u_nv_sw(inout wire p0, p1, p2); endmodule
(* blackbox, rt_spec = \"rt1047.u_nv_link.v1\" *) module u_nv_link(inout wire a, b); endmodule
(* rt_spec = \"rt1047.u_comp.v1\" *)
module island_comp;
    wire w0, w1, w2, w3, w4, w5;
    u_nv_sw s0(.p0(w0), .p1(w2), .p2(w4));
    u_nv_sw s1(.p0(w1), .p1(w3), .p2(w5));
    u_nv_link l0(.a(w0), .b(w1));
    u_nv_link l1(.a(w2), .b(w3));
    u_nv_link l2(.a(w4), .b(w5));
endmodule
(* rt_spec = \"rt1047.u_rack.v1\" *)
module sep_rack;
    wire w0, w1, w2, w3, w4, w5;
    u_nv_sw rs0(.p0(w0), .p1(w2), .p2(w4));
    u_nv_sw rs1(.p0(w1), .p1(w3), .p2(w5));
    u_nv_link rk0(.a(w0), .b(w1));
    u_nv_link rk1(.a(w2), .b(w3));
    u_nv_link rk2(.a(w4), .b(w5));
    island_comp c0();
    island_comp c1();
endmodule
module design;
    wire [1:0] ha, hb;
    genvar i;
    for (i = 0; i < 2; i = i + 1) begin : lanes
        host h(.nic(ha[i]));
        host peer(.nic(hb[i]));
        lead c(.a(ha[i]), .b(hb[i]));
    end
    sep_rack r0();
    sep_rack r1();
endmodule\n"
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("constraints.tcl"),
        "current_block design {\n\
         create_network_domain fabric0\n\
         set_property RT_REACHABILITY_TERMINALS [list [get_pins {lanes[0]/h/nic}] [get_pins {lanes[0]/peer/nic}]] [get_domains fabric0]\n\
         set_property RT_MAX_HOP_COUNT 20 [get_domains fabric0]\n\
         set_property RT_MAX_LATENCY_PS 1000000 [get_domains fabric0]\n\
         create_network_domain fabric1\n\
         set_property RT_REACHABILITY_TERMINALS [list [get_pins {lanes[1]/h/nic}] [get_pins {lanes[1]/peer/nic}]] [get_domains fabric1]\n\
         set_property RT_MAX_HOP_COUNT 20 [get_domains fabric1]\n\
         set_property RT_MAX_LATENCY_PS 1000000 [get_domains fabric1]\n\
         }\n",
    )
    .unwrap();

    let design = dir.join("design.json");
    let indep = compile_archived_in(&design, Default::default()).unwrap();
    let native = build_archived_terms(&design).unwrap();
    let built = build(&design).unwrap();
    let cx = built.cx();
    let model = term_lower(&cx).unwrap();
    let before_internal = cx
        .counters()
        .get("InternalTopology")
        .map_or(0, |c| c.computes);
    board_check::check(&cx).unwrap();
    let parts = unit_parts(&cx, &model).unwrap().unwrap();
    assert!(cx.counters()["OwnerIslands"].computes >= 1);
    assert_eq!(
        cx.counters()
            .get("InternalTopology")
            .map_or(0, |c| c.computes),
        before_internal,
        "separated rack owners must compose unit_parts without InternalTopology"
    );

    let mut all_placed = Vec::new();
    for path in ["r0", "r1"] {
        let resolved = fabric_engine::build::constraints::resolve(&cx, path)
            .unwrap()
            .unwrap();
        let &(p, c) = resolved.chain.last().unwrap();
        let term = cx.ids().child(p, c);
        let unit = parts.units.iter().find(|u| u.term == term).unwrap();
        assert_eq!(unit.placements, 2);
        for actual_path in unit.placement_paths(&cx, &model, usize::MAX).unwrap() {
            if actual_path != path {
                continue;
            }
            for island in &unit.islands {
                let mut placed = island.clone();
                for sw in &mut placed.switch_nodes {
                    *sw = format!("{actual_path}/{sw}");
                }
                for bridge in &mut placed.bridges {
                    *bridge = bridge.replacen(&unit.at, &actual_path, 1);
                }
                all_placed.push(placed);
            }
        }
    }
    all_placed.sort_by_key(|i| (i.vertices, i.switch_nodes.clone(), i.bridges.clone()));
    let mut expected = universe_islands(&indep.fabric, "", "expected")
        .unwrap()
        .unwrap();
    expected
        .islands
        .sort_by_key(|i| (i.vertices, i.switch_nodes.clone(), i.bridges.clone()));
    assert_eq!(all_placed, expected.islands);

    let rows = design_rows(&cx, &model).unwrap();
    let expected_rows = flat_rows(&indep.fabric).unwrap();
    for ((id, actual), expected_id) in word_rows(&rows).into_iter().zip(ROW_IDS) {
        assert_eq!(id, expected_id);
        let actual = actual.unwrap();
        let diff = row_differences(expected_rows.get(id), actual.as_ref());
        assert!(diff.is_empty(), "{id}: {diff:?}");
    }

    let _ = native;
    let archive = tempfile::tempdir().unwrap();
    model_store::physical::build_archive(&design, archive.path(), Default::default(), false)
        .unwrap();
    drop(fixture);
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap().model;
    assert_eq!(
        serde_json::to_value(expand_rows(&saved).unwrap().internal_topology).unwrap(),
        serde_json::to_value(&indep.fabric.internal_topology).unwrap()
    );
}

#[test]
fn rt1047_unit_parts_and_board_check_compose_contextual_owners_and_shared_class_no_connect() {
    use design_rows_law::{flat_rows, row_differences, word_rows};
    use fabric_engine::{
        build::{
            board_check,
            design_rows::{design_rows, ROW_IDS},
            expand::expand_rows,
            term_lower,
            unit_graph::unit_parts,
        },
        model_store,
    };

    let fixture = tempfile::tempdir().unwrap();
    let dir = fixture.path();
    stage_inherited_trace_contacts(dir, false);
    let bp = root().join("examples/designs/board-pads");
    let bp_specs: serde_json::Value =
        serde_json::from_slice(&std::fs::read(bp.join("specifications.json")).unwrap()).unwrap();
    let mut pkg_spec = bp_specs["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "bp.fp.qfn_8_1ep_3x3mm_p0_5mm.v1")
        .unwrap()
        .clone();
    pkg_spec["id"] = "rt1047.ctx_pkg.v1".into();
    let copper_spec = bp_specs["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "bp.copper.v1")
        .unwrap()
        .clone();
    let eth_mode = serde_json::json!({
        "id": "eth",
        "protocol": "ethernet",
        "lanes": {"literal": 1},
        "rate_bps": {"literal": 40000000}
    });
    let link_iface = |name: &str| {
        serde_json::json!({
            "direction": "inout",
            "granularity": "link",
            "binding": {"kind": "fixed", "terminals": [name]},
            "required": false
        })
    };
    std::fs::write(
        dir.join("extra_specs.json"),
        serde_json::json!({
            "format": "computwin.specifications.v1",
            "components": [
                pkg_spec,
                copper_spec,
                {
                    "id": "rt1047.ctx_node.v1",
                    "revision": "1",
                    "kind": "computer",
                    "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                    "interfaces": {},
                    "terminals": [],
                    "modes": []
                },
                {
                    "id": "rt1047.ctx_host.v1",
                    "revision": "1",
                    "kind": "computer",
                    "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                    "interfaces": {"nic": link_iface("nic")},
                    "terminals": [
                        {"id": "nic", "modes": ["eth"], "logical_index": 0, "connector": "LcDuplex"}
                    ],
                    "modes": [eth_mode.clone()]
                },
                {
                    "id": "rt1047.ctx_cable.v1",
                    "revision": "1",
                    "kind": "cable",
                    "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                    "interfaces": {"a": link_iface("a"), "b": link_iface("b")},
                    "terminals": [
                        {"id": "a", "modes": ["eth"], "connector": "LcDuplex"},
                        {"id": "b", "modes": ["eth"], "connector": "LcDuplex"}
                    ],
                    "modes": [eth_mode],
                    "facts": {"length": {"value": {"literal": 1000}, "unit": "millimeters"}},
                    "cable": {"medium": "copper", "positions": {"literal": 2}, "copper_lanes": {"literal": 1}}
                }
            ]
        })
        .to_string(),
    )
    .unwrap();
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("design.json")).unwrap()).unwrap();
    manifest["specifications"]
        .as_array_mut()
        .unwrap()
        .push("extra_specs.json".into());
    manifest["constraints"] = serde_json::json!(["constraints.tcl"]);
    std::fs::write(dir.join("design.json"), manifest.to_string()).unwrap();

    let src = std::fs::read_to_string(dir.join("design.v")).unwrap();
    let (prefix, design_body) = src.rsplit_once("module design;").unwrap();
    let design_body = design_body.replacen(
        "endmodule",
        "    wire ha, hb;\n    ctx_host h0(.nic(ha));\n    ctx_host h1(.nic(hb));\n    ctx_cable hc(.a(ha), .b(hb));\n    ctx_node #(.TAG(0)) ca();\n    ctx_node #(.TAG(1)) cb();\nendmodule",
        1,
    );
    std::fs::write(
        dir.join("design.v"),
        format!(
            "{prefix}
(* blackbox, rt_spec = \"rt1047.ctx_pkg.v1\" *) module ctx_pkg(inout wire p1, p2, p3, p4, p5, pEP); endmodule
(* blackbox, rt_spec = \"bp.copper.v1\" *) module bp_copper(inout wire a, b); endmodule
(* blackbox, rt_spec = \"rt1047.ctx_host.v1\" *) module ctx_host(inout wire nic); endmodule
(* blackbox, rt_spec = \"rt1047.ctx_cable.v1\" *) module ctx_cable(inout wire a, b); endmodule
(* rt_spec = \"rt1047.ctx_node.v1\" *)
module ctx_node #(parameter integer TAG = 0);
    wire w1, w2;
    ctx_pkg u(.p1(w1), .p2(w2), .p3(), .p4(), .p5(), .pEP());
    bp_copper c(.a(w1), .b(w2));
endmodule
module design;{design_body}"
        ),
    )
    .unwrap();
    let valid_tcl = "current_block design {\n\
        create_network_domain fabric\n\
        set_property RT_REACHABILITY_TERMINALS [list [get_pins h0/nic] [get_pins h1/nic]] [get_domains fabric]\n\
        set_property RT_MAX_HOP_COUNT 20 [get_domains fabric]\n\
        set_property RT_MAX_LATENCY_PS 1000000 [get_domains fabric]\n\
        set_property RT_NO_CONNECT true [list [get_pins ca/u/p3] [get_pins ca/u/p4] [get_pins ca/u/p5] [get_pins ca/u/pEP] [get_pins cb/u/p3] [get_pins cb/u/p4] [get_pins cb/u/p5] [get_pins cb/u/pEP]]\n\
    }\n";
    std::fs::write(dir.join("constraints.tcl"), valid_tcl).unwrap();

    let design = dir.join("design.json");
    let indep = compile_archived_in(&design, Default::default()).unwrap();
    let native = build_archived_terms(&design).unwrap();
    let built = build(&design).unwrap();
    let cx = built.cx();
    let model = term_lower(&cx).unwrap();
    let before_context = cx
        .counters()
        .get("ContextTopologies")
        .map_or(0, |c| c.computes);
    board_check::check(&cx).unwrap();
    let _ = unit_parts(&cx, &model).unwrap().unwrap();
    for path in ["ca", "cb"] {
        let resolved = fabric_engine::build::constraints::resolve(&cx, path)
            .unwrap()
            .unwrap();
        let &(p, c) = resolved.chain.last().unwrap();
        let term = cx.ids().child(p, c);
        assert!(
            fabric_engine::build::internal::topology_for_owners(&cx, cx.internal_class(term))
                .unwrap()
                .is_some()
        );
    }
    assert_eq!(
        cx.counters()
            .get("ContextTopologies")
            .map_or(0, |c| c.computes),
        before_context,
        "composable contextual owners must not force ContextTopologies"
    );

    let rows = design_rows(&cx, &model).unwrap();
    let expected_rows = flat_rows(&indep.fabric).unwrap();
    for ((id, actual), expected_id) in word_rows(&rows).into_iter().zip(ROW_IDS) {
        assert_eq!(id, expected_id);
        let actual = actual.unwrap();
        let diff = row_differences(expected_rows.get(id), actual.as_ref());
        assert!(diff.is_empty(), "{id}: {diff:?}");
    }

    let _ = native;
    let archive = tempfile::tempdir().unwrap();
    model_store::physical::build_archive(&design, archive.path(), Default::default(), false)
        .unwrap();

    std::fs::write(
        dir.join("constraints.tcl"),
        format!("{valid_tcl}\ncurrent_block design {{\n    set_property RT_NO_CONNECT true [get_pins cb/u/p1]\n}}\n"),
    )
    .unwrap();
    let expected_err = format!(
        "{:#}",
        compile_archived_in(&design, Default::default()).unwrap_err()
    );
    let actual_err = format!("{:#}", build_archived_terms(&design).unwrap_err());
    assert!(expected_err.contains("board no-connect check failed"));
    assert_eq!(actual_err, expected_err);

    drop(fixture);
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap().model;
    assert_eq!(
        serde_json::to_value(expand_rows(&saved).unwrap().internal_topology).unwrap(),
        serde_json::to_value(&indep.fabric.internal_topology).unwrap()
    );
}

#[test]
fn rt1047_unit_parts_succeeds_on_service_resources_owners() {
    use design_rows_law::{flat_rows, row_differences, word_rows};
    use fabric_engine::{
        build::{
            board_check,
            design_rows::{design_rows, ROW_IDS},
            expand::expand_rows,
            term_lower,
            unit_graph::{unit_parts, universe_islands},
        },
        model_store,
    };

    let stage_service_specs = |specs: &mut Vec<serde_json::Value>| {
        let jtag_mode = serde_json::json!({"id": "jtag", "protocol": "jtag"});
        let eth_mode = serde_json::json!({
            "id": "eth",
            "protocol": "ethernet",
            "lanes": {"literal": 1},
            "rate_bps": {"literal": 40000000}
        });
        let nv_mode = serde_json::json!({
            "id": "nv",
            "protocol": "nvlink",
            "lanes": {"literal": 1},
            "rate_bps": {"literal": 40000000}
        });
        let pin_bare = |id: &str| {
            serde_json::json!({
                "id": id,
                "modes": []
            })
        };
        let pin = |id: &str, mode: &str| {
            serde_json::json!({
                "id": id,
                "modes": [mode]
            })
        };
        let iface = |name: &str| {
            serde_json::json!({
                "direction": "inout",
                "granularity": "link",
                "binding": {"kind": "fixed", "terminals": [name]},
                "required": false
            })
        };
        specs.extend([
            serde_json::json!({
                "id": "rt1047.svc_cpu.v1",
                "revision": "1",
                "kind": "cpu",
                "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                "interfaces": {"memory": iface("memory")},
                "terminals": [pin_bare("memory")],
                "modes": []
            }),
            serde_json::json!({
                "id": "rt1047.svc_mem.v1",
                "revision": "1",
                "kind": "memory",
                "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                "interfaces": {"dram": iface("dram")},
                "terminals": [pin_bare("dram")],
                "modes": []
            }),
            serde_json::json!({
                "id": "rt1047.svc_link.v1",
                "revision": "1",
                "kind": "service_link",
                "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                "interfaces": {"a": iface("a"), "b": iface("b")},
                "terminals": [pin_bare("a"), pin_bare("b")],
                "modes": [],
                "service_link": {
                    "scope": "device",
                    "from_terminal": "a",
                    "to_terminal": "b",
                    "medium": "memory",
                    "bidirectional": true,
                    "resources": ["mem_bw"]
                }
            }),
            serde_json::json!({
                "id": "rt1047.svc_comp.v1",
                "revision": "1",
                "kind": "computer",
                "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                "service_resources": [
                    {"id": "mem_bw", "capacity": {"value": {"literal": 1000}, "unit": "bytes_per_second"}}
                ],
                "interfaces": {},
                "terminals": [],
                "modes": []
            }),
            serde_json::json!({
                "id": "rt1047.svc_ep.v1",
                "revision": "1",
                "kind": "component",
                "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                "interfaces": {"p0": iface("p0")},
                "terminals": [pin("p0", "jtag")],
                "modes": [jtag_mode.clone()]
            }),
            serde_json::json!({
                "id": "rt1047.svc_port_comp.v1",
                "revision": "1",
                "kind": "computer",
                "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                "service_resources": [
                    {"id": "mem_bw", "capacity": {"value": {"literal": 1000}, "unit": "bytes_per_second"}}
                ],
                "interfaces": {"p0": iface("p0")},
                "terminals": [{
                    "id": "p0",
                    "modes": ["jtag"],
                    "export": {"instance": ["ep"], "interface": "p0", "bit": 0}
                }],
                "modes": [jtag_mode]
            }),
            serde_json::json!({
                "id": "rt1047.svc_rack.v1",
                "revision": "1",
                "kind": "rack",
                "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                "interfaces": {},
                "terminals": [],
                "modes": []
            }),
            serde_json::json!({
                "id": "rt1047.svc_host.v1",
                "revision": "1",
                "kind": "computer",
                "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                "interfaces": {"nic": iface("nic")},
                "terminals": [
                    {"id": "nic", "modes": ["eth"], "logical_index": 0, "connector": "LcDuplex"}
                ],
                "modes": [eth_mode.clone()]
            }),
            serde_json::json!({
                "id": "rt1047.svc_cable.v1",
                "revision": "1",
                "kind": "cable",
                "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                "interfaces": {"a": iface("a"), "b": iface("b")},
                "terminals": [
                    {"id": "a", "modes": ["eth"], "connector": "LcDuplex"},
                    {"id": "b", "modes": ["eth"], "connector": "LcDuplex"}
                ],
                "modes": [eth_mode],
                "facts": {"length": {"value": {"literal": 1000}, "unit": "millimeters"}},
                "cable": {"medium": "copper", "positions": {"literal": 2}, "copper_lanes": {"literal": 1}}
            }),
            serde_json::json!({
                "id": "rt1047.svc_nv_sw.v1",
                "revision": "1",
                "kind": "switch",
                "switch_tier": "nvlink",
                "forwarding": "all_ports",
                "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                "interfaces": {"p0": iface("p0"), "p1": iface("p1"), "p2": iface("p2")},
                "terminals": [
                    {"id": "p0", "modes": ["nv"], "logical_index": 0},
                    {"id": "p1", "modes": ["nv"], "logical_index": 1},
                    {"id": "p2", "modes": ["nv"], "logical_index": 2}
                ],
                "modes": [nv_mode.clone()]
            }),
            serde_json::json!({
                "id": "rt1047.svc_nv_link.v1",
                "revision": "1",
                "kind": "internal_link",
                "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                "interfaces": {"a": iface("a"), "b": iface("b")},
                "terminals": [pin("a", "nv"), pin("b", "nv")],
                "modes": [nv_mode],
                "internal_link": {
                    "protocol": "nvlink",
                    "mode": "nv",
                    "topology": "point_to_point",
                    "bidirectional": true
                }
            }),
        ]);
    };

    let svc_modules = r#"
(* blackbox, rt_spec = "rt1047.svc_cpu.v1" *) module svc_cpu(inout wire memory); endmodule
(* blackbox, rt_spec = "rt1047.svc_mem.v1" *) module svc_mem(inout wire dram); endmodule
(* blackbox, rt_spec = "rt1047.svc_link.v1" *) module svc_link(inout wire a, b); endmodule
(* blackbox, rt_spec = "rt1047.svc_ep.v1" *) module svc_ep(inout wire p0); endmodule
(* blackbox, rt_spec = "rt1047.svc_host.v1" *) module svc_host(inout wire nic); endmodule
(* blackbox, rt_spec = "rt1047.svc_cable.v1" *) module svc_cable(inout wire a, b); endmodule
(* blackbox, rt_spec = "rt1047.svc_nv_sw.v1" *) module svc_nv_sw(inout wire p0, p1, p2); endmodule
(* blackbox, rt_spec = "rt1047.svc_nv_link.v1" *) module svc_nv_link(inout wire a, b); endmodule

(* rt_spec = "rt1047.svc_comp.v1" *)
module plain_svc_comp;
    wire a, b;
    svc_cpu cpu(.memory(a));
    svc_mem mem(.dram(b));
    svc_link link(.a(a), .b(b));
endmodule

(* rt_spec = "rt1047.svc_comp.v1" *)
module island_svc_comp;
    wire a, b, rw0, rw1, rw2, rw3, rw4, rw5;
    svc_cpu cpu(.memory(a));
    svc_mem mem(.dram(b));
    svc_link link(.a(a), .b(b));
    svc_nv_sw rs0(.p0(rw0), .p1(rw2), .p2(rw4));
    svc_nv_sw rs1(.p0(rw1), .p1(rw3), .p2(rw5));
    svc_nv_link rk0(.a(rw0), .b(rw1));
    svc_nv_link rk1(.a(rw2), .b(rw3));
    svc_nv_link rk2(.a(rw4), .b(rw5));
endmodule

(* rt_spec = "rt1047.svc_port_comp.v1" *)
module portful_svc_comp(inout wire p0);
    wire a, b;
    svc_ep ep(.p0(p0));
    svc_cpu cpu(.memory(a));
    svc_mem mem(.dram(b));
    svc_link link(.a(a), .b(b));
endmodule

(* rt_spec = "rt1047.svc_rack.v1" *)
module plain_svc_rack;
    wire rw0, rw1, rw2, rw3, rw4, rw5;
    svc_nv_sw rs0(.p0(rw0), .p1(rw2), .p2(rw4));
    svc_nv_sw rs1(.p0(rw1), .p1(rw3), .p2(rw5));
    svc_nv_link rk0(.a(rw0), .b(rw1));
    svc_nv_link rk1(.a(rw2), .b(rw3));
    svc_nv_link rk2(.a(rw4), .b(rw5));
    plain_svc_comp sc();
endmodule

(* rt_spec = "rt1047.svc_rack.v1" *)
module portful_svc_rack;
    wire rw0, rw1, rw2, rw3, rw4, rw5, sw_p0;
    svc_nv_sw rs0(.p0(rw0), .p1(rw2), .p2(rw4));
    svc_nv_sw rs1(.p0(rw1), .p1(rw3), .p2(rw5));
    svc_nv_link rk0(.a(rw0), .b(rw1));
    svc_nv_link rk1(.a(rw2), .b(rw3));
    svc_nv_link rk2(.a(rw4), .b(rw5));
    portful_svc_comp psc(.p0(sw_p0));
endmodule
"#;

    let assert_units_match_flat =
        |cx: &fabric_engine::build::BuildCx<'_>,
         parts: &fabric_engine::build::unit_graph::UnitParts,
         paths: &[&str],
         flat: &fabric_model::FabricDef| {
            let mut all_placed = Vec::new();
            let mut total_non_device_vertices = 0u64;
            for &path in paths {
                let term = {
                    let resolved = fabric_engine::build::constraints::resolve(cx, path)
                        .unwrap()
                        .unwrap();
                    let &(p, c) = resolved.chain.last().unwrap();
                    cx.ids().child(p, c)
                };
                let unit = parts
                    .units
                    .iter()
                    .find(|u| u.term == term)
                    .unwrap_or_else(|| panic!("missing unit {path}"));
                total_non_device_vertices += unit.non_device_vertices;
                for island in &unit.islands {
                    let mut placed = island.clone();
                    for sw in &mut placed.switch_nodes {
                        *sw = if sw.is_empty() {
                            path.to_owned()
                        } else {
                            format!("{path}/{sw}")
                        };
                    }
                    for bridge in &mut placed.bridges {
                        *bridge = bridge.replacen(&unit.at, path, 1);
                    }
                    all_placed.push(placed);
                }
            }
            all_placed.sort_by_key(|i| {
                (
                    i.vertices,
                    i.terminals,
                    i.forwarding,
                    i.internal_links,
                    i.switching,
                    i.switch_nodes.clone(),
                    i.bridges.clone(),
                )
            });
            let mut expected = universe_islands(flat, "", "expected all").unwrap().unwrap();
            expected.islands.sort_by_key(|i| {
                (
                    i.vertices,
                    i.terminals,
                    i.forwarding,
                    i.internal_links,
                    i.switching,
                    i.switch_nodes.clone(),
                    i.bridges.clone(),
                )
            });
            assert_eq!(all_placed, expected.islands);
            let _ = total_non_device_vertices;
            let all_non_device_vertices: u64 = parts
                .units
                .iter()
                .map(|u| u.non_device_vertices * u.placements as u64)
                .sum();
            assert_eq!(all_non_device_vertices, expected.non_device_vertices);
        };

    // Fixture A: plain mode — direct owner (lower_universe) + rack-wrapped portless & portful
    // separated_child_owners (separated_parent_fabric + separated_islands).
    let fixture_a = stage_crossing_composite_child();
    let dir_a = fixture_a.path();
    let mut devices_a: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir_a.join("devices.json")).unwrap()).unwrap();
    stage_service_specs(devices_a["components"].as_array_mut().unwrap());
    std::fs::write(dir_a.join("devices.json"), devices_a.to_string()).unwrap();

    let src_a = std::fs::read_to_string(dir_a.join("design.v")).unwrap();
    let (prefix_a, _) = src_a.rsplit_once("module design;").unwrap();
    std::fs::write(
        dir_a.join("design.v"),
        format!(
            "{prefix_a}\n{svc_modules}
module design;
    wire ha, hb;
    wire [1:0] tp;
    host h0(.nic(ha));
    host h1(.nic(hb));
    tray tr(.port(tp));
    lead la(.a(ha), .b(tp[0]));
    lead lb(.a(hb), .b(tp[1]));
    plain_svc_comp direct_sc();
    island_svc_comp island_sc();
    plain_svc_rack plain_sr();
    portful_svc_rack portful_sr();
endmodule\n"
        ),
    )
    .unwrap();
    std::fs::write(
        dir_a.join("constraints.tcl"),
        "current_block design {\n\
         create_network_domain fabric\n\
         set_property RT_REACHABILITY_TERMINALS [list {*}[get_pins h0/nic] {*}[get_pins h1/nic]] [get_domains fabric]\n\
         set_property RT_MAX_HOP_COUNT 20 [get_domains fabric]\n\
         set_property RT_MAX_LATENCY_PS 1000000 [get_domains fabric]\n\
         }\n",
    )
    .unwrap();

    let design_a = dir_a.join("design.json");
    let indep_a = compile_archived_in(&design_a, Default::default()).unwrap();
    let native_a = build_archived_terms(&design_a).unwrap();
    let built_a = build(&design_a).unwrap();
    let cx_a = built_a.cx();
    let model_a = term_lower(&cx_a).unwrap();
    board_check::check(&cx_a).unwrap();
    let parts_a = unit_parts(&cx_a, &model_a)
        .unwrap()
        .expect("plain service_resources unit_parts must succeed");
    assert!(cx_a.counters()["OwnerIslands"].computes >= 1);
    assert_units_match_flat(
        &cx_a,
        &parts_a,
        &["direct_sc", "island_sc", "plain_sr", "portful_sr"],
        &indep_a.fabric,
    );
    let rows_a = design_rows(&cx_a, &model_a).unwrap();
    let expected_rows_a = flat_rows(&indep_a.fabric).unwrap();
    for ((id, actual), expected_id) in word_rows(&rows_a).into_iter().zip(ROW_IDS) {
        assert_eq!(id, expected_id);
        let actual = actual.unwrap();
        let diff = row_differences(expected_rows_a.get(id), actual.as_ref());
        assert!(diff.is_empty(), "{id}: {diff:?}");
    }
    let _ = native_a;
    let archive_a = tempfile::tempdir().unwrap();
    model_store::physical::build_archive(&design_a, archive_a.path(), Default::default(), false)
        .unwrap();
    drop(fixture_a);
    let (_, db_a) = model_store::physical::open_archive(archive_a.path()).unwrap();
    let saved_a = model_store::physical::load_primary(&db_a).unwrap().model;
    assert_eq!(
        serde_json::to_value(expand_rows(&saved_a).unwrap().internal_topology).unwrap(),
        serde_json::to_value(&indep_a.fabric.internal_topology).unwrap()
    );

    // Fixture B: mixed-variant design (inherited_jtag triggers ends.needs_variants() == true)
    // alongside plain_svc_comp + plain_svc_rack + portful_svc_rack.
    let fixture_b = tempfile::tempdir().unwrap();
    let dir_b = fixture_b.path();
    stage_inherited_trace_contacts(dir_b, false);
    let mut extra_specs = Vec::new();
    stage_service_specs(&mut extra_specs);
    std::fs::write(
        dir_b.join("extra_specs.json"),
        serde_json::json!({
            "format": "computwin.specifications.v1",
            "components": extra_specs
        })
        .to_string(),
    )
    .unwrap();
    let mut manifest_b: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir_b.join("design.json")).unwrap()).unwrap();
    manifest_b["specifications"]
        .as_array_mut()
        .unwrap()
        .push("extra_specs.json".into());
    manifest_b["constraints"] = serde_json::json!(["constraints.tcl"]);
    std::fs::write(dir_b.join("design.json"), manifest_b.to_string()).unwrap();
    std::fs::write(
        dir_b.join("constraints.tcl"),
        "current_block design {\n\
         create_network_domain fabric\n\
         set_property RT_REACHABILITY_TERMINALS [list [get_pins sh0/nic] [get_pins sh1/nic]] [get_domains fabric]\n\
         set_property RT_MAX_HOP_COUNT 20 [get_domains fabric]\n\
         set_property RT_MAX_LATENCY_PS 1000000 [get_domains fabric]\n\
         }\n",
    )
    .unwrap();
    let src_b = std::fs::read_to_string(dir_b.join("design.v")).unwrap();
    let (prefix_b, design_body_b) = src_b.rsplit_once("module design;").unwrap();
    let design_body_b = design_body_b.replacen(
        "endmodule",
        "    wire sh_a, sh_b;\n    svc_host sh0(.nic(sh_a));\n    svc_host sh1(.nic(sh_b));\n    svc_cable sh_c(.a(sh_a), .b(sh_b));\n    plain_svc_comp direct_sc();\n    island_svc_comp island_sc();\n    plain_svc_rack plain_sr();\n    portful_svc_rack portful_sr();\nendmodule",
        1,
    );
    std::fs::write(
        dir_b.join("design.v"),
        format!("{prefix_b}\n{svc_modules}\nmodule design;{design_body_b}"),
    )
    .unwrap();

    let design_b = dir_b.join("design.json");
    let indep_b = compile_archived_in(&design_b, Default::default()).unwrap();
    let native_b = build_archived_terms(&design_b).unwrap();
    let built_b = build(&design_b).unwrap();
    let cx_b = built_b.cx();
    let model_b = term_lower(&cx_b).unwrap();
    board_check::check(&cx_b).unwrap();
    let parts_b = unit_parts(&cx_b, &model_b)
        .unwrap()
        .expect("mixed-variant service_resources unit_parts must succeed");
    assert_units_match_flat(
        &cx_b,
        &parts_b,
        &[
            "first",
            "later",
            "direct_sc",
            "island_sc",
            "plain_sr",
            "portful_sr",
        ],
        &indep_b.fabric,
    );
    let rows_b = design_rows(&cx_b, &model_b).unwrap();
    let expected_rows_b = flat_rows(&indep_b.fabric).unwrap();
    for ((id, actual), expected_id) in word_rows(&rows_b).into_iter().zip(ROW_IDS) {
        assert_eq!(id, expected_id);
        let actual = actual.unwrap();
        let diff = row_differences(expected_rows_b.get(id), actual.as_ref());
        assert!(diff.is_empty(), "{id}: {diff:?}");
    }
    let _ = native_b;
    let archive_b = tempfile::tempdir().unwrap();
    model_store::physical::build_archive(&design_b, archive_b.path(), Default::default(), false)
        .unwrap();
    drop(fixture_b);
    let (_, db_b) = model_store::physical::open_archive(archive_b.path()).unwrap();
    let saved_b = model_store::physical::load_primary(&db_b).unwrap().model;
    assert_eq!(
        serde_json::to_value(expand_rows(&saved_b).unwrap().internal_topology).unwrap(),
        serde_json::to_value(&indep_b.fabric.internal_topology).unwrap()
    );
}

#[test]
fn rt1047_variant_context_owner_islands_falls_back_on_nested_hierarchy_and_asic_no_connect() {
    use design_rows_law::{flat_rows, row_differences, word_rows};
    use fabric_engine::{
        build::{
            board_check,
            design_rows::{design_rows, ROW_IDS},
            expand::expand_rows,
            internal::ContextTopologies,
            term_lower,
            unit_graph::{unit_parts, universe_islands},
        },
        model_store,
    };

    // Part A: Variant `probe_rack` with portful `inner_node` nesting `sub_node`
    // (`has_nested_physical_hierarchy == true`), verifying `ContextOwnerIslands` returns `None`
    // and `unit_parts` falls back to `ContextTopologies` cleanly for both islands and G-one faults.
    let fixture_a = tempfile::tempdir().unwrap();
    let dir_a = fixture_a.path();
    stage_inherited_trace_contacts(dir_a, false);

    let pkg_specs_a: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir_a.join("package.json")).unwrap()).unwrap();
    let mut board_specs_a: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir_a.join("board.json")).unwrap()).unwrap();
    board_specs_a["components"][0]["containment"]["allowed_parents"] =
        serde_json::json!(["computer", "rack"]);
    std::fs::write(dir_a.join("board.json"), board_specs_a.to_string()).unwrap();
    let jtag_mode = pkg_specs_a["components"][0]["modes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|mode| mode["id"] == "jtag")
        .unwrap()
        .clone();
    let eth_mode = serde_json::json!({
        "id": "eth",
        "protocol": "ethernet",
        "lanes": {"literal": 1},
        "rate_bps": {"literal": 40000000}
    });
    let nv_mode = serde_json::json!({
        "id": "nv",
        "protocol": "nvlink",
        "lanes": {"literal": 1},
        "rate_bps": {"literal": 40000000}
    });
    let link_iface = |name: &str| {
        serde_json::json!({
            "direction": "inout",
            "granularity": "link",
            "binding": {"kind": "fixed", "terminals": [name]},
            "required": false
        })
    };
    std::fs::write(
        dir_a.join("extra_specs.json"),
        serde_json::json!({
            "format": "computwin.specifications.v1",
            "components": [
                {
                    "id": "rt1047.var_pkg.v1",
                    "revision": "1",
                    "kind": "component",
                    "package": {"footprint": "BGA"},
                    "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                    "interfaces": {
                        "tck": link_iface("tck"),
                        "tms": link_iface("tms"),
                        "tdi": link_iface("tdi")
                    },
                    "terminals": [
                        {"id": "tck", "modes": ["jtag"]},
                        {"id": "tms", "modes": ["jtag"]},
                        {"id": "tdi", "modes": ["jtag"]}
                    ],
                    "modes": [jtag_mode.clone()]
                },
                {
                    "id": "rt1047.var_board.v1",
                    "revision": "1",
                    "kind": "board",
                    "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                    "interfaces": {
                        "tck": link_iface("tck"),
                        "tms": link_iface("tms"),
                        "link_peer": link_iface("link_peer")
                    },
                    "terminals": [
                        {
                            "id": "tck",
                            "modes": ["jtag"],
                            "export": {"instance": ["pkg"], "interface": "tck", "bit": 0}
                        },
                        {
                            "id": "tms",
                            "modes": ["jtag"],
                            "export": {"instance": ["pkg"], "interface": "tms", "bit": 0}
                        },
                        {
                            "id": "link_peer",
                            "modes": ["jtag"],
                            "export": {"instance": ["trace"], "interface": "b", "bit": 0}
                        }
                    ],
                    "modes": [jtag_mode.clone()],
                    "containment": {
                        "allowed_parents": ["computer", "rack"],
                        "allowed_children": ["component", "internal_link"]
                    }
                },
                {
                    "id": "rt1047.probe_nv_sw.v1",
                    "revision": "1",
                    "kind": "switch",
                    "switch_tier": "nvlink",
                    "forwarding": "all_ports",
                    "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                    "interfaces": {"p0": link_iface("p0"), "p1": link_iface("p1"), "p2": link_iface("p2")},
                    "terminals": [
                        {"id": "p0", "modes": ["nv"], "logical_index": 0},
                        {"id": "p1", "modes": ["nv"], "logical_index": 1},
                        {"id": "p2", "modes": ["nv"], "logical_index": 2}
                    ],
                    "modes": [nv_mode.clone()]
                },
                {
                    "id": "rt1047.probe_nv_link.v1",
                    "revision": "1",
                    "kind": "internal_link",
                    "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                    "interfaces": {"a": link_iface("a"), "b": link_iface("b")},
                    "terminals": [
                        {"id": "a", "modes": ["nv"]},
                        {"id": "b", "modes": ["nv"]}
                    ],
                    "modes": [nv_mode],
                    "internal_link": {
                        "protocol": "nvlink",
                        "mode": "nv",
                        "topology": "point_to_point",
                        "bidirectional": true
                    }
                },
                {
                    "id": "rt1047.probe_eth_link.v1",
                    "revision": "1",
                    "kind": "internal_link",
                    "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                    "interfaces": {"a": link_iface("a"), "b": link_iface("b")},
                    "terminals": [
                        {"id": "a", "modes": ["eth"]},
                        {"id": "b", "modes": ["eth"]}
                    ],
                    "modes": [eth_mode.clone()],
                    "internal_link": {
                        "protocol": "ethernet",
                        "mode": "eth",
                        "topology": "point_to_point",
                        "bidirectional": true
                    }
                },
                {
                    "id": "rt1047.probe_eth_ep.v1",
                    "revision": "1",
                    "kind": "component",
                    "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                    "interfaces": {"p0": link_iface("p0")},
                    "terminals": [{"id": "p0", "modes": ["eth"]}],
                    "modes": [eth_mode.clone()]
                },
                {
                    "id": "rt1047.inner_ep.v1",
                    "revision": "1",
                    "kind": "component",
                    "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                    "interfaces": {"p0": link_iface("p0")},
                    "terminals": [{"id": "p0", "modes": ["jtag"]}],
                    "modes": [jtag_mode.clone()]
                },
                {
                    "id": "rt1047.sub_node.v1",
                    "revision": "1",
                    "kind": "computer",
                    "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                    "interfaces": {},
                    "terminals": [],
                    "modes": []
                },
                {
                    "id": "rt1047.inner_node.v1",
                    "revision": "1",
                    "kind": "computer",
                    "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                    "interfaces": {"p0": link_iface("p0")},
                    "terminals": [{
                        "id": "p0",
                        "modes": ["jtag"],
                        "export": {"instance": ["ep"], "interface": "p0", "bit": 0}
                    }],
                    "modes": [jtag_mode]
                },
                {
                    "id": "rt1047.probe_host.v1",
                    "revision": "1",
                    "kind": "computer",
                    "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                    "interfaces": {"nic": link_iface("nic")},
                    "terminals": [{"id": "nic", "modes": ["eth"], "logical_index": 0, "connector": "LcDuplex"}],
                    "modes": [eth_mode.clone()]
                },
                {
                    "id": "rt1047.probe_sw.v1",
                    "revision": "1",
                    "kind": "switch",
                    "switch_tier": "access",
                    "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                    "interfaces": {"p0": link_iface("p0"), "p1": link_iface("p1"), "p2": link_iface("p2")},
                    "terminals": [
                        {"id": "p0", "modes": ["eth"], "logical_index": 0, "connector": "LcDuplex"},
                        {"id": "p1", "modes": ["eth"], "logical_index": 1, "connector": "LcDuplex"},
                        {"id": "p2", "modes": ["eth"], "logical_index": 2, "connector": "LcDuplex"}
                    ],
                    "modes": [eth_mode.clone()]
                },
                {
                    "id": "rt1047.probe_cable.v1",
                    "revision": "1",
                    "kind": "cable",
                    "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                    "interfaces": {"a": link_iface("a"), "b": link_iface("b")},
                    "terminals": [
                        {"id": "a", "modes": ["eth"], "connector": "LcDuplex"},
                        {"id": "b", "modes": ["eth"], "connector": "LcDuplex"}
                    ],
                    "modes": [eth_mode],
                    "facts": {"length": {"value": {"literal": 1000}, "unit": "millimeters"}},
                    "cable": {"medium": "copper", "positions": {"literal": 2}, "copper_lanes": {"literal": 1}}
                },
                {
                    "id": "rt1047.probe_rack.v1",
                    "revision": "1",
                    "kind": "rack",
                    "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                    "interfaces": {},
                    "terminals": [],
                    "modes": [],
                    "containment": {
                        "allowed_parents": [],
                        "allowed_children": ["board", "computer", "switch", "cable", "internal_link", "component"]
                    }
                }
            ]
        })
        .to_string(),
    )
    .unwrap();

    let mut manifest_a: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir_a.join("design.json")).unwrap()).unwrap();
    manifest_a["specifications"]
        .as_array_mut()
        .unwrap()
        .push("extra_specs.json".into());
    manifest_a["constraints"] = serde_json::json!(["constraints.tcl"]);
    std::fs::write(dir_a.join("design.json"), manifest_a.to_string()).unwrap();
    std::fs::write(
        dir_a.join("constraints.tcl"),
        "current_block probe_rack {\n\
         create_network_domain pr_data\n\
         set_property RT_REACHABILITY_TERMINALS [list [get_pins h0/nic] [get_pins h1/nic] [get_pins h2/nic]] [get_domains pr_data]\n\
         set_property RT_MAX_HOP_COUNT 20 [get_domains pr_data]\n\
         set_property RT_MAX_LATENCY_PS 1000000 [get_domains pr_data]\n\
         set_property RT_NO_CONNECT true [list [get_pins b0/pkg/tms] [get_pins b1/pkg/tck]]\n\
         }\n",
    )
    .unwrap();

    let src_a = std::fs::read_to_string(dir_a.join("design.v")).unwrap();
    let (prefix_a, design_body_a) = src_a.rsplit_once("module design;").unwrap();
    let design_body_a = design_body_a.replacen("endmodule", "    probe_rack pr();\nendmodule", 1);
    let probe_modules = r#"
(* blackbox, rt_spec = "rt1047.probe_nv_sw.v1" *) module probe_nv_sw(inout wire p0, p1, p2); endmodule
(* blackbox, rt_spec = "rt1047.probe_nv_link.v1" *) module probe_nv_link(inout wire a, b); endmodule
(* blackbox, rt_spec = "rt1047.probe_eth_link.v1" *) module probe_eth_link(inout wire a, b); endmodule
(* blackbox, rt_spec = "rt1047.probe_eth_ep.v1" *) module probe_eth_ep(inout wire p0); endmodule
(* blackbox, rt_spec = "rt1047.inner_ep.v1" *) module inner_ep(inout wire p0); endmodule
(* blackbox, rt_spec = "rt1047.sub_node.v1" *) module sub_node(); endmodule
(* blackbox, rt_spec = "rt1047.probe_host.v1" *) module probe_host(inout wire nic); endmodule
(* blackbox, rt_spec = "rt1047.probe_sw.v1" *) module probe_sw(inout wire p0, p1, p2); endmodule
(* blackbox, rt_spec = "rt1047.probe_cable.v1" *) module probe_cable(inout wire a, b); endmodule
(* blackbox, rt_spec = "rt1047.var_pkg.v1" *) module var_pkg(inout wire tck, tms, tdi); endmodule
(* rt_spec = "rt1047.var_board.v1" *)
module var_board(inout wire tck, tms, link_peer);
    wire tdi_w;
    st_trace_jtag trace(.a(tdi_w), .b(link_peer));
    var_pkg pkg(.tck(tck), .tms(tms), .tdi(tdi_w));
endmodule
(* rt_spec = "rt1047.inner_node.v1" *)
module inner_node(inout wire p0);
    inner_ep ep(.p0(p0));
    sub_node sub();
endmodule
(* rt_spec = "rt1047.probe_rack.v1" *)
module probe_rack;
    wire rw0, rw1, rw2, rw3, rw4, rw5, inner_w;
    wire ha, hb, hc, pa, pb, pc;
    wire [1:0] vtck, vtms;
    probe_nv_sw rs0(.p0(rw0), .p1(rw2), .p2(rw4));
    probe_nv_sw rs1(.p0(rw1), .p1(rw3), .p2(rw5));
    probe_nv_link rk0(.a(rw0), .b(rw1));
    probe_nv_link rk1(.a(rw2), .b(rw3));
    probe_nv_link rk2(.a(rw4), .b(rw5));
    inner_node inner(.p0(inner_w));
    var_board b0(.tck(vtck[0]), .tms(vtms[0]), .link_peer(vtck[0]));
    var_board b1(.tck(vtck[1]), .tms(vtms[1]), .link_peer(vtms[1]));
    probe_host h0(.nic(ha));
    probe_host h1(.nic(hb));
    probe_host h2(.nic(hc));
    probe_sw sw(.p0(pa), .p1(pb), .p2(pc));
    probe_cable ca(.a(ha), .b(pa));
    probe_cable cb(.a(hb), .b(pb));
    probe_cable cc(.a(hc), .b(pc));
endmodule
"#;
    let probe_clean_v = format!("{prefix_a}\n{probe_modules}\nmodule design;{design_body_a}");
    std::fs::write(dir_a.join("design.v"), &probe_clean_v).unwrap();

    let design_a = dir_a.join("design.json");
    let indep_a = compile_archived_in(&design_a, Default::default()).unwrap();
    let native_a = build_archived_terms(&design_a).unwrap();
    let built_a = build(&design_a).unwrap();
    let cx_a = built_a.cx();
    let model_a = term_lower(&cx_a).unwrap();
    let parts_a = unit_parts(&cx_a, &model_a)
        .unwrap()
        .expect("probe_rack clean control must succeed");
    assert!(
        cx_a.counters()
            .get("ContextOwnerIslands")
            .is_some_and(|c| c.computes >= 1),
        "probe_rack must query ContextOwnerIslands"
    );
    assert!(
        cx_a.counters()
            .get("ContextTopologies")
            .is_some_and(|c| c.computes >= 1),
        "unit_parts must fall back to ContextTopologies when ContextOwnerIslands returns None"
    );
    let pr_term = {
        let resolved = fabric_engine::build::constraints::resolve(&cx_a, "pr")
            .unwrap()
            .unwrap();
        let &(p, c) = resolved.chain.last().unwrap();
        cx_a.ids().child(p, c)
    };
    let pr_unit = parts_a
        .units
        .iter()
        .find(|u| u.term == pr_term)
        .expect("probe_rack unit pr must retain its islands");
    let mut pr_placed = pr_unit.islands.clone();
    for island in &mut pr_placed {
        for sw in &mut island.switch_nodes {
            *sw = if sw.is_empty() {
                "pr".to_owned()
            } else {
                format!("pr/{sw}")
            };
        }
        for bridge in &mut island.bridges {
            *bridge = bridge.replacen(&pr_unit.at, "pr", 1);
        }
    }
    let expected_all = universe_islands(&indep_a.fabric, "", "expected all")
        .unwrap()
        .unwrap();
    assert!(
        pr_placed.iter().any(|i| i.switching && i.vertices == 17),
        "probe_rack must retain its 17-vertex switch island: {pr_placed:?}"
    );
    for island in &pr_placed {
        assert!(
            expected_all.islands.contains(island),
            "missing placed probe_rack island {island:?} in {expected_all:?}"
        );
    }

    let rows_a = design_rows(&cx_a, &model_a).unwrap();
    let expected_rows_a = flat_rows(&indep_a.fabric).unwrap();
    for ((id, actual), expected_id) in word_rows(&rows_a).into_iter().zip(ROW_IDS) {
        assert_eq!(id, expected_id);
        let actual = actual.unwrap();
        let diff = row_differences(expected_rows_a.get(id), actual.as_ref());
        assert!(diff.is_empty(), "{id}: {diff:?}");
    }
    let _ = cx_a.get::<ContextTopologies>(pr_unit.term).unwrap();
    let _ = native_a;

    // G-one fault inside `probe_rack`: joining a cabled `ha` fabric net to an internal trace must
    // surface the exact same G-one refusal as `compile_archived_in`.
    let probe_fault_v = probe_clean_v.replace(
        "inner_node inner(.p0(inner_w));",
        "inner_node inner(.p0(inner_w));\n    wire fault_w;\n    probe_eth_ep fault_ep(.p0(fault_w));\n    probe_eth_link g1_bad(.a(ha), .b(fault_w));",
    );
    std::fs::write(dir_a.join("design.v"), probe_fault_v).unwrap();
    let indep_fault = compile_archived_in(&design_a, Default::default()).unwrap();
    let expected_g1 = universe_islands(&indep_fault.fabric, "", "expected fault")
        .unwrap()
        .unwrap_err();
    assert!(
        expected_g1.contains("joins the cabled fabric to an internal part"),
        "{expected_g1}"
    );
    let built_fault = build(&design_a).unwrap();
    let cx_fault = built_fault.cx();
    let model_fault = term_lower(&cx_fault).unwrap();
    let unit_g1 = unit_parts(&cx_fault, &model_fault).unwrap().unwrap_err();
    assert!(
        unit_g1.contains("joins the cabled fabric to an internal part"),
        "{unit_g1}"
    );
    assert_eq!(
        unit_g1.replace("RT_UNIVERSE/", "pr/"),
        expected_g1.replace("expected fault", "probe_rack")
    );
    let rows_fault = design_rows(&cx_fault, &model_fault).unwrap();
    let expected_rows_fault = flat_rows(&indep_fault.fabric).unwrap();
    for ((id, actual), expected_id) in word_rows(&rows_fault).into_iter().zip(ROW_IDS) {
        assert_eq!(id, expected_id);
        match (id, actual) {
            ("graph.no_partitions", Ok(Some(actual))) => {
                let expected = &expected_rows_fault["graph.no_partitions"];
                assert_eq!(actual.passed, expected.passed);
                for key in [
                    "component_sizes",
                    "components_without_endpoints_or_switches",
                    "declared_domains",
                    "num_components",
                    "scope_alignment",
                ] {
                    assert_eq!(
                        actual.details.as_ref().unwrap()[key],
                        expected.details.as_ref().unwrap()[key],
                        "{key}"
                    );
                }
            }
            ("graph.no_bridges", Err(reason)) => assert_eq!(reason, unit_g1),
            (_, Ok(actual)) => {
                let diff = row_differences(expected_rows_fault.get(id), actual.as_ref());
                assert!(diff.is_empty(), "{id}: {diff:?}");
            }
            (_, Err(reason)) => panic!("unexpected uncomposed {id}: {reason}"),
        }
    }
    drop(fixture_a);

    // Part B: `rack` containing `NetworkAsic` with sub-cell `sub` and `RT_NO_CONNECT` on
    // `asic/sub/p0` alongside a `separated_child_owners` `node` candidate, verifying both
    // passing and failing `RT_NO_CONNECT` parity against `compile_archived_in`.
    let fixture_b = tempfile::tempdir().unwrap();
    let dir_b = fixture_b.path();
    let bp = root().join("examples/designs/board-pads");
    let mut bp_specs: serde_json::Value =
        serde_json::from_slice(&std::fs::read(bp.join("specifications.json")).unwrap()).unwrap();
    let mut pkg_spec = bp_specs["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "bp.fp.qfn_8_1ep_3x3mm_p0_5mm.v1")
        .unwrap()
        .clone();
    pkg_spec["id"] = "rt1047.asic_pkg.v1".into();
    bp_specs["components"].as_array_mut().unwrap().extend([
        pkg_spec,
        serde_json::json!({
            "id": "rt1047.asic_rack.v1",
            "revision": "1",
            "kind": "rack",
            "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
            "interfaces": {},
            "terminals": [],
            "modes": []
        }),
        serde_json::json!({
            "id": "rt1047.net_asic.v1",
            "revision": "1",
            "kind": "network_asic",
            "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
            "interfaces": {},
            "terminals": [],
            "modes": []
        }),
        serde_json::json!({
            "id": "rt1047.asic_node.v1",
            "revision": "1",
            "kind": "computer",
            "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
            "interfaces": {},
            "terminals": [],
            "modes": []
        }),
    ]);
    std::fs::write(dir_b.join("specifications.json"), bp_specs.to_string()).unwrap();
    std::fs::write(
        dir_b.join("design.json"),
        serde_json::json!({
            "format": "computwin.design.v1",
            "top": "design",
            "sources": ["design.v"],
            "library_dirs": [],
            "specifications": ["specifications.json"],
            "constraints": ["constraints.tcl"],
            "parameters": {},
            "parameter_domains": {},
            "objectives": []
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        dir_b.join("design.v"),
        "(* blackbox, rt_spec = \"rt1047.asic_pkg.v1\" *)
         module asic_pkg(inout wire p1, p2, p3, p4, p5, pEP); endmodule
         (* blackbox, rt_spec = \"bp.copper.v1\" *)
         module bp_copper(inout wire a, b); endmodule
         (* rt_spec = \"rt1047.net_asic.v1\" *)
         module net_asic;
             wire w1, w2;
             asic_pkg sub(.p1(w1), .p2(w2), .p3(), .p4(), .p5(), .pEP());
             bp_copper c(.a(w1), .b(w2));
         endmodule
         (* rt_spec = \"rt1047.asic_node.v1\" *)
         module inner_comp;
             wire w1, w2;
             asic_pkg u(.p1(w1), .p2(w2), .p3(), .p4(), .p5(), .pEP());
             bp_copper c(.a(w1), .b(w2));
         endmodule
         (* rt_spec = \"rt1047.asic_rack.v1\" *)
         module asic_rack;
             net_asic asic();
             inner_comp node();
         endmodule
         module design;
             asic_rack r();
         endmodule\n",
    )
    .unwrap();
    let valid_nc = "current_block design {\n\
        set_property RT_NO_CONNECT true [list [get_pins r/asic/sub/p3] [get_pins r/asic/sub/p4] [get_pins r/asic/sub/p5] [get_pins r/asic/sub/pEP] [get_pins r/node/u/p3] [get_pins r/node/u/p4] [get_pins r/node/u/p5] [get_pins r/node/u/pEP]]\n\
    }\n";
    std::fs::write(dir_b.join("constraints.tcl"), valid_nc).unwrap();

    let design_b = dir_b.join("design.json");
    let indep_b = compile_archived_in(&design_b, Default::default()).unwrap();
    let native_b = build_archived_terms(&design_b).unwrap();
    let built_b = build(&design_b).unwrap();
    let cx_b = built_b.cx();
    let model_b = term_lower(&cx_b).unwrap();
    board_check::check(&cx_b).unwrap();
    let rows_b = design_rows(&cx_b, &model_b).unwrap();
    let expected_rows_b = flat_rows(&indep_b.fabric).unwrap();
    for ((id, actual), expected_id) in word_rows(&rows_b).into_iter().zip(ROW_IDS) {
        assert_eq!(id, expected_id);
        let actual = actual.unwrap();
        let diff = row_differences(expected_rows_b.get(id), actual.as_ref());
        assert!(diff.is_empty(), "{id}: {diff:?}");
    }
    let _ = native_b;
    let archive_b = tempfile::tempdir().unwrap();
    model_store::physical::build_archive(&design_b, archive_b.path(), Default::default(), false)
        .unwrap();

    std::fs::write(
        dir_b.join("constraints.tcl"),
        format!("{valid_nc}\ncurrent_block design {{\n    set_property RT_NO_CONNECT true [get_pins r/asic/sub/p1]\n}}\n"),
    )
    .unwrap();
    let expected_nc_err = format!(
        "{:#}",
        compile_archived_in(&design_b, Default::default()).unwrap_err()
    );
    let actual_nc_err = format!("{:#}", build_archived_terms(&design_b).unwrap_err());
    assert!(expected_nc_err.contains("board no-connect check failed"));
    assert_eq!(actual_nc_err, expected_nc_err);

    drop(fixture_b);
    let (_, db_b) = model_store::physical::open_archive(archive_b.path()).unwrap();
    let saved_b = model_store::physical::load_primary(&db_b).unwrap().model;
    assert_eq!(
        serde_json::to_value(expand_rows(&saved_b).unwrap().internal_topology).unwrap(),
        serde_json::to_value(&indep_b.fabric.internal_topology).unwrap()
    );
}

#[test]
fn rt1047_descendant_service_resources_across_separated_and_fallback_universes() {
    use design_rows_law::{flat_rows, row_differences, word_rows};
    use fabric_engine::{
        build::{
            board_check,
            design_rows::{design_rows, ROW_IDS},
            expand::expand_rows,
            internal::{ContextTopologies, InternalTopology},
            term_lower,
            unit_graph::{unit_parts, universe_islands},
        },
        model_store,
    };

    let jtag_mode = serde_json::json!({"id": "jtag", "protocol": "jtag"});
    let eth_mode = serde_json::json!({
        "id": "eth",
        "protocol": "ethernet",
        "lanes": {"literal": 1},
        "rate_bps": {"literal": 40000000}
    });
    let nv_mode = serde_json::json!({
        "id": "nv",
        "protocol": "nvlink",
        "lanes": {"literal": 1},
        "rate_bps": {"literal": 40000000}
    });
    let pin_bare = |id: &str| serde_json::json!({"id": id, "modes": []});
    let pin = |id: &str, mode: &str| serde_json::json!({"id": id, "modes": [mode]});
    let iface = |name: &str| {
        serde_json::json!({
            "direction": "inout",
            "granularity": "link",
            "binding": {"kind": "fixed", "terminals": [name]},
            "required": false
        })
    };

    let stage_common_specs = |specs: &mut Vec<serde_json::Value>| {
        specs.extend([
            serde_json::json!({
                "id": "rt1047.r3_cpu.v1",
                "revision": "1",
                "kind": "cpu",
                "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                "interfaces": {"memory": iface("memory")},
                "terminals": [pin_bare("memory")],
                "modes": []
            }),
            serde_json::json!({
                "id": "rt1047.r3_mem.v1",
                "revision": "1",
                "kind": "memory",
                "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                "interfaces": {"dram": iface("dram")},
                "terminals": [pin_bare("dram")],
                "modes": []
            }),
            serde_json::json!({
                "id": "rt1047.r3_svc_link.v1",
                "revision": "1",
                "kind": "service_link",
                "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                "interfaces": {"a": iface("a"), "b": iface("b")},
                "terminals": [pin_bare("a"), pin_bare("b")],
                "modes": [],
                "service_link": {
                    "scope": "device",
                    "from_terminal": "a",
                    "to_terminal": "b",
                    "medium": "memory",
                    "bidirectional": true,
                    "resources": ["mem_bw"]
                }
            }),
            serde_json::json!({
                "id": "rt1047.r3_svc_comp.v1",
                "revision": "1",
                "kind": "computer",
                "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                "service_resources": [
                    {"id": "mem_bw", "capacity": {"value": {"literal": 1000}, "unit": "bytes_per_second"}}
                ],
                "interfaces": {},
                "terminals": [],
                "modes": []
            }),
            serde_json::json!({
                "id": "rt1047.r3_param_svc_comp.v1",
                "revision": "1",
                "kind": "computer",
                "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                "service_resources": [
                    {"id": "mem_bw", "capacity": {"value": {"parameter": "MEM_BW"}, "unit": "bytes_per_second"}}
                ],
                "interfaces": {},
                "terminals": [],
                "modes": []
            }),
            serde_json::json!({
                "id": "rt1047.r3_ep.v1",
                "revision": "1",
                "kind": "component",
                "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                "interfaces": {"p0": iface("p0")},
                "terminals": [pin("p0", "jtag")],
                "modes": [jtag_mode.clone()]
            }),
            serde_json::json!({
                "id": "rt1047.r3_jtag_link.v1",
                "revision": "1",
                "kind": "internal_link",
                "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                "interfaces": {"a": iface("a"), "b": iface("b")},
                "terminals": [pin("a", "jtag"), pin("b", "jtag")],
                "modes": [jtag_mode.clone()],
                "internal_link": {
                    "protocol": "jtag",
                    "mode": "jtag",
                    "topology": "point_to_point",
                    "bidirectional": true
                }
            }),
            serde_json::json!({
                "id": "rt1047.r3_port_svc_comp.v1",
                "revision": "1",
                "kind": "computer",
                "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                "service_resources": [
                    {"id": "mem_bw", "capacity": {"value": {"literal": 1000}, "unit": "bytes_per_second"}}
                ],
                "interfaces": {"p0": iface("p0")},
                "terminals": [{
                    "id": "p0",
                    "modes": ["jtag"],
                    "export": {"instance": ["ep"], "interface": "p0", "bit": 0}
                }],
                "modes": [jtag_mode.clone()]
            }),
            serde_json::json!({
                "id": "rt1047.r3_svc_sw.v1",
                "revision": "1",
                "kind": "switch",
                "switch_tier": "nvlink",
                "forwarding": "all_ports",
                "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                "service_resources": [
                    {"id": "mem_bw", "capacity": {"value": {"literal": 1000}, "unit": "bytes_per_second"}}
                ],
                "interfaces": {"p0": iface("p0"), "p1": iface("p1"), "p2": iface("p2")},
                "terminals": [
                    {"id": "p0", "modes": ["nv"], "logical_index": 0},
                    {"id": "p1", "modes": ["nv"], "logical_index": 1},
                    {"id": "p2", "modes": ["nv"], "logical_index": 2}
                ],
                "modes": [nv_mode.clone()]
            }),
            serde_json::json!({
                "id": "rt1047.r3_rack.v1",
                "revision": "1",
                "kind": "rack",
                "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                "interfaces": {},
                "terminals": [],
                "modes": []
            }),
            serde_json::json!({
                "id": "rt1047.r3_host.v1",
                "revision": "1",
                "kind": "computer",
                "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                "interfaces": {"nic": iface("nic")},
                "terminals": [
                    {"id": "nic", "modes": ["eth"], "logical_index": 0, "connector": "LcDuplex"}
                ],
                "modes": [eth_mode.clone()]
            }),
            serde_json::json!({
                "id": "rt1047.r3_cable.v1",
                "revision": "1",
                "kind": "cable",
                "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                "interfaces": {"a": iface("a"), "b": iface("b")},
                "terminals": [
                    {"id": "a", "modes": ["eth"], "connector": "LcDuplex"},
                    {"id": "b", "modes": ["eth"], "connector": "LcDuplex"}
                ],
                "modes": [eth_mode],
                "facts": {"length": {"value": {"literal": 1000}, "unit": "millimeters"}},
                "cable": {"medium": "copper", "positions": {"literal": 2}, "copper_lanes": {"literal": 1}}
            }),
            serde_json::json!({
                "id": "rt1047.r3_nv_sw.v1",
                "revision": "1",
                "kind": "switch",
                "switch_tier": "nvlink",
                "forwarding": "all_ports",
                "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                "interfaces": {"p0": iface("p0"), "p1": iface("p1"), "p2": iface("p2")},
                "terminals": [
                    {"id": "p0", "modes": ["nv"], "logical_index": 0},
                    {"id": "p1", "modes": ["nv"], "logical_index": 1},
                    {"id": "p2", "modes": ["nv"], "logical_index": 2}
                ],
                "modes": [nv_mode.clone()]
            }),
            serde_json::json!({
                "id": "rt1047.r3_nv_link.v1",
                "revision": "1",
                "kind": "internal_link",
                "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
                "interfaces": {"a": iface("a"), "b": iface("b")},
                "terminals": [pin("a", "nv"), pin("b", "nv")],
                "modes": [nv_mode],
                "internal_link": {
                    "protocol": "nvlink",
                    "mode": "nv",
                    "topology": "point_to_point",
                    "bidirectional": true
                }
            }),
        ]);
    };

    let common_modules = r#"
(* blackbox, rt_spec = "rt1047.r3_cpu.v1" *) module r3_cpu(inout wire memory); endmodule
(* blackbox, rt_spec = "rt1047.r3_mem.v1" *) module r3_mem(inout wire dram); endmodule
(* blackbox, rt_spec = "rt1047.r3_svc_link.v1" *) module r3_svc_link(inout wire a, b); endmodule
(* blackbox, rt_spec = "rt1047.r3_ep.v1" *) module r3_ep(inout wire p0); endmodule
(* blackbox, rt_spec = "rt1047.r3_jtag_link.v1" *) module r3_jtag_link(inout wire a, b); endmodule
(* blackbox, rt_spec = "rt1047.r3_host.v1" *) module r3_host(inout wire nic); endmodule
(* blackbox, rt_spec = "rt1047.r3_cable.v1" *) module r3_cable(inout wire a, b); endmodule
(* blackbox, rt_spec = "rt1047.r3_nv_sw.v1" *) module r3_nv_sw(inout wire p0, p1, p2); endmodule
(* blackbox, rt_spec = "rt1047.r3_nv_link.v1" *) module r3_nv_link(inout wire a, b); endmodule

(* rt_spec = "rt1047.r3_svc_comp.v1" *)
module plain_svc_comp;
    wire a, b;
    r3_cpu cpu(.memory(a));
    r3_mem mem(.dram(b));
    r3_svc_link link(.a(a), .b(b));
endmodule

(* rt_spec = "rt1047.r3_param_svc_comp.v1" *)
module param_svc_comp #(parameter integer MEM_BW = 1000);
    wire a, b;
    r3_cpu cpu(.memory(a));
    r3_mem mem(.dram(b));
    r3_svc_link link(.a(a), .b(b));
endmodule

(* rt_spec = "rt1047.r3_svc_comp.v1" *)
module island_svc_comp;
    wire a, b, rw0, rw1, rw2, rw3, rw4, rw5;
    r3_cpu cpu(.memory(a));
    r3_mem mem(.dram(b));
    r3_svc_link link(.a(a), .b(b));
    r3_nv_sw rs0(.p0(rw0), .p1(rw2), .p2(rw4));
    r3_nv_sw rs1(.p0(rw1), .p1(rw3), .p2(rw5));
    r3_nv_link rk0(.a(rw0), .b(rw1));
    r3_nv_link rk1(.a(rw2), .b(rw3));
    r3_nv_link rk2(.a(rw4), .b(rw5));
endmodule

(* rt_spec = "rt1047.r3_port_svc_comp.v1" *)
module portful_island_svc_comp(inout wire p0);
    wire a, b, rw0, rw1, rw2, rw3, rw4, rw5;
    r3_ep ep(.p0(p0));
    r3_cpu cpu(.memory(a));
    r3_mem mem(.dram(b));
    r3_svc_link link(.a(a), .b(b));
    r3_nv_sw rs0(.p0(rw0), .p1(rw2), .p2(rw4));
    r3_nv_sw rs1(.p0(rw1), .p1(rw3), .p2(rw5));
    r3_nv_link rk0(.a(rw0), .b(rw1));
    r3_nv_link rk1(.a(rw2), .b(rw3));
    r3_nv_link rk2(.a(rw4), .b(rw5));
endmodule

(* rt_spec = "rt1047.r3_svc_sw.v1" *)
module svc_sw(inout wire p0, p1, p2);
    wire a, b;
    r3_cpu cpu(.memory(a));
    r3_mem mem(.dram(b));
    r3_svc_link link(.a(a), .b(b));
endmodule
"#;

    let verify_design =
        |dir: &Path,
         expected_service_islands: usize,
         paths: &[&str],
         check_cx: &dyn Fn(&fabric_engine::build::BuildCx<'_>)| {
            let design = dir.join("design.json");
            let indep = compile_archived_in(&design, Default::default()).unwrap();
            let native = build_archived_terms(&design).unwrap();
            let built = build(&design).unwrap();
            let cx = built.cx();
            let model = term_lower(&cx).unwrap();
            board_check::check(&cx).unwrap();
            let parts = unit_parts(&cx, &model)
                .unwrap()
                .expect("unit_parts must succeed");

            let mut all_placed = Vec::new();
            for &path in paths {
                let term = {
                    let resolved = fabric_engine::build::constraints::resolve(&cx, path)
                        .unwrap()
                        .unwrap();
                    let &(p, c) = resolved.chain.last().unwrap();
                    cx.ids().child(p, c)
                };
                let unit = parts
                    .units
                    .iter()
                    .find(|u| u.term == term)
                    .unwrap_or_else(|| panic!("missing unit {path}"));
                for island in &unit.islands {
                    let mut placed = island.clone();
                    for sw in &mut placed.switch_nodes {
                        *sw = if sw.is_empty() {
                            path.to_owned()
                        } else {
                            format!("{path}/{sw}")
                        };
                    }
                    for bridge in &mut placed.bridges {
                        *bridge = bridge.replacen(&unit.at, path, 1);
                    }
                    all_placed.push(placed);
                }
            }
            all_placed.sort_by_key(|i| {
                (
                    i.vertices,
                    i.terminals,
                    i.forwarding,
                    i.internal_links,
                    i.switching,
                    i.switch_nodes.clone(),
                    i.bridges.clone(),
                )
            });
            let mut expected = universe_islands(&indep.fabric, "", "expected all")
                .unwrap()
                .unwrap();
            expected.islands.sort_by_key(|i| {
                (
                    i.vertices,
                    i.terminals,
                    i.forwarding,
                    i.internal_links,
                    i.switching,
                    i.switch_nodes.clone(),
                    i.bridges.clone(),
                )
            });
            assert_eq!(
                all_placed
                    .iter()
                    .filter(|i| !i.switching && i.vertices == 2 && i.internal_links == 1)
                    .count(),
                expected_service_islands
            );
            assert_eq!(all_placed, expected.islands);
            let all_non_device_vertices: u64 = parts
                .units
                .iter()
                .map(|u| u.non_device_vertices * u.placements as u64)
                .sum();
            assert_eq!(all_non_device_vertices, expected.non_device_vertices);

            let rows = design_rows(&cx, &model).unwrap();
            let expected_rows = flat_rows(&indep.fabric).unwrap();
            for ((id, actual), expected_id) in word_rows(&rows).into_iter().zip(ROW_IDS) {
                assert_eq!(id, expected_id);
                let actual = actual.unwrap();
                let diff = row_differences(expected_rows.get(id), actual.as_ref());
                assert!(diff.is_empty(), "{id}: {diff:?}");
            }

            let _ = native;
            let archive = tempfile::tempdir().unwrap();
            model_store::physical::build_archive(
                &design,
                archive.path(),
                Default::default(),
                false,
            )
            .unwrap();
            let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
            let saved = model_store::physical::load_primary(&db).unwrap().model;
            let replayed = expand_rows(&saved).unwrap();
            assert_eq!(
                serde_json::to_value(&replayed.internal_topology).unwrap(),
                serde_json::to_value(&indep.fabric.internal_topology).unwrap()
            );
            check_cx(&cx);
            replayed
        };

    let stage_plain_dir = |dir: &Path, verilog_body: &str| {
        let mut specs = Vec::new();
        stage_common_specs(&mut specs);
        std::fs::write(
            dir.join("specifications.json"),
            serde_json::json!({
                "format": "computwin.specifications.v1",
                "components": specs
            })
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            dir.join("design.json"),
            serde_json::json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "library_dirs": [],
                "specifications": ["specifications.json"],
                "constraints": ["constraints.tcl"],
                "parameters": {},
                "parameter_domains": {},
                "objectives": []
            })
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            dir.join("constraints.tcl"),
            "current_block design {\n\
             create_network_domain fabric\n\
             set_property RT_REACHABILITY_TERMINALS [list [get_pins h0/nic] [get_pins h1/nic]] [get_domains fabric]\n\
             set_property RT_MAX_HOP_COUNT 20 [get_domains fabric]\n\
             set_property RT_MAX_LATENCY_PS 1000000 [get_domains fabric]\n\
             }\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("design.v"),
            format!("{common_modules}\n{verilog_body}"),
        )
        .unwrap();
    };

    // Scenario (a): `separated_parent_fabric` descending into bare wrapper enclosing `svc_comp`
    // (`sep_bare_rack` with `nv_sw` + direct `plain_svc_comp` + `bare_svc_wrap` -> `plain_svc_comp`).
    let dir_a = tempfile::tempdir().unwrap();
    stage_plain_dir(
        dir_a.path(),
        r#"
module bare_svc_wrap;
    plain_svc_comp bsc();
endmodule

(* rt_spec = "rt1047.r3_rack.v1" *)
module sep_bare_rack;
    wire rw0, rw1, rw2, rw3, rw4, rw5;
    r3_nv_sw rs0(.p0(rw0), .p1(rw2), .p2(rw4));
    r3_nv_sw rs1(.p0(rw1), .p1(rw3), .p2(rw5));
    r3_nv_link rk0(.a(rw0), .b(rw1));
    r3_nv_link rk1(.a(rw2), .b(rw3));
    r3_nv_link rk2(.a(rw4), .b(rw5));
    plain_svc_comp sc();
    bare_svc_wrap wrap();
endmodule

module design;
    wire ha, hb;
    r3_host h0(.nic(ha));
    r3_host h1(.nic(hb));
    r3_cable c0(.a(ha), .b(hb));
    sep_bare_rack r();
endmodule
"#,
    );
    verify_design(dir_a.path(), 2, &["r"], &|cx| {
        assert!(cx.counters()["OwnerIslands"].computes >= 1);
    });
    drop(dir_a);

    // Scenario (b): parameterized `rack` (`MEM_BW=1000` vs `2000`) sharing `InternalClass`
    // (`InternalTopology` fallback) with distinct capacities preserved on SQLite replay.
    let dir_b = tempfile::tempdir().unwrap();
    stage_plain_dir(
        dir_b.path(),
        r#"
(* rt_spec = "rt1047.r3_rack.v1" *)
module param_svc_rack #(parameter integer MEM_BW = 1000);
    wire rw0, rw1, rw2, rw3, rw4, rw5;
    r3_nv_sw rs0(.p0(rw0), .p1(rw2), .p2(rw4));
    r3_nv_sw rs1(.p0(rw1), .p1(rw3), .p2(rw5));
    r3_nv_link rk0(.a(rw0), .b(rw1));
    r3_nv_link rk1(.a(rw2), .b(rw3));
    r3_nv_link rk2(.a(rw4), .b(rw5));
    param_svc_comp #(.MEM_BW(MEM_BW)) sc();
endmodule

module design;
    wire ha, hb;
    r3_host h0(.nic(ha));
    r3_host h1(.nic(hb));
    r3_cable c0(.a(ha), .b(hb));
    param_svc_rack #(.MEM_BW(1000)) rk_1000();
    param_svc_rack #(.MEM_BW(2000)) rk_2000();
endmodule
"#,
    );
    let replayed_b = verify_design(dir_b.path(), 2, &["rk_1000", "rk_2000"], &|cx_b| {
        let resolve_term = |path: &str| {
            let resolved = fabric_engine::build::constraints::resolve(cx_b, path)
                .unwrap()
                .unwrap();
            let &(p, c) = resolved.chain.last().unwrap();
            cx_b.ids().child(p, c)
        };
        assert_eq!(
            cx_b.internal_class(resolve_term("rk_1000")),
            cx_b.internal_class(resolve_term("rk_2000"))
        );
        assert!(cx_b.counters()["InternalTopology"].computes >= 1);
        let _ = cx_b.get::<InternalTopology>(cx_b.internal_class(resolve_term("rk_1000")));
    });
    let cap_of = |owner: &str| -> Option<u64> {
        replayed_b
            .internal_topology
            .as_ref()
            .unwrap()
            .instances
            .iter()
            .find(|i| i.owner_path == owner)
            .unwrap()
            .topology
            .resources[0]
            .capacity_bytes_per_second
    };
    assert_eq!(cap_of("rk_1000/sc"), Some(1000));
    assert_eq!(cap_of("rk_2000/sc"), Some(2000));
    drop(dir_b);

    // Scenario (c): `rack` with `svc_sw` (switch owning `service_resources` + `service_link`,
    // verified end-to-end with SQLite replay) + coupled `portful_island_svc_comp` coupled via
    // `jtag_link` (verified on `term_lower` + `unit_parts` + `design_rows` + `expand_rows`).
    let dir_c1 = tempfile::tempdir().unwrap();
    stage_plain_dir(
        dir_c1.path(),
        r#"
(* rt_spec = "rt1047.r3_rack.v1" *)
module sw_svc_rack;
    wire sw_p0, sw_p1, sw_p2, nv_p0, nv_p1, nv_p2;
    svc_sw s0(.p0(sw_p0), .p1(sw_p1), .p2(sw_p2));
    r3_nv_sw p_nv(.p0(nv_p0), .p1(nv_p1), .p2(nv_p2));
    r3_nv_link lk0(.a(sw_p0), .b(nv_p0));
    r3_nv_link lk1(.a(sw_p1), .b(nv_p1));
    r3_nv_link lk2(.a(sw_p2), .b(nv_p2));
    plain_svc_comp sc();
endmodule

module design;
    wire ha, hb;
    r3_host h0(.nic(ha));
    r3_host h1(.nic(hb));
    r3_cable c0(.a(ha), .b(hb));
    sw_svc_rack r();
endmodule
"#,
    );
    verify_design(dir_c1.path(), 2, &["r"], &|_| {});
    drop(dir_c1);

    let dir_c2 = tempfile::tempdir().unwrap();
    stage_plain_dir(
        dir_c2.path(),
        r#"
(* rt_spec = "rt1047.r3_rack.v1" *)
module coupled_svc_rack;
    wire c_p0, c_peer;
    portful_island_svc_comp coupled_sc(.p0(c_p0));
    r3_ep ep_c(.p0(c_peer));
    r3_jtag_link jl_c(.a(c_p0), .b(c_peer));
    plain_svc_comp sc();
endmodule

module design;
    wire ha, hb;
    r3_host h0(.nic(ha));
    r3_host h1(.nic(hb));
    r3_cable c0(.a(ha), .b(hb));
    coupled_svc_rack r();
endmodule
"#,
    );
    {
        let design_c2 = dir_c2.path().join("design.json");
        let indep_c2 = compile_archived_in(&design_c2, Default::default()).unwrap();
        let built_c2 = build(&design_c2).unwrap();
        let cx_c2 = built_c2.cx();
        let model_c2 = term_lower(&cx_c2).unwrap();
        board_check::check(&cx_c2).unwrap();
        let parts_c2 = unit_parts(&cx_c2, &model_c2)
            .unwrap()
            .expect("coupled_svc_rack unit_parts must succeed");
        let r_term = {
            let resolved = fabric_engine::build::constraints::resolve(&cx_c2, "r")
                .unwrap()
                .unwrap();
            let &(p, c) = resolved.chain.last().unwrap();
            cx_c2.ids().child(p, c)
        };
        let r_unit = parts_c2.units.iter().find(|u| u.term == r_term).unwrap();
        let mut placed_c2: Vec<_> = r_unit
            .islands
            .iter()
            .map(|island| {
                let mut placed = island.clone();
                for sw in &mut placed.switch_nodes {
                    *sw = if sw.is_empty() {
                        "r".to_owned()
                    } else {
                        format!("r/{sw}")
                    };
                }
                for bridge in &mut placed.bridges {
                    *bridge = bridge.replacen(&r_unit.at, "r", 1);
                }
                placed
            })
            .collect();
        placed_c2.sort_by_key(|i| {
            (
                i.vertices,
                i.terminals,
                i.forwarding,
                i.internal_links,
                i.switching,
                i.switch_nodes.clone(),
                i.bridges.clone(),
            )
        });
        let mut expected_c2 = universe_islands(&indep_c2.fabric, "", "expected c2")
            .unwrap()
            .unwrap();
        expected_c2.islands.sort_by_key(|i| {
            (
                i.vertices,
                i.terminals,
                i.forwarding,
                i.internal_links,
                i.switching,
                i.switch_nodes.clone(),
                i.bridges.clone(),
            )
        });
        assert_eq!(
            placed_c2
                .iter()
                .filter(|i| !i.switching && i.vertices == 2 && i.internal_links == 1)
                .count(),
            2
        );
        assert_eq!(placed_c2, expected_c2.islands);
        let rows_c2 = design_rows(&cx_c2, &model_c2).unwrap();
        let expected_rows_c2 = flat_rows(&indep_c2.fabric).unwrap();
        for ((id, actual), expected_id) in word_rows(&rows_c2).into_iter().zip(ROW_IDS) {
            assert_eq!(id, expected_id);
            let actual = actual.unwrap();
            let diff = row_differences(expected_rows_c2.get(id), actual.as_ref());
            assert!(diff.is_empty(), "{id}: {diff:?}");
        }
        assert_eq!(
            serde_json::to_value(expand_rows(&model_c2).unwrap().internal_topology).unwrap(),
            serde_json::to_value(&indep_c2.fabric.internal_topology).unwrap()
        );
        // Defect C: `coupled_sc/p0` (`logical_index: None`) must emit `tg_vertex` + `tg_internal_link`
        // and verify cleanly through `physical::build_archive` / `open_archive` / `load_for_graph`.
        let _built_term_c2 = build_archived_terms(&design_c2).unwrap();
        let db_dir = tempfile::tempdir().unwrap();
        model_store::physical::build_archive(&design_c2, db_dir.path(), Default::default(), false)
            .unwrap();
        let (_, db_c2) = model_store::physical::open_archive(db_dir.path()).unwrap();
        let reopened_c2 = model_store::physical::load_for_graph(&db_c2).unwrap();
        assert!(
            fabric_engine::term_graph::internal::saved_internal_links_match(&reopened_c2).unwrap()
        );
        fabric_engine::term_graph::hold_to_derivation(&reopened_c2).unwrap();
        assert!(
            reopened_c2
                .graph
                .packed("tg_name")
                .iter()
                .any(|r| r.text("kind").unwrap() == "vertex"
                    && r.text("name").unwrap() == "coupled_sc/p0"),
            "coupled_sc/p0 vertex missing from tg_name"
        );
        assert!(
            reopened_c2.graph.packed("tg_internal_link").len() > 0,
            "tg_internal_link rows missing in coupled_svc_rack"
        );
    }
    drop(dir_c2);

    // Scenario (d): variant `probe_rack` falling back via `ContextOwnerIslands == None` ->
    // `ContextTopologies` with `plain_svc_comp` inside.
    let dir_d = tempfile::tempdir().unwrap();
    stage_inherited_trace_contacts(dir_d.path(), false);
    let mut extra_specs_d = Vec::new();
    stage_common_specs(&mut extra_specs_d);
    let pkg_specs_d: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir_d.path().join("package.json")).unwrap()).unwrap();
    let mut board_specs_d: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir_d.path().join("board.json")).unwrap()).unwrap();
    board_specs_d["components"][0]["containment"]["allowed_parents"] =
        serde_json::json!(["computer", "rack"]);
    std::fs::write(dir_d.path().join("board.json"), board_specs_d.to_string()).unwrap();
    let jtag_var_mode = pkg_specs_d["components"][0]["modes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|mode| mode["id"] == "jtag")
        .unwrap()
        .clone();
    extra_specs_d.extend([
        serde_json::json!({
            "id": "rt1047.r3_var_pkg.v1",
            "revision": "1",
            "kind": "component",
            "package": {"footprint": "BGA"},
            "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
            "interfaces": {
                "tck": iface("tck"),
                "tms": iface("tms"),
                "tdi": iface("tdi")
            },
            "terminals": [
                {"id": "tck", "modes": ["jtag"]},
                {"id": "tms", "modes": ["jtag"]},
                {"id": "tdi", "modes": ["jtag"]}
            ],
            "modes": [jtag_var_mode.clone()]
        }),
        serde_json::json!({
            "id": "rt1047.r3_var_board.v1",
            "revision": "1",
            "kind": "board",
            "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
            "interfaces": {
                "tck": iface("tck"),
                "tms": iface("tms"),
                "link_peer": iface("link_peer")
            },
            "terminals": [
                {
                    "id": "tck",
                    "modes": ["jtag"],
                    "export": {"instance": ["pkg"], "interface": "tck", "bit": 0}
                },
                {
                    "id": "tms",
                    "modes": ["jtag"],
                    "export": {"instance": ["pkg"], "interface": "tms", "bit": 0}
                },
                {
                    "id": "link_peer",
                    "modes": ["jtag"],
                    "export": {"instance": ["trace"], "interface": "b", "bit": 0}
                }
            ],
            "modes": [jtag_var_mode.clone()],
            "containment": {
                "allowed_parents": ["computer", "rack"],
                "allowed_children": ["component", "internal_link"]
            }
        }),
        serde_json::json!({
            "id": "rt1047.r3_sub_node.v1",
            "revision": "1",
            "kind": "computer",
            "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
            "interfaces": {},
            "terminals": [],
            "modes": []
        }),
        serde_json::json!({
            "id": "rt1047.r3_inner_node.v1",
            "revision": "1",
            "kind": "computer",
            "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
            "interfaces": {"p0": iface("p0")},
            "terminals": [{
                "id": "p0",
                "modes": ["jtag"],
                "export": {"instance": ["ep"], "interface": "p0", "bit": 0}
            }],
            "modes": [jtag_var_mode]
        }),
        serde_json::json!({
            "id": "rt1047.r3_probe_rack.v1",
            "revision": "1",
            "kind": "rack",
            "source": {"title": "Fixture", "reference": "rt1047", "revision": "1"},
            "interfaces": {},
            "terminals": [],
            "modes": [],
            "containment": {
                "allowed_parents": [],
                "allowed_children": ["board", "computer", "switch", "cable", "internal_link", "component"]
            }
        }),
    ]);
    std::fs::write(
        dir_d.path().join("extra_specs.json"),
        serde_json::json!({
            "format": "computwin.specifications.v1",
            "components": extra_specs_d
        })
        .to_string(),
    )
    .unwrap();
    let mut manifest_d: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir_d.path().join("design.json")).unwrap()).unwrap();
    manifest_d["specifications"]
        .as_array_mut()
        .unwrap()
        .push("extra_specs.json".into());
    manifest_d["constraints"] = serde_json::json!(["constraints.tcl"]);
    std::fs::write(dir_d.path().join("design.json"), manifest_d.to_string()).unwrap();
    std::fs::write(
        dir_d.path().join("constraints.tcl"),
        "current_block probe_svc_rack {\n\
         create_network_domain pr_data\n\
         set_property RT_REACHABILITY_TERMINALS [list [get_pins h0/nic] [get_pins h1/nic]] [get_domains pr_data]\n\
         set_property RT_MAX_HOP_COUNT 20 [get_domains pr_data]\n\
         set_property RT_MAX_LATENCY_PS 1000000 [get_domains pr_data]\n\
         set_property RT_NO_CONNECT true [list [get_pins b0/pkg/tms] [get_pins b1/pkg/tck]]\n\
         }\n",
    )
    .unwrap();
    let src_d = std::fs::read_to_string(dir_d.path().join("design.v")).unwrap();
    let (prefix_d, design_body_d) = src_d.rsplit_once("module design;").unwrap();
    let design_body_d =
        design_body_d.replacen("endmodule", "    probe_svc_rack pr();\nendmodule", 1);
    std::fs::write(
        dir_d.path().join("design.v"),
        format!(
            "{prefix_d}\n{common_modules}
(* blackbox, rt_spec = \"rt1047.r3_var_pkg.v1\" *) module r3_var_pkg(inout wire tck, tms, tdi); endmodule
(* blackbox, rt_spec = \"rt1047.r3_sub_node.v1\" *) module r3_sub_node(); endmodule
(* rt_spec = \"rt1047.r3_var_board.v1\" *)
module r3_var_board(inout wire tck, tms, link_peer);
    wire tdi_w;
    st_trace_jtag trace(.a(tdi_w), .b(link_peer));
    r3_var_pkg pkg(.tck(tck), .tms(tms), .tdi(tdi_w));
endmodule
(* rt_spec = \"rt1047.r3_inner_node.v1\" *)
module r3_inner_node(inout wire p0);
    r3_ep ep(.p0(p0));
    r3_sub_node sub();
endmodule
(* rt_spec = \"rt1047.r3_probe_rack.v1\" *)
module probe_svc_rack;
    wire rw0, rw1, rw2, rw3, rw4, rw5, inner_w;
    wire ha, hb;
    wire [1:0] vtck, vtms;
    r3_nv_sw rs0(.p0(rw0), .p1(rw2), .p2(rw4));
    r3_nv_sw rs1(.p0(rw1), .p1(rw3), .p2(rw5));
    r3_nv_link rk0(.a(rw0), .b(rw1));
    r3_nv_link rk1(.a(rw2), .b(rw3));
    r3_nv_link rk2(.a(rw4), .b(rw5));
    r3_inner_node inner(.p0(inner_w));
    plain_svc_comp sc();
    r3_var_board b0(.tck(vtck[0]), .tms(vtms[0]), .link_peer(vtck[0]));
    r3_var_board b1(.tck(vtck[1]), .tms(vtms[1]), .link_peer(vtms[1]));
    r3_host h0(.nic(ha));
    r3_host h1(.nic(hb));
    r3_cable c0(.a(ha), .b(hb));
endmodule
module design;{design_body_d}"
        ),
    )
    .unwrap();
    verify_design(dir_d.path(), 3, &["first", "later", "pr"], &|cx_d| {
        assert!(cx_d.counters()["ContextOwnerIslands"].computes >= 1);
        assert!(cx_d.counters()["ContextTopologies"].computes >= 1);
        let pr_term_d = {
            let resolved = fabric_engine::build::constraints::resolve(cx_d, "pr")
                .unwrap()
                .unwrap();
            let &(p, c) = resolved.chain.last().unwrap();
            cx_d.ids().child(p, c)
        };
        let _ = cx_d.get::<ContextTopologies>(pr_term_d).unwrap();
    });
    drop(dir_d);

    // Scenario (e): multi-tier `multi_tier_sep_rack` with `island_svc_comp` (`owned.len() == 3`)
    // + `portful_island_svc_comp` (`owned.len() == 3`) falling back via `separated_islands == None`
    // -> `InternalTopology`.
    let dir_e = tempfile::tempdir().unwrap();
    stage_plain_dir(
        dir_e.path(),
        r#"
(* rt_spec = "rt1047.r3_rack.v1" *)
module multi_tier_sep_rack;
    wire rw0, rw1, rw2, rw3, rw4, rw5, w_p0;
    r3_nv_sw rs0(.p0(rw0), .p1(rw2), .p2(rw4));
    r3_nv_sw rs1(.p0(rw1), .p1(rw3), .p2(rw5));
    r3_nv_link rk0(.a(rw0), .b(rw1));
    r3_nv_link rk1(.a(rw2), .b(rw3));
    r3_nv_link rk2(.a(rw4), .b(rw5));
    island_svc_comp isc();
    portful_island_svc_comp pisc(.p0(w_p0));
endmodule

module design;
    wire ha, hb;
    r3_host h0(.nic(ha));
    r3_host h1(.nic(hb));
    r3_cable c0(.a(ha), .b(hb));
    multi_tier_sep_rack r();
endmodule
"#,
    );
    verify_design(dir_e.path(), 2, &["r"], &|cx_e| {
        assert!(cx_e.counters()["InternalTopology"].computes >= 1);
    });
    drop(dir_e);
}
