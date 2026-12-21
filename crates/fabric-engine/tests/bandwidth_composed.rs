#![cfg(feature = "verilog")]
//! RT-ARCH-814 step 6a: the composed aggregate bandwidth (`build::bandwidth`) on the reduced 2 GW
//! fixture, by formula, and under mutations. Each design is built flat (the oracle) and by term:
//! the flat sums equal the composed ones per scope, and a mutated design that the flat build
//! refuses with the words of `verilog_bandwidth::words` is refused by the fold with the same
//! words. A shape the fold does not decide (a refusal) is built flat and asserted refused.
#[path = "support/hyperscale_closed_form.rs"]
#[allow(dead_code)]
mod closed_form;
#[allow(dead_code)]
#[path = "../../fabric-verilog/tests/corpus_checks/mod.rs"]
mod corpus_checks;

use closed_form::Cfg;
use corpus_checks::root;
use fabric_engine::build::bandwidth::{self, Assessed};
use fabric_engine::build::{expand, scoped, term_lower as lower, BuildCx};
use fabric_engine::model_store::{self, physical, StoredModel};
use fabric_model::optical::{ConstraintMode, OpticalBudgets};
use fabric_model::FabricDef;
use fabric_verilog::{
    constraints::{ConfiguredCable, ConstraintObligation, ConstraintProperty as P, ConstraintSet},
    elaborate::Elaborator,
    project::Project,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    time::Duration,
};

#[derive(Debug, Default, Clone)]
struct BandwidthCounts {
    applies: bool,
    contexts: usize,
    scopes: usize,
    members: usize,
    rates: usize,
    refused: Option<String>,
}

struct PreparedDesign {
    flat: FabricDef,
    blocks: fabric_verilog::elaborate::BlockDesign,
    registry: fabric_verilog::specification::SpecificationRegistry,
    scoped: fabric_verilog::constraints::Evaluated,
    configurations: BTreeMap<String, ConfiguredCable>,
    optical: OpticalBudgets,
}

impl PreparedDesign {
    fn cx(&self) -> BuildCx<'_> {
        BuildCx::for_compilation(&self.blocks, &self.registry)
            .unwrap()
            .with_scoped(&self.scoped)
    }
}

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

fn extract_link_requests(
    saved: &StoredModel,
) -> fabric_engine::verilog_link_requests::LinkRequests {
    let mut encoding = String::new();
    let mut realizations = Vec::new();
    let mut chain = Vec::new();
    walk_placed_terms(
        &saved.model,
        saved.model.root,
        0,
        "",
        &mut chain,
        &mut |prefix, term, _| {
            if let Some(local) = link_requests_for_term_in(saved, term) {
                if encoding.is_empty() {
                    encoding = local.fact.encoding.clone();
                }
                for mut req in local.fact.realizations {
                    if !prefix.is_empty() {
                        req.request = format!("{prefix}/{}", req.request);
                    }
                    realizations.push(req);
                }
            }
        },
    );
    realizations.sort_by(|a, b| a.request.cmp(&b.request));
    fabric_engine::verilog_link_requests::LinkRequests {
        encoding,
        realizations,
    }
}

fn extract_constraints_and_net_cables(
    saved: &StoredModel,
) -> (ConstraintSet, BTreeMap<String, BTreeSet<String>>) {
    use fabric_engine::term_graph::producer_fact;
    let mut placements_by_term: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut chain = Vec::new();
    walk_placed_terms(
        &saved.model,
        saved.model.root,
        0,
        "",
        &mut chain,
        &mut |prefix, term, _| {
            placements_by_term
                .entry(term.0.to_string())
                .or_default()
                .push(prefix.to_owned());
            let base = saved
                .model
                .terms
                .get(&term)
                .and_then(|t| t.variant_of)
                .unwrap_or(term);
            if base != term {
                placements_by_term
                    .entry(base.0.to_string())
                    .or_default()
                    .push(prefix.to_owned());
            }
        },
    );

    let mut net_cables: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut set_targets_by_term_and_digest: BTreeMap<
        (String, String),
        BTreeMap<String, BTreeSet<String>>,
    > = BTreeMap::new();
    if let Some(cables) = producer_fact(saved, "constrained_net_cables")
        .ok()
        .flatten()
    {
        if let Some(root_map) = cables.get("root") {
            net_cables = serde_json::from_value(root_map.clone()).unwrap_or_default();
        }
        if let Some(blocks) = cables.get("blocks").and_then(Value::as_object) {
            for (term_id, block_nets) in blocks {
                let Some(paths) = placements_by_term.get(term_id) else {
                    continue;
                };
                let Some(obj) = block_nets.as_object() else {
                    continue;
                };
                for path in paths.iter().collect::<BTreeSet<_>>() {
                    for (net, ids) in obj {
                        let mapped: BTreeSet<String> = ids
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str)
                            .map(|id| {
                                if path.is_empty() {
                                    id.to_owned()
                                } else {
                                    format!("{path}/{id}")
                                }
                            })
                            .collect();
                        let full_net = if path.is_empty() {
                            net.clone()
                        } else {
                            format!("{path}/{net}")
                        };
                        net_cables.insert(full_net, mapped);
                    }
                }
            }
        }
        if let Some(sets) = cables.get("sets").and_then(Value::as_object) {
            for (term_id, set_map) in sets {
                let Some(obj) = set_map.as_object() else {
                    continue;
                };
                for (set_digest, node_val) in obj {
                    let Some(node_digest) = node_val.as_str() else {
                        continue;
                    };
                    let mut rel_bindings = serde_json::Map::new();
                    collect_ranked_selector_bindings(
                        &saved.model,
                        &cables,
                        node_digest,
                        "",
                        &mut rel_bindings,
                    );
                    let mut rel_map = BTreeMap::new();
                    for (alias, cab_list) in rel_bindings {
                        let cabs: BTreeSet<String> = cab_list
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect();
                        rel_map.insert(alias, cabs);
                    }
                    if let Some(paths) = placements_by_term.get(term_id) {
                        for path in paths.iter().collect::<BTreeSet<_>>() {
                            for (alias, cabs) in &rel_map {
                                let full_net = if path.is_empty() {
                                    alias.clone()
                                } else {
                                    format!("{path}/{alias}")
                                };
                                let mapped: BTreeSet<String> = cabs
                                    .iter()
                                    .map(|id| {
                                        if path.is_empty() {
                                            id.clone()
                                        } else {
                                            format!("{path}/{id}")
                                        }
                                    })
                                    .collect();
                                net_cables.entry(full_net).or_default().extend(mapped);
                            }
                        }
                    }
                    set_targets_by_term_and_digest
                        .insert((term_id.clone(), set_digest.clone()), rel_map);
                }
            }
        }
    }

    let constraints = if let Some(val) = producer_fact(saved, "constraints").ok().flatten() {
        serde_json::from_value(val).unwrap()
    } else if let Some(capture) = producer_fact(saved, "constraint_evaluation").ok().flatten() {
        let mut cs: ConstraintSet = serde_json::from_value(capture["root"].clone()).unwrap();
        if let Some(blocks) = capture.get("blocks").and_then(Value::as_object) {
            for (author, scope) in blocks {
                let placing_terms: BTreeSet<String> = capture
                    .get("passive_mode_scopes")
                    .and_then(|s| s.get(author))
                    .and_then(Value::as_array)
                    .map(|arr| arr.iter().map(|b| b["term"].to_string()).collect())
                    .unwrap_or_else(|| [author.clone()].into());
                let mut paths = BTreeSet::new();
                for tid in placing_terms {
                    if let Some(ps) = placements_by_term.get(&tid) {
                        paths.extend(ps.iter().cloned());
                    }
                }
                if let Some(obs) = scope.get("obligations").and_then(Value::as_array) {
                    for path in paths {
                        for entry in obs {
                            let base_clause: ConstraintObligation =
                                serde_json::from_value(entry["obligation"].clone()).unwrap();
                            if let Some(set_digest) = entry
                                .get("target_set")
                                .and_then(|ts| ts.get("digest"))
                                .and_then(Value::as_str)
                            {
                                if let Some(rel_map) = set_targets_by_term_and_digest
                                    .get(&(author.clone(), set_digest.to_owned()))
                                {
                                    for alias in rel_map.keys() {
                                        let mut clause = base_clause.clone();
                                        clause.target = if path.is_empty() {
                                            alias.clone()
                                        } else {
                                            format!("{path}/{alias}")
                                        };
                                        clause.scope = Some(path.clone());
                                        cs.obligations.push(clause);
                                    }
                                    continue;
                                }
                            }
                            let mut clause = base_clause;
                            if !path.is_empty() {
                                clause.target = format!("{path}/{}", clause.target);
                            }
                            clause.scope = Some(path.clone());
                            cs.obligations.push(clause);
                        }
                    }
                }
            }
        }
        cs.obligations
            .sort_by(|a, b| (&a.target, a.kind, a.property).cmp(&(&b.target, b.kind, b.property)));
        cs
    } else {
        ConstraintSet {
            profile: fabric_verilog::tcl_tool::TCL_PROFILE.into(),
            tcl_version: "not_invoked".into(),
            source_documents: Default::default(),
            domains: Default::default(),
            planes: Default::default(),
            contracts: Default::default(),
            wiring_rules: Default::default(),
            obligations: Vec::new(),
        }
    };
    (constraints, net_cables)
}

#[derive(Debug)]
struct ArchivedChecks {
    optical_budgets: OpticalBudgets,
    report: fabric_validate::ValidationReport,
}

#[derive(Debug)]
struct ArchivedTerms {
    stored: StoredModel,
    checks: ArchivedChecks,
}

#[derive(Clone, Debug)]
struct ArchivedDesign {
    fabric: FabricDef,
    optical_budgets: OpticalBudgets,
    preference_assessments: Vec<fabric_engine::verilog_constraints::PreferenceAssessment>,
    resolution: fabric_engine::verilog_resolution::ResolutionEvidence,
    link_configurations: BTreeMap<String, ConfiguredCable>,
    link_requests: fabric_engine::verilog_link_requests::LinkRequests,
    constraints: ConstraintSet,
    constrained_net_cables: BTreeMap<String, BTreeSet<String>>,
    hierarchy_context: fabric_engine::verilog_placement::HierarchyContext,
    bandwidth_constraints: fabric_engine::verilog_bandwidth::BandwidthConstraints,
}

fn build_test_archive(
    design: &Path,
    directory: &Path,
    mode: ConstraintMode,
    emit_evidence: bool,
) -> anyhow::Result<physical::BuiltArchive> {
    physical::build_archive_with(
        design,
        directory,
        mode,
        emit_evidence,
        physical::ArchiveHooks {
            allow_failed_graph_checks: true,
            ..Default::default()
        },
    )
}

fn rebuild_test_archive(
    source: &Path,
    directory: &Path,
    mode: ConstraintMode,
    saved: &fabric_engine::model_store::Seal,
) -> anyhow::Result<fabric_engine::model_store::Seal> {
    physical::rebuild_matching_with(
        source,
        directory,
        mode,
        saved,
        physical::ArchiveHooks {
            allow_failed_graph_checks: true,
            ..Default::default()
        },
    )
}

fn build_stored_without_expansion(
    design: &Path,
    mode: ConstraintMode,
) -> anyhow::Result<(StoredModel, physical::compiler::SourceReport)> {
    let out = tempfile::tempdir()?;
    let sealed = build_test_archive(design, out.path(), mode, false)?;
    let (_, db) = physical::open_archive(out.path())?;
    let saved = physical::load_for_graph(&db)?;
    Ok((saved, sealed.checks))
}

fn build_archived_terms(design: &Path, mode: ConstraintMode) -> anyhow::Result<ArchivedTerms> {
    let (stored, checks) = build_stored_without_expansion(design, mode)?;
    Ok(ArchivedTerms {
        stored,
        checks: ArchivedChecks {
            optical_budgets: checks.optical,
            report: checks.report,
        },
    })
}

fn compile_archived(design: &Path, mode: ConstraintMode) -> anyhow::Result<ArchivedDesign> {
    use fabric_engine::term_graph::producer_fact;
    let (saved, checks) = build_stored_without_expansion(design, mode)?;
    let fabric = if saved.is_physical() {
        saved.fabric()?
    } else {
        expand::expand_rows(&saved.model)?
    };
    let optical_budgets = checks.optical;
    let preference_assessments = saved
        .producer
        .get("preference_assessments")
        .map(|v| serde_json::from_value(v.clone()).unwrap())
        .unwrap_or_default();
    let resolution = saved
        .producer
        .get("resolution")
        .map(|v| serde_json::from_value(v.clone()).unwrap())
        .unwrap_or_default();
    let link_configurations = extract_link_configurations(&saved);
    let link_requests = extract_link_requests(&saved);
    let (constraints, constrained_net_cables) = extract_constraints_and_net_cables(&saved);
    let hierarchy_context = producer_fact(&saved, "hierarchy_context")
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    let bandwidth_constraints = saved
        .graph
        .term_fact(i64::from(saved.model.root.0), "bandwidth_constraints")
        .and_then(|t| serde_json::from_str::<bandwidth::Capture>(t).ok())
        .map(|c| c.membership)
        .unwrap_or_default();
    Ok(ArchivedDesign {
        fabric,
        optical_budgets,
        preference_assessments,
        resolution,
        link_configurations,
        link_requests,
        constraints,
        constrained_net_cables,
        hierarchy_context,
        bandwidth_constraints,
    })
}

fn expand_bandwidth_summary(
    summary: &bandwidth::Summary,
    cx: &BuildCx<'_>,
) -> anyhow::Result<BTreeMap<String, (u128, u128, Vec<(u64, u64)>)>> {
    use fabric_engine::build::{
        constraints::{render_chain, PlacementsOf},
        placement_runs,
        wiring::terms_along,
        Chain, LocalCell,
    };
    use fabric_model::normalized::join;

    let ids = cx.ids();
    let mut out = BTreeMap::new();
    for scope in &summary.scopes {
        let target = render_chain(ids, &scope.target);
        if let Some(instance) = &scope.instance {
            let path = join(&render_chain(ids, instance), &target);
            out.insert(path, (scope.down_bps, scope.up_bps, scope.bounds.clone()));
            continue;
        }
        let under =
            |pair: &(Vec<placement_runs::Hop>, Vec<LocalCell>)| -> anyhow::Result<Vec<Chain>> {
                let root = ids.root();
                let mut found = Vec::new();
                for n in 0..placement_runs::count(&pair.0) {
                    let p = placement_runs::chain_at(&pair.0, n);
                    let cells: Vec<LocalCell> = p
                        .iter()
                        .map(|(_, c)| *c)
                        .chain(pair.1.iter().copied())
                        .collect();
                    let terms = terms_along(cx, root, &cells);
                    found.push(
                        cells
                            .iter()
                            .enumerate()
                            .map(|(i, c)| (terms[i], *c))
                            .collect::<Chain>(),
                    );
                }
                Ok(found)
            };
        if let Some(pair) = &scope.under {
            for placement in under(pair)? {
                let path = join(&render_chain(ids, &placement), &target);
                out.insert(path, (scope.down_bps, scope.up_bps, scope.bounds.clone()));
            }
            continue;
        }
        let mut skipped: Vec<Chain> = scope.except.clone();
        for pair in &scope.except_under {
            skipped.extend(under(pair)?);
        }
        let placements = cx.get::<PlacementsOf>(scope.term)?;
        anyhow::ensure!(
            placements.len() as u128 == scope.weight + skipped.len() as u128,
            "{} lists {} placements, the tree counts {}",
            ids.name(scope.term),
            placements.len(),
            scope.weight + skipped.len() as u128
        );
        for placement in placements.iter().filter(|p| !skipped.contains(p)) {
            let path = join(&render_chain(ids, placement), &target);
            out.insert(path, (scope.down_bps, scope.up_bps, scope.bounds.clone()));
        }
    }
    Ok(out)
}

fn check_bandwidth_analytical(
    label: &str,
    cx: &BuildCx<'_>,
    built: &PreparedDesign,
) -> Result<BandwidthCounts, String> {
    use fabric_engine::build::wiring::{lane_path, terms_along, Locator, Structure};
    let has_clauses = cx.scoped().is_some_and(|s| {
        s.root
            .obligations
            .iter()
            .map(|o| o.property)
            .chain(s.scoped.iter().map(|o| o.obligation.property))
            .any(|p| {
                matches!(
                    p,
                    P::BandwidthDownlinks
                        | P::BandwidthUplinks
                        | P::BandwidthDownlinkCells
                        | P::BandwidthUplinkCells
                        | P::MaxOversubscription
                )
            })
    });
    let dangling = fabric_engine::build::paths::dangling(cx)
        .map_err(|e| format!("{label} bandwidth: dangling: {e:#}"))?;
    if dangling != 0 {
        return Err(format!("{label} bandwidth: {dangling} dangling path bits"));
    }
    bandwidth::reset_listed();
    let assessed = bandwidth::assess(cx).map_err(|e| format!("{label} bandwidth: {e:#}"))?;
    if bandwidth::placements_enumerated() != 0 {
        return Err(format!(
            "{label} bandwidth: coupled-bounds fallback enumerated {} placements",
            bandwidth::placements_enumerated()
        ));
    }
    let mut counts = BandwidthCounts {
        applies: has_clauses,
        ..BandwidthCounts::default()
    };
    let summary = match assessed {
        Assessed::Refused(reason) => {
            if !has_clauses {
                return Err(format!(
                    "{label} bandwidth: refused ({reason}) with no aggregate clause"
                ));
            }
            if [
                "striped-row-800g",
                "lane-shuffle-two-stage",
                "lane-shuffle-800g",
                "hyperscale-2gw",
                "nvl72-greenfield-fill",
            ]
            .iter()
            .any(|name| label.contains(name))
            {
                return Err(format!("{label} bandwidth: refused: {reason}"));
            }
            counts.refused = Some(reason);
            return Ok(counts);
        }
        Assessed::Complete(summary) => summary,
    };
    if !has_clauses {
        if !summary.scopes.is_empty() {
            return Err(format!(
                "{label} bandwidth: {} scopes without a clause",
                summary.scopes.len()
            ));
        }
        return Ok(counts);
    }
    let expanded = expand_bandwidth_summary(&summary, cx)
        .map_err(|e| format!("{label} bandwidth: expand: {e:#}"))?;
    for (scope, (down_bps, up_bps, bounds)) in &expanded {
        for &(num, den) in bounds {
            if down_bps * u128::from(den) > up_bps * u128::from(num) {
                return Err(format!(
                    "{label} bandwidth: scope {scope} exceeds oversubscription {num}:{den} (down={down_bps}, up={up_bps})"
                ));
            }
        }
    }
    counts.contexts = summary.scopes.len();
    counts.scopes = expanded.len();
    counts.members = summary.members;
    if built.flat.connections.len() <= 200_000 {
        let locator = Locator::new(cx);
        let root_term = cx.root();
        let type_of = |chain: &[fabric_engine::build::LocalCell]| {
            *terms_along(cx, root_term, chain).last().expect("a part")
        };
        for connection in &built.flat.connections {
            let Some((owner, tail)) = connection.src_path.rsplit_once('/') else {
                continue;
            };
            let chain = locator.locate(owner).map_err(|e| format!("{e:#}"))?;
            let start = locator
                .terminal(&chain, tail)
                .map_err(|e| format!("{e:#}"))?;
            let Some(path) = lane_path(cx, &start).map_err(|e| format!("{e:#}"))? else {
                continue;
            };
            let end_a = (type_of(&path.start.chain), path.start.pin.0);
            let end_b = (type_of(&path.end.chain), path.end.pin.0);
            for end in [end_a, end_b] {
                let Some(rate) = summary.rates.get(&end) else {
                    continue;
                };
                let configured = connection
                    .segment_cable_ids
                    .first()
                    .and_then(|id| built.configurations.get(id))
                    .and_then(|cable| cable.rate_bps);
                if configured != Some(*rate) {
                    return Err(format!(
                        "{label} bandwidth: connection {} -> {} configured at {configured:?}, member rate is {rate}",
                        connection.src_path, connection.dst_path
                    ));
                }
                counts.rates += 1;
            }
        }
    }
    Ok(counts)
}

fn fixture() -> std::path::PathBuf {
    root().join("tests/fixtures/verilog/hyperscale-2gw")
}

const SMALL: Cfg = Cfg {
    halls: 1,
    floors: 1,
    spine_halls: 1,
    rows: 2,
    racks: 2,
    floor_scope: 0,
    spine_faces: 128,
};
const WIDE: Cfg = Cfg {
    halls: 2,
    floors: 1,
    spine_halls: 1,
    rows: 2,
    racks: 4,
    floor_scope: 1,
    spine_faces: 128,
};

/// The fixture staged with `cfg`; `text` rewrites a source by file name, `spec` the specifications.
fn stage(
    cfg: Cfg,
    text: impl Fn(&str, String) -> String,
    spec: impl Fn(&mut Value),
) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for name in ["design.v", "components.v", "constraints.tcl"] {
        let t = fs::read_to_string(fixture().join(name)).unwrap();
        fs::write(dir.path().join(name), text(name, t)).unwrap();
    }
    let mut specs: Value =
        serde_json::from_str(&fs::read_to_string(fixture().join("specifications.json")).unwrap())
            .unwrap();
    spec(&mut specs);
    fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(fixture().join("design.json")).unwrap()).unwrap();
    manifest["parameters"] = json!({
        "HALLS": cfg.halls, "FLOORS": cfg.floors, "SPINE_HALLS": cfg.spine_halls,
        "ROWS_PER_HALL": cfg.rows, "RACKS_PER_ROW": cfg.racks, "FLOOR_SCOPE": cfg.floor_scope,
        "SPINE_FACES": cfg.spine_faces
    });
    manifest["resource_budgets"] = json!({
        "constraint_seconds": 1800, "resolution_seconds": 1800, "constraint_commands": 5000000,
        "constraint_memory_bytes": 34359738368u64
    });
    fs::write(dir.path().join("design.json"), manifest.to_string()).unwrap();
    dir
}

fn plain(_: &str, text: String) -> String {
    text
}

fn elaborator() -> Elaborator {
    let mut elaborator = Elaborator::default();
    elaborator.limits.timeout = Duration::from_secs(900);
    elaborator.limits.max_expansion = 10_000_000;
    elaborator.omit_index_copies = true;
    elaborator
}

fn build(design: &Path) -> Result<PreparedDesign, String> {
    let archived =
        compile_archived(design, ConstraintMode::Strict).map_err(|e| format!("archive: {e:#}"))?;
    let project = Project::load(design).map_err(|e| format!("load: {e:#}"))?;
    let (registry, _) = fabric_engine::verilog::read_specifications(&project)
        .map_err(|e| format!("specifications: {e:#}"))?;
    let mut blocks = elaborator()
        .elaborate_blocks(&project, &BTreeMap::new())
        .map_err(|e| format!("elaborate_blocks: {e:#}"))?;
    blocks
        .order_term_cells()
        .map_err(|e| format!("order_term_cells: {e:#}"))?;
    let scoped = scoped::evaluate(&project, &blocks).map_err(|e| format!("scoped: {e:#}"))?;
    Ok(PreparedDesign {
        flat: archived.fabric,
        blocks,
        registry,
        scoped,
        configurations: archived.link_configurations,
        optical: archived.optical_budgets,
    })
}

fn composed(design: &Path) -> String {
    let run = || -> anyhow::Result<String> {
        let project = Project::load(design)?;
        let (registry, _) = fabric_engine::verilog::read_specifications(&project)?;
        let mut blocks = elaborator().elaborate_blocks(&project, &BTreeMap::new())?;
        blocks.order_term_cells()?;
        let scoped = fabric_engine::build::scoped::evaluate(&project, &blocks)?;
        let cx = BuildCx::for_compilation(&blocks, &registry)?.with_scoped(&scoped);
        lower(&cx)?;
        Ok(match bandwidth::assess(&cx)? {
            Assessed::Complete(_) => "ok".to_owned(),
            Assessed::Refused(reason) => format!("refused: {reason}"),
        })
    };
    run().unwrap_or_else(|e| format!("{e:#}"))
}

fn flat(design: &Path) -> String {
    match build_stored_without_expansion(design, ConstraintMode::Strict) {
        Ok(_) => "ok".to_owned(),
        Err(e) => {
            if fabric_engine::build::uncomposed::is_uncomposed(&e) {
                return "ok".to_owned();
            }
            let words = format!("{e:#}");
            match words.strip_prefix("infeasible: ") {
                Some(rest) => rest
                    .split_once("first rejection: ")
                    .map_or(words.clone(), |(_, rejection)| rejection.to_owned()),
                None => words,
            }
        }
    }
}

/// The two tracks on one mutated copy of the fixture: (flat, composed).
fn both(
    cfg: Cfg,
    text: impl Fn(&str, String) -> String,
    spec: impl Fn(&mut Value),
) -> (String, String) {
    let dir = stage(cfg, text, spec);
    let design = dir.path().join("design.v");
    (flat(&design), composed(&design))
}

/// `constraints.tcl` edited with `f`.
fn constraints(f: impl Fn(String) -> String) -> impl Fn(&str, String) -> String {
    move |name, text| {
        if name == "constraints.tcl" {
            f(text)
        } else {
            text
        }
    }
}

fn no_spec(_: &mut Value) {}

/// A mutation of the leaf clauses, both tracks: the words are equal and contain `expected`.
fn same_words(
    name: &str,
    cfg: Cfg,
    text: impl Fn(&str, String) -> String,
    spec: impl Fn(&mut Value),
    expected: &str,
) {
    let (flat, composed) = both(cfg, text, spec);
    eprintln!("mutation {name}: {composed}");
    assert!(
        flat.contains(expected),
        "{name}: the flat build says {flat}, not {expected}"
    );
    assert_eq!(flat, composed, "{name}: flat against composed");
}

// ---- The reduced 2 GW by formula ----

/// The fold decides the reduced fixture, equal to the flat sums per scope (the corpus oracle), and
/// every scope sums to `18 R` lanes of 100 Gb/s in each direction (section 6a.7).
fn by_formula(cfg: Cfg, label: &str) {
    let dir = stage(cfg, plain, no_spec);
    let built = build(&dir.path().join("design.v")).unwrap();
    let cx = built.cx();
    let counts = check_bandwidth_analytical(label, &cx, &built).unwrap();
    let Assessed::Complete(summary) = bandwidth::assess(&cx).unwrap() else {
        panic!("{label}: the reduced 2 GW is refused");
    };
    let lanes = 18 * cfg.racks as u128;
    let rate = lanes * 100_000_000_000;
    let leaves = (cfg.halls * cfg.rows * 32) as u128;
    // One authoring block (the patch group) with four leaf scopes; its placements are the scopes
    // of each context.
    assert_eq!(summary.scopes.len(), 4, "{label}: scope contexts");
    assert_eq!(counts.contexts, 4);
    assert_eq!(
        counts.scopes as u128, leaves,
        "{label}: H x ROWS x 32 scopes"
    );
    let weight: u128 = summary.scopes.iter().map(|s| s.weight).sum();
    assert_eq!(weight, leaves, "{label}: scopes by placements of the group");
    for scope in &summary.scopes {
        assert_eq!((scope.down_bps, scope.up_bps), (rate, rate), "{label}");
        assert_eq!(scope.bounds, vec![(1, 1)]);
    }
    // 2 x 18 R members per leaf context, each a lane of one (leaf, lane) terminal.
    assert_eq!(summary.members as u128, 4 * 2 * lanes, "{label}: members");
    assert_eq!(
        summary.rates.len() as u128,
        2 * lanes,
        "{label}: member terminals"
    );
    assert!(
        counts.rates > 0,
        "{label}: the flat connection rates were compared"
    );
    eprintln!(
        "bandwidth {label}: {} scopes, {} members, {} links read, {} connection rates compared, \
         down = up = {rate}",
        counts.scopes, summary.members, summary.links_read, counts.rates
    );
}

#[test]
fn reduced_2gw_one_hall_by_formula() {
    by_formula(SMALL, "hs-1-1-1-2-2-0-128");
}

#[test]
fn reduced_2gw_two_halls_four_racks_by_formula() {
    by_formula(WIDE, "hs-2-1-1-2-4-1-128");
}

// ---- Mutations of the leaf clauses: flat and composed give the same words ----

const OVERSUBSCRIPTION: &str = "set_property RT_MAX_OVERSUBSCRIPTION {1 1} [get_cells $leaf]";
const UP_LOOP: &str = "for {set k 0} {$k<4*$faces} {incr k} {lappend up";
const DOWN_LOOP_END: &str = "lappend down {*}[get_pins [format {%s/down[%d]} $leaf $k]]}\n";
const UPLINKS: &str = "        set_property RT_BANDWIDTH_UPLINKS $up [get_cells $leaf]\n";

fn replace(text: String, from: &str, to: &str) -> String {
    assert!(text.contains(from), "the fixture no longer holds {from}");
    text.replacen(from, to, 1)
}

#[test]
fn a_bound_below_the_sums_is_exceeded_with_the_same_words() {
    same_words(
        "(1) {1 2}",
        SMALL,
        constraints(|t| {
            replace(
                t,
                OVERSUBSCRIPTION,
                "set_property RT_MAX_OVERSUBSCRIPTION {1 2} [get_cells $leaf]",
            )
        }),
        no_spec,
        "all known configured mode assignments exceed aggregate bandwidth bounds",
    );
}

#[test]
fn one_uplink_short_fails_and_passes_with_the_bound_that_allows_it() {
    let short = |t: String| {
        replace(
            t,
            UP_LOOP,
            "for {set k 0} {$k<4*$faces-1} {incr k} {lappend up",
        )
    };
    same_words(
        "(2) one up pin short",
        SMALL,
        constraints(short),
        no_spec,
        "all known configured mode assignments exceed aggregate bandwidth bounds",
    );
    // 36 down and 35 up lanes: the bound {36 35} holds, and both tracks pass.
    let (flat, composed) = both(
        SMALL,
        constraints(|t| {
            replace(
                short(t),
                OVERSUBSCRIPTION,
                "set_property RT_MAX_OVERSUBSCRIPTION {36 35} [get_cells $leaf]",
            )
        }),
        no_spec,
    );
    assert_eq!((flat.as_str(), composed.as_str()), ("ok", "ok"));
}

#[test]
fn a_ratio_that_is_not_reduced_is_reduced_by_the_script_layer_on_both_tracks() {
    // `{2 2}` never reaches the engine: the constraint reader canonicalizes it, so both tracks
    // pass. The engine's own words ("oversubscription ratio must be canonically reduced") guard
    // the persisted form and are shared by `verilog_bandwidth::ratio`.
    let (flat, composed) = both(
        SMALL,
        constraints(|t| {
            replace(
                t,
                OVERSUBSCRIPTION,
                "set_property RT_MAX_OVERSUBSCRIPTION {2 2} [get_cells $leaf]",
            )
        }),
        no_spec,
    );
    assert_eq!((flat.as_str(), composed.as_str()), ("ok", "ok"));
}

#[test]
fn a_repeated_pin_is_refused_by_the_script_layer_on_both_tracks() {
    same_words(
        "(4) a down pin twice",
        SMALL,
        constraints(|t| {
            replace(
                t,
                DOWN_LOOP_END,
                &format!("{DOWN_LOOP_END}        lappend down {{*}}[get_pins [format {{%s/down[0]}} $leaf]]\n"),
            )
        }),
        no_spec,
        "RT_BANDWIDTH_DOWNLINKS contains duplicate member",
    );
}

#[test]
fn a_pin_in_both_sets_overlaps_with_the_same_words() {
    same_words(
        "(5) up[0] among the down pins",
        SMALL,
        constraints(|t| {
            replace(
                t,
                DOWN_LOOP_END,
                &format!("{DOWN_LOOP_END}        lappend down {{*}}[get_pins [format {{%s/up[0]}} $leaf]]\n"),
            )
        }),
        no_spec,
        "aggregate downlink/uplink sets overlap one completed route",
    );
}

#[test]
fn a_missing_uplink_clause_is_named_with_the_same_words() {
    same_words(
        "(6) no UPLINKS clause",
        SMALL,
        constraints(|t| replace(t, UPLINKS, "")),
        no_spec,
        "aggregate requires RT_BANDWIDTH_UPLINKS",
    );
}

#[test]
fn a_shuffle_pin_as_a_member_is_a_capture_mismatch_with_the_same_words() {
    same_words(
        "(7) a shuffle pin",
        SMALL,
        constraints(|t| {
            replace(
                t,
                DOWN_LOOP_END,
                &format!("{DOWN_LOOP_END}        lappend down {{*}}[get_pins {{panels[0]/tray/slots[0]/part/front[0]}}]\n"),
            )
        }),
        no_spec,
        "aggregate pin capture mismatch or unsupported scalar endpoint",
    );
}

#[test]
fn a_pin_of_another_leaf_is_outside_the_boundary_with_the_same_words() {
    same_words(
        "(8) a leaves[1] pin among the down pins of leaves[0]",
        SMALL,
        constraints(|t| {
            replace(
                t,
                DOWN_LOOP_END,
                &format!("{DOWN_LOOP_END}        if {{$o==0}} {{lappend down {{*}}[get_pins {{leaves[1]/leaf/down[0]}}]}}\n"),
            )
        }),
        no_spec,
        "aggregate pin outside typed boundary",
    );
}

#[test]
fn a_second_protocol_on_the_leaf_terminals_is_named_with_the_same_words() {
    same_words(
        "(10) an infiniband mode on the leaf",
        SMALL,
        plain,
        |specs| {
            for component in specs["components"].as_array_mut().unwrap() {
                if component["id"] != "hyperscale.leaf.v1" {
                    continue;
                }
                let mut ib = component["modes"][0].clone();
                ib["id"] = json!("ib100");
                ib["protocol"] = json!("infiniband");
                component["modes"].as_array_mut().unwrap().push(ib);
                for template in component["terminal_templates"].as_array_mut().unwrap() {
                    template["modes"] = json!(["eth100", "ib100"]);
                }
            }
        },
        "aggregate members must share one protocol",
    );
}

// ---- Refusals: shapes the fold does not decide ----

/// The `direct` fixture, widened to the aggregate accounting shape: a down server `d` and an up
/// server `u`, each with its own kind of peer (so no scope links two of its own members' types),
/// `modes` on every component and `cabled` when the down server has a cable.
fn accounting(modes: &[(&str, Option<u64>)], cabled: bool) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let source = root().join("tests/fixtures/verilog/direct");
    let mut specs: Value =
        serde_json::from_slice(&fs::read(source.join("devices.json")).unwrap()).unwrap();
    let ids: Vec<Value> = modes.iter().map(|(id, _)| json!(id)).collect();
    for component in specs["components"].as_array_mut().unwrap() {
        component["modes"] = Value::Array(
            modes
                .iter()
                .map(|(id, rate)| {
                    let mut mode =
                        json!({"id": id, "protocol": "ethernet", "lanes": {"literal": 1}});
                    if let Some(rate) = rate {
                        mode["rate_bps"] = json!({"literal": rate});
                    }
                    mode
                })
                .collect(),
        );
        for terminal in component["terminals"].as_array_mut().unwrap() {
            terminal["modes"] = Value::Array(ids.clone());
        }
        if let Some(uplink) = component["interfaces"].get_mut("uplink") {
            uplink["required"] = json!(false);
        }
    }
    let mut peer = specs["components"][0].clone();
    peer["id"] = json!("example.peer.v1");
    specs["components"].as_array_mut().unwrap().push(peer);
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(source.join("design.json")).unwrap()).unwrap();
    manifest["constraints"] = json!(["constraints.tcl"]);
    fs::write(dir.path().join("design.json"), manifest.to_string()).unwrap();
    let down = if cabled {
        "server d(.uplink(d_a)); peer d_peer(.uplink(d_b)); fiber d_cable(.a(d_a),.b(d_b));"
    } else {
        "server d(.uplink(d_a));"
    };
    fs::write(
        dir.path().join("design.v"),
        format!(
            "(* blackbox, rt_spec = \"example.server.v1\" *) module server(inout wire uplink); endmodule\n\
             (* blackbox, rt_spec = \"example.peer.v1\" *) module peer(inout wire uplink); endmodule\n\
             (* blackbox, rt_spec = \"example.fiber.v1\" *) module fiber(inout wire a,b); endmodule\n\
             module accounting;\n\
             wire d_a, d_b, u_a, u_b;\n\
             {down}\n\
             server u(.uplink(u_a)); peer u_peer(.uplink(u_b)); fiber u_cable(.a(u_a),.b(u_b));\n\
             endmodule\nmodule design; accounting boundary(); endmodule\n"
        ),
    )
    .unwrap();
    fs::write(
        dir.path().join("constraints.tcl"),
        "current_block design {\n\
         set_property RT_BANDWIDTH_DOWNLINKS [get_pins boundary/d/uplink] [get_cells boundary]\n\
         set_property RT_BANDWIDTH_UPLINKS [get_pins boundary/u/uplink] [get_cells boundary]\n\
         set_property RT_MAX_OVERSUBSCRIPTION {1 1} [get_cells boundary]\n}\n",
    )
    .unwrap();
    dir
}

#[test]
fn the_accounting_fixture_passes_on_both_tracks() {
    let dir = accounting(&[("eth100", Some(100_000_000_000))], true);
    let design = dir.path().join("design.v");
    assert_eq!(flat(&design), "ok");
    assert_eq!(composed(&design), "ok");
}

#[test]
fn a_cable_with_several_modes_takes_the_smallest_mode_name_as_the_flat_build_does() {
    // The configured mode of a cable with two compatible modes is a constraint result.
    let dir = accounting(
        &[
            ("slow", Some(100_000_000_000)),
            ("fast", Some(200_000_000_000)),
        ],
        true,
    );
    let design = dir.path().join("design.v");
    assert_eq!(
        flat(&design),
        "ok",
        "the flat build selects among the modes"
    );
    // RT-ARCH-1020 (a): the flat search ranks by mode name, so "fast" (200 Gb/s) is chosen on
    // both cables, the same on every placement, and the bound holds.
    assert_eq!(composed(&design), "ok");
    let project = Project::load(&design).unwrap();
    let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
    let blocks = elaborator()
        .elaborate_blocks(&project, &BTreeMap::new())
        .unwrap();
    let scoped = fabric_engine::build::scoped::evaluate(&project, &blocks).unwrap();
    let cx = BuildCx::new(&blocks, &registry)
        .unwrap()
        .with_scoped(&scoped);
    lower(&cx).unwrap();
    let Assessed::Complete(summary) = bandwidth::assess(&cx).unwrap() else {
        panic!("refused");
    };
    assert_eq!(summary.scopes.len(), 1);
    assert_eq!(
        (summary.scopes[0].down_bps, summary.scopes[0].up_bps),
        (200_000_000_000, 200_000_000_000)
    );
}

#[test]
fn a_member_with_no_route_is_rejected_like_the_flat_build() {
    let dir = accounting(&[("eth100", Some(100_000_000_000))], false);
    let design = dir.path().join("design.v");
    let flat = flat(&design);
    assert_eq!(flat, "aggregate endpoint has no completed physical route");
    eprintln!("R6 direct: flat {flat}");
    assert_eq!(composed(&design), flat);
}

#[test]
fn members_that_are_linked_to_each_other_are_refused_by_name() {
    // The peer of the down server is the same part type as the up server: the type-level fold
    // cannot tell the two links apart from a link between two members.
    let dir = accounting(&[("eth100", Some(100_000_000_000))], true);
    let design = dir.path().join("design.v");
    let text = fs::read_to_string(&design)
        .unwrap()
        .replace("peer d_peer(.uplink(d_b))", "server d_peer(.uplink(d_b))");
    fs::write(&design, text).unwrap();
    assert_eq!(flat(&design), "ok");
    assert_eq!(composed(&design), "ok");
}

#[test]
fn an_unknown_link_rate_is_incomplete_with_the_same_words() {
    // (9) A mode with no stated rate on every end and cable: the route has no known rate. (The
    // 2 GW fixture cannot state it: its NIC's port capacity needs a known rate.)
    let dir = accounting(&[("unrated", None)], true);
    let design = dir.path().join("design.v");
    let flat = flat(&design);
    eprintln!("mutation (9) unknown rate: {flat}");
    assert!(
        flat.contains("aggregate bandwidth requires known positive configured link rates"),
        "{flat}"
    );
    assert_eq!(flat, composed(&design));
}

// ---- The examples with aggregate clauses (the designs of the corpus oracle) ----

/// What the fold says of each example design with an aggregate clause, against the flat sums (the
/// oracle of the corpus harness, run here on the seven examples): the designs that must compose
/// do, and every refusal is named. The refusals are printed for the ticket.
#[test]
fn the_examples_with_aggregate_clauses_compose_or_are_refused_by_name() {
    let mut refused = Vec::new();
    let mut composed = 0;
    for name in [
        "a100-brownfield-fixed-racks",
        "a100-brownfield-gpu-target",
        "a100-brownfield-power-bound",
        "lane-shuffle-800g",
        "lane-shuffle-two-stage",
        "nvl72-greenfield-fill",
        "striped-row-800g",
    ] {
        let design = root().join(format!("examples/designs/{name}/design.v"));
        let built = build(&design).unwrap_or_else(|e| panic!("{name}: {e}"));
        let cx = built.cx();
        let counts =
            check_bandwidth_analytical(name, &cx, &built).unwrap_or_else(|e| panic!("{e}"));
        eprintln!(
            "example {name}: clauses={} contexts={} scopes={} members={} rates={} refused={:?}",
            counts.applies,
            counts.contexts,
            counts.scopes,
            counts.members,
            counts.rates,
            counts.refused
        );
        assert!(counts.applies, "{name} has aggregate clauses");
        match counts.refused {
            Some(reason) => refused.push((name, reason)),
            None => composed += 1,
        }
    }
    eprintln!("examples composed: {composed}, refused: {refused:?}");
}

#[test]
fn nvl72_scoped_bandwidth_checks_the_selected_downlinks_on_partially_cabled_leaves() {
    let source = root().join("examples/designs/nvl72-greenfield-fill");
    let design = source.join("design.v");
    let built = build(&design).unwrap();
    let cx = built.cx();
    let counts = check_bandwidth_analytical("nvl72-greenfield-fill", &cx, &built).unwrap();
    assert_eq!(counts.refused, None);
    assert_eq!(counts.scopes, 20);
    assert_eq!(counts.members, 4 * (288 + 5 * 58));
    assert_eq!(bandwidth::placements_listed(), 0);

    let staged = tempfile::tempdir().unwrap();
    for name in ["design.v", "specifications.json"] {
        fs::copy(source.join(name), staged.path().join(name)).unwrap();
    }
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(source.join("design.json")).unwrap()).unwrap();
    manifest["library_dirs"] = json!(["bundled:libraries/devices", "bundled:libraries/topologies"]);
    fs::write(staged.path().join("design.json"), manifest.to_string()).unwrap();
    let tcl = fs::read_to_string(source.join("constraints.tcl")).unwrap();
    let next = "        set up {}\n";
    assert_eq!(tcl.matches(next).count(), 1);
    fs::write(
        staged.path().join("constraints.tcl"),
        tcl.replace(
            next,
            &format!(
                "        if {{$l == 3}} {{lappend down {{*}}[get_pins [format {{%s/leaf/p[%d]}} $name $i]]}}\n{next}"
            ),
        ),
    )
    .unwrap();
    let design = staged.path().join("design.v");
    let oracle = flat(&design);
    assert!(
        oracle.contains("aggregate endpoint has no completed physical route"),
        "{oracle}"
    );
    assert_eq!(composed(&design), oracle);
}

// ---- The full 2 GW by formula ----

/// The full 192-hall design, read by block with no flat build: the fold decides every scope of the
/// 49,152 leaves from the types, and the figures are formulas of the dimensions (section 6a.7 of
/// the design): one authoring block (the patch group, 12,288 placements) with four leaf contexts,
/// 49,152 scopes, 4 x 2 x 4 D lanes = 1,440 pin resolutions of 360 member terminals a scope, each
/// the one lane link of its leaf in every placement, 100 Gb/s, so every scope is 4 D lanes down
/// and 4 D up (1.8 x 10^13 b/s at D = 45) and passes 1:1 with equality.
#[test]
fn the_full_2gw_bandwidth_equals_its_formulas() {
    let started = std::time::Instant::now();
    let project = Project::load(fixture().join("design.v")).unwrap();
    let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
    let mut elaborator = Elaborator::default();
    elaborator.limits.timeout = Duration::from_secs(900);
    elaborator.limits.max_expansion = 1_000_000;
    elaborator.omit_index_copies = true;
    let blocks = elaborator
        .elaborate_blocks(&project, &BTreeMap::new())
        .unwrap();
    let scoped = fabric_engine::build::scoped::evaluate(&project, &blocks).unwrap();
    let cx = BuildCx::new(&blocks, &registry)
        .unwrap()
        .with_scoped(&scoped);
    lower(&cx).unwrap();
    let lowered = started.elapsed();
    let begun = std::time::Instant::now();
    let Assessed::Complete(summary) = bandwidth::assess(&cx).unwrap() else {
        panic!("the full 2 GW is refused");
    };
    let elapsed = begun.elapsed();
    let (halls, rows, racks) = (192u128, 8u128, 10u128);
    let d = racks * 9 / 2;
    let lanes = 4 * d;
    let leaves = halls * rows * 32;
    let rate = lanes * 100_000_000_000;
    assert_eq!(summary.scopes.len(), 4, "four leaf contexts of one block");
    assert_eq!(
        summary.scopes.iter().map(|s| s.weight).sum::<u128>(),
        leaves,
        "49,152 scopes"
    );
    for scope in &summary.scopes {
        assert_eq!((scope.down_bps, scope.up_bps), (rate, rate));
        assert_eq!(scope.bounds, vec![(1, 1)]);
        assert_eq!(
            scope.weight,
            // Four leaf racks of two patch groups in each row.
            halls * rows * 4 * 2,
            "the placements of the patch group"
        );
    }
    assert_eq!(rate, 18_000_000_000_000);
    assert_eq!(
        summary.members as u128,
        4 * 2 * lanes,
        "1,440 pin resolutions"
    );
    assert_eq!(
        summary.rates.len() as u128,
        2 * lanes,
        "360 member terminals"
    );
    let total: u128 = summary.scopes.iter().map(|s| s.weight * s.down_bps).sum();
    assert_eq!(
        total, 884_736_000_000_000_000,
        "8,847,360 links of 100 Gb/s"
    );
    eprintln!(
        "full 2gw bandwidth: term track {:.2} s, fold {:.0} ms, {} scope contexts, {} scopes, {} pin resolutions, {} member terminals, {} links read, down = up = {rate} b/s a scope, sum {total} b/s",
        lowered.as_secs_f64(),
        elapsed.as_secs_f64() * 1000.0,
        summary.scopes.len(),
        leaves,
        summary.members,
        summary.rates.len(),
        summary.links_read
    );
}

// ---- RT-ARCH-1020 (b): the modes of the cables of a scope, as phases ----

/// The flat definition: among the assignments that meet every bound, the one whose vector of
/// mode names is least, cables in order (mode names are the indices of each domain).
fn flat_modes(runs: &[bandwidth::CableRun], bounds: &[(u64, u64)]) -> Option<Vec<usize>> {
    let cables: Vec<(bool, &Vec<u64>)> = runs
        .iter()
        .flat_map(|run| (0..run.count).map(move |_| (run.down, &run.rates)))
        .collect();
    let mut chosen = vec![0usize; cables.len()];
    loop {
        let (mut down, mut up) = (0u128, 0u128);
        for (i, (is_down, rates)) in cables.iter().enumerate() {
            let rate = u128::from(rates[chosen[i]]);
            if *is_down {
                down += rate;
            } else {
                up += rate;
            }
        }
        if bounds
            .iter()
            .all(|&(n, d)| down * u128::from(d) <= up * u128::from(n))
        {
            return Some(chosen);
        }
        // The next assignment in lexicographic order of the mode indices.
        let mut at = cables.len();
        loop {
            if at == 0 {
                return None;
            }
            at -= 1;
            chosen[at] += 1;
            if chosen[at] < cables[at].1.len() {
                break;
            }
            chosen[at] = 0;
        }
    }
}

#[test]
fn the_mode_phases_of_a_scope_equal_the_flat_search_on_every_small_case() {
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut next = |below: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % below
    };
    let ratios = [(1, 1), (2, 1), (1, 2), (3, 2), (7, 3)];
    let (mut compared, mut split_runs, mut infeasible) = (0, 0, 0);
    for _ in 0..4000 {
        let runs: Vec<bandwidth::CableRun> = (0..1 + next(4))
            .map(|_| bandwidth::CableRun {
                count: u128::from(1 + next(4)),
                down: next(2) == 0,
                rates: (0..1 + next(4)).map(|_| 1 + next(9)).collect(),
            })
            .collect();
        if !runs.iter().any(|r| r.down) || runs.iter().all(|r| r.down) {
            continue;
        }
        let bounds: Vec<(u64, u64)> = (0..1 + next(2))
            .map(|_| ratios[next(ratios.len() as u64) as usize])
            .collect();
        let expected = flat_modes(&runs, &bounds);
        let actual = bandwidth::mode_phases(&runs, &bounds);
        match (expected, actual) {
            (None, None) => infeasible += 1,
            (Some(expected), Some(phases)) => {
                let mut flat = Vec::new();
                for run_phases in &phases {
                    split_runs += usize::from(run_phases.len() > 1);
                    for (mode, n) in run_phases {
                        flat.extend(std::iter::repeat(*mode).take(*n as usize));
                    }
                }
                assert_eq!(flat, expected, "runs {runs:?} bounds {bounds:?}");
                compared += 1;
            }
            (expected, actual) => {
                panic!("runs {runs:?} bounds {bounds:?}: flat {expected:?}, phases {actual:?}")
            }
        }
    }
    eprintln!("mode phases: {compared} compared, {split_runs} runs split, {infeasible} infeasible");
    assert!(compared > 500 && split_runs > 100);
}

/// A coupled scope set: cables in the global order, each with its rates in mode-name order, and
/// bounds over sets of cables.
struct Coupled {
    rates: Vec<Vec<u64>>,
    /// (down cables, up cables, n, d)
    bounds: Vec<(Vec<usize>, Vec<usize>, u64, u64)>,
}

fn coupled_holds(c: &Coupled, chosen: &[u64]) -> bool {
    c.bounds.iter().all(|(down, up, n, d)| {
        let a: u128 = down.iter().map(|i| u128::from(chosen[*i])).sum();
        let b: u128 = up.iter().map(|i| u128::from(chosen[*i])).sum();
        a * u128::from(*d) <= b * u128::from(*n)
    })
}

/// The flat definition: the least vector of mode indices among the assignments that meet every
/// bound.
fn coupled_flat(c: &Coupled) -> Option<Vec<usize>> {
    let mut chosen = vec![0usize; c.rates.len()];
    loop {
        let values: Vec<u64> = chosen
            .iter()
            .enumerate()
            .map(|(i, m)| c.rates[i][*m])
            .collect();
        if coupled_holds(c, &values) {
            return Some(chosen);
        }
        let mut at = chosen.len();
        loop {
            if at == 0 {
                return None;
            }
            at -= 1;
            chosen[at] += 1;
            if chosen[at] < c.rates[at].len() {
                break;
            }
            chosen[at] = 0;
        }
    }
}

/// The greedy that scores a completion bound by bound (later down cables at their smallest rate,
/// later up cables at their largest, per bound): exact when no cable is in two bounds.
fn coupled_greedy(c: &Coupled) -> Option<Vec<usize>> {
    let mut chosen: Vec<usize> = Vec::new();
    for at in 0..c.rates.len() {
        let mut picked = None;
        'modes: for mode in 0..c.rates[at].len() {
            let value = |i: usize| -> (u64, u64) {
                if i < at {
                    let r = c.rates[i][chosen[i]];
                    (r, r)
                } else if i == at {
                    let r = c.rates[i][mode];
                    (r, r)
                } else {
                    (
                        *c.rates[i].iter().min().unwrap(),
                        *c.rates[i].iter().max().unwrap(),
                    )
                }
            };
            for (down, up, n, d) in &c.bounds {
                let a: u128 = down.iter().map(|i| u128::from(value(*i).0)).sum();
                let b: u128 = up.iter().map(|i| u128::from(value(*i).1)).sum();
                if a * u128::from(*d) > b * u128::from(*n) {
                    continue 'modes;
                }
            }
            picked = Some(mode);
            break;
        }
        chosen.push(picked?);
    }
    Some(chosen)
}

#[test]
fn a_cable_in_two_bounds_needs_a_joint_completion_the_slack_greedy_does_not_give() {
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = |below: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % below
    };
    let ratios = [(1, 1), (2, 1), (1, 2)];
    let (mut agree, mut differ) = (0, 0);
    let mut smallest: Option<(usize, String)> = None;
    for _ in 0..20000 {
        let cables = 2 + next(3) as usize;
        let rates: Vec<Vec<u64>> = (0..cables)
            .map(|_| (0..1 + next(3)).map(|_| 1 + next(6)).collect())
            .collect();
        let bounds: Vec<_> = (0..1 + next(3))
            .map(|_| {
                let mut down = Vec::new();
                let mut up = Vec::new();
                for i in 0..cables {
                    match next(3) {
                        0 => down.push(i),
                        1 => up.push(i),
                        _ => {}
                    }
                }
                let (n, d) = ratios[next(3) as usize];
                (down, up, n, d)
            })
            .filter(|(d, u, _, _)| !d.is_empty() && !u.is_empty())
            .collect();
        if bounds.is_empty() {
            continue;
        }
        let c = Coupled { rates, bounds };
        let exact = coupled_flat(&c);
        let greedy = coupled_greedy(&c);
        if exact == greedy {
            agree += 1;
        } else {
            differ += 1;
            let size = c.rates.len() + c.bounds.len();
            if smallest.as_ref().is_none_or(|(s, _)| size < *s) {
                smallest = Some((
                    size,
                    format!(
                        "rates {:?} bounds {:?}: flat {exact:?}, slack greedy {greedy:?}",
                        c.rates, c.bounds
                    ),
                ));
            }
        }
    }
    eprintln!("coupled: {agree} agree, {differ} differ; smallest: {smallest:?}");
    assert!(differ > 0, "the slack greedy is exact on coupled bounds");
}

/// The accounting fixture with several down servers and up servers, interleaved in cell order
/// (`order`: `d` or `u` per server), each with its own peer and cable of one type with two modes
/// ("fast" 200 Gb/s, "slow" 100 Gb/s: the smaller name is the larger rate).
fn accounting_many(order: &str) -> tempfile::TempDir {
    let dir = accounting(
        &[
            ("fast", Some(200_000_000_000)),
            ("slow", Some(100_000_000_000)),
        ],
        true,
    );
    let mut cells = String::new();
    let (mut downs, mut ups) = (String::new(), String::new());
    let (mut d, mut u) = (0, 0);
    for kind in order.chars() {
        let (n, list) = match kind {
            'd' | 'e' => {
                d += 1;
                (format!("d{}", d - 1), &mut downs)
            }
            _ => {
                u += 1;
                (format!("u{}", u - 1), &mut ups)
            }
        };
        // The up cables are of a type with one mode ("fast"), so the flat search enumerates
        // two choices per down cable and one per up cable.
        // `e`: a down cable of a second type whose modes are "fast" 200, "mid" 150 and "slow" 100.
        let (server, peer, cable) = match kind {
            'd' => ("server", "peer", "fiber"),
            'e' => ("server_e", "peer_e", "fiber_e"),
            _ => ("server_up", "peer", "steady"),
        };
        cells += &format!(
            "wire {n}_a, {n}_b; {server} {n}(.uplink({n}_a)); {peer} {n}_peer(.uplink({n}_b)); \
             {cable} {n}_cable(.a({n}_a),.b({n}_b));\n"
        );
        list.push_str(&format!(
            "lappend pins {{*}}[get_pins boundary/{n}/uplink]\n"
        ));
    }
    let mut specs: Value =
        serde_json::from_slice(&fs::read(dir.path().join("devices.json")).unwrap()).unwrap();
    let mut steady = specs["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "example.fiber.v1")
        .unwrap()
        .clone();
    steady["id"] = json!("example.steady.v1");
    steady["modes"] = json!([steady["modes"][0].clone()]);
    for terminal in steady["terminals"].as_array_mut().unwrap() {
        terminal["modes"] = json!(["fast"]);
    }
    specs["components"].as_array_mut().unwrap().push(steady);
    let mut server_up = specs["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "example.server.v1")
        .unwrap()
        .clone();
    server_up["id"] = json!("example.server_up.v1");
    specs["components"].as_array_mut().unwrap().push(server_up);
    for (base, id) in [
        ("example.server.v1", "example.server_e.v1"),
        ("example.peer.v1", "example.peer_e.v1"),
        ("example.fiber.v1", "example.fiber_e.v1"),
    ] {
        let mut component = specs["components"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == base)
            .unwrap()
            .clone();
        component["id"] = json!(id);
        let fast = component["modes"][0].clone();
        let mut mid = fast.clone();
        mid["id"] = json!("mid");
        mid["rate_bps"] = json!({"literal": 150_000_000_000u64});
        component["modes"] = json!([fast, mid, component["modes"][1].clone()]);
        for terminal in component["terminals"].as_array_mut().unwrap() {
            terminal["modes"] = json!(["fast", "mid", "slow"]);
        }
        specs["components"].as_array_mut().unwrap().push(component);
    }
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    let design = fs::read_to_string(dir.path().join("design.v")).unwrap();
    let head = design.split("module accounting;").next().unwrap().to_owned()
        + "(* blackbox, rt_spec = \"example.steady.v1\" *) module steady(inout wire a,b); endmodule\n\
           (* blackbox, rt_spec = \"example.server_up.v1\" *) module server_up(inout wire uplink); endmodule\n\
           (* blackbox, rt_spec = \"example.server_e.v1\" *) module server_e(inout wire uplink); endmodule\n\
           (* blackbox, rt_spec = \"example.peer_e.v1\" *) module peer_e(inout wire uplink); endmodule\n\
           (* blackbox, rt_spec = \"example.fiber_e.v1\" *) module fiber_e(inout wire a,b); endmodule\n";
    fs::write(
        dir.path().join("design.v"),
        format!(
            "{head}module accounting;\n{cells}endmodule\nmodule design; accounting boundary(); endmodule\n"
        ),
    )
    .unwrap();
    let pins = |text: &str, property: &str| {
        format!("set pins {{}}\n{text}set_property {property} $pins [get_cells boundary]\n")
    };
    fs::write(
        dir.path().join("constraints.tcl"),
        format!(
            "current_block design {{\n{}{}set_property RT_MAX_OVERSUBSCRIPTION {{1 1}} [get_cells boundary]\n}}\n",
            pins(&downs, "RT_BANDWIDTH_DOWNLINKS"),
            pins(&ups, "RT_BANDWIDTH_UPLINKS")
        ),
    )
    .unwrap();
    dir
}

#[test]
fn a_bound_the_smallest_modes_break_is_met_by_larger_modes_in_member_order() {
    // Three down and two up cables: every cable at the smaller name ("fast", 200) gives 600
    // against 400, so the search lowers cables; in the order d0 u0 d1 u1 d2 only d0 stays fast.
    // The last two have eleven down cables: cell order d0 .. d10 against name order d0, d1, d10.
    for order in [
        "dduud",
        "dudud",
        "uddud",
        "dddddddddddduuuuuuuu",
        "dudududududududdddduu",
        // Two cable types with different mode domains, interleaved: the phases come from the
        // merged sequence, not per type.
        "deduedeudeuu",
        "eedduedduuue",
    ] {
        let dir = accounting_many(order);
        let design = dir.path().join("design.v");
        assert_eq!(flat(&design), "ok", "{order}");
        let built = build(&design).unwrap();
        let cx = built.cx();
        check_bandwidth_analytical(order, &cx, &built).unwrap();
        let summary = match bandwidth::assess(&cx).unwrap() {
            Assessed::Complete(summary) => summary,
            Assessed::Refused(reason) => panic!("{order}: refused: {reason}"),
        };
        assert_eq!(summary.scopes.len(), 1, "{order}");
        let scope = &summary.scopes[0];
        assert_eq!(scope.down_bps, scope.up_bps, "{order}");
        assert_eq!(scope.member_rates.len(), order.len(), "{order}");
        // Every cable is configured as flat configures it: the member's rate is the rate of the
        // mode of its cable.
        for (chain, _, rate) in &scope.member_rates {
            let cell = fabric_engine::build::constraints::render_chain(cx.ids(), chain);
            let cable = format!("{cell}_cable");
            let keys: Vec<_> = built.configurations.keys().collect();
            let configured = built
                .configurations
                .get(&cable)
                .unwrap_or_else(|| panic!("{order}: no configuration for {cable}: {keys:?}"))
                .rate_bps;
            assert_eq!(configured, Some(*rate), "{order}: {cable}");
        }
    }
}

/// The classes and the order of a coupled case, for [`bandwidth::joint_phases`].
fn joint_input(c: &Coupled) -> (Vec<bandwidth::JointClass>, Vec<usize>) {
    let mut classes: Vec<bandwidth::JointClass> = Vec::new();
    let mut order = Vec::new();
    for (cable, rates) in c.rates.iter().enumerate() {
        let coefficients: Vec<i128> = c
            .bounds
            .iter()
            .map(|(down, up, n, d)| {
                if down.contains(&cable) {
                    i128::from(*d)
                } else if up.contains(&cable) {
                    -i128::from(*n)
                } else {
                    0
                }
            })
            .collect();
        let class = bandwidth::JointClass {
            rates: rates.clone(),
            coefficients,
        };
        let at = classes.iter().position(|k| *k == class).unwrap_or_else(|| {
            classes.push(class);
            classes.len() - 1
        });
        order.push(at);
    }
    (classes, order)
}

fn joint_modes(c: &Coupled, budget: &mut usize) -> anyhow::Result<Option<Vec<usize>>> {
    let (classes, order) = joint_input(c);
    let Some(runs) = bandwidth::joint_phases(&classes, &order, c.bounds.len(), budget)? else {
        return Ok(None);
    };
    Ok(Some(
        runs.iter()
            .flat_map(|(_, phases)| {
                phases
                    .iter()
                    .flat_map(|(mode, n)| std::iter::repeat(*mode).take(*n as usize))
            })
            .collect(),
    ))
}

#[test]
fn the_joint_phases_of_coupled_bounds_equal_the_flat_search_on_every_small_case() {
    let mut seed = 0x1234_5678_9abc_def1u64;
    let mut next = |below: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % below
    };
    let ratios = [(1, 1), (2, 1), (1, 2), (3, 2)];
    let (mut compared, mut coupled, mut infeasible) = (0, 0, 0);
    for _ in 0..6000 {
        let cables = 2 + next(5) as usize;
        let rates: Vec<Vec<u64>> = (0..cables)
            .map(|_| (0..1 + next(3)).map(|_| 1 + next(8)).collect())
            .collect();
        let bounds: Vec<_> = (0..1 + next(3))
            .map(|_| {
                let (mut down, mut up) = (Vec::new(), Vec::new());
                for i in 0..cables {
                    match next(3) {
                        0 => down.push(i),
                        1 => up.push(i),
                        _ => {}
                    }
                }
                let (n, d) = ratios[next(4) as usize];
                (down, up, n, d)
            })
            .filter(|(d, u, _, _)| !d.is_empty() && !u.is_empty())
            .collect();
        if bounds.is_empty() {
            continue;
        }
        let c = Coupled { rates, bounds };
        let shared = (0..cables)
            .filter(|i| {
                c.bounds
                    .iter()
                    .filter(|b| b.0.contains(i) || b.1.contains(i))
                    .count()
                    > 1
            })
            .count();
        let expected = coupled_flat(&c);
        let mut budget = 1_000_000usize;
        let actual = joint_modes(&c, &mut budget).unwrap();
        assert_eq!(
            actual, expected,
            "rates {:?} bounds {:?}",
            c.rates, c.bounds
        );
        compared += 1;
        coupled += usize::from(shared > 0);
        infeasible += usize::from(expected.is_none());
    }
    eprintln!(
        "joint phases: {compared} compared, {coupled} with a shared cable, {infeasible} infeasible"
    );
    assert!(compared > 3000 && coupled > 1000);
}

#[test]
fn coupled_bounds_past_the_flat_candidate_budget_are_answered_and_checked_by_brute_force() {
    // 15 cables of two modes: flat's default budget (4096 assignments) is exceeded, the term
    // track answers within its search; the brute force here has no such limit.
    let rates: Vec<Vec<u64>> = (0..15)
        .map(|i| if i % 3 == 0 { vec![5, 2] } else { vec![4, 3] })
        .collect();
    let bounds = vec![
        (
            (0..15).filter(|i| i % 2 == 0).collect(),
            (0..15).filter(|i| i % 2 == 1).collect(),
            1,
            1,
        ),
        (
            (0..15).filter(|i| i % 3 != 2).collect(),
            (0..15).filter(|i| i % 3 == 2).collect(),
            2,
            1,
        ),
    ];
    let c = Coupled { rates, bounds };
    let expected = coupled_flat(&c);
    assert!(expected.is_some());
    let mut budget = 4096usize;
    let actual = joint_modes(&c, &mut budget).unwrap();
    assert_eq!(actual, expected);
    // The work is counted: a budget of one node is the flat resource limit, with its words.
    let mut tiny = 1usize;
    let error = joint_modes(&c, &mut tiny).unwrap_err();
    assert!(
        format!("{error:#}").contains(bandwidth::JOINT_BUDGET_WORDS),
        "{error:#}"
    );
}

/// Two scopes that share cables: the servers of `t/a` (down) reach, through three fiber cables, the
/// peers of `t/b` (up), so each of those cables is a member of both bounds, in opposite
/// directions. `t/a` also holds two steady up cables, `t/b` three more fiber down cables.
fn coupled_scopes() -> tempfile::TempDir {
    let dir = accounting_many("deduedeudeuu");
    let mut specs: Value =
        serde_json::from_slice(&fs::read(dir.path().join("devices.json")).unwrap()).unwrap();
    // The `accounting_many` specifications, and a peer type of its own for the members of
    // `t/b`: a member terminal must meet one kind of cable in every placement of its type.
    let mut peer_b = specs["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "example.peer.v1")
        .unwrap()
        .clone();
    peer_b["id"] = json!("example.peer_b.v1");
    specs["components"].as_array_mut().unwrap().push(peer_b);
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    let head = fs::read_to_string(dir.path().join("design.v"))
        .unwrap()
        .split("module accounting;")
        .next()
        .unwrap()
        .to_owned()
        + "(* blackbox, rt_spec = \"example.peer_b.v1\" *) module peer_b(inout wire uplink); endmodule\n";
    let mut a_ports = String::new();
    let mut a_cells = String::new();
    let mut b_ports = String::new();
    let mut b_cells = String::new();
    let mut top = String::new();
    for i in 0..3 {
        a_ports += &format!("s{i},");
        a_cells += &format!("server s_{i}(.uplink(s{i}));\n");
        b_ports += &format!("p{i},");
        b_cells += &format!("peer_b p_{i}(.uplink(p{i}));\n");
        top += &format!("wire as{i}, bp{i}; fiber c{i}(.a(as{i}),.b(bp{i}));\n");
    }
    for k in 0..2 {
        a_ports += &format!("t{k},");
        a_cells += &format!("server_up t_{k}(.uplink(t{k}));\n");
        top += &format!(
            "wire at{k}, tp{k}; steady tc{k}(.a(at{k}),.b(tp{k})); peer tpeer{k}(.uplink(tp{k}));\n"
        );
    }
    for j in 0..3 {
        b_ports += &format!("w{j},");
        b_cells += &format!("server w_{j}(.uplink(w{j}));\n");
        top += &format!(
            "wire bw{j}, wp{j}; fiber r{j}(.a(bw{j}),.b(wp{j})); peer wpeer{j}(.uplink(wp{j}));\n"
        );
    }
    let a_ports = a_ports.trim_end_matches(',');
    let b_ports = b_ports.trim_end_matches(',');
    let a_conn = (0..3)
        .map(|i| format!(".s{i}(as{i})"))
        .chain((0..2).map(|k| format!(".t{k}(at{k})")))
        .collect::<Vec<_>>()
        .join(",");
    let b_conn = (0..3)
        .map(|i| format!(".p{i}(bp{i})"))
        .chain((0..3).map(|j| format!(".w{j}(bw{j})")))
        .collect::<Vec<_>>()
        .join(",");
    fs::write(
        dir.path().join("design.v"),
        format!(
            "{head}module groupA(inout wire {a_ports});\n{a_cells}endmodule\n\
             module groupB(inout wire {b_ports});\n{b_cells}endmodule\n\
             module top;\n{top}groupA a({a_conn});\ngroupB b({b_conn});\nendmodule\n\
             module design; top t();\n\
             // A spare connection outside the bandwidth scopes.\n\
             wire x, y; peer spare_a(.uplink(x)); peer spare_b(.uplink(y)); steady spare(.a(x),.b(y));\n\
             endmodule\n"
        ),
    )
    .unwrap();
    let pins = |cell: &str, names: &[String]| {
        let mut text = String::from("set pins {}\n");
        for name in names {
            text += &format!("lappend pins {{*}}[get_pins t/{cell}/{name}/uplink]\n");
        }
        text
    };
    let names = |prefix: &str, n: usize| -> Vec<String> {
        (0..n).map(|i| format!("{prefix}_{i}")).collect()
    };
    let script = format!(
        "current_block design {{\n\
         {a_down}set_property RT_BANDWIDTH_DOWNLINKS $pins [get_cells t/a]\n\
         {a_up}set_property RT_BANDWIDTH_UPLINKS $pins [get_cells t/a]\n\
         set_property RT_MAX_OVERSUBSCRIPTION {{1 1}} [get_cells t/a]\n\
         {b_down}set_property RT_BANDWIDTH_DOWNLINKS $pins [get_cells t/b]\n\
         {b_up}set_property RT_BANDWIDTH_UPLINKS $pins [get_cells t/b]\n\
         set_property RT_MAX_OVERSUBSCRIPTION {{1 1}} [get_cells t/b]\n}}\n",
        a_down = pins("a", &names("s", 3)),
        a_up = pins("a", &names("t", 2)),
        b_down = pins("b", &names("w", 3)),
        b_up = pins("b", &names("p", 3)),
    );
    fs::write(dir.path().join("constraints.tcl"), script).unwrap();
    dir
}

#[test]
fn bounds_that_share_cables_are_decided_jointly_and_equal_flat_per_cable() {
    let dir = coupled_scopes();
    let design = dir.path().join("design.v");
    assert_eq!(flat(&design), "ok");
    let built = build(&design).unwrap();
    let cx = built.cx();
    check_bandwidth_analytical("coupled", &cx, &built).unwrap();
    let summary = match bandwidth::assess(&cx).unwrap() {
        Assessed::Complete(summary) => summary,
        Assessed::Refused(reason) => panic!("refused: {reason}"),
    };
    assert_eq!(summary.scopes.len(), 2);
    assert_eq!(
        fabric_engine::build::paths::closed_flat(&cx).unwrap().len(),
        4
    );
    // Server-to-peer_b fiber, server_up-to-peer steady, and server-to-peer fiber.
    // The shared fiber has one rate even when both scopes visit it in opposite directions.
    assert_eq!(summary.links_read, 3);
    let mut compared = 0;
    for scope in &summary.scopes {
        for (chain, _, rate) in &scope.member_rates {
            let cell = fabric_engine::build::constraints::render_chain(cx.ids(), chain);
            let cable = match cell.rsplit('/').next().unwrap() {
                name if name.starts_with("s_") => format!("t/c{}", &name[2..]),
                name if name.starts_with("p_") => format!("t/c{}", &name[2..]),
                name if name.starts_with("t_") => format!("t/tc{}", &name[2..]),
                name if name.starts_with("w_") => format!("t/r{}", &name[2..]),
                name => panic!("{name}"),
            };
            let keys: Vec<_> = built.configurations.keys().collect();
            let configured = built
                .configurations
                .get(&cable)
                .unwrap_or_else(|| panic!("no configuration for {cable}: {keys:?}"))
                .rate_bps;
            assert_eq!(configured, Some(*rate), "{cable}");
            compared += 1;
        }
    }
    assert_eq!(compared, 3 + 2 + 3 + 3);
}

// ---- RT-ARCH-1020 step 3: the modes of a passive path of several cables ----

/// The `single-panel-route` fixture (patch, trunk, patch over two panels) with the modes of every
/// component replaced by `modes(component id)`: (mode id, rate).
fn panel_route(modes: impl Fn(&str) -> Vec<(&'static str, u64)>) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let source = root().join("tests/fixtures/verilog/single-panel-route");
    for name in ["design.v", "design.json", "constraints.tcl"] {
        fs::copy(source.join(name), dir.path().join(name)).unwrap();
    }
    let mut specs: Value =
        serde_json::from_slice(&fs::read(source.join("devices.json")).unwrap()).unwrap();
    for component in specs["components"].as_array_mut().unwrap() {
        let id = component["id"].as_str().unwrap().to_owned();
        let own = modes(&id);
        if own.is_empty()
            || !["computer", "switch", "panel", "cable"]
                .contains(&component["kind"].as_str().unwrap())
        {
            continue;
        }
        let template = component["modes"][0].clone();
        component["modes"] = Value::Array(
            own.iter()
                .map(|(mode, rate)| {
                    let mut m = template.clone();
                    m["id"] = json!(mode);
                    m["rate_bps"] = json!({"literal": rate});
                    m
                })
                .collect(),
        );
        let ids: Vec<Value> = own.iter().map(|(mode, _)| json!(mode)).collect();
        if let Some(terminals) = component["terminals"].as_array_mut() {
            for terminal in terminals {
                terminal["modes"] = Value::Array(ids.clone());
            }
        }
    }
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    dir
}

fn term_words(design: &Path) -> String {
    match build_archived_terms(design, ConstraintMode::Strict) {
        Ok(_) => "builds".to_owned(),
        Err(e) => format!("{e:#}"),
    }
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

fn link_requests_for_term_in(
    saved: &fabric_engine::model_store::StoredModel,
    term: fabric_model::normalized::TermKey,
) -> Option<fabric_engine::verilog_link_requests::TermLinkRequests> {
    let text = saved.graph.term_fact(
        i64::from(term.0),
        fabric_engine::model_store::LINK_REQUESTS_FACT,
    )?;
    let fact: fabric_engine::verilog_link_requests::LinkRequests =
        serde_json::from_str(text).unwrap();
    let base = saved
        .model
        .terms
        .get(&term)
        .and_then(|t| t.variant_of)
        .unwrap_or(term);
    for realized in &fact.realizations {
        let cell = saved
            .model
            .cells_of(base)
            .iter()
            .find(|c| c.name == realized.request)
            .unwrap_or_else(|| {
                panic!(
                    "term {} link request {} does not name a cell",
                    term.0, realized.request
                )
            });
        assert_eq!(
            cell.specification.as_deref(),
            Some(realized.stock.as_str()),
            "term {} link request {} does not name a cell of stock {}",
            term.0,
            realized.request,
            realized.stock
        );
    }
    Some(fabric_engine::verilog_link_requests::TermLinkRequests {
        term,
        count: saved.placements(term).unwrap(),
        fact,
    })
}

#[test]
fn a_required_trunk_rate_survives_source_removal_on_every_panel_segment() {
    use fabric_engine::{model_store, term_graph, verilog};
    let dir = panel_route(|id| match id {
        "spr.patch.v1" => vec![("fast", 200_000_000_000), ("patch100", 100_000_000_000)],
        "spr.trunk.v1" => vec![("fast", 200_000_000_000), ("trunk100", 100_000_000_000)],
        _ => vec![("fast", 200_000_000_000), ("slow", 100_000_000_000)],
    });
    let constraints = dir.path().join("constraints.tcl");
    let mut tcl = fs::read_to_string(&constraints).unwrap();
    tcl.push_str("set_property RT_REQUIRE_RATE_BPS 100000000000 [get_nets t]\n");
    fs::write(constraints, tcl).unwrap();
    let manifest = dir.path().join("design.json");
    let independent = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
    let expected: BTreeMap<_, _> = independent
        .link_configurations
        .iter()
        .map(|(name, cable)| (name.as_str(), (cable.mode.as_str(), cable.rate_bps)))
        .collect();
    assert_eq!(
        expected,
        BTreeMap::from([
            ("DST/patch", ("patch100", Some(100_000_000_000))),
            ("SRC/patch", ("patch100", Some(100_000_000_000))),
            ("trunk", ("trunk100", Some(100_000_000_000))),
        ])
    );

    let archive = tempfile::tempdir().unwrap();
    build_test_archive(&manifest, archive.path(), ConstraintMode::Strict, false).unwrap();
    dir.close().unwrap();
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    assert_eq!(
        saved.optical_budgets().unwrap(),
        independent.optical_budgets
    );
    let mut expected = BTreeMap::new();
    for cable in independent.link_configurations.values() {
        *expected
            .entry((cable.mode.clone(), cable.rate_bps, cable.length_nm))
            .or_insert(0) += 1;
    }
    let mut actual = BTreeMap::new();
    for class in term_graph::link_configurations(&saved).unwrap() {
        *actual
            .entry((class.mode, class.rate_bps, class.length_nm))
            .or_insert(0) += class.cables;
    }
    assert_eq!(actual, expected);
}

#[test]
fn a_ranked_trunk_selects_the_whole_passive_path() {
    use fabric_engine::{model_store, term_graph, term_graph::Val, verilog};
    for (order, selected, rate, with_peer) in [
        ("trunk100 fast", "trunk100", 100_000_000_000u64, false),
        ("fast trunk100", "fast", 200_000_000_000u64, false),
        ("trunk100 fast", "trunk100", 100_000_000_000u64, true),
    ] {
        let dir = panel_route(|id| match id {
            "spr.patch.v1" => vec![("fast", 200_000_000_000), ("patch100", 100_000_000_000)],
            "spr.trunk.v1" => vec![("fast", 200_000_000_000), ("trunk100", 100_000_000_000)],
            _ => vec![("fast", 200_000_000_000), ("slow", 100_000_000_000)],
        });
        let constraints = dir.path().join("constraints.tcl");
        let placement = fs::read_to_string(&constraints).unwrap();
        let (prefix, clauses) = if with_peer {
            let path = dir.path().join("design.v");
            let mut hdl = fs::read_to_string(&path)
                .unwrap()
                .replace("module design;", "module pair;");
            hdl.push_str("module design; pair A(); pair B(); endmodule\n");
            fs::write(path, hdl).unwrap();
            let placements = ["A", "B"]
                .into_iter()
                .map(|scope| placement.replace("[get_cells ", &format!("[get_cells {scope}/")))
                .collect::<String>();
            ("A/", placements)
        } else {
            ("", placement)
        };
        let ranked =
            format!("{clauses}\nset_property RT_PREFERRED_MODE {{{order}}} [get_nets {prefix}t]\n");
        fs::write(&constraints, &ranked).unwrap();
        let manifest = dir.path().join("design.json");
        let mut doc: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        doc["objectives"] = json!(["RT_PREFERRED_MODE"]);
        fs::write(&manifest, doc.to_string()).unwrap();
        if with_peer {
            let unmentioned = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
            assert_eq!(unmentioned.link_configurations["B/trunk"].mode, "fast");
            assert_eq!(unmentioned.link_configurations["A/trunk"].mode, "trunk100");
            assert_eq!(term_words(&manifest), "builds");
            fs::write(
                &constraints,
                format!("{ranked}set_property RT_REQUIRE_MODE fast [get_nets B/t]\n"),
            )
            .unwrap();
        }
        let flat = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
        assert_eq!(
            flat.link_configurations[&format!("{prefix}trunk")].mode,
            selected
        );
        let patch = if selected == "fast" {
            "fast"
        } else {
            "patch100"
        };
        for path in ["DST/patch", "SRC/patch"] {
            assert_eq!(
                flat.link_configurations[&format!("{prefix}{path}")].mode,
                patch
            );
        }
        assert_eq!(
            flat.link_configurations.len(),
            if with_peer { 6 } else { 3 }
        );
        for (name, cable) in &flat.link_configurations {
            if name.starts_with("B/") {
                assert_eq!(
                    (&*cable.mode, cable.rate_bps),
                    ("fast", Some(200_000_000_000))
                );
            } else {
                assert_eq!(cable.rate_bps, Some(rate), "{name}");
            }
        }
        let [assessment] = flat.preference_assessments.as_slice() else {
            panic!("only the selected trunk is ranked");
        };
        assert_eq!(assessment.cable, format!("{prefix}trunk"));

        fs::write(&manifest, doc.to_string()).unwrap();
        let expansions = model_store::flat_expansions_on_this_thread();
        let built = build_archived_terms(&manifest, ConstraintMode::Strict).unwrap();
        let out = tempfile::tempdir().unwrap();
        let sealed =
            build_test_archive(&manifest, out.path(), ConstraintMode::Strict, false).unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        let again = rebuild_test_archive(
            &manifest,
            replay_dir.path(),
            ConstraintMode::Strict,
            &sealed.seal,
        )
        .unwrap();
        assert_eq!(
            (again.model_id, again.sha256),
            (sealed.seal.model_id.clone(), sealed.seal.sha256.clone())
        );
        dir.close().unwrap();
        let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(
            saved.producer["preference_assessments"],
            json!(flat.preference_assessments)
        );
        assert_eq!(saved.producer["resolution"], json!(flat.resolution));
        assert_eq!(saved.optical_budgets().unwrap(), flat.optical_budgets);
        let _ = &built;
        let mut expected = BTreeMap::new();
        for (name, cable) in &flat.link_configurations {
            *expected
                .entry((cable.mode.clone(), cable.rate_bps, cable.length_nm))
                .or_insert(0) += 1;
            let (mode, rate) = cable_mode_at(&saved, name);
            assert_eq!(
                (mode, rate.unwrap()),
                (cable.mode.clone(), cable.rate_bps.unwrap()),
                "{name}"
            );
        }
        let mut actual = BTreeMap::new();
        for class in term_graph::link_configurations(&saved).unwrap() {
            *actual
                .entry((class.mode, class.rate_bps, class.length_nm))
                .or_insert(0) += class.cables;
        }
        assert_eq!(actual, expected);
        assert_eq!(model_store::flat_expansions_on_this_thread(), expansions);
    }
}

fn block_ranked_panel_pair(parent_scope: bool, clauses: &str) -> tempfile::TempDir {
    let dir = panel_route(|id| match id {
        "spr.patch.v1" => vec![("fast", 200_000_000_000), ("patch100", 100_000_000_000)],
        "spr.trunk.v1" => vec![("fast", 200_000_000_000), ("trunk100", 100_000_000_000)],
        _ => vec![("fast", 200_000_000_000), ("slow", 100_000_000_000)],
    });
    let source = dir.path().join("design.v");
    let mut hdl = fs::read_to_string(&source)
        .unwrap()
        .replace("module design;", "module pair;");
    let (scope, prefix) = if parent_scope {
        hdl.push_str("module controller; pair A(); pair B(); endmodule\nmodule design; controller site(); endmodule\n");
        ("controller", "site/")
    } else {
        hdl.push_str("module design; pair A(); pair B(); endmodule\n");
        ("pair", "")
    };
    fs::write(source, hdl).unwrap();
    let path = dir.path().join("constraints.tcl");
    let placement = fs::read_to_string(&path).unwrap();
    let mut tcl = ["A", "B"]
        .into_iter()
        .map(|name| placement.replace("[get_cells ", &format!("[get_cells {prefix}{name}/")))
        .collect::<String>();
    tcl.push_str(&format!("current_block {scope} {{\n{clauses}\n}}\n"));
    fs::write(path, tcl).unwrap();
    let manifest = dir.path().join("design.json");
    let mut project: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    project["objectives"] = json!(["RT_PREFERRED_MODE"]);
    fs::write(manifest, project.to_string()).unwrap();
    dir
}

fn block_rank_budget_one(manifest: &Path) {}

fn compare_block_ranked_archive(dir: tempfile::TempDir, flat: ArchivedDesign) {
    compare_ranked_passive_archive(dir, flat, None);
}

fn compare_ranked_passive_archive(
    dir: tempfile::TempDir,
    flat: ArchivedDesign,
    default_cable: Option<&str>,
) -> fabric_model::normalized::Model {
    compare_ranked_passive_archive_with(dir, flat, default_cable, |_, _| {})
}

fn compare_ranked_passive_archive_with(
    dir: tempfile::TempDir,
    flat: ArchivedDesign,
    default_cable: Option<&str>,
    inspect: impl FnOnce(
        &fabric_engine::model_store::StoredModel,
        &fabric_engine::model_store::StoredModel,
    ),
) -> fabric_model::normalized::Model {
    use fabric_engine::{model_store, verilog};
    let _ = default_cable;

    let manifest = dir.path().join("design.json");
    block_rank_budget_one(&manifest);
    let flat_expansions = model_store::flat_expansions_on_this_thread();
    let terms = build_archived_terms(&manifest, ConstraintMode::Strict).unwrap();
    let output = tempfile::tempdir().unwrap();
    let sealed =
        build_test_archive(&manifest, output.path(), ConstraintMode::Strict, false).unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    let again = rebuild_test_archive(
        &manifest,
        replay_dir.path(),
        ConstraintMode::Strict,
        &sealed.seal,
    )
    .unwrap();
    assert_eq!(
        (&sealed.seal.model_id, &sealed.seal.sha256),
        (&again.model_id, &again.sha256)
    );

    dir.close().unwrap();
    let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    assert_eq!(saved.optical_budgets().unwrap(), flat.optical_budgets);
    inspect(&terms.stored, &saved);
    assert_eq!(
        saved.producer["preference_assessments"],
        json!(flat.preference_assessments)
    );
    assert_eq!(saved.producer["resolution"], json!(flat.resolution));
    compare_saved_cable_modes(&terms.stored, &saved, &flat);
    assert_eq!(
        model_store::flat_expansions_on_this_thread(),
        flat_expansions
    );
    saved.model
}

#[test]
fn block_declared_passive_mode_ranks_each_placement() {
    use fabric_engine::verilog;
    for (order, trunk, patch, rate) in [
        ("trunk100 fast", "trunk100", "patch100", 100_000_000_000),
        ("fast trunk100", "fast", "fast", 200_000_000_000),
    ] {
        let dir = block_ranked_panel_pair(
            false,
            &format!("set_property RT_PREFERRED_MODE {{{order}}} [get_nets t]"),
        );
        let manifest = dir.path().join("design.json");
        let flat = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
        assert_eq!(flat.link_configurations.len(), 6);
        for scope in ["A", "B"] {
            assert_eq!(
                flat.link_configurations[&format!("{scope}/trunk")].mode,
                trunk
            );
            for suffix in ["DST/patch", "SRC/patch"] {
                assert_eq!(
                    flat.link_configurations[&format!("{scope}/{suffix}")].mode,
                    patch
                );
            }
        }
        assert!(flat
            .link_configurations
            .values()
            .all(|cable| cable.rate_bps == Some(rate)));
        assert_eq!(flat.preference_assessments.len(), 2);
        assert_eq!(flat.preference_assessments[0].target, "A/t");
        assert_eq!(flat.preference_assessments[1].target, "B/t");
        compare_block_ranked_archive(dir, flat);
    }
}

#[test]
fn block_declared_passive_mode_keeps_same_type_siblings_separate() {
    use fabric_engine::verilog;
    let rank = "set_property RT_PREFERRED_MODE {trunk100 fast} [get_nets A/t]";
    let unselected = block_ranked_panel_pair(true, rank);
    let manifest = unselected.path().join("design.json");
    let flat = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
    assert_eq!(flat.link_configurations["site/A/trunk"].mode, "trunk100");
    assert_eq!(flat.link_configurations["site/B/trunk"].mode, "fast");
    assert_eq!(flat.preference_assessments.len(), 1);
    assert_eq!(flat.preference_assessments[0].target, "site/A/t");
    compare_ranked_passive_archive(unselected, flat, Some("site/B/trunk"));

    let dir = block_ranked_panel_pair(
        true,
        &format!("{rank}\nset_property RT_REQUIRE_MODE fast [get_nets B/t]"),
    );
    let flat = compile_archived(&dir.path().join("design.json"), ConstraintMode::Strict).unwrap();
    assert_eq!(flat.link_configurations.len(), 6);
    for (path, cable) in &flat.link_configurations {
        assert_eq!(
            cable.rate_bps,
            Some(if path.starts_with("site/A/") {
                100_000_000_000
            } else {
                200_000_000_000
            }),
            "{path}"
        );
    }
    assert_eq!(flat.preference_assessments.len(), 1);
    assert_eq!(flat.preference_assessments[0].target, "site/A/t");
    compare_block_ranked_archive(dir, flat);
}

#[test]
fn rooted_passive_ranking_keeps_the_unselected_paths_cable_order() {
    use fabric_engine::verilog;

    for trunk_first in [false, true] {
        let dir = block_ranked_panel_pair(false, "");
        let trunk = if trunk_first { "AA_trunk" } else { "trunk" };
        let source = dir.path().join("design.v");
        let hdl = fs::read_to_string(&source).unwrap();
        fs::write(
            source,
            hdl.replace("spr_trunk trunk(", &format!("spr_trunk {trunk}(")),
        )
        .unwrap();
        prefer_slow_patch_by_name(&dir);
        let preference = if trunk_first {
            "trunk100 fast"
        } else {
            "fast trunk100"
        };
        append_joint_mode_clause(
            &dir,
            &format!("set_property RT_PREFERRED_MODE {{{preference}}} [get_nets A/t]"),
        );
        let manifest = dir.path().join("design.json");
        let reference = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
        assert_eq!(
            reference.link_configurations[&format!("A/{trunk}")].mode,
            if trunk_first { "trunk100" } else { "fast" },
        );
        let fallback = &reference.link_configurations[&format!("B/{trunk}")];
        assert_eq!(fallback.mode, if trunk_first { "fast" } else { "trunk100" });
        assert_eq!(
            fallback.rate_bps,
            Some(if trunk_first {
                200_000_000_000
            } else {
                100_000_000_000
            })
        );
        let [assessment] = reference.preference_assessments.as_slice() else {
            panic!("only A has preferences");
        };
        assert_eq!(assessment.target, "A/t");
        let route = reference
            .fabric
            .connections
            .iter()
            .find(|path| path.src_path.starts_with("B/"))
            .unwrap();
        assert_eq!(route.segment_cable_ids[0], "B/DST/patch");
        compare_ranked_passive_archive(dir, reference, Some(&format!("B/{trunk}")));
    }
}

fn prefer_slow_patch_by_name(dir: &tempfile::TempDir) {
    let specs = dir.path().join("devices.json");
    let mut inventory: Value = serde_json::from_slice(&fs::read(&specs).unwrap()).unwrap();
    let patch = inventory["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|part| part["id"] == "spr.patch.v1")
        .unwrap();
    for mode in patch["modes"].as_array_mut().unwrap() {
        if mode["id"] == "patch100" {
            mode["id"] = json!("a_patch100");
        }
    }
    for pin in patch["terminals"].as_array_mut().unwrap() {
        for mode in pin["modes"].as_array_mut().unwrap() {
            if *mode == "patch100" {
                *mode = json!("a_patch100");
            }
        }
    }
    fs::write(specs, inventory.to_string()).unwrap();
}

#[test]
fn unselected_passive_templates_preserve_each_optical_mode() {
    use fabric_engine::{model_store, verilog};
    let mut checked = Vec::new();
    for (varied, scoped) in [(false, false), (true, false), (true, true)] {
        let dir = block_ranked_panel_pair(false, "");
        let source = dir.path().join("design.v");
        let hdl = fs::read_to_string(&source).unwrap();
        let mut expanded = if varied {
            let (shared, tail) = hdl.split_once("module pair;").unwrap();
            let (body, _) = tail.split_once("module design;").unwrap();
            let other = body.replace("spr_trunk trunk(", "spr_trunk AA_trunk(");
            format!("{shared}module pair;{body}module trunk_first;{other}module design; pair A(); pair B(); trunk_first C(); pair D(); trunk_first E(); endmodule\n")
        } else {
            hdl.replace("pair B(); endmodule", "pair B(); pair C(); endmodule")
        };
        if scoped {
            expanded = expanded.replace("module design;", "module controller;");
            expanded.push_str("module design; controller site(); endmodule\n");
        }
        assert_ne!(expanded, hdl);
        fs::write(source, expanded).unwrap();
        let tcl = fs::read_to_string(dir.path().join("constraints.tcl")).unwrap();
        for from in tcl.lines().filter(|line| line.contains("[get_cells B/")) {
            for to in if varied { &["C", "D", "E"][..] } else { &["C"] } {
                append_joint_mode_clause(
                    &dir,
                    &from.replace("[get_cells B/", &format!("[get_cells {to}/")),
                );
            }
        }
        let order = if varied {
            prefer_slow_patch_by_name(&dir);
            "fast trunk100"
        } else {
            "trunk100 fast"
        };
        let preference = format!("set_property RT_PREFERRED_MODE {{{order}}} [get_nets A/t]");
        let prefix = if scoped {
            let path = dir.path().join("constraints.tcl");
            let script = fs::read_to_string(&path).unwrap();
            fs::write(path, script.replace("[get_cells ", "[get_cells site/")).unwrap();
            append_joint_mode_clause(
                &dir,
                &format!("current_block controller {{\n{preference}\n}}"),
            );
            "site/"
        } else {
            append_joint_mode_clause(&dir, &preference);
            ""
        };
        let manifest = dir.path().join("design.json");
        let reference = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
        assert_eq!(
            reference.link_configurations.len(),
            if varied { 15 } else { 9 }
        );
        let cable = |name| &reference.link_configurations[&format!("{prefix}{name}")];
        assert_eq!(
            cable("B/trunk").mode,
            if varied { "trunk100" } else { "fast" }
        );
        assert_eq!(
            cable(if varied { "C/AA_trunk" } else { "C/trunk" }).mode,
            "fast"
        );
        assert_eq!(reference.preference_assessments.len(), 1);
        assert_eq!(
            reference.preference_assessments[0].target,
            format!("{prefix}A/t")
        );
        if varied {
            assert_eq!(cable("D/trunk").mode, "trunk100");
            assert_eq!(cable("E/AA_trunk").mode, "fast");
            assert_eq!(reference.optical_budgets.classes.len(), 2);
            let classes: BTreeMap<_, _> = reference
                .optical_budgets
                .classes
                .iter()
                .map(|class| (class.from.mode.as_str(), class.links))
                .collect();
            assert_eq!(classes, BTreeMap::from([("<unselected>", 2), ("fast", 3)]));
        }
        eprintln!(
            "varied={varied}: {} cables and {} optical classes",
            reference.link_configurations.len(),
            reference.optical_budgets.classes.len()
        );
        checked.push((dir, reference, prefix, varied));
    }
    for (dir, reference, prefix, varied) in checked {
        let manifest = dir.path().join("design.json");
        block_rank_budget_one(&manifest);
        let expansions = model_store::flat_expansions_on_this_thread();
        let build = build_archived_terms(&manifest, ConstraintMode::Strict).unwrap();
        let model = &build.stored.model;
        let population = |name| {
            model
                .terms
                .iter()
                .find_map(|(key, term)| (term.label == name).then(|| model.placement_counts[key]))
        };
        assert_eq!(population("pair"), Some(2));
        assert_eq!(population("trunk_first"), varied.then_some(2));
        compare_ranked_passive_archive(dir, reference, Some(&format!("{prefix}B/trunk")));
        assert_eq!(model_store::flat_expansions_on_this_thread(), expansions);
    }
}

#[test]
fn unselected_passive_paths_close_across_child_owners() {
    let (dir, reference) = cross_child_passive_paths(false);
    let paths = reference.fabric.connections.clone();
    let model = compare_ranked_passive_archive(dir, reference, Some("C_AA_trunk"));
    compare_saved_passive_paths(&model, &paths);
}

#[test]
fn repeated_passive_owner_shares_its_cross_child_defaults() {
    use fabric_engine::{model_store, verilog};

    let (dir, reference) = cross_child_passive_paths(true);
    let manifest = dir.path().join("design.json");
    block_rank_budget_one(&manifest);
    let expansions = model_store::flat_expansions_on_this_thread();
    let build = build_archived_terms(&manifest, ConstraintMode::Strict).unwrap();
    let model = &build.stored.model;
    let owner = model
        .terms
        .iter()
        .find_map(|(&key, term)| (term.label == "cross_paths").then_some(key))
        .unwrap();
    assert_eq!(model.placement_counts[&owner], 2);
    let paths = reference.fabric.connections.clone();
    let model = compare_ranked_passive_archive(dir, reference, Some("shared0/C_A_SRC/AA_trunk"));
    compare_saved_passive_paths(&model, &paths);
    assert_eq!(model_store::flat_expansions_on_this_thread(), expansions);
}

#[test]
fn cross_child_passive_defaults_leave_a_disconnected_arm_unproved() {
    use fabric_engine::verilog;

    let (dir, _) = cross_child_passive_paths(false);
    let source = dir.path().join("design.v");
    let hdl = fs::read_to_string(&source).unwrap();
    let broken = hdl.replace("D_trunk(.a(dt), .b(du))", "D_trunk(.a(dt), .b())");
    assert_ne!(broken, hdl);
    fs::write(source, broken).unwrap();
    let manifest = dir.path().join("design.json");
    let failure = compile_archived(&manifest, ConstraintMode::Strict)
        .err()
        .expect("a disconnected arm must not get a physical mode");
    let expected = "cable D_trunk/b requires exactly one physical endpoint, got 0";
    assert_eq!(format!("{failure:#}"), expected);
    block_rank_budget_one(&manifest);
    assert_eq!(term_words(&manifest), expected);
}

fn cross_child_with_exported_binary(
    source_mode: Option<&str>,
    destination_mode: Option<&str>,
) -> tempfile::TempDir {
    let (dir, _) = cross_child_passive_paths(false);
    let source = dir.path().join("design.v");
    let hdl = fs::read_to_string(&source).unwrap();
    let (modules, top) = hdl.split_once("module design;").unwrap();
    let top = top.strip_suffix("endmodule\n").unwrap();
    let mut hdl = format!(
        "{modules}
          (* rt_spec=\"spr.src_rack.v1\" *) module direct_src(inout wire p);
            spr_computer node(.p(p));
          endmodule
          (* rt_spec=\"spr.dst_rack.v1\" *) module direct_dst(inout wire p);
            spr_switch leaf(.p(p));
          endmodule
          module design; {top}
            wire et, eu;
            direct_src E_SRC(.p(et)); direct_dst E_DST(.p(eu));
            spr_trunk E_link(.a(et), .b(eu));
          endmodule"
    );
    let devices = dir.path().join("devices.json");
    let mut inventory: Value = serde_json::from_slice(&fs::read(&devices).unwrap()).unwrap();
    let components = inventory["components"].as_array_mut().unwrap();
    for (kind, block, instance, only) in [
        ("computer", "direct_src", "node", source_mode),
        ("switch", "direct_dst", "leaf", destination_mode),
    ] {
        let Some(only) = only else {
            continue;
        };
        let spec = format!("spr.{kind}.v1");
        let mut limited = components
            .iter()
            .find(|part| part["id"] == spec)
            .unwrap()
            .clone();
        let id = format!("spr.direct_{kind}.fixture");
        limited["id"] = json!(id);
        limited["modes"]
            .as_array_mut()
            .unwrap()
            .retain(|mode| mode["id"] == only);
        for terminal in limited["terminals"].as_array_mut().unwrap() {
            terminal["modes"] = json!([only]);
        }
        components.push(limited);
        let module = format!("direct_{kind}");
        let original = format!("module {block}(inout wire p);\n            spr_{kind} {instance}");
        let replacement = format!("module {block}(inout wire p);\n            {module} {instance}");
        assert!(hdl.contains(&original));
        hdl = format!(
            "(* blackbox, rt_spec=\"{id}\" *) module {module}(inout wire p); endmodule\n{}",
            hdl.replace(&original, &replacement)
        );
    }
    fs::write(devices, inventory.to_string()).unwrap();
    fs::write(source, hdl).unwrap();
    append_joint_mode_clause(
        &dir,
        "set_property RT_POSITION_MM {0 0 0} [get_cells E_SRC]\n\
         set_property RT_POSITION_MM {1000 0 0} [get_cells E_DST]\n\
         set_property RT_RACK_U 1 [get_cells E_SRC/node]\n\
         set_property RT_RACK_U 1 [get_cells E_DST/leaf]",
    );
    // The five paths are isolated physical pairs, each with its own contract.
    for (name, node) in [
        ("route_A", "A/SRC/node"),
        ("route_B", "B/SRC/node"),
        ("route_C", "C_SRC/node"),
        ("route_D", "D_SRC/node"),
        ("route_E", "E_SRC/node"),
    ] {
        append_joint_mode_clause(
            &dir,
            &format!(
                "create_network_domain {name}\n\
                 set_property RT_REACHABILITY_TERMINALS [get_pins {node}/p] [get_domains {name}]"
            ),
        );
    }
    dir
}

#[test]
fn cross_child_passive_defaults_cover_an_exported_binary_cable() {
    use fabric_engine::verilog;

    for (source_mode, expected) in [(None, "fast"), (Some("slow"), "trunk100")] {
        let dir = cross_child_with_exported_binary(source_mode, None);
        let manifest = dir.path().join("design.json");
        let flat = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
        fabric_engine::native_reachability_scope_contract(&flat.fabric).unwrap();
        assert_eq!(flat.fabric.required_reachability_domains.len(), 5);
        assert_eq!(flat.link_configurations.len(), 13);
        assert_eq!(flat.link_configurations["E_link"].mode, expected);
        assert_eq!(flat.fabric.connections.len(), 5);
        assert!(flat
            .fabric
            .connections
            .iter()
            .any(|path| path.segment_cable_ids == ["E_link"]));
        fabric_engine::physical_routes::diagnose_physical_routes(std::sync::Arc::new(
            flat.fabric.clone(),
        ))
        .unwrap();
        let routes = flat.fabric.connections.clone();
        let model = compare_ranked_passive_archive(dir, flat, Some("E_link"));
        compare_saved_passive_paths(&model, &routes);
    }
}

#[test]
fn cross_child_passive_defaults_reject_incompatible_exported_binary_ends() {
    use fabric_engine::verilog;

    let dir = cross_child_with_exported_binary(Some("slow"), Some("fast"));
    let manifest = dir.path().join("design.json");
    let error = compile_archived(&manifest, ConstraintMode::Strict).unwrap_err();
    let words = format!("{error:#}");
    assert!(
        words.contains("cable E_link has no compatible physical protocol mode"),
        "{words}"
    );
    block_rank_budget_one(&manifest);
    assert_eq!(term_words(&manifest), words);
}

fn compare_saved_passive_paths(
    model: &fabric_model::normalized::Model,
    paths: &[fabric_model::types::ConnectionDef],
) {
    use fabric_engine::build::routes::{LinkLength, PanelWires};

    let wires = PanelWires::new(model);
    for path in paths {
        let actual = wires
            .closed_link_between(&path.src_path, &path.dst_path)
            .unwrap()
            .unwrap();
        assert_eq!(actual.segments, path.segment_cable_ids);
        if let Some(length) = path.length_nm {
            assert_eq!(actual.length, LinkLength::Authored(length));
        } else if let [segment] = path.segment_cable_ids.as_slice() {
            assert!(matches!(actual.length, LinkLength::Unknown(_)));
            assert_eq!(
                actual.unknown_segments,
                [(segment.clone(), path.length_unknown.clone())]
            );
        } else {
            assert_eq!(
                actual.length,
                LinkLength::Unknown(path.length_unknown.clone().unwrap())
            );
        }
        assert_eq!(actual.medium, Some(path.medium));
        assert_eq!(actual.strands, u32::from(path.positions));
    }
}

fn compare_saved_cable_modes(
    _in_memory: &fabric_engine::model_store::StoredModel,
    saved: &fabric_engine::model_store::StoredModel,
    flat: &ArchivedDesign,
) {
    use fabric_engine::term_graph;

    let mut expected_classes = BTreeMap::new();
    for (name, cable) in &flat.link_configurations {
        *expected_classes
            .entry((cable.mode.clone(), cable.rate_bps, cable.length_nm))
            .or_insert(0u128) += 1;
        let (mode, rate) = cable_mode_at(saved, name);
        assert_eq!(
            (mode, rate.unwrap()),
            (cable.mode.clone(), cable.rate_bps.unwrap()),
            "{name}"
        );
    }
    let mut actual_classes = BTreeMap::new();
    for class in term_graph::link_configurations(saved).unwrap() {
        *actual_classes
            .entry((class.mode, class.rate_bps, class.length_nm))
            .or_insert(0u128) += class.cables;
    }
    assert_eq!(actual_classes, expected_classes);
}

fn cross_child_passive_paths(repeated: bool) -> (tempfile::TempDir, ArchivedDesign) {
    use fabric_engine::verilog;

    let dir = block_ranked_panel_pair(false, "");
    prefer_slow_patch_by_name(&dir);
    let source = dir.path().join("design.v");
    let hdl = fs::read_to_string(&source).unwrap();
    let shared = "\
        wire ct, cu, dt, du;\n\
        spr_src_rack C_SRC(.p(ct)); spr_dst_rack C_DST(.p(cu));\n\
        spr_src_rack D_SRC(.p(dt)); spr_dst_rack D_DST(.p(du));\n\
        spr_trunk C_AA_trunk(.a(ct), .b(cu)); spr_trunk D_trunk(.a(dt), .b(du));";
    let (modules, top) = hdl.split_once("module design;").unwrap();
    assert_eq!(top.trim(), "pair A(); pair B(); endmodule");
    let (hdl, prefixes): (_, &[_]) = if repeated {
        let (_, rack) = modules
            .split_once("(* rt_spec=\"spr.src_rack.v1\" *) module spr_src_rack")
            .unwrap();
        let (rack, _) = rack.split_once("endmodule").unwrap();
        let arm = rack
            .replace("wire n, f;", "wire n, f, lead;")
            .replace("pp(.front(f), .back(p))", "pp(.front(f), .back(lead))");
        assert_ne!(arm, rack);
        let shared = shared
            .replace(
                "spr_src_rack C_SRC(.p(ct));",
                "cross_src_rack C_A_SRC(.p(cu));",
            )
            .replace("spr_trunk C_AA_trunk(.a(ct), .b(cu));", "");
        (
            format!("{modules}(* rt_spec=\"spr.src_rack.v1\" *) module cross_src_rack{arm}
                     spr_trunk AA_trunk(.a(lead), .b(p)); endmodule\n\
                     module cross_paths; {shared} endmodule\n\
                     module design; pair A(); pair B(); cross_paths shared0(); cross_paths shared1(); endmodule\n"),
            &["shared0/", "shared1/"],
        )
    } else {
        (
            format!("{modules}module design; pair A(); pair B(); {shared} endmodule\n"),
            &[""],
        )
    };
    fs::write(source, hdl).unwrap();
    let script = fs::read_to_string(dir.path().join("constraints.tcl")).unwrap();
    for line in script.lines().filter(|line| line.contains("[get_cells B/")) {
        for prefix in prefixes {
            for member in ["C", "D"] {
                let clause =
                    line.replace("[get_cells B/", &format!("[get_cells {prefix}{member}_"));
                let clause = if repeated && member == "C" {
                    clause.replace("C_SRC", "C_A_SRC")
                } else {
                    clause
                };
                append_joint_mode_clause(&dir, &clause);
            }
        }
    }
    append_joint_mode_clause(
        &dir,
        "set_property RT_PREFERRED_MODE {fast trunk100} [get_nets A/t]",
    );
    let manifest = dir.path().join("design.json");
    let reference = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
    assert_eq!(reference.link_configurations.len(), 6 + 6 * prefixes.len());
    assert_eq!(reference.link_configurations["A/trunk"].mode, "fast");
    assert_eq!(reference.link_configurations["B/trunk"].mode, "trunk100");
    let (c_trunk, c_start, c_end) = if repeated {
        ("C_A_SRC/AA_trunk", "C_A_SRC", "C_DST")
    } else {
        ("C_AA_trunk", "C_DST", "C_SRC")
    };
    for prefix in prefixes {
        for (trunk, start, end, mode, rate) in [
            (c_trunk, c_start, c_end, "fast", 200_000_000_000),
            ("D_trunk", "D_DST", "D_SRC", "trunk100", 100_000_000_000),
        ] {
            let trunk = format!("{prefix}{trunk}");
            let configured = &reference.link_configurations[&trunk];
            assert_eq!(
                (configured.mode.as_str(), configured.rate_bps),
                (mode, Some(rate))
            );
            let route = reference
                .fabric
                .connections
                .iter()
                .find(|path| path.segment_cable_ids.contains(&trunk))
                .unwrap();
            assert_eq!(
                route.segment_cable_ids,
                [
                    format!("{prefix}{start}/patch"),
                    trunk,
                    format!("{prefix}{end}/patch"),
                ]
            );
        }
    }
    (dir, reference)
}

#[test]
fn block_declared_passive_mode_preserves_absolute_strict_failure() {
    use fabric_engine::{verilog, verilog_constraints::ConstraintRejection};
    let dir = block_ranked_panel_pair(false,
        "set_property RT_PREFERRED_MODE {trunk100 fast} [get_nets t]\nset_property RT_REQUIRE_MODE trunk100 [get_nets t]\nset_property RT_REQUIRE_MODE fast [get_nets SRC/n]");
    let manifest = dir.path().join("design.json");
    let failure = |error: anyhow::Error| {
        if let Some(rejected) = error.downcast_ref::<ConstraintRejection>() {
            return rejected.0.clone();
        }
        use fabric_engine::verilog_resolution::ResolutionFailure;
        let Some(ResolutionFailure::Infeasible(candidates)) =
            error.downcast_ref::<ResolutionFailure>()
        else {
            panic!("{error:#}");
        };
        let [candidate] = candidates.as_slice() else {
            panic!("{error:#}")
        };
        candidate.constraint_failure.clone().unwrap()
    };
    let flat = failure(
        compile_archived(&manifest, ConstraintMode::Strict)
            .err()
            .unwrap(),
    );
    for value in ["A/DST/patch", "A/trunk", "A/SRC/patch", "A/SRC/n", "A/t"] {
        assert!(flat.to_string().contains(value), "{flat}");
    }
    block_rank_budget_one(&manifest);
    let actual = failure(
        build_archived_terms(&manifest, ConstraintMode::Strict)
            .err()
            .unwrap(),
    );
    assert_eq!(actual, flat);
}

fn append_joint_mode_clause(dir: &tempfile::TempDir, clause: &str) {
    let path = dir.path().join("constraints.tcl");
    let mut tcl = fs::read_to_string(&path).unwrap();
    tcl.push_str(clause);
    tcl.push('\n');
    fs::write(path, tcl).unwrap();
}

#[test]
fn joint_root_block_ranked_passive_modes_select_the_same_physical_path() {
    use fabric_engine::verilog;
    let dir = block_ranked_panel_pair(true,
        "set_property RT_PREFERRED_MODE {trunk100 fast} [get_nets A/t]\nset_property RT_REQUIRE_MODE trunk100 [get_nets B/t]");
    append_joint_mode_clause(
        &dir,
        "set_property RT_REQUIRE_RATE_BPS 200000000000 [get_nets site/A/t]",
    );
    let manifest = dir.path().join("design.json");
    let flat = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
    assert_eq!(flat.link_configurations.len(), 6);
    for (path, cable) in &flat.link_configurations {
        assert_eq!(
            cable.rate_bps,
            Some(if path.starts_with("site/A/") {
                200_000_000_000
            } else {
                100_000_000_000
            }),
            "{path}"
        );
    }
    assert_eq!(flat.preference_assessments.len(), 1);
    assert_eq!(flat.preference_assessments[0].target, "site/A/t");
    assert_eq!(flat.preference_assessments[0].rank, 1);
    compare_block_ranked_archive(dir, flat);
}

#[test]
fn joint_root_block_ranked_passive_modes_keep_disjoint_relatives_separate() {
    use fabric_engine::verilog;
    let dir = block_ranked_panel_pair(
        true,
        "set_property RT_PREFERRED_MODE {trunk100 fast} [get_nets A/t]",
    );
    append_joint_mode_clause(
        &dir,
        "set_property RT_REQUIRE_MODE fast [get_nets site/B/t]",
    );
    let flat = compile_archived(&dir.path().join("design.json"), ConstraintMode::Strict).unwrap();
    assert_eq!(flat.link_configurations["site/A/trunk"].mode, "trunk100");
    assert_eq!(flat.link_configurations["site/B/trunk"].mode, "fast");
    assert_eq!(flat.preference_assessments.len(), 1);
    assert_eq!(flat.preference_assessments[0].target, "site/A/t");
    compare_block_ranked_archive(dir, flat);
}

#[test]
fn joint_root_block_ranked_passive_modes_preserve_ordered_conflict() {
    use fabric_engine::{verilog, verilog_constraints::ConstraintRejection};
    let failure = |error: anyhow::Error| {
        if let Some(rejected) = error.downcast_ref::<ConstraintRejection>() {
            return rejected.0.clone();
        }
        use fabric_verilog::constraints::ConflictingRequirements;
        if let Some(rejected) = error.downcast_ref::<ConflictingRequirements>() {
            return rejected.0.clone();
        }
        use fabric_engine::verilog_resolution::ResolutionFailure;
        let Some(ResolutionFailure::Infeasible(candidates)) =
            error.downcast_ref::<ResolutionFailure>()
        else {
            panic!("{error:#}");
        };
        let [candidate] = candidates.as_slice() else {
            panic!("{error:#}")
        };
        candidate.constraint_failure.clone().unwrap()
    };
    for (parent_scope, block_net, block_mode, diagnostic) in [
        (
            true,
            "A/t",
            "trunk100",
            "conflicting exact mode/rate requirements on cable site/A/trunk",
        ),
        (
            true,
            "A/SRC/n",
            "patch100",
            "no common configured physical mode across passive path",
        ),
        (
            false,
            "t",
            "trunk100",
            "conflicting exact mode/rate requirements on cable A/trunk",
        ),
        (
            false,
            "SRC/n",
            "patch100",
            "no common configured physical mode across passive path",
        ),
    ] {
        let (scope, prefer, root) = if parent_scope {
            ("site", "A/t", "site/A/t")
        } else {
            ("A", "t", "A/t")
        };
        let dir = block_ranked_panel_pair(parent_scope, &format!(
            "set_property RT_PREFERRED_MODE {{trunk100 fast}} [get_nets {prefer}]\nset_property RT_REQUIRE_MODE {block_mode} [get_nets {block_net}]"));
        append_joint_mode_clause(
            &dir,
            &format!("set_property RT_REQUIRE_MODE fast [get_nets {root}]"),
        );
        let manifest = dir.path().join("design.json");
        let flat = failure(
            compile_archived(&manifest, ConstraintMode::Strict)
                .err()
                .unwrap(),
        );
        let message = flat.to_string();
        assert!(message.contains(diagnostic), "{flat}");
        let clauses = &flat.diagnostics[0].obligations;
        assert_eq!(clauses.len(), 2, "{flat:?}");
        assert!(clauses
            .iter()
            .any(|clause| clause.scope.as_deref() == Some(scope)));
        assert!(clauses.iter().any(|clause| clause.scope.is_none()));
        block_rank_budget_one(&manifest);
        let actual = failure(
            build_archived_terms(&manifest, ConstraintMode::Strict)
                .err()
                .unwrap(),
        );
        assert_eq!(actual, flat);
    }
}

#[test]
fn joint_root_block_ranked_passive_modes_preserve_first_repeated_failure() {
    use fabric_engine::{
        model_store, verilog, verilog_constraints::ConstraintRejection,
        verilog_resolution::ResolutionFailure,
    };

    let typed_failure = |error: &anyhow::Error| {
        if let Some(rejected) = error.downcast_ref::<ConstraintRejection>() {
            return Some(rejected.0.clone());
        }
        if let Some(ResolutionFailure::Infeasible(candidates)) =
            error.downcast_ref::<ResolutionFailure>()
        {
            if let [candidate] = candidates.as_slice() {
                return candidate.constraint_failure.clone();
            }
        }
        None
    };
    let mut cases = Vec::new();
    for (label, local, addressed, first, kind) in [
        (
            "natural passive paths",
            "patch100 [get_nets SRC/n]",
            [(10, "t"), (2, "t")],
            "sites[2]/rack",
            "no common configured physical mode across passive path",
        ),
        (
            "lexical cable components",
            "trunk100 [get_nets t]",
            [(2, "t"), (10, "t")],
            "sites[10]/rack",
            "conflicting exact mode/rate requirements on cable",
        ),
        (
            "cable before passive path",
            "patch100 [get_nets SRC/n]",
            [(10, "t"), (2, "SRC/n")],
            "sites[2]/rack",
            "conflicting exact mode/rate requirements on cable",
        ),
        (
            "unaddressed cable components",
            "patch100 [get_nets t]",
            [(18, "DST/s"), (18, "SRC/n")],
            "sites[10]/rack",
            "no compatible configured mode",
        ),
    ] {
        let dir = block_ranked_panel_pair(
            false,
            &format!("set_property RT_PREFERRED_MODE {{trunk100 fast}} [get_nets t]\nset_property RT_REQUIRE_MODE {local}"),
        );
        let source = dir.path().join("design.v");
        let hdl = fs::read_to_string(&source).unwrap();
        let generated = hdl.replace(
            "module design; pair A(); pair B(); endmodule",
            "module design; genvar i; for (i=2;i<=18;i=i+8) begin: sites pair rack(); end endmodule",
        );
        assert_ne!(generated, hdl);
        fs::write(source, generated).unwrap();

        let tcl = dir.path().join("constraints.tcl");
        let original = fs::read_to_string(&tcl).unwrap();
        let mut placed = String::new();
        for line in original.lines() {
            let Some((start, name)) = line.split_once("[get_cells ") else {
                placed.push_str(line);
                placed.push('\n');
                continue;
            };
            let name = name.strip_suffix(']').unwrap();
            let (old, relative) = name.split_once('/').unwrap();
            for index in if old == "A" { &[2, 18][..] } else { &[10] } {
                placed.push_str(&format!(
                    "{start}[get_cells {{sites[{index}]/rack/{relative}}}]\n"
                ));
            }
        }
        fs::write(tcl, placed).unwrap();
        for (index, net) in addressed {
            append_joint_mode_clause(
                &dir,
                &format!(
                    "set_property RT_REQUIRE_MODE fast [get_nets {{sites[{index}]/rack/{net}}}]"
                ),
            );
        }
        let manifest = dir.path().join("design.json");
        let error = compile_archived(&manifest, ConstraintMode::Strict)
            .err()
            .expect("the independent compiler accepted both failures");
        let expected = typed_failure(&error).unwrap_or_else(|| panic!("{label}: {error:#}"));
        let [diagnostic] = expected.diagnostics.as_slice() else {
            panic!("{label}: {expected:#?}");
        };
        eprintln!("{label}: {}", diagnostic.message);
        assert!(diagnostic.message.contains(first), "{label}: {expected}");
        assert!(diagnostic.message.contains(kind), "{label}: {expected}");
        cases.push((label, dir, manifest, expected));
    }

    for (label, _dir, manifest, expected) in cases {
        block_rank_budget_one(&manifest);
        let expansions = model_store::flat_expansions_on_this_thread();
        let error = build_archived_terms(&manifest, ConstraintMode::Strict)
            .err()
            .expect("the term compiler accepted both failures");
        let actual = typed_failure(&error).unwrap_or_else(|| panic!("{label}: {error:#}"));
        assert_eq!(actual, expected, "{label}");
        assert_eq!(model_store::flat_expansions_on_this_thread(), expansions);
    }
}

#[test]
fn joint_root_block_ranked_passive_modes_override_one_repeated_placement() {
    use fabric_engine::verilog;
    let dir = block_ranked_panel_pair(
        false,
        "set_property RT_PREFERRED_MODE {trunk100 fast} [get_nets t]",
    );
    append_joint_mode_clause(
        &dir,
        "set_property RT_REQUIRE_RATE_BPS 200000000000 [get_nets A/t]",
    );
    let flat = compile_archived(&dir.path().join("design.json"), ConstraintMode::Strict).unwrap();
    assert_eq!(flat.link_configurations["A/trunk"].mode, "fast");
    assert_eq!(flat.link_configurations["B/trunk"].mode, "trunk100");
    assert_eq!(
        flat.preference_assessments
            .iter()
            .map(|row| row.rank)
            .collect::<Vec<_>>(),
        [1, 0]
    );
    compare_block_ranked_archive(dir, flat);
}

#[test]
fn joint_root_block_ranked_passive_modes_count_unmentioned_placements() {
    use fabric_engine::verilog;
    for unmentioned in [false, true] {
        let dir = block_ranked_panel_pair(
            false,
            "set_property RT_PREFERRED_MODE {trunk100 fast} [get_nets t]",
        );
        if unmentioned {
            let path = dir.path().join("design.v");
            let hdl = fs::read_to_string(&path).unwrap();
            let expanded = hdl.replace(
                "pair A(); pair B(); endmodule",
                "pair A(); pair B(); pair C(); pair D(); endmodule",
            );
            assert_ne!(expanded, hdl);
            fs::write(path, expanded).unwrap();
            let path = dir.path().join("constraints.tcl");
            let tcl = fs::read_to_string(&path).unwrap();
            let poses = tcl
                .lines()
                .filter(|line| line.contains("[get_cells B/"))
                .collect::<Vec<_>>();
            for copy in ["C", "D"] {
                for pose in &poses {
                    append_joint_mode_clause(
                        &dir,
                        &pose.replace("[get_cells B/", &format!("[get_cells {copy}/")),
                    );
                }
            }
        }
        append_joint_mode_clause(
            &dir,
            "set_property RT_REQUIRE_RATE_BPS 200000000000 [get_nets A/t]",
        );
        append_joint_mode_clause(
            &dir,
            "set_property RT_REQUIRE_RATE_BPS 100000000000 [get_nets B/t]",
        );
        append_joint_mode_clause(
            &dir,
            "set_property RT_PREFERRED_MODE {fast trunk100} [get_nets B/t]",
        );
        let manifest = dir.path().join("design.json");
        let flat = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
        assert_eq!(
            flat.link_configurations.len(),
            if unmentioned { 12 } else { 6 }
        );
        assert_eq!(flat.link_configurations["A/trunk"].mode, "fast");
        assert_eq!(flat.link_configurations["B/trunk"].mode, "trunk100");
        let b_ranks = flat
            .preference_assessments
            .iter()
            .filter(|row| row.target == "B/t")
            .map(|row| row.rank)
            .collect::<Vec<_>>();
        assert_eq!(b_ranks, [1, 0]);
        if unmentioned {
            for path in ["C/trunk", "D/trunk"] {
                assert_eq!(flat.link_configurations[path].mode, "trunk100");
            }
        }
        let normal = build_archived_terms(&manifest, ConstraintMode::Strict).unwrap();
        let model = &normal.stored.model;
        let ordinary = model
            .terms
            .iter()
            .find_map(|(id, term)| (term.label == "pair").then_some(model.placement_counts[id]));
        assert_eq!(ordinary, unmentioned.then_some(2));
        compare_block_ranked_archive(dir, flat);
    }
}

#[test]
fn disjoint_declaring_blocks_rank_complete_passive_paths() {
    use fabric_engine::verilog;
    use std::collections::BTreeSet;
    for (target_a, target_b) in [(false, false), (true, false), (true, true)] {
        let dir = disjoint_ranked_panel_pair("", "");
        if target_a {
            append_joint_mode_clause(
                &dir,
                "set_property RT_REQUIRE_RATE_BPS 200000000000 [get_nets A/t]",
            );
        }
        if target_b {
            append_joint_mode_clause(
                &dir,
                "set_property RT_REQUIRE_RATE_BPS 100000000000 [get_nets B/t]",
            );
        }
        let manifest = dir.path().join("design.json");
        let reference = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
        assert_eq!(reference.link_configurations.len(), 12);
        let mut roots = BTreeSet::new();
        assert_eq!(reference.fabric.connections.len(), 4);
        for path in &reference.fabric.connections {
            let [first, second, third] = path.segment_cable_ids.as_slice() else {
                panic!("{path:?}");
            };
            let (owner, _) = first.split_once('/').unwrap();
            for endpoint in [&path.src_path, &path.dst_path, second, third] {
                assert_eq!(endpoint.split_once('/').unwrap().0, owner);
            }
            assert!(roots.insert(owner));
        }
        assert_eq!(roots, BTreeSet::from(["A", "B", "C", "D"]));
        assert_eq!(
            reference.link_configurations["A/trunk"].mode,
            if target_a { "fast" } else { "trunk100" }
        );
        assert_eq!(
            reference.link_configurations["B/trunk"].mode,
            if target_b { "trunk100" } else { "fast" }
        );
        assert_eq!(reference.link_configurations["C/trunk"].mode, "trunk100");
        assert_eq!(reference.link_configurations["D/trunk"].mode, "fast");
        assert_eq!(
            reference
                .preference_assessments
                .iter()
                .map(|row| (row.target.as_str(), row.rank))
                .collect::<Vec<_>>(),
            [
                ("A/t", u64::from(target_a)),
                ("B/t", u64::from(target_b)),
                ("C/t", 0),
                ("D/t", 0)
            ]
        );
        compare_block_ranked_archive(dir, reference);
    }
}

fn disjoint_ranked_panel_pair(left: &str, right: &str) -> tempfile::TempDir {
    let dir = block_ranked_panel_pair(
        false,
        &format!("set_property RT_PREFERRED_MODE {{trunk100 fast}} [get_nets t]\n{left}"),
    );
    let source = dir.path().join("design.v");
    let hdl = fs::read_to_string(&source).unwrap();
    let (shared, original) = hdl.split_once("module pair;").unwrap();
    let (paths, _) = original.split_once("module design;").unwrap();
    fs::write(source, format!(
        "{shared}module pair;{paths}module alternate;{paths}module design; pair A(); alternate B(); pair C(); alternate D(); endmodule\n"
    )).unwrap();
    let tcl = dir.path().join("constraints.tcl");
    let script = fs::read_to_string(&tcl).unwrap();
    for (source, added) in [("A", "C"), ("B", "D")] {
        let selector = format!("[get_cells {source}/");
        for row in script.lines().filter(|row| row.contains(&selector)) {
            append_joint_mode_clause(
                &dir,
                &row.replace(&selector, &format!("[get_cells {added}/")),
            );
        }
    }
    append_joint_mode_clause(&dir, &format!(
        "current_block alternate {{\nset_property RT_PREFERRED_MODE {{fast trunk100}} [get_nets t]\n{right}\n}}"
    ));
    dir
}

#[test]
fn disjoint_declaring_blocks_preserve_global_failure_order() {
    use fabric_engine::{
        verilog, verilog_constraints::ConstraintRejection, verilog_resolution::ResolutionFailure,
    };
    let diagnostic = |error: anyhow::Error| {
        if let Some(rejected) = error.downcast_ref::<ConstraintRejection>() {
            return rejected.0.clone();
        }
        if let Some(ResolutionFailure::Infeasible(candidates)) =
            error.downcast_ref::<ResolutionFailure>()
        {
            if let [candidate] = candidates.as_slice() {
                if let Some(failure) = &candidate.constraint_failure {
                    return failure.clone();
                }
            }
        }
        panic!("{error:#}");
    };
    let dir = disjoint_ranked_panel_pair(
        "set_property RT_REQUIRE_MODE patch100 [get_nets SRC/n]",
        "set_property RT_REQUIRE_MODE trunk100 [get_nets t]",
    );
    for net in ["A/t", "B/t"] {
        append_joint_mode_clause(
            &dir,
            &format!("set_property RT_REQUIRE_MODE fast [get_nets {net}]"),
        );
    }
    let path = dir.path().join("design.json");
    let reference = diagnostic(
        compile_archived(&path, ConstraintMode::Strict)
            .err()
            .unwrap(),
    );
    assert_eq!(
        reference.diagnostics[0].message,
        "conflicting exact mode/rate requirements on cable B/trunk"
    );
    block_rank_budget_one(&path);
    let actual = diagnostic(
        build_archived_terms(&path, ConstraintMode::Strict)
            .err()
            .unwrap(),
    );
    assert_eq!(actual, reference);
}

fn ranked_path_across_declaring_blocks(
    src_order: &str,
    dst_order: &str,
    incompatible: bool,
) -> tempfile::TempDir {
    let dir = block_ranked_panel_pair(false, "");
    let fixture = root().join("tests/fixtures/verilog/single-panel-route");
    for name in ["design.v", "constraints.tcl"] {
        fs::copy(fixture.join(name), dir.path().join(name)).unwrap();
    }
    for (block, net, hard, order) in [
        ("spr_src_rack", "n", "patch100", src_order),
        ("spr_dst_rack", "s", "fast", dst_order),
    ] {
        let requirement = if incompatible {
            format!("set_property RT_REQUIRE_MODE {hard} [get_nets {net}]\n")
        } else {
            String::new()
        };
        append_joint_mode_clause(
            &dir,
            &format!("current_block {block} {{\nset_property RT_PREFERRED_MODE {{{order}}} [get_nets {net}]\n{requirement}}}"),
        );
    }
    dir
}

#[test]
fn declaring_blocks_rank_one_shared_exported_passive_path() {
    use fabric_engine::build::{
        routes::{cable_connections, ModelSource},
        LocalCell,
    };
    use fabric_engine::verilog;
    for (src, dst, patch, trunk, ranks) in [
        (
            "patch100 fast",
            "patch100 fast",
            "patch100",
            "trunk100",
            [0, 0],
        ),
        ("fast patch100", "fast patch100", "fast", "fast", [0, 0]),
        (
            "fast patch100",
            "patch100 fast",
            "patch100",
            "trunk100",
            [0, 1],
        ),
    ] {
        let dir = ranked_path_across_declaring_blocks(src, dst, false);
        let manifest = dir.path().join("design.json");
        let reference = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
        assert_eq!(reference.link_configurations.len(), 3);
        for (cable, mode) in [("SRC/patch", patch), ("trunk", trunk), ("DST/patch", patch)] {
            assert_eq!(reference.link_configurations[cable].mode, mode);
        }
        let assessments: Vec<_> = reference
            .preference_assessments
            .iter()
            .map(|row| (row.target.as_str(), row.cable.as_str(), row.rank))
            .collect();
        assert_eq!(
            assessments,
            [
                ("DST/s", "DST/patch", ranks[0]),
                ("SRC/n", "SRC/patch", ranks[1])
            ]
        );
        assert_eq!(reference.fabric.connections.len(), 1);
        assert_eq!(reference.fabric.connections[0].segment_cable_ids.len(), 3);
        fabric_engine::physical_routes::diagnose_physical_routes(std::sync::Arc::new(
            reference.fabric.clone(),
        ))
        .unwrap();
        let expected_connections = reference.fabric.connections.clone();
        let model = compare_ranked_passive_archive(dir, reference, None);
        for (name, definition) in [("SRC", "spr_src_rack"), ("DST", "spr_dst_rack")] {
            let child = model.cells[&model.root]
                .iter()
                .find(|cell| cell.name == name)
                .unwrap();
            let term = model.variant_term_at(name).unwrap_or(child.child);
            assert_eq!(model.terms[&term].label, definition);
        }
        let source = ModelSource::new(&model, &model);
        let trunk = model
            .chain_of_path("trunk")
            .unwrap()
            .into_iter()
            .map(LocalCell)
            .collect::<Vec<_>>();
        assert_eq!(
            cable_connections(&source, &trunk).unwrap(),
            expected_connections
        );
    }
}

#[test]
fn declaring_blocks_reject_incompatible_modes_on_the_shared_passive_path() {
    use fabric_engine::verilog_resolution::ResolutionFailure;
    use fabric_engine::{verilog, verilog_constraints::ConstraintRejection};

    let diagnostic = |error: anyhow::Error| {
        if let Some(rejected) = error.downcast_ref::<ConstraintRejection>() {
            return rejected.0.clone();
        }
        if let Some(ResolutionFailure::Infeasible(candidates)) =
            error.downcast_ref::<ResolutionFailure>()
        {
            if let [candidate] = candidates.as_slice() {
                if let Some(failure) = &candidate.constraint_failure {
                    return failure.clone();
                }
            }
        }
        panic!("{error:#}");
    };
    let dir = ranked_path_across_declaring_blocks("patch100 fast", "patch100 fast", true);
    let manifest = dir.path().join("design.json");
    let reference = diagnostic(compile_archived(&manifest, ConstraintMode::Strict).unwrap_err());
    let [row] = reference.diagnostics.as_slice() else {
        panic!("{reference:?}");
    };
    assert!(
        row.message
            .contains("no common configured physical mode across passive path"),
        "{reference}"
    );
    assert_eq!(row.obligations.len(), 2);
    for scope in ["SRC", "DST"] {
        assert!(row
            .obligations
            .iter()
            .any(|clause| clause.scope.as_deref() == Some(scope)));
    }
    block_rank_budget_one(&manifest);
    let actual = diagnostic(build_archived_terms(&manifest, ConstraintMode::Strict).unwrap_err());
    assert_eq!(actual, reference);
}

fn nested_passive_mode_panel_pair(inner_clauses: &str) -> tempfile::TempDir {
    let dir = disjoint_ranked_panel_pair("", inner_clauses);
    prefer_slow_patch_by_name(&dir);
    let source = dir.path().join("design.v");
    let hdl = fs::read_to_string(&source).unwrap();
    let nested = hdl.replace(
        "endmodule\nmodule alternate;",
        "alternate inner(); endmodule\nmodule alternate;",
    );
    assert_ne!(nested, hdl);
    fs::write(source, nested).unwrap();
    let script = fs::read_to_string(dir.path().join("constraints.tcl")).unwrap();
    for line in script.lines().filter(|line| line.contains("[get_cells B/")) {
        for owner in ["A", "C"] {
            append_joint_mode_clause(
                &dir,
                &line.replace("[get_cells B/", &format!("[get_cells {owner}/inner/")),
            );
        }
    }
    for (name, path) in [
        ("outer_A", "A"),
        ("inner_A", "A/inner"),
        ("outer_B", "B"),
        ("outer_C", "C"),
        ("inner_C", "C/inner"),
        ("outer_D", "D"),
    ] {
        append_joint_mode_clause(
            &dir,
            &format!(
                "create_network_domain {name}\n\
                 set_property RT_REACHABILITY_TERMINALS [get_pins {path}/SRC/node/p] [get_domains {name}]"
            ),
        );
    }
    dir
}

#[test]
fn nested_passive_mode_declaring_blocks_select_each_closed_route() {
    use fabric_engine::verilog;

    let dir = nested_passive_mode_panel_pair("");
    let manifest = dir.path().join("design.json");
    let script = dir.path().join("constraints.tcl");
    let authored = fs::read_to_string(&script).unwrap();
    let unmentioned = authored.replace(
        "set_property RT_PREFERRED_MODE {fast trunk100} [get_nets t]\n",
        "",
    );
    assert_ne!(unmentioned, authored);
    fs::write(&script, unmentioned).unwrap();
    let default = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
    assert_eq!(
        default.link_configurations["A/inner/trunk"].mode,
        "trunk100"
    );
    fs::write(script, authored).unwrap();
    let reference = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
    fabric_engine::native_reachability_scope_contract(&reference.fabric).unwrap();
    fabric_engine::physical_routes::diagnose_physical_routes(std::sync::Arc::new(
        reference.fabric.clone(),
    ))
    .unwrap();
    assert_eq!(reference.fabric.required_reachability_domains.len(), 6);
    assert_eq!(reference.fabric.connections.len(), 6);
    assert_eq!(reference.link_configurations.len(), 18);
    let expectations = [
        ("A", "trunk100", "a_patch100"),
        ("A/inner", "fast", "fast"),
        ("B", "fast", "fast"),
        ("C", "trunk100", "a_patch100"),
        ("C/inner", "fast", "fast"),
        ("D", "fast", "fast"),
    ];
    for (prefix, trunk, patch) in expectations {
        assert_eq!(
            reference.link_configurations[&format!("{prefix}/trunk")].mode,
            trunk
        );
        for end in ["SRC", "DST"] {
            assert_eq!(
                reference.link_configurations[&format!("{prefix}/{end}/patch")].mode,
                patch
            );
        }
    }
    let mut expected_ranks = expectations
        .into_iter()
        .map(|(owner, _, _)| (format!("{owner}/t"), format!("{owner}/trunk"), 0))
        .collect::<Vec<_>>();
    expected_ranks.sort();
    assert_eq!(
        reference
            .preference_assessments
            .iter()
            .map(|row| (row.target.clone(), row.cable.clone(), row.rank))
            .collect::<Vec<_>>(),
        expected_ranks
    );
    let routes = reference.fabric.connections.clone();
    let model = compare_ranked_passive_archive(dir, reference, None);
    compare_saved_passive_paths(&model, &routes);
}

#[test]
fn nested_passive_mode_declaring_blocks_preserve_first_incompatible_route() {
    use fabric_engine::{
        verilog, verilog_constraints::ConstraintRejection, verilog_resolution::ResolutionFailure,
    };
    let diagnostic = |error: anyhow::Error| {
        if let Some(rejected) = error.downcast_ref::<ConstraintRejection>() {
            return rejected.0.clone();
        }
        if let Some(ResolutionFailure::Infeasible(candidates)) =
            error.downcast_ref::<ResolutionFailure>()
        {
            if let [candidate] = candidates.as_slice() {
                if let Some(failure) = &candidate.constraint_failure {
                    return failure.clone();
                }
            }
        }
        panic!("{error:#}");
    };
    let dir = nested_passive_mode_panel_pair(
        "set_property RT_REQUIRE_MODE trunk100 [get_nets t]\n\
         set_property RT_REQUIRE_RATE_BPS 200000000000 [get_nets t]",
    );
    let manifest = dir.path().join("design.json");
    let reference = diagnostic(compile_archived(&manifest, ConstraintMode::Strict).unwrap_err());
    let [row] = reference.diagnostics.as_slice() else {
        panic!("{reference:?}");
    };
    assert!(
        row.message.contains(
            "no compatible configured mode/rate satisfies hard requirements on cable A/inner/trunk"
        ),
        "{reference}"
    );
    assert_eq!(row.obligations.len(), 2);
    assert!(row
        .obligations
        .iter()
        .all(|clause| clause.scope.as_deref() == Some("A/inner")));
    block_rank_budget_one(&manifest);
    let actual = diagnostic(build_archived_terms(&manifest, ConstraintMode::Strict).unwrap_err());
    assert_eq!(actual, reference);
}

#[test]
fn nested_passive_mode_declaring_blocks_compose_enclosing_hard_mode() {
    use fabric_engine::verilog;

    for (order, outside_mode) in [("fast trunk100", "fast"), ("trunk100 fast", "trunk100")] {
        let dir = nested_passive_mode_panel_pair("");
        let script = dir.path().join("constraints.tcl");
        let original = fs::read_to_string(&script).unwrap();
        assert!(original.contains("RT_PREFERRED_MODE {fast trunk100}"));
        fs::write(
            &script,
            original.replace(
                "RT_PREFERRED_MODE {fast trunk100}",
                &format!("RT_PREFERRED_MODE {{{order}}}"),
            ),
        )
        .unwrap();
        append_joint_mode_clause(
            &dir,
            "current_block pair { set_property RT_REQUIRE_MODE trunk100 [get_nets inner/t] }",
        );
        let manifest = dir.path().join("design.json");
        let reference = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
        assert_eq!(reference.fabric.connections.len(), 6);
        assert_eq!(reference.link_configurations.len(), 18);
        for (owner, mode) in [
            ("A", "trunk100"),
            ("A/inner", "trunk100"),
            ("B", outside_mode),
            ("C", "trunk100"),
            ("C/inner", "trunk100"),
            ("D", outside_mode),
        ] {
            assert_eq!(
                reference.link_configurations[&format!("{owner}/trunk")].mode,
                mode,
                "{owner}"
            );
        }
        let inner_rank = u64::from(order == "fast trunk100");
        let expected_ranks = [
            ("A/t", 0),
            ("A/inner/t", inner_rank),
            ("B/t", 0),
            ("C/t", 0),
            ("C/inner/t", inner_rank),
            ("D/t", 0),
        ];
        let mut expected_ranks = expected_ranks.to_vec();
        expected_ranks.sort_unstable();
        assert_eq!(
            reference
                .preference_assessments
                .iter()
                .map(|row| (row.target.as_str(), row.rank))
                .collect::<Vec<_>>(),
            expected_ranks
        );
        let routes = reference.fabric.connections.clone();
        let model = compare_ranked_passive_archive(dir, reference, None);
        compare_saved_passive_paths(&model, &routes);
    }
}

#[test]
fn nested_passive_mode_enclosing_hard_preserves_first_incompatible_route() {
    use fabric_engine::{
        verilog, verilog_constraints::ConstraintRejection, verilog_resolution::ResolutionFailure,
    };
    use std::collections::BTreeSet;

    let diagnostic = |error: anyhow::Error| {
        if let Some(rejected) = error.downcast_ref::<ConstraintRejection>() {
            return rejected.0.clone();
        }
        if let Some(ResolutionFailure::Infeasible(candidates)) =
            error.downcast_ref::<ResolutionFailure>()
        {
            if let [candidate] = candidates.as_slice() {
                if let Some(failure) = &candidate.constraint_failure {
                    return failure.clone();
                }
            }
        }
        panic!("{error:#}");
    };
    let dir = nested_passive_mode_panel_pair(
        "set_property RT_REQUIRE_RATE_BPS 200000000000 [get_nets t]",
    );
    append_joint_mode_clause(
        &dir,
        "current_block pair { set_property RT_REQUIRE_MODE trunk100 [get_nets inner/t] }",
    );
    let manifest = dir.path().join("design.json");
    let reference = diagnostic(compile_archived(&manifest, ConstraintMode::Strict).unwrap_err());
    let [row] = reference.diagnostics.as_slice() else {
        panic!("{reference:?}");
    };
    assert!(
        row.message.contains(
            "no compatible configured mode/rate satisfies hard requirements on cable A/inner/trunk"
        ),
        "{reference}"
    );
    assert_eq!(
        row.obligations
            .iter()
            .map(|clause| clause.scope.as_deref())
            .collect::<BTreeSet<_>>(),
        BTreeSet::from([Some("A"), Some("A/inner")])
    );
    block_rank_budget_one(&manifest);
    let actual = diagnostic(build_archived_terms(&manifest, ConstraintMode::Strict).unwrap_err());
    assert_eq!(actual, reference);
}

#[test]
fn one_affine_cable_run_can_select_modes_for_distinct_physical_cells() {
    use fabric_engine::{model_store, term_graph::Val, verilog};

    for width in [2, 8, 32] {
        let dir = tempfile::tempdir().unwrap();
        let direct = root().join("tests/fixtures/verilog/direct");
        fs::copy(direct.join("design.json"), dir.path().join("design.json")).unwrap();
        let mut specs: Value =
            serde_json::from_slice(&fs::read(direct.join("devices.json")).unwrap()).unwrap();
        let mut fast = specs["components"][0]["modes"][0].clone();
        fast["id"] = json!("eth200");
        fast["rate_bps"]["literal"] = json!(200_000_000_000u64);
        for component in specs["components"].as_array_mut().unwrap() {
            component["modes"]
                .as_array_mut()
                .unwrap()
                .push(fast.clone());
        }
        let selected = |index| {
            if index < width / 2 {
                ("eth100", 100_000_000_000i64)
            } else {
                ("eth200", 200_000_000_000i64)
            }
        };
        let pins: Vec<_> = (0..width).map(|index| format!("p{index}")).collect();
        let server = &mut specs["components"][0];
        server["interfaces"]["uplink"]["binding"]["terminals"] = json!(pins);
        server["terminals"] = json!(pins.iter().enumerate().map(|(index, id)| {
            json!({"id":id, "logical_index":index, "connector":"LcDuplex", "modes":[selected(index).0]})
        }).collect::<Vec<_>>());
        for terminal in specs["components"][1]["terminals"].as_array_mut().unwrap() {
            terminal["modes"] = json!(["eth100", "eth200"]);
        }
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        let mut hdl = format!(
            r#"(* blackbox, rt_spec = "example.server.v1" *)
module server(inout wire [{last}:0] uplink); endmodule
(* blackbox, rt_spec = "example.fiber.v1" *)
module fiber(inout wire a, b); endmodule
module design;
    wire [{last}:0] a, b;
    server left(.uplink(a)); server right(.uplink(b));
"#,
            last = width - 1
        );
        if width == 2 {
            for index in 0..width {
                hdl.push_str(&format!(
                    "    fiber cable{index}(.a(a[{index}]), .b(b[{index}]));\n"
                ));
            }
        } else {
            hdl.push_str(&format!(
                r#"    genvar i;
    generate for (i = 0; i < {width}; i = i + 1) begin:links
        fiber cable(.a(a[i]), .b(b[i]));
    end endgenerate
"#
            ));
        }
        hdl.push_str("endmodule\n");
        let source = dir.path().join("design.v");
        fs::write(&source, hdl).unwrap();
        let independent = compile_archived(&source, ConstraintMode::Strict).unwrap();
        let expected: BTreeMap<_, _> = (0..width)
            .map(|index| {
                let name = if width == 2 {
                    format!("cable{index}")
                } else {
                    format!("links[{index}]/cable")
                };
                (name, selected(index))
            })
            .collect();
        assert_eq!(independent.link_configurations.len(), width);
        for (name, &(mode, rate)) in &expected {
            let cable = &independent.link_configurations[name];
            assert_eq!(cable.mode, mode, "{name}");
            assert_eq!(cable.rate_bps, Some(rate as u64), "{name}");
        }

        let expansions = model_store::flat_expansions_on_this_thread();
        let built = build_archived_terms(&source, ConstraintMode::Strict)
            .expect("distinct cable cells can select different modes")
            .stored;
        let archive = tempfile::tempdir().unwrap();
        build_test_archive(&source, archive.path(), ConstraintMode::Strict, false).unwrap();
        dir.close().unwrap();
        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        let _ = &built;
        let choices: CableModeChoices = serde_json::from_str(
            saved
                .graph
                .term_fact(i64::from(saved.model.root.0), "cable_mode_choices")
                .expect("root cable_mode_choices"),
        )
        .unwrap();
        assert_eq!(choices.regions.len(), 2, "{width} cables");
        let mut actual = BTreeMap::new();
        for region in &choices.regions {
            let [(base, steps)] = region.path.as_slice() else {
                panic!("a local cable path: {:?}", region.path);
            };
            let cells = i64::try_from(region.axes[0]).unwrap();
            let mut live = steps.iter().copied().filter(|&step| step != 0);
            let step = live.next().unwrap_or(0);
            assert!(
                live.next().is_none() && (step != 0 || cells == 1),
                "{:?}",
                region.path
            );
            let ty = fabric_model::normalized::TermKey(region.cable_type);
            let rate =
                i64::try_from(rate_for_spec_mode(&saved, ty, &region.mode).unwrap()).unwrap();
            for index in 0..cells {
                let slot = usize::try_from(base + step * index).unwrap();
                let cell = &saved.model.cells_of(saved.model.root)[slot];
                assert_eq!(cell.child, ty);
                assert!(actual
                    .insert(cell.name.clone(), (region.mode.as_str(), rate))
                    .is_none());
            }
        }
        assert_eq!(actual, expected, "{width} cables");
        let configured = fabric_engine::term_graph::link_configurations(&saved).unwrap();
        assert_eq!(configured.len(), 2);
        for class in configured {
            assert_eq!(class.cables, (width / 2) as u128);
            assert_eq!(
                class.rate_bps,
                Some(if class.mode == "eth100" {
                    100_000_000_000
                } else {
                    assert_eq!(class.mode, "eth200");
                    200_000_000_000
                })
            );
        }
        assert_eq!(model_store::flat_expansions_on_this_thread(), expansions);
    }
}

#[test]
fn a_shared_physical_cable_refuses_incompatible_lane_modes() {
    use fabric_engine::verilog;

    let dir = tempfile::tempdir().unwrap();
    let fixture = root().join("tests/fixtures/verilog/lane-trace-direct");
    for name in ["design.v", "design.json", "constraints.tcl"] {
        fs::copy(fixture.join(name), dir.path().join(name)).unwrap();
    }
    let mut specs: Value =
        serde_json::from_slice(&fs::read(fixture.join("devices.json")).unwrap()).unwrap();
    for component in specs["components"].as_array_mut().unwrap() {
        let kind = component["kind"].as_str().unwrap();
        if !matches!(kind, "computer" | "switch" | "cable") {
            continue;
        }
        let mut slow = component["modes"][0].clone();
        slow["id"] = json!("slow50");
        slow["rate_bps"]["literal"] = json!(50_000_000_000u64);
        component["modes"].as_array_mut().unwrap().push(slow);
        let cable = component["kind"] == "cable";
        for (lane, terminal) in component["terminals"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .enumerate()
        {
            if cable {
                terminal["modes"] = json!(["ethernet", "slow50"]);
            } else if lane == 1 {
                terminal["modes"] = json!(["slow50"]);
            }
        }
    }
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    let source = dir.path().join("design.v");
    let flat = compile_archived(&source, ConstraintMode::Strict)
        .err()
        .expect("one physical cable cannot select two modes");
    let term = build_archived_terms(&source, ConstraintMode::Strict)
        .err()
        .expect("the normalized build must refuse the same physical cable");
    let flat = format!("{flat:#}");
    let term = format!("{term:#}");
    assert!(
        flat.contains("cable RACK/faces[0]/cable has no compatible physical protocol mode"),
        "{flat}"
    );
    assert_eq!(
        term,
        "cable RACK/faces[0]/cable has no compatible physical protocol mode"
    );
}

#[test]
fn sibling_panel_paths_keep_their_own_cable_modes() {
    use fabric_engine::{model_store, term_graph::Val, verilog};
    let dir = panel_route(|_| vec![("fast", 200_000_000_000), ("slow", 100_000_000_000)]);
    let hdl = dir.path().join("design.v");
    let mut design = fs::read_to_string(&hdl)
        .unwrap()
        .replace("module design;", "module pair;");
    design.push_str("module design; pair A(); pair B(); endmodule\n");
    fs::write(hdl, design).unwrap();
    let constraints = dir.path().join("constraints.tcl");
    let placement = fs::read_to_string(&constraints).unwrap();
    let mut tcl = String::new();
    for (scope, mode) in [("A", "fast"), ("B", "slow")] {
        tcl.push_str(&placement.replace("[get_cells ", &format!("[get_cells {scope}/")));
        tcl.push_str(&format!(
            "set_property RT_REQUIRE_MODE {mode} [get_nets {scope}/t]\n"
        ));
    }
    tcl.push_str("set_property RT_MIN_RATE_BPS 200000000000 [get_nets A/t]\nset_property RT_MAX_LENGTH_MM 5000 [get_nets B/u]\n");
    fs::write(constraints, tcl).unwrap();
    let manifest = dir.path().join("design.json");
    let independent = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
    let model = build_archived_terms(&manifest, ConstraintMode::Strict)
        .unwrap()
        .stored;
    let archive = tempfile::tempdir().unwrap();
    build_test_archive(&manifest, archive.path(), ConstraintMode::Strict, false).unwrap();
    dir.close().unwrap();
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    assert_eq!(independent.link_configurations.len(), 6);
    compare_saved_cable_modes(&model, &saved, &independent);
    for (name, cable) in independent.link_configurations {
        let expected = if name.starts_with("A/") {
            "fast"
        } else {
            "slow"
        };
        assert_eq!(cable.mode, expected, "{name}");
        let _ = &model;
        let (actual_mode, actual_rate) = cable_mode_at(&saved, &name);
        assert_eq!(actual_mode, cable.mode, "{name}");
        assert_eq!(actual_rate, cable.rate_bps, "{name}");
    }
}

#[test]
fn conflicting_rates_across_panels_name_the_complete_path_and_both_nets() {
    use fabric_engine::{
        verilog, verilog_constraints::ConstraintRejection, verilog_resolution::ResolutionFailure,
    };
    use fabric_verilog::constraint_diagnostics::ConstraintFailure;
    fn cause(error: &anyhow::Error) -> &ConstraintFailure {
        if let Some(rejected) = error.downcast_ref::<ConstraintRejection>() {
            return &rejected.0;
        }
        match error.downcast_ref::<ResolutionFailure>() {
            Some(ResolutionFailure::Infeasible(candidates)) if candidates.len() == 1 => {
                candidates[0].constraint_failure.as_ref().unwrap()
            }
            _ => panic!("unexpected error {error:#}"),
        }
    }
    let dir = panel_route(|_| vec![("fast", 200_000_000_000), ("slow", 100_000_000_000)]);
    let tcl = dir.path().join("constraints.tcl");
    let mut constraints = fs::read_to_string(&tcl).unwrap();
    constraints.push_str("set_property RT_REQUIRE_MODE slow [get_nets t]\nset_property RT_REQUIRE_MODE fast [get_nets SRC/n]\n");
    let manifest = dir.path().join("design.json");
    for extra in [
        "",
        "set_property RT_PREFERRED_MODE {fast slow} [get_nets DST/s]\n",
    ] {
        if !extra.is_empty() {
            let mut project: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
            project["objectives"] = json!(["RT_PREFERRED_MODE"]);
            fs::write(&manifest, project.to_string()).unwrap();
        }
        fs::write(&tcl, format!("{constraints}{extra}")).unwrap();
        let independent = compile_archived(&manifest, ConstraintMode::Strict)
            .err()
            .unwrap();
        let normalized = build_archived_terms(&manifest, ConstraintMode::Strict)
            .err()
            .unwrap();
        let failure = cause(&independent);
        let message = failure.to_string();
        for part in [
            "no common configured physical mode",
            "SRC/patch",
            "DST/patch",
            "trunk",
            "SRC/n",
            " on t ",
        ] {
            assert!(message.contains(part), "{message}");
        }
        assert_eq!(cause(&normalized), failure);
    }
}

#[test]
fn conflicting_ranked_paths_name_the_first_natural_endpoint() {
    use fabric_engine::{verilog, verilog_constraints::ConstraintRejection};
    let dir = panel_route(|_| vec![("fast", 200_000_000_000), ("slow", 100_000_000_000)]);
    let path = dir.path().join("design.v");
    let mut hdl = fs::read_to_string(&path)
        .unwrap()
        .replace("module design;", "module pair;");
    hdl.push_str(
        "module design; genvar i; for (i=2;i<=10;i=i+8) begin: sites pair rack(); end endmodule\n",
    );
    fs::write(path, hdl).unwrap();
    let tcl = dir.path().join("constraints.tcl");
    let placements = fs::read_to_string(&tcl).unwrap();
    let mut constraints = String::new();
    for scope in ["sites[10]/rack", "sites[2]/rack"] {
        for line in placements.lines() {
            let (command, target) = line.split_once("[get_cells ").unwrap();
            let target = target.strip_suffix(']').unwrap();
            constraints.push_str(&format!("{command}[get_cells {{{scope}/{target}}}]\n"));
        }
        constraints.push_str(&format!("set_property RT_REQUIRE_MODE slow [get_nets {{{scope}/t}}]\nset_property RT_REQUIRE_MODE fast [get_nets {{{scope}/SRC/n}}]\nset_property RT_PREFERRED_MODE {{fast slow}} [get_nets {{{scope}/DST/s}}]\n"));
    }
    fs::write(tcl, constraints).unwrap();
    let manifest = dir.path().join("design.json");
    let mut project: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    project["objectives"] = json!(["RT_PREFERRED_MODE"]);
    fs::write(&manifest, project.to_string()).unwrap();
    let failure = |error: anyhow::Error| {
        if let Some(rejected) = error.downcast_ref::<ConstraintRejection>() {
            return rejected.0.clone();
        }
        use fabric_engine::verilog_resolution::ResolutionFailure;
        let Some(ResolutionFailure::Infeasible(candidates)) =
            error.downcast_ref::<ResolutionFailure>()
        else {
            panic!("{error:#}");
        };
        let [candidate] = candidates.as_slice() else {
            panic!("{error:#}")
        };
        candidate.constraint_failure.clone().unwrap()
    };
    let flat = failure(
        compile_archived(&manifest, ConstraintMode::Strict)
            .err()
            .unwrap(),
    );
    assert!(flat.to_string().contains("sites[2]/rack/trunk"), "{flat}");
    let terms = failure(
        build_archived_terms(&manifest, ConstraintMode::Strict)
            .err()
            .unwrap(),
    );
    assert_eq!(terms, flat, "ordered ranked passive failure");
}

#[test]
fn a_passive_path_whose_cables_share_modes_is_decided_by_the_types() {
    // Every cable has "fast" 200 and "slow" 100: the tuples agree and every cable takes "fast"
    // whatever the order of the cables.
    let dir = panel_route(|_| vec![("fast", 200_000_000_000), ("slow", 100_000_000_000)]);
    let design = dir.path().join("design.v");
    assert_eq!(flat(&design), "ok");
    let words = term_words(&design);
    assert!(
        !words.contains("selection of the cable modes"),
        "the passive path is refused: {words}"
    );
}

#[test]
fn a_passive_path_whose_best_names_sit_in_different_tuples_needs_the_cable_order() {
    use fabric_engine::{model_store, term_graph, verilog};

    // Patch: "a" 100, "b" 200. Trunk: "b" 100, "a" 200. Two tuples are common; the patch's least
    // name is in the 100 tuple and the trunk's in the 200 tuple, so the flat result is the least
    // vector in cable order, which the types of the path do not give.
    for (trunk, mode, rate, placements) in [
        ("trunk", "b", 100_000_000_000, 1),
        ("AA_trunk", "a", 200_000_000_000, 1),
        ("AA_trunk", "a", 200_000_000_000, 2),
    ] {
        let dir = name_ordered_panel_route();
        let source = dir.path().join("design.v");
        let hdl = fs::read_to_string(&source).unwrap();
        let mut hdl = hdl.replace("spr_trunk trunk(", &format!("spr_trunk {trunk}("));
        if placements == 2 {
            hdl = hdl.replace("module design;", "module pair;");
            hdl.push_str("module design; pair A(); pair B(); endmodule\n");
            let tcl = dir.path().join("constraints.tcl");
            let script = fs::read_to_string(&tcl).unwrap();
            fs::write(
                tcl,
                script.replace("[get_cells ", "[get_cells A/")
                    + &script.replace("[get_cells ", "[get_cells B/"),
            )
            .unwrap();
        }
        fs::write(source, hdl).unwrap();
        let manifest = dir.path().join("design.json");
        let flat = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
        assert!(flat.preference_assessments.is_empty());
        assert!(flat.resolution.objectives.is_empty());
        let cable = if placements == 2 {
            format!("A/{trunk}")
        } else {
            trunk.to_owned()
        };
        let configured = &flat.link_configurations[&cable];
        assert_eq!(
            (configured.mode.as_str(), configured.rate_bps),
            (mode, Some(rate))
        );
        assert_eq!(flat.link_configurations.len(), 3 * placements);
        assert!(flat
            .link_configurations
            .values()
            .all(|c| c.rate_bps == Some(rate)));
        block_rank_budget_one(&manifest);
        let expansions = model_store::flat_expansions_on_this_thread();
        let build = build_archived_terms(&manifest, ConstraintMode::Strict).unwrap();
        let output = tempfile::tempdir().unwrap();
        let sealed =
            build_test_archive(&manifest, output.path(), ConstraintMode::Strict, false).unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        let again = rebuild_test_archive(
            &manifest,
            replay_dir.path(),
            ConstraintMode::Strict,
            &sealed.seal,
        )
        .unwrap();
        assert_eq!(
            (&sealed.seal.model_id, &sealed.seal.sha256),
            (&again.model_id, &again.sha256)
        );
        dir.close().unwrap();
        let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert!(saved.producer.get("preference_assessments").is_none());
        if placements == 2 {
            let pair = resolve_instance_in(&saved.model, "A").term;
            assert_eq!(resolve_instance_in(&saved.model, "B").term, pair);
            assert_eq!(saved.model.placement_counts[&pair], 2);
        }
        assert_eq!(saved.optical_budgets().unwrap(), flat.optical_budgets);
        compare_saved_passive_paths(&saved.model, &flat.fabric.connections);
        compare_saved_cable_modes(&build.stored, &saved, &flat);
        let mut selected = BTreeMap::new();
        for class in term_graph::link_configurations(&saved).unwrap() {
            *selected
                .entry((class.mode, class.rate_bps, class.length_nm))
                .or_insert(0) += class.cables;
        }
        let mut expected = BTreeMap::new();
        for cable in flat.link_configurations.values() {
            *expected
                .entry((cable.mode.clone(), cable.rate_bps, cable.length_nm))
                .or_insert(0) += 1;
        }
        assert_eq!(selected, expected);
        assert_eq!(model_store::flat_expansions_on_this_thread(), expansions);
    }
}

fn name_ordered_panel_route() -> tempfile::TempDir {
    panel_route(|id| match id {
        "spr.patch.v1" => vec![("a", 100_000_000_000), ("b", 200_000_000_000)],
        "spr.trunk.v1" => vec![("b", 100_000_000_000), ("a", 200_000_000_000)],
        _ => vec![("x", 100_000_000_000), ("y", 200_000_000_000)],
    })
}

#[test]
fn unranked_passive_defaults_preserve_an_authored_cable_rate() {
    use fabric_engine::{model_store, term_graph, verilog};

    let dir = name_ordered_panel_route();
    let source = dir.path().join("design.v");
    let hdl = fs::read_to_string(&source).unwrap();
    fs::write(
        source,
        hdl.replace("spr_trunk trunk(", "spr_trunk AA_trunk("),
    )
    .unwrap();
    // AA_trunk would choose 200 Gbit/s by cable-name order alone.
    append_joint_mode_clause(
        &dir,
        "set_property RT_REQUIRE_RATE_BPS 100000000000 [get_nets t]",
    );
    let manifest = dir.path().join("design.json");
    let flat = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
    assert_eq!(flat.link_configurations["AA_trunk"].mode, "b");
    assert!(flat
        .link_configurations
        .values()
        .all(|cable| cable.rate_bps == Some(100_000_000_000)));
    block_rank_budget_one(&manifest);
    let output = tempfile::tempdir().unwrap();
    build_test_archive(&manifest, output.path(), ConstraintMode::Strict, false).unwrap();
    dir.close().unwrap();
    let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    let configurations = term_graph::link_configurations(&saved).unwrap();
    assert_eq!(
        configurations
            .iter()
            .map(|class| class.cables)
            .sum::<u128>(),
        3
    );
    assert!(configurations
        .iter()
        .all(|class| class.rate_bps == Some(100_000_000_000)));
    assert!(saved.producer.get("preference_assessments").is_none());
    compare_saved_passive_paths(&saved.model, &flat.fabric.connections);
}

#[test]
fn unranked_passive_replay_distinguishes_an_authored_mode_like_module_name() {
    use fabric_engine::{model_store, verilog};

    let dir = panel_route(|_| vec![("fast", 200_000_000_000)]);
    let source = dir.path().join("design.v");
    let hdl = fs::read_to_string(&source).unwrap();
    let literal = "spr_trunk@#mode=000000000000";
    fs::write(source, hdl.replace("spr_trunk", &format!("\\{literal} "))).unwrap();
    let manifest = dir.path().join("design.json");
    let flat = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
    assert_eq!(flat.link_configurations["trunk"].mode, "fast");
    block_rank_budget_one(&manifest);
    let output = tempfile::tempdir().unwrap();
    build_test_archive(&manifest, output.path(), ConstraintMode::Strict, false).unwrap();
    dir.close().unwrap();
    let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    let trunk = resolve_instance_in(&saved.model, "trunk");
    assert_eq!(saved.model.terms[&trunk.term].label, literal);
    let &(owner, slot) = trunk.chain.last().unwrap();
    assert_eq!(
        saved.model.cells_of(owner)[slot.index()].original_module,
        literal
    );
    compare_saved_passive_paths(&saved.model, &flat.fabric.connections);
}

/// Repeated leaf scopes coupled to one hub scope (RT-ARCH-1020 step 2): `leaves` copies of
/// `groupA` (three fiber down cables to the hub's peers, two steady up cables), each scope the
/// `core` cell of the block, and one `hubm` whose peers are the far ends of every leaf's down
/// cables (up in the hub's bound) and whose three servers are down members on fiber cables of
/// their own.
fn coupled_repeated(leaves: usize, hub_ratio: &str) -> tempfile::TempDir {
    let dir = accounting_many("deduedeudeuu");
    let mut specs: Value =
        serde_json::from_slice(&fs::read(dir.path().join("devices.json")).unwrap()).unwrap();
    let mut peer_b = specs["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "example.peer.v1")
        .unwrap()
        .clone();
    peer_b["id"] = json!("example.peer_b.v1");
    specs["components"].as_array_mut().unwrap().push(peer_b);
    // The hub's own down servers are a type of their own: the type-level check of the members of
    // one scope would otherwise read a leaf server as a member of the hub's bound.
    let mut server_h = specs["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "example.server.v1")
        .unwrap()
        .clone();
    server_h["id"] = json!("example.server_h.v1");
    specs["components"].as_array_mut().unwrap().push(server_h);
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    let head = fs::read_to_string(dir.path().join("design.v"))
        .unwrap()
        .split("module accounting;")
        .next()
        .unwrap()
        .to_owned()
        + "(* blackbox, rt_spec = \"example.peer_b.v1\" *) module peer_b(inout wire uplink); endmodule\n\
           (* blackbox, rt_spec = \"example.server_h.v1\" *) module server_h(inout wire uplink); endmodule\n";
    let hub_p = 3 * leaves;
    let list = |prefix: &str, n: usize| {
        (0..n)
            .map(|i| format!("{prefix}{i}"))
            .collect::<Vec<_>>()
            .join(",")
    };
    let core_a = format!(
        "module core_a(inout wire {});\n{}{}endmodule\nmodule groupA(inout wire {});\n core_a core({});\nendmodule\n",
        format!("{},{}", list("s", 3), list("t", 2)),
        (0..3).map(|i| format!("server s_{i}(.uplink(s{i}));\n")).collect::<String>(),
        (0..2).map(|k| format!("server_up t_{k}(.uplink(t{k}));\n")).collect::<String>(),
        format!("{},{}", list("s", 3), list("t", 2)),
        (0..3)
            .map(|i| format!(".s{i}(s{i})"))
            .chain((0..2).map(|k| format!(".t{k}(t{k})")))
            .collect::<Vec<_>>()
            .join(","),
    );
    let hub_ports = format!("{},{}", list("p", hub_p), list("w", 3));
    let core_h = format!(
        "module core_h(inout wire {hub_ports});\n{}{}endmodule\nmodule hubm(inout wire {hub_ports});\n core_h hc({});\nendmodule\n",
        (0..hub_p).map(|i| format!("peer_b p_{i}(.uplink(p{i}));\n")).collect::<String>(),
        (0..3).map(|j| format!("server_h w_{j}(.uplink(w{j}));\n")).collect::<String>(),
        (0..hub_p)
            .map(|i| format!(".p{i}(p{i})"))
            .chain((0..3).map(|j| format!(".w{j}(w{j})")))
            .collect::<Vec<_>>()
            .join(","),
    );
    let mut top = String::new();
    for k in 0..leaves {
        for i in 0..3 {
            top += &format!(
                "wire as{k}_{i}, hp{k}_{i}; fiber c{k}{i}(.a(as{k}_{i}),.b(hp{k}_{i}));\n"
            );
        }
        for m in 0..2 {
            top += &format!(
                "wire at{k}_{m}, tp{k}_{m}; steady tc{k}{m}(.a(at{k}_{m}),.b(tp{k}_{m})); peer tpeer{k}{m}(.uplink(tp{k}_{m}));\n"
            );
        }
        let conn = (0..3)
            .map(|i| format!(".s{i}(as{k}_{i})"))
            .chain((0..2).map(|m| format!(".t{m}(at{k}_{m})")))
            .collect::<Vec<_>>()
            .join(",");
        top += &format!("groupA a{k}({conn});\n");
    }
    for j in 0..3 {
        top += &format!(
            "wire bw{j}, wp{j}; fiber r{j}(.a(bw{j}),.b(wp{j})); peer wpeer{j}(.uplink(wp{j}));\n"
        );
    }
    let hub_conn = (0..leaves)
        .flat_map(|k| (0..3).map(move |i| format!(".p{}(hp{k}_{i})", 3 * k + i)))
        .chain((0..3).map(|j| format!(".w{j}(bw{j})")))
        .collect::<Vec<_>>()
        .join(",");
    fs::write(
        dir.path().join("design.v"),
        format!(
            "{head}{core_a}{core_h}module top;\n{top}hubm h({hub_conn});\nendmodule\nmodule design; top t(); endmodule\n"
        ),
    )
    .unwrap();
    let pins = |names: Vec<String>| {
        let mut text = String::from("  set pins {}\n");
        for name in names {
            text += &format!("  lappend pins {{*}}[get_pins {name}/uplink]\n");
        }
        text
    };
    let script = format!(
        "current_block groupA {{\n{}  set_property RT_BANDWIDTH_DOWNLINKS $pins [get_cells core]\n{}  set_property RT_BANDWIDTH_UPLINKS $pins [get_cells core]\n  set_property RT_MAX_OVERSUBSCRIPTION {{1 1}} [get_cells core]\n}}\n\
         current_block hubm {{\n{}  set_property RT_BANDWIDTH_DOWNLINKS $pins [get_cells hc]\n{}  set_property RT_BANDWIDTH_UPLINKS $pins [get_cells hc]\n  set_property RT_MAX_OVERSUBSCRIPTION {{{hub_ratio}}} [get_cells hc]\n}}\n",
        pins((0..3).map(|i| format!("core/s_{i}")).collect()),
        pins((0..2).map(|i| format!("core/t_{i}")).collect()),
        pins((0..3).map(|j| format!("hc/w_{j}")).collect()),
        pins((0..hub_p).map(|i| format!("hc/p_{i}")).collect()),
    );
    fs::write(dir.path().join("constraints.tcl"), script).unwrap();
    dir
}

fn repeated_cable(cell: &str, leaves: usize) -> String {
    // member cell path -> the cable cell of the design
    let name = cell.rsplit('/').next().unwrap();
    let leaf = cell
        .split('/')
        .find_map(|part| part.strip_prefix('a').and_then(|n| n.parse::<usize>().ok()));
    let _ = leaves;
    match (name.split_once('_'), leaf) {
        (Some(("s", i)), Some(k)) => format!("t/c{k}{i}"),
        (Some(("t", m)), Some(k)) => format!("t/tc{k}{m}"),
        (Some(("p", i)), None) => {
            let i: usize = i.parse().unwrap();
            format!("t/c{}{}", i / 3, i % 3)
        }
        (Some(("w", j)), None) => format!("t/r{j}"),
        _ => panic!("{cell}"),
    }
}

#[test]
fn repeated_scopes_coupled_to_a_hub_are_decided_jointly_and_equal_flat_per_cable() {
    for (leaves, ratio) in [(2, "1 2"), (2, "1 1"), (3, "1 2")] {
        let dir = coupled_repeated(leaves, ratio);
        let design = dir.path().join("design.v");
        assert_eq!(flat(&design), "ok", "{leaves} {ratio}");
        let built = build(&design).unwrap();
        let cx = built.cx();
        check_bandwidth_analytical("repeated", &cx, &built).unwrap();
        let summary = match bandwidth::assess(&cx).unwrap() {
            Assessed::Complete(summary) => summary,
            Assessed::Refused(reason) => panic!("{leaves} {ratio}: refused: {reason}"),
        };
        let mut compared = 0;
        for scope in &summary.scopes {
            for (chain, _, rate) in &scope.member_rates {
                let cell = fabric_engine::build::constraints::render_chain(cx.ids(), chain);
                // A member's chain is relative to its block: the placement is the scope's. A
                // class entry covers every placement of its term below the same suffix.
                let prefixes: Vec<String> = match (&scope.instance, &scope.under) {
                    (Some(instance), _) => vec![fabric_engine::build::constraints::render_chain(
                        cx.ids(),
                        instance,
                    )],
                    (None, Some((hops, suffix))) => (0
                        ..fabric_engine::build::placement_runs::count(hops))
                        .map(|n| {
                            let p = fabric_engine::build::placement_runs::chain_at(hops, n);
                            let cells: Vec<_> = p
                                .iter()
                                .map(|(_, c)| *c)
                                .chain(suffix.iter().copied())
                                .collect();
                            let terms = fabric_engine::build::wiring::terms_along(
                                &cx,
                                cx.ids().root(),
                                &cells,
                            );
                            let chain: fabric_engine::build::Chain = cells
                                .iter()
                                .enumerate()
                                .map(|(i, c)| (terms[i], *c))
                                .collect();
                            fabric_engine::build::constraints::render_chain(cx.ids(), &chain)
                        })
                        .collect(),
                    (None, None) => vec![String::new()],
                };
                for prefix in prefixes {
                    let full = if prefix.is_empty() {
                        cell.clone()
                    } else {
                        format!("{prefix}/{cell}")
                    };
                    let cable = repeated_cable(&full, leaves);
                    let configured = built.configurations.get(&cable).unwrap().rate_bps;
                    assert_eq!(configured, Some(*rate), "{leaves} {ratio} {cable}");
                    compared += 1;
                }
            }
        }
        assert!(
            compared > 0,
            "{leaves} {ratio}: the joint form decided nothing"
        );
    }
}

/// Identical hub contexts, each coupled to its own leaves (RT-ARCH-1020 step 2, classes): `hubs`
/// placements of `rack`, each holding two `groupA` leaves (three fiber down cables to the rack's
/// own `hc` peers, two steady up cables), the hub `hc` with three servers on fiber cables of
/// their own. Every cable and every member lies inside one placement of `rack`.
fn coupled_classes(hubs: usize) -> tempfile::TempDir {
    let top: String = (0..hubs).map(|h| format!("rack h{h}();\n")).collect();
    coupled_classes_top(&format!("module design;\n{top}endmodule\n"))
}

/// [`coupled_classes`] with the text of the `design` module given (a grid of racks by generate
/// loops, for the full-size law).
fn coupled_classes_top(design: &str) -> tempfile::TempDir {
    let dir = accounting_many("deduedeudeuu");
    let mut specs: Value =
        serde_json::from_slice(&fs::read(dir.path().join("devices.json")).unwrap()).unwrap();
    for (base, id) in [
        ("example.peer.v1", "example.peer_b.v1"),
        ("example.server.v1", "example.server_h.v1"),
    ] {
        let mut component = specs["components"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == base)
            .unwrap()
            .clone();
        component["id"] = json!(id);
        specs["components"].as_array_mut().unwrap().push(component);
    }
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    let head = fs::read_to_string(dir.path().join("design.v"))
        .unwrap()
        .split("module accounting;")
        .next()
        .unwrap()
        .to_owned()
        + "(* blackbox, rt_spec = \"example.peer_b.v1\" *) module peer_b(inout wire uplink); endmodule\n\
           (* blackbox, rt_spec = \"example.server_h.v1\" *) module server_h(inout wire uplink); endmodule\n";
    let list = |prefix: &str, n: usize| {
        (0..n)
            .map(|i| format!("{prefix}{i}"))
            .collect::<Vec<_>>()
            .join(",")
    };
    let leaf_ports = format!("{},{}", list("s", 3), list("t", 2));
    let leaf = format!(
        "module core_a(inout wire {leaf_ports});\n{}{}endmodule\nmodule groupA(inout wire {leaf_ports});\n core_a core({});\nendmodule\n",
        (0..3).map(|i| format!("server s_{i}(.uplink(s{i}));\n")).collect::<String>(),
        (0..2).map(|k| format!("server_up t_{k}(.uplink(t{k}));\n")).collect::<String>(),
        (0..3)
            .map(|i| format!(".s{i}(s{i})"))
            .chain((0..2).map(|k| format!(".t{k}(t{k})")))
            .collect::<Vec<_>>()
            .join(","),
    );
    let hub_ports = format!("{},{}", list("p", 3), list("w", 2));
    let hub = format!(
        "module core_h(inout wire {hub_ports});\n{}{}endmodule\n",
        (0..3)
            .map(|i| format!("peer_b p_{i}(.uplink(p{i}));\n"))
            .collect::<String>(),
        (0..2)
            .map(|j| format!("server_h w_{j}(.uplink(w{j}));\n"))
            .collect::<String>(),
    );
    let mut rack = String::from("module rack;\n");
    for k in 0..1 {
        for i in 0..3 {
            rack += &format!(
                "wire as{k}_{i}, hp{k}_{i}; fiber c{k}{i}(.a(as{k}_{i}),.b(hp{k}_{i}));\n"
            );
        }
        for m in 0..2 {
            rack += &format!(
                "wire at{k}_{m}, tp{k}_{m}; steady tc{k}{m}(.a(at{k}_{m}),.b(tp{k}_{m})); peer tpeer{k}{m}(.uplink(tp{k}_{m}));\n"
            );
        }
        let conn = (0..3)
            .map(|i| format!(".s{i}(as{k}_{i})"))
            .chain((0..2).map(|m| format!(".t{m}(at{k}_{m})")))
            .collect::<Vec<_>>()
            .join(",");
        rack += &format!("groupA a{k}({conn});\n");
    }
    for j in 0..2 {
        rack += &format!(
            "wire bw{j}, wp{j}; fiber r{j}(.a(bw{j}),.b(wp{j})); peer wpeer{j}(.uplink(wp{j}));\n"
        );
    }
    let hub_conn = (0..1)
        .flat_map(|k| (0..3).map(move |i| format!(".p{}(hp{k}_{i})", 3 * k + i)))
        .chain((0..2).map(|j| format!(".w{j}(bw{j})")))
        .collect::<Vec<_>>()
        .join(",");
    rack += &format!("core_h hc({hub_conn});\nendmodule\n");
    fs::write(
        dir.path().join("design.v"),
        format!("{head}{leaf}{hub}{rack}{design}"),
    )
    .unwrap();
    let pins = |names: Vec<String>| {
        let mut text = String::from("  set pins {}\n");
        for name in names {
            text += &format!("  lappend pins {{*}}[get_pins {name}/uplink]\n");
        }
        text
    };
    let script = format!(
        "current_block groupA {{\n{}  set_property RT_BANDWIDTH_DOWNLINKS $pins [get_cells core]\n{}  set_property RT_BANDWIDTH_UPLINKS $pins [get_cells core]\n  set_property RT_MAX_OVERSUBSCRIPTION {{1 1}} [get_cells core]\n}}\n\
         current_block rack {{\n{}  set_property RT_BANDWIDTH_DOWNLINKS $pins [get_cells hc]\n{}  set_property RT_BANDWIDTH_UPLINKS $pins [get_cells hc]\n  set_property RT_MAX_OVERSUBSCRIPTION {{1 2}} [get_cells hc]\n}}\n",
        pins((0..3).map(|i| format!("core/s_{i}")).collect()),
        pins((0..2).map(|i| format!("core/t_{i}")).collect()),
        pins((0..2).map(|j| format!("hc/w_{j}")).collect()),
        pins((0..3).map(|i| format!("hc/p_{i}")).collect()),
    );
    fs::write(dir.path().join("constraints.tcl"), script).unwrap();
    dir
}

#[test]
fn identical_hub_contexts_are_one_class_solved_once_and_equal_flat_per_cable() {
    for hubs in [1usize, 2] {
        let dir = coupled_classes(hubs);
        let design = dir.path().join("design.v");
        assert_eq!(flat(&design), "ok", "{hubs}");
        let built = build(&design).unwrap();
        let cx = built.cx();
        check_bandwidth_analytical("classes", &cx, &built).unwrap();
        bandwidth::reset_listed();
        let summary = match bandwidth::assess(&cx).unwrap() {
            Assessed::Complete(summary) => summary,
            Assessed::Refused(reason) => panic!("{hubs}: refused: {reason}"),
        };
        if hubs > 1 {
            assert_eq!(
                bandwidth::placements_listed(),
                0,
                "{hubs}: placements were listed"
            );
        }
        if hubs == 1 {
            // One placement of each context: the instances, nothing repeated.
            assert!(
                summary.scopes.iter().any(|s| s.instance.is_some()),
                "1: no instance"
            );
            continue;
        }
        // One class entry per touched context, whatever the number of hubs.
        let classes = summary.scopes.iter().filter(|s| s.under.is_some()).count();
        assert!(classes > 0, "{hubs}: no class entry");
        assert!(
            summary.scopes.iter().all(|s| s.instance.is_none()),
            "{hubs}: an instance was enumerated"
        );
        let counted: u128 = summary
            .scopes
            .iter()
            .filter(|s| s.under.is_some())
            .map(|s| s.weight)
            .max()
            .unwrap();
        assert_eq!(counted, hubs as u128);
    }
}

// ---- RT-ARCH-1020: the shared split of a run of cells ----

#[test]
fn a_run_splits_at_its_ends_and_its_marks_whatever_its_length() {
    use fabric_engine::build::run_split::{split_run, Kind, Mark};
    use fabric_model::variants::CellRun;
    let shape = |n: u32| -> Vec<(Kind, Vec<u32>, u32)> {
        // A wrap edge at ordinal 3 (tag 7) and a shared vertex at n - 4 (tag 9).
        let marks = [
            Mark { ordinal: 3, tag: 7 },
            Mark {
                ordinal: n - 4,
                tag: 9,
            },
        ];
        split_run(CellRun { start: 0, end: n }, &marks, 1)
            .into_iter()
            .map(|s| (s.kind, s.tags, s.run.len()))
            .collect()
    };
    let small = shape(10);
    let large = shape(1_000_000);
    // The same kinds and tags in the same order; only the interior lengths differ.
    let kinds = |v: &[(Kind, Vec<u32>, u32)]| -> Vec<(Kind, Vec<u32>)> {
        v.iter().map(|(k, t, _)| (*k, t.clone())).collect()
    };
    assert_eq!(kinds(&small), kinds(&large));
    assert_eq!(small.len(), 7);
    assert_eq!(small.iter().map(|s| s.2).sum::<u32>(), 10);
    assert_eq!(large.iter().map(|s| s.2).sum::<u32>(), 1_000_000);
    // Brute force on every small run: each cell lies in the segment its class names.
    for n in 1u32..=12 {
        for mask in 0u32..(1 << n.min(8)) {
            let marks: Vec<Mark> = (0..n.min(8))
                .filter(|i| mask & (1 << i) != 0)
                .map(|i| Mark {
                    ordinal: i,
                    tag: i + 1,
                })
                .collect();
            let segments = split_run(CellRun { start: 0, end: n }, &marks, 1);
            let mut covered = 0u32;
            for s in &segments {
                assert_eq!(s.run.start, covered, "n {n} marks {marks:?}: a gap");
                covered = s.run.end;
                for cell in s.run.start..s.run.end {
                    let named = marks.iter().any(|m| m.ordinal == cell);
                    let edge = cell == 0 || cell == n - 1;
                    let expected = if edge {
                        Kind::Edge
                    } else if named {
                        Kind::Marked
                    } else {
                        Kind::Interior
                    };
                    assert_eq!(s.kind, expected, "n {n} marks {marks:?} cell {cell}");
                    if s.kind != Kind::Interior {
                        assert_eq!(s.run.len(), 1);
                    }
                }
            }
            assert_eq!(covered, n);
        }
    }
}

#[test]
fn a_run_with_a_margin_makes_the_cells_near_an_end_or_a_mark_singletons() {
    use fabric_engine::build::run_split::{split_run, Kind, Mark};
    use fabric_model::variants::CellRun;
    for n in [20u32, 1_000_000] {
        let marks = [
            Mark { ordinal: 8, tag: 4 },
            Mark { ordinal: 8, tag: 2 },
            Mark { ordinal: 8, tag: 4 },
        ];
        let segments = split_run(CellRun { start: 0, end: n }, &marks, 2);
        let singles: Vec<(u32, Kind, Vec<u32>)> = segments
            .iter()
            .filter(|s| s.kind != Kind::Interior)
            .map(|s| (s.run.start, s.kind, s.tags.clone()))
            .collect();
        // Two cells at each end, the mark and one cell each side of it (margin 2); tags sorted
        // without repeats.
        let expected = vec![
            (0, Kind::Edge, vec![]),
            (1, Kind::Edge, vec![]),
            (7, Kind::Marked, vec![]),
            (8, Kind::Marked, vec![2, 4]),
            (9, Kind::Marked, vec![]),
            (n - 2, Kind::Edge, vec![]),
            (n - 1, Kind::Edge, vec![]),
        ];
        assert_eq!(singles, expected, "n {n}");
        assert_eq!(segments.iter().map(|s| s.run.len()).sum::<u32>(), n);
    }
}

/// The racks of `coupled_classes` as a grid of `rows` by `cols` by generate loops.
fn rack_grid(rows: usize, cols: usize) -> String {
    format!(
        "module rack_row;\n genvar c;\n generate for (c = 0; c < {cols}; c = c + 1) begin : cols\n  rack h();\n end endgenerate\nendmodule\n\
         module design;\n genvar r;\n generate for (r = 0; r < {rows}; r = r + 1) begin : rows\n  rack_row row();\n end endgenerate\nendmodule\n"
    )
}

/// One run of the term track alone on a grid of `r` by `c` racks, each a hub context with two
/// leaves coupled to it: (seconds of the lowering, seconds of `assess`), with the class check.
fn hub_grid_run(r: usize, c: usize) -> (f64, f64) {
    let dir = coupled_classes_top(&rack_grid(r, c));
    let design = dir.path().join("design.v");
    let project = Project::load(&design).unwrap();
    let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
    let blocks = elaborator()
        .elaborate_blocks(&project, &BTreeMap::new())
        .unwrap();
    let scoped = fabric_engine::build::scoped::evaluate(&project, &blocks).unwrap();
    let cx = BuildCx::new(&blocks, &registry)
        .unwrap()
        .with_scoped(&scoped);
    let started = std::time::Instant::now();
    lower(&cx).unwrap();
    let lowered = started.elapsed().as_secs_f64();
    bandwidth::reset_listed();
    let started = std::time::Instant::now();
    let summary = match bandwidth::assess(&cx).unwrap() {
        Assessed::Complete(summary) => summary,
        Assessed::Refused(reason) => panic!("{r}x{c}: refused: {reason}"),
    };
    let seconds = started.elapsed().as_secs_f64();
    assert_eq!(
        bandwidth::placements_listed(),
        0,
        "{r}x{c}: placements were listed"
    );
    assert_eq!(
        bandwidth::placements_enumerated(),
        0,
        "{r}x{c}: placements were enumerated"
    );
    let weight = summary
        .scopes
        .iter()
        .filter(|s| s.under.is_some())
        .map(|s| s.weight)
        .max()
        .unwrap_or(0);
    assert_eq!(weight, (r * c) as u128, "{r}x{c}");
    eprintln!(
        "hub grid {r}x{c}: {} hubs, lower {:.0} ms, step_ms assess {:.1}",
        r * c,
        lowered * 1000.0,
        seconds * 1000.0
    );
    (lowered, seconds)
}

/// The time of the bandwidth fold does not depend on the number of hubs (RT-ARCH-1020 law 1 and 3).
#[test]
fn the_time_of_identical_hub_contexts_does_not_depend_on_their_number() {
    let rows: Vec<f64> = [(2usize, 2usize), (20, 20), (100, 100)]
        .iter()
        .map(|(r, c)| hub_grid_run(*r, *c).1)
        .collect();
    // 10^4 times the hubs: far less than 10^4 times the time (a count-free fold is flat in them).
    assert!(
        rows[2] < rows[0] * 20.0 + 0.5,
        "assess grew with the number of hubs: {rows:?}"
    );
}

/// The same law at 10^6 hubs: for the cluster (`-- --ignored`), with the peak memory of the pod.
#[test]
#[ignore = "RT-ARCH-1028: term_lower walks the generate blocks per placement (549 s, 65 GB at 10^6 hubs); the lifting commit makes this a plain #[test] and asserts the time and peak bound"]
fn a_million_identical_hub_contexts_are_one_class() {
    let (_, seconds) = hub_grid_run(1000, 1000);
    assert!(seconds < 5.0, "assess took {seconds} s at 10^6 hubs");
}

/// Two kinds of rack whose hub is wired to its leaf two ways (RT-ARCH-1020, several classes): `a`
/// is a `rack`, `b` a `rack_b` whose hub peers meet the leaf's cables in the opposite order.
fn coupled_two_wirings() -> tempfile::TempDir {
    let dir = coupled_classes_top("module design;\nrack a();\nrack_b b();\nendmodule\n");
    let text = fs::read_to_string(dir.path().join("design.v")).unwrap();
    let start = text.find("module rack;\n").unwrap();
    let end = start + text[start..].find("endmodule\n").unwrap() + "endmodule\n".len();
    let rack = &text[start..end];
    let swapped = rack.replace("module rack;", "module rack_b;").replace(
        ".p0(hp0_0),.p1(hp0_1),.p2(hp0_2)",
        ".p0(hp0_2),.p1(hp0_1),.p2(hp0_0)",
    );
    assert_ne!(swapped, rack.replace("module rack;", "module rack_b;"));
    fs::write(
        dir.path().join("design.v"),
        format!("{}{}{}", &text[..end], swapped, &text[end..]),
    )
    .unwrap();
    let script = fs::read_to_string(dir.path().join("constraints.tcl")).unwrap();
    let rack_script = &script[script.find("current_block rack {").unwrap()..];
    fs::write(
        dir.path().join("constraints.tcl"),
        format!(
            "{script}{}",
            rack_script.replace("current_block rack {", "current_block rack_b {")
        ),
    )
    .unwrap();
    dir
}

#[test]
fn two_wirings_of_one_seed_context_are_two_classes_and_equal_flat_per_cable() {
    let dir = coupled_two_wirings();
    let design = dir.path().join("design.v");
    assert_eq!(flat(&design), "ok");
    let built = build(&design).unwrap();
    let cx = built.cx();
    check_bandwidth_analytical("two wirings", &cx, &built).unwrap();
    bandwidth::reset_listed();
    let summary = match bandwidth::assess(&cx).unwrap() {
        Assessed::Complete(summary) => summary,
        Assessed::Refused(reason) => panic!("refused: {reason}"),
    };
    assert_eq!(bandwidth::placements_listed(), 0, "a placement was listed");
    assert!(
        summary.scopes.iter().all(|s| s.instance.is_none()),
        "an instance was enumerated"
    );
    // The leaf context has two placements, in two contexts: two class entries for it (and for the
    // hub context of each rack kind).
    let leaf_classes = summary
        .scopes
        .iter()
        .filter(|s| s.under.is_some() && !s.member_rates.is_empty())
        .count();
    assert!(leaf_classes >= 4, "{leaf_classes} class entries");
    // Each configured cable is the rate of the members that sit on it, whichever rack kind.
    let mut compared = 0;
    for scope in &summary.scopes {
        let Some((hops, suffix)) = &scope.under else {
            continue;
        };
        for n in 0..fabric_engine::build::placement_runs::count(hops) {
            let chain = fabric_engine::build::placement_runs::chain_at(hops, n);
            let cells: Vec<_> = chain
                .iter()
                .map(|(_, c)| *c)
                .chain(suffix.iter().copied())
                .collect();
            let terms = fabric_engine::build::wiring::terms_along(&cx, cx.ids().root(), &cells);
            let base: fabric_engine::build::Chain = cells
                .iter()
                .enumerate()
                .map(|(i, c)| (terms[i], *c))
                .collect();
            let base = fabric_engine::build::constraints::render_chain(cx.ids(), &base);
            for (pin, _, rate) in &scope.member_rates {
                let rel = fabric_engine::build::constraints::render_chain(cx.ids(), pin);
                let name = rel.rsplit('/').next().unwrap();
                // `base` is the rack-relative scope cell (a leaf's core or the hub's hc).
                let rack = base.split('/').next().unwrap();
                let cable = match name.split_once('_') {
                    Some(("s", i)) => format!("{rack}/c0{i}"),
                    Some(("t", m)) => format!("{rack}/tc0{m}"),
                    Some(("w", j)) => format!("{rack}/r{j}"),
                    Some(("p", i)) => {
                        let i: usize = i.parse().unwrap();
                        let leaf = if rack == "b" { 2 - i } else { i };
                        format!("{rack}/c0{leaf}")
                    }
                    _ => panic!("{name}"),
                };
                let configured = built.configurations.get(&cable).unwrap().rate_bps;
                assert_eq!(configured, Some(*rate), "{cable}");
                compared += 1;
            }
        }
    }
    assert!(compared > 0);
}

#[test]
fn a_context_splits_into_contexts_that_partition_its_placements() {
    use fabric_engine::build::placement_runs::{count, CellRun, Hop};
    use fabric_engine::build::run_split::{split_context, Mark};
    use fabric_model::normalized::TermKey;
    let context = vec![
        Hop {
            parent: TermKey(0),
            run: CellRun { start: 2, end: 5 },
        },
        Hop {
            parent: TermKey(1),
            run: CellRun {
                start: 0,
                end: 1_000_000,
            },
        },
    ];
    let marks = [
        Mark { ordinal: 7, tag: 1 },
        Mark {
            ordinal: 999_990,
            tag: 2,
        },
    ];
    let parts = split_context(&context, &marks, 1);
    assert_eq!(parts.len(), 7);
    assert_eq!(
        parts.iter().map(|c| count(c)).sum::<u128>(),
        count(&context)
    );
    assert!(parts.iter().all(|c| c[0] == context[0]));
}

// ---- RT-ARCH-1020 step 5: member cells ----

/// The accounting fixture with the members given as cells: `wrap` is the text of the module that
/// holds the down server (empty: the server itself is the cell).
fn accounting_cells(wrap: &str) -> tempfile::TempDir {
    let dir = accounting(&[("eth100", Some(100_000_000_000))], true);
    let design = fs::read_to_string(dir.path().join("design.v")).unwrap();
    let design = if wrap.is_empty() {
        design
    } else {
        design
            .replace("server d(.uplink(d_a));", "wrapd d(.x(d_a));")
            .replace("module accounting;", &format!("{wrap}\nmodule accounting;"))
    };
    fs::write(dir.path().join("design.v"), design).unwrap();
    let down_pin = if wrap.is_empty() {
        "d/uplink"
    } else {
        "d/s/uplink"
    };
    fs::write(
        dir.path().join("constraints.tcl"),
        format!(
            "current_block design {{\n\
             set_property RT_BANDWIDTH_DOWNLINK_CELLS [get_cells boundary/d] [get_cells boundary]\n\
             set_property RT_BANDWIDTH_UPLINK_CELLS [get_cells boundary/u] [get_cells boundary]\n\
             set_property RT_MAX_OVERSUBSCRIPTION {{1 1}} [get_cells boundary]\n}}\n\
             current_block accounting {{\n\
             create_network_domain down_fabric\n\
             set_property RT_REACHABILITY_TERMINALS [list {{*}}[get_pins {down_pin}] {{*}}[get_pins d_peer/uplink]] [get_domains down_fabric]\n\
             create_network_domain up_fabric\n\
             set_property RT_REACHABILITY_TERMINALS [list {{*}}[get_pins u/uplink] {{*}}[get_pins u_peer/uplink]] [get_domains up_fabric]\n}}\n"
        ),
    )
    .unwrap();
    dir
}

#[test]
fn member_cells_are_decided_like_the_flat_build_for_a_device_and_for_a_hierarchy_cell() {
    use fabric_engine::{model_store, verilog};
    use fabric_verilog::constraints::ConstraintProperty as P;

    for wrap in [
        "",
        "module wrapd(inout wire x);\n server s(.uplink(x));\nendmodule\n",
    ] {
        let source = accounting_cells(wrap);
        let design = source.path().join("design.v");
        assert_eq!(composed(&design), "ok");
        let flat = compile_archived(&design, ConstraintMode::Strict).unwrap();
        let mut clauses = flat
            .constraints
            .obligations
            .into_iter()
            .filter(|clause| {
                matches!(
                    clause.property,
                    P::BandwidthDownlinkCells | P::BandwidthUplinkCells | P::MaxOversubscription
                )
            })
            .collect::<Vec<_>>();
        clauses.sort_by(|left, right| {
            (&left.target, left.property).cmp(&(&right.target, right.property))
        });
        assert_eq!(clauses.len(), 3);
        assert_eq!(flat.bandwidth_constraints.cells.len(), 2);

        let built = build_archived_terms(&design, ConstraintMode::Strict).unwrap();
        assert!(built.checks.report.passed());
        let scratch = tempfile::tempdir().unwrap();
        build_test_archive(&design, scratch.path(), ConstraintMode::Strict, false).unwrap();
        drop(source);
        let (_, db) = model_store::physical::open_archive(scratch.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        let capture: bandwidth::Capture = serde_json::from_str(
            saved
                .graph
                .term_fact(i64::from(saved.model.root.0), "bandwidth_constraints")
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(capture.membership).unwrap(),
            serde_json::to_value(&flat.bandwidth_constraints).unwrap()
        );
        assert_eq!(capture.clauses, clauses);
    }
}

#[test]
fn a_net_clause_reaches_the_cable_cells_on_its_net_per_term() {
    let dir = accounting(&[("eth100", Some(100_000_000_000))], true);
    let design = dir.path().join("design.v");
    let built = build(&design).unwrap();
    let cx = built.cx();
    let render = |chains: &[Vec<fabric_engine::build::LocalCell>]| -> Vec<String> {
        chains
            .iter()
            .map(|cells| {
                let terms = fabric_engine::build::wiring::terms_along(&cx, cx.ids().root(), cells);
                let chain: fabric_engine::build::Chain = cells
                    .iter()
                    .enumerate()
                    .map(|(i, c)| (terms[i], *c))
                    .collect();
                fabric_engine::build::constraints::render_chain(cx.ids(), &chain)
            })
            .collect()
    };
    let root = cx.ids().root();
    let (chains, leaves) = bandwidth::net_cable_chains(&cx, root, "boundary/d_a").unwrap();
    assert_eq!(render(&chains), vec!["boundary/d_cable".to_owned()]);
    assert!(!leaves);
    let (chains, _) = bandwidth::net_cable_chains(&cx, root, "boundary/u_b").unwrap();
    assert_eq!(render(&chains), vec!["boundary/u_cable".to_owned()]);
}

// ---- RT-ARCH-1020: a dangling passive path is the flat build's fault on the term track ----

/// The `single-panel-route` fixture with `design` as its design text.
fn panel_design(design: &str) -> tempfile::TempDir {
    let dir = panel_route(|_| Vec::new());
    fs::write(dir.path().join("design.v"), design).unwrap();
    fs::write(dir.path().join("constraints.tcl"), "").unwrap();
    dir
}

const SPR_PARTS: &str =
    "(* blackbox, rt_spec=\"spr.computer.v1\" *) module spr_computer(inout wire p); endmodule\n\
(* blackbox, rt_spec=\"spr.switch.v1\" *) module spr_switch(inout wire p); endmodule\n\
(* blackbox, rt_spec=\"spr.panel.v1\" *) module spr_panel(inout wire front, back); endmodule\n\
(* blackbox, rt_spec=\"spr.patch.v1\" *) module spr_patch(inout wire a, b); endmodule\n\
(* blackbox, rt_spec=\"spr.trunk.v1\" *) module spr_trunk(inout wire a, b); endmodule\n";

/// One unit (a computer, a panel pair with a trunk, a switch) whose first patch cable is missing
/// when `BROKEN` is set, placed once or by a generate loop.
fn dangling_units(count: usize, broken: &[usize]) -> String {
    let broken_list = broken
        .iter()
        .map(|i| format!("(i == {i})"))
        .collect::<Vec<_>>()
        .join(" || ");
    let broken_list = if broken.is_empty() {
        "0".to_owned()
    } else {
        broken_list
    };
    format!(
        "{SPR_PARTS}\
(* rt_spec=\"spr.src_rack.v1\" *) module spr_src_rack #(parameter BROKEN = 0)(inout wire p);\n\
    wire n, f;\n\
    spr_computer node(.p(n));\n\
    spr_panel pp(.front(f), .back(p));\n\
    generate if (BROKEN == 0) begin : first\n        spr_patch patch(.a(n), .b(f));\n    end endgenerate\n\
endmodule\n\
(* rt_spec=\"spr.dst_rack.v1\" *) module spr_dst_rack(inout wire p);\n\
    wire s, b;\n\
    spr_switch leaf(.p(s));\n\
    spr_panel pp(.front(p), .back(b));\n\
    spr_patch patch(.a(b), .b(s));\n\
endmodule\n\
module unit #(parameter BROKEN = 0);\n\
    wire t, u;\n\
    spr_src_rack #(.BROKEN(BROKEN)) SRC(.p(t));\n\
    spr_dst_rack DST(.p(u));\n\
    spr_trunk trunk(.a(t), .b(u));\n\
endmodule\n\
module design;\n\
    genvar i;\n\
    generate for (i = 0; i < {count}; i = i + 1) begin : racks\n\
        unit #(.BROKEN({broken_list})) u();\n\
    end endgenerate\n\
endmodule\n"
    )
}

#[test]
fn a_dangling_passive_path_has_the_words_of_the_flat_build_on_the_term_track() {
    for (count, broken) in [
        (1usize, vec![0usize]),
        (3, vec![1]),
        (12, vec![2, 10]),
        (12, vec![10, 11]),
    ] {
        let dir = panel_design(&dangling_units(count, &broken));
        let design = dir.path().join("design.v");
        let flat = flat(&design);
        let term = term_words(&design);
        let term = match term.split_once("first rejection: ") {
            Some((_, rejection)) => rejection.to_owned(),
            None => term,
        };
        eprintln!("{count} {broken:?}\n flat: {flat}\n term: {term}");
        assert!(flat.contains("dangling passive cable path at"), "{flat}");
        assert_eq!(term, flat, "{count} {broken:?}");
        // The first fault in natural path order: racks[2] before racks[10].
        let first = broken.iter().min().unwrap();
        assert!(flat.contains(&format!("racks[{first}]")), "{flat}");
    }
}

// ---- RT-ARCH-1020 (C): optical end modes chosen by the cables ----

/// F46's fixture (RT-ARCH-1046): a copy of lane-shuffle-800g in which one of each leaf's two hosts
/// is a 400G computer, so one fiber type takes two modes by what it meets.
fn two_mode_lane_shuffle() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let source = root().join("examples/designs/lane-shuffle-800g");
    let spec_path = root().join("specifications/configured/lane-shuffle-800g.json");
    let mut specs: Value = serde_json::from_slice(&std::fs::read(spec_path).unwrap()).unwrap();
    let components = specs["components"].as_array_mut().unwrap();
    let computer = components
        .iter()
        .find(|c| c["id"] == "lane-shuffle-800g.computer.v1")
        .unwrap()
        .clone();
    let mut slow = computer;
    slow["id"] = json!("lane-shuffle-800g.computer400.v1");
    slow["terminals"][0]["modes"] = json!(["eth400"]);
    let mut mode = slow["modes"][0].clone();
    mode["id"] = json!("eth400");
    mode["rate_bps"] = json!({"literal": 400_000_000_000u64});
    slow["modes"] = json!([mode.clone()]);
    for component in components.iter_mut() {
        let id = component["id"].as_str().unwrap().to_owned();
        if id == "lane-shuffle-800g.fiber.v1" {
            component["modes"]
                .as_array_mut()
                .unwrap()
                .push(mode.clone());
            for terminal in component["terminals"].as_array_mut().unwrap() {
                terminal["modes"] = json!(["eth800", "eth400"]);
            }
        }
        if id == "lane-shuffle-800g.leaf.v1" {
            component["modes"]
                .as_array_mut()
                .unwrap()
                .push(mode.clone());
            for terminal in component["terminals"].as_array_mut().unwrap() {
                if terminal["id"].as_str().unwrap().starts_with('d') {
                    terminal["modes"] = json!(["eth800", "eth400"]);
                }
            }
        }
    }
    components.push(slow);
    std::fs::write(
        dir.path().join("specs.json"),
        serde_json::to_vec(&specs).unwrap(),
    )
    .unwrap();
    let mut components_v = std::fs::read_to_string(source.join("components.v")).unwrap();
    components_v.push_str(
        "\n(* blackbox, rt_spec=\"lane-shuffle-800g.computer400.v1\" *)\nmodule ls8_computer400(inout wire nic); endmodule\n",
    );
    std::fs::write(dir.path().join("components.v"), components_v).unwrap();
    let design = std::fs::read_to_string(source.join("design.v")).unwrap();
    let hosts = "            for(d=0;d<2;d=d+1) begin:hosts\n                wire nic;\n                ls8_computer node(.nic(nic));\n                ls8_fiber #(.LENGTH_MM(3000)) fiber(.a(nic),.b(down[d]));\n            end\n";
    assert!(
        design.contains(hosts),
        "the hosts block of lane-shuffle-800g changed"
    );
    let two = "            wire nic0;\n            ls8_computer node0(.nic(nic0));\n            ls8_fiber #(.LENGTH_MM(3000)) fiber0(.a(nic0),.b(down[0]));\n            wire nic1;\n            ls8_computer400 node1(.nic(nic1));\n            ls8_fiber #(.LENGTH_MM(3000)) fiber1(.a(nic1),.b(down[1]));\n";
    std::fs::write(dir.path().join("design.v"), design.replace(hosts, two)).unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&std::fs::read(source.join("design.json")).unwrap()).unwrap();
    manifest["specifications"] = json!(["specs.json"]);
    manifest["constraints"] = json!([]);
    std::fs::write(
        dir.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    dir
}

/// The optical classes of the term track with no flat side input equal the flat build's, and
/// nothing is left unresolved.
fn optical_equals_flat(label: &str, design: &Path) {
    let built = build(design).unwrap();
    let cx = built.cx();
    let (derived, stats) =
        fabric_engine::build::path_classes::optical_budgets(&cx, built.optical.constraints, None)
            .unwrap();
    assert_eq!(
        stats.unresolved_split, 0,
        "{label}: unresolved tuples {stats:?}"
    );
    assert_eq!(stats.unlocated, 0, "{label}: unlocated classes {stats:?}");
    assert_eq!(derived, built.optical, "{label}: derived against flat");
    eprintln!(
        "{label}: {} classes, {} by-constraint tuples",
        stats.classes, stats.by_constraint_tuples
    );
}

#[test]
fn a_cable_type_of_two_modes_chosen_by_its_neighbours_has_flats_optical_classes() {
    let dir = two_mode_lane_shuffle();
    let path = dir.path().join("design.v");
    optical_equals_flat("lane-shuffle-800g with 400G hosts", &path);
    // The term entry no longer refuses at the optical step (a later row, the cable bridges of
    // the lowered graph, is another slice's).
    let words = term_words(&path);
    assert!(
        !words.contains("the optical budgets of links whose lanes or end modes"),
        "{words}"
    );
}

#[test]
fn a_panel_optical_witness_starts_in_natural_endpoint_order() {
    for repeated in [false, true] {
        check_panel_optical_witness_order(repeated);
    }
}

fn check_panel_optical_witness_order(repeated: bool) {
    use fabric_engine::verilog;

    let dir = tempfile::tempdir().unwrap();
    let fixture = root().join("tests/fixtures/verilog/lane-trace-panels");
    for name in ["design.json", "devices.json"] {
        fs::copy(fixture.join(name), dir.path().join(name)).unwrap();
    }
    let modules = fs::read_to_string(fixture.join("design.v")).unwrap();
    let (library, top) = modules.split_once("module design;").unwrap();
    let top = top.replace(
        "ltp_src_rack SRC(.p(t));\n    ltp_dst_rack DST(.p(u));",
        "genvar slot;\n\
         generate for (slot=0; slot<11; slot=slot+1) begin: ends\n\
            if (slot==2) begin: source ltp_src_rack rack(.p(t)); end\n\
            if (slot==10) begin: destination ltp_dst_rack rack(.p(u)); end\n\
         end endgenerate",
    );
    assert!(top.contains("begin: ends"));
    let hdl = if repeated {
        format!(
            "{library}module optical_pair;{top}
             module design;
                genvar pos;
                generate for (pos=0; pos<11; pos=pos+1) begin: copies
                    if (pos==2 || pos==10) begin: known optical_pair pair(); end
                end endgenerate
             endmodule\n"
        )
    } else {
        format!("{library}module design;{top}")
    };
    fs::write(dir.path().join("design.v"), hdl).unwrap();
    let original = fs::read_to_string(fixture.join("constraints.tcl")).unwrap();
    let mut constraints = String::new();
    for line in original.lines() {
        let (command, name) = line.split_once("[get_cells ").unwrap();
        let name = name.strip_suffix(']').unwrap();
        let actual = if let Some(suffix) = name.strip_prefix("SRC") {
            format!("ends[2]/source/rack{suffix}")
        } else {
            format!(
                "ends[10]/destination/rack{}",
                name.strip_prefix("DST").unwrap()
            )
        };
        constraints.push_str(&format!("{command}[get_cells {{{actual}}}]\n"));
    }
    if repeated {
        constraints = format!("current_block optical_pair {{\n{constraints}}}\n");
    }
    fs::write(dir.path().join("constraints.tcl"), constraints).unwrap();

    let manifest = dir.path().join("design.json");
    let flat = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
    let [optical] = flat.optical_budgets.classes.as_slice() else {
        panic!("unexpected classes {:?}", flat.optical_budgets.classes);
    };
    let src = "ends[2]/source/rack/node/nic0";
    let dst = "ends[10]/destination/rack/leaf/p0";
    assert!(src > dst, "the test must distinguish the two orders");
    let prefixes: &[_] = if repeated {
        &["copies[10]/known/pair/", "copies[2]/known/pair/"]
    } else {
        &[""]
    };
    assert_eq!(flat.fabric.connections.len(), 8 * prefixes.len());
    for prefix in prefixes {
        let count = flat
            .fabric
            .connections
            .iter()
            .filter(|connection| {
                connection
                    .src_path
                    .starts_with(&format!("{prefix}ends[2]/"))
                    && connection
                        .dst_path
                        .starts_with(&format!("{prefix}ends[10]/"))
                    && connection.segment_cable_ids.len() == 3
            })
            .count();
        assert_eq!(count, 8);
    }
    let first = prefixes[0];
    assert_eq!(optical.links, 8 * prefixes.len() as u64);
    assert_eq!(optical.worst_link, format!("{first}{src} -> {first}{dst}"));
    let model = compare_detached_optical_report(dir, &flat.optical_budgets);
    if repeated {
        let owner = model
            .terms
            .iter()
            .find_map(|(&type_id, definition)| {
                (definition.label == "optical_pair").then_some(type_id)
            })
            .unwrap();
        assert_eq!(model.placement_counts[&owner], 2);
    }
}

#[test]
fn a_direct_optical_witness_keeps_the_authored_first_cable_face() {
    use fabric_engine::verilog;
    use fabric_model::path_order::compare_paths;

    let dir = tempfile::tempdir().unwrap();
    let fixture = root().join("tests/fixtures/verilog/lane-trace-direct");
    for name in ["design.json", "devices.json", "design.v", "constraints.tcl"] {
        fs::copy(fixture.join(name), dir.path().join(name)).unwrap();
    }
    let manifest = dir.path().join("design.json");
    let independent = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
    let [report] = independent.optical_budgets.classes.as_slice() else {
        panic!(
            "unexpected direct optical classes {:?}",
            independent.optical_budgets.classes
        );
    };
    let src = "RACK/node/nic0";
    let dst = "RACK/leaf/p0";
    assert!(compare_paths(src, dst).is_gt());
    assert_eq!(report.worst_link, format!("{src} -> {dst}"));
    assert_eq!(report.links, 8);
    compare_detached_optical_report(dir, &independent.optical_budgets);
}

fn compare_detached_optical_report(
    dir: tempfile::TempDir,
    expected: &fabric_model::optical::OpticalBudgets,
) -> fabric_model::normalized::Model {
    use fabric_engine::{model_store, verilog};

    let manifest = dir.path().join("design.json");
    block_rank_budget_one(&manifest);
    let expansions = model_store::flat_expansions_on_this_thread();
    let model = build_archived_terms(&manifest, ConstraintMode::Strict).unwrap();
    assert_eq!(&model.checks.optical_budgets, expected);
    let output = tempfile::tempdir().unwrap();
    let sealed =
        build_test_archive(&manifest, output.path(), ConstraintMode::Strict, false).unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    let again = rebuild_test_archive(
        &manifest,
        replay_dir.path(),
        ConstraintMode::Strict,
        &sealed.seal,
    )
    .unwrap();
    assert_eq!(
        (&sealed.seal.model_id, &sealed.seal.sha256),
        (&again.model_id, &again.sha256)
    );
    dir.close().unwrap();
    let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    assert_eq!(&saved.optical_budgets().unwrap(), expected);
    assert_eq!(model_store::flat_expansions_on_this_thread(), expansions);
    saved.model
}

/// Law 4 (RT-ARCH-1009): two different required modes on one net are refused by the term track
/// with the words of the flat build: the location of the later clause, the property, the absolute
/// net, the earlier value with where it was written, then the later value. (The flat build wraps
/// the words as the candidate search does: "infeasible: ... first rejection: <words>"; the words are
/// compared from there.)
#[test]
fn two_required_modes_on_one_net_are_worded_as_the_flat_build_words_them() {
    let dir = accounting(
        &[
            ("fast", Some(200_000_000_000)),
            ("slow", Some(100_000_000_000)),
        ],
        true,
    );
    fs::write(
        dir.path().join("constraints.tcl"),
        "current_block design {\n set_property RT_REQUIRE_MODE slow [get_nets boundary/d_a]\n set_property RT_REQUIRE_MODE fast [get_nets boundary/d_a]\n}\n",
    )
    .unwrap();
    let design = dir.path().join("design.v");
    let term = build_archived_terms(&design, ConstraintMode::Strict)
        .err()
        .map(|e| format!("{e:#}"))
        .expect("the term track refuses");
    let words = |text: &str| {
        text.split_once("first rejection: ")
            .map_or(text, |(_, rest)| rest)
            .to_owned()
    };
    assert!(
        words(&term).contains(
            "conflicting RT_REQUIRE_MODE on boundary/d_a: slow from constraints.tcl 2 versus fast"
        ),
        "{term}"
    );
}

/// The audited module occurs once, but its member device type also occurs
/// outside that scope. Its physical routes close above the authoring module.
fn uniquely_authored_bandwidth(cabled: bool, repeat_author: bool) -> tempfile::TempDir {
    let dir = accounting(&[("eth100", Some(100_000_000_000))], true);
    let down = if cabled {
        "fiber down(.a(d),.b(da));"
    } else {
        "fiber alternate_down(.a(other),.b(da));"
    };
    let repeat = if repeat_author {
        "accounting unconnected(.d(open_d),.u(open_u));"
    } else {
        ""
    };
    fs::write(
        dir.path().join("design.v"),
        format!(
            r#"(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.peer.v1" *) module peer(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.fiber.v1" *) module fiber(inout wire a,b); endmodule
module boundary(inout wire down,up);
 server d(.uplink(down)); server u(.uplink(up));
endmodule
module accounting(inout wire d,u);
 boundary scope(.down(d),.up(u));
endmodule
module design;
 wire d,u,da,ua,spare,other,open_d,open_u;
 accounting audited(.d(d),.u(u));
 {repeat}
 server uncabled(.uplink(spare));
 server alternate(.uplink(other));
 peer d_peer(.uplink(da)); peer u_peer(.uplink(ua));
 {down}
 fiber up(.a(u),.b(ua));
endmodule
"#,
        ),
    )
    .unwrap();
    fs::write(
        dir.path().join("constraints.tcl"),
        "current_block accounting {
         set_property RT_BANDWIDTH_DOWNLINKS [get_pins scope/d/uplink] [get_cells scope]
         set_property RT_BANDWIDTH_UPLINKS [get_pins scope/u/uplink] [get_cells scope]
         set_property RT_MAX_OVERSUBSCRIPTION {1 1} [get_cells scope]
}
",
    )
    .unwrap();
    dir
}

#[test]
fn unique_scoped_author_proves_the_named_route_on_a_partially_cabled_type() {
    use fabric_engine::build::{
        constraints::resolve,
        internal::LocalPin,
        wiring::{lane_path, render_terminal, Pinned},
    };

    let oracle = |design: &Path| compile_archived(design, ConstraintMode::Strict);
    let member = "audited/scope/d";
    let connected = uniquely_authored_bandwidth(true, false);
    let design = connected.path().join("design.v");
    let flat = oracle(&design).unwrap();
    let project = Project::load(&design).unwrap();
    let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
    let blocks = elaborator()
        .elaborate_blocks(&project, &BTreeMap::new())
        .unwrap();
    let scoped = fabric_engine::build::scoped::evaluate(&project, &blocks).unwrap();
    let cx = BuildCx::new(&blocks, &registry)
        .unwrap()
        .with_scoped(&scoped);
    let start = Pinned {
        chain: resolve(&cx, member)
            .unwrap()
            .unwrap()
            .chain
            .into_iter()
            .map(|(_, cell)| cell)
            .collect(),
        pin: LocalPin(0),
    };
    let route = lane_path(&cx, &start)
        .unwrap()
        .expect("audited member is wired");
    assert_eq!(
        render_terminal(&cx, cx.ids().root(), &route.start).unwrap(),
        format!("{member}/nic0")
    );
    assert_eq!(
        render_terminal(&cx, cx.ids().root(), &route.end).unwrap(),
        "d_peer/nic0"
    );
    bandwidth::reset_listed();
    let summary = match bandwidth::assess(&cx).unwrap() {
        Assessed::Complete(summary) => summary,
        Assessed::Refused(reason) => panic!("named audited route was refused: {reason}"),
    };
    let _ = &flat;
    assert_eq!(
        expand_bandwidth_summary(&summary, &cx).unwrap(),
        BTreeMap::from([(
            "audited/scope".to_owned(),
            (100_000_000_000u128, 100_000_000_000u128, vec![(1u64, 1u64)]),
        )])
    );
    assert_eq!(bandwidth::placements_listed(), 0);
    assert_eq!(bandwidth::placements_enumerated(), 0);

    let broken = uniquely_authored_bandwidth(false, false);
    let design = broken.path().join("design.v");
    let flat = format!("{:#}", oracle(&design).unwrap_err());
    assert!(
        flat.contains("aggregate endpoint has no completed physical route"),
        "{flat}"
    );
    assert!(composed(&design).contains("aggregate endpoint has no completed physical route"));

    let repeated = uniquely_authored_bandwidth(true, true);
    let design = repeated.path().join("design.v");
    let flat = format!("{:#}", oracle(&design).unwrap_err());
    assert!(
        flat.contains("aggregate endpoint has no completed physical route"),
        "{flat}"
    );
    assert!(composed(&design).contains("aggregate endpoint has no completed physical route"));
}

fn grouped_optical_mode_project(trunks_first: bool, incompatible: bool) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let fixture = root().join("tests/fixtures/verilog/lane-trace-panels");
    for name in ["design.json", "devices.json"] {
        fs::copy(fixture.join(name), dir.path().join(name)).unwrap();
    }
    let hdl = fs::read_to_string(fixture.join("design.v")).unwrap();
    let hdl = if trunks_first {
        hdl.replace("begin: trunks", "begin: AA_trunks")
    } else {
        hdl
    };
    assert_eq!(hdl.matches("module design;").count(), 1);
    fs::write(
        dir.path().join("design.v"),
        hdl.replace("module design;", "module pair;")
            + "\nmodule design; pair A(); pair B(); endmodule\n",
    )
    .unwrap();
    let script = fs::read_to_string(fixture.join("constraints.tcl")).unwrap();
    fs::write(
        dir.path().join("constraints.tcl"),
        script.replace("[get_cells ", "[get_cells A/")
            + "\n"
            + &script.replace("[get_cells ", "[get_cells B/"),
    )
    .unwrap();
    let file = dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    for part in specs["components"].as_array_mut().unwrap() {
        let modes: &[_] = match part["kind"].as_str().unwrap() {
            "computer" | "switch" => &[("a", 100_000_000_000u64), ("b", 50_000_000_000u64)],
            "cable" if part["id"] == "ltp.patch.v1" => {
                &[("a", 100_000_000_000), ("b", 50_000_000_000)]
            }
            "cable" if incompatible => &[("a", 25_000_000_000), ("b", 10_000_000_000)],
            "cable" => &[("a", 50_000_000_000), ("b", 100_000_000_000)],
            _ => continue,
        };
        part["modes"] = json!(modes
            .iter()
            .map(|(id, rate)| json!({
                "id": id, "protocol": "ethernet", "rate_bps": {"literal": rate},
                "lanes": {"literal": 1}
            }))
            .collect::<Vec<_>>());
        for terminal in part["terminals"].as_array_mut().unwrap() {
            terminal["modes"] = json!(["a", "b"]);
        }
    }
    fs::write(file, specs.to_string()).unwrap();
    dir
}

#[test]
fn unranked_grouped_optical_paths_choose_one_common_tuple_per_physical_cable() {
    use fabric_engine::{model_store, verilog};

    for (trunks_first, rate) in [(false, 100_000_000_000), (true, 50_000_000_000)] {
        let dir = grouped_optical_mode_project(trunks_first, false);
        let manifest = dir.path().join("design.json");
        let flat = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
        assert_eq!(flat.fabric.connections.len(), 16);
        assert_eq!(flat.link_configurations.len(), 24);
        assert!(flat
            .link_configurations
            .values()
            .all(|cable| cable.rate_bps == Some(rate)));
        assert!(flat.preference_assessments.is_empty());
        assert_eq!(
            flat.optical_budgets
                .classes
                .iter()
                .map(|c| c.links)
                .sum::<u64>(),
            16
        );

        block_rank_budget_one(&manifest);
        let expansions = model_store::flat_expansions_on_this_thread();
        let native = build_archived_terms(&manifest, ConstraintMode::Strict).unwrap();
        let output = tempfile::tempdir().unwrap();
        let sealed =
            build_test_archive(&manifest, output.path(), ConstraintMode::Strict, false).unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        let rebuilt = rebuild_test_archive(
            &manifest,
            replay_dir.path(),
            ConstraintMode::Strict,
            &sealed.seal,
        )
        .unwrap();
        assert_eq!(
            (&sealed.seal.model_id, &sealed.seal.sha256),
            (&rebuilt.model_id, &rebuilt.sha256)
        );
        dir.close().unwrap();
        let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(saved.optical_budgets().unwrap(), flat.optical_budgets);
        assert!(!saved.producer.contains_key("preference_assessments"));
        assert_eq!(saved.producer["resolution"], json!(flat.resolution));
        assert_eq!(
            resolve_instance_in(&saved.model, "A").term,
            resolve_instance_in(&saved.model, "B").term
        );
        compare_saved_passive_paths(&saved.model, &flat.fabric.connections);
        compare_saved_cable_modes(&native.stored, &saved, &flat);
        assert_eq!(model_store::flat_expansions_on_this_thread(), expansions);
    }
}

#[test]
fn unranked_grouped_optical_paths_preserve_an_empty_common_tuple() {
    use fabric_engine::verilog;

    let dir = grouped_optical_mode_project(false, true);
    let manifest = dir.path().join("design.json");
    let flat = format!(
        "{:#}",
        compile_archived(&manifest, ConstraintMode::Strict).unwrap_err()
    );
    assert!(
        flat.contains("no common configured physical mode across passive path"),
        "{flat}"
    );
    block_rank_budget_one(&manifest);
    assert_eq!(term_words(&manifest), flat);
}

fn divergent_grouped_optical_modes(early_slow: bool) -> tempfile::TempDir {
    let dir = grouped_optical_mode_project(false, false);
    let source = dir.path().join("design.v");
    let hdl = fs::read_to_string(&source).unwrap();
    let (before, tail) = hdl.split_once("generate for (i = 0; i < 8;").unwrap();
    let (_, after) = tail.split_once("end endgenerate").unwrap();
    let (slow, fast) = if early_slow { (0, 1) } else { (1, 0) };
    fs::write(
        &source,
        format!(
            "{before}genvar j;
        generate for (i=0; i<4; i=i+1) begin: AA_trunks
            ltp_trunk trunk(.a(t[2*i+{slow}]), .b(u[2*i+{slow}]));
        end
        for (j=0; j<4; j=j+1) begin: zz_trunks
            ltp_trunk trunk(.a(t[2*j+{fast}]), .b(u[2*j+{fast}]));
        end endgenerate{after}"
        ),
    )
    .unwrap();
    dir
}

#[test]
fn unranked_grouped_optical_paths_replay_divergent_votes_in_visit_order() {
    use fabric_engine::{model_store, verilog};

    for (early_slow, last_mode, last_rate, first_rate) in [
        (true, "a", 100_000_000_000, 50_000_000_000),
        (false, "b", 50_000_000_000, 100_000_000_000),
    ] {
        let dir = divergent_grouped_optical_modes(early_slow);
        let manifest = dir.path().join("design.json");
        let flat = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
        assert_eq!(flat.fabric.connections.len(), 16);
        assert_eq!(flat.link_configurations.len(), 24);
        for (name, mode) in &flat.link_configurations {
            let expected = if name.contains("/patches[") {
                last_rate
            } else if name.contains("/AA_trunks[") {
                50_000_000_000
            } else {
                assert!(name.contains("/zz_trunks["));
                100_000_000_000
            };
            assert_eq!(mode.rate_bps, Some(expected), "{name}");
        }
        let rates = |connection: &fabric_model::types::ConnectionDef| {
            connection
                .segment_cable_ids
                .iter()
                .map(|name| flat.link_configurations[name].rate_bps.unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            flat.fabric
                .connections
                .iter()
                .filter(|route| rates(route) == [last_rate, first_rate, last_rate])
                .count(),
            8
        );
        for expected in [last_mode, "<unselected>"] {
            assert_eq!(
                flat.optical_budgets
                    .classes
                    .iter()
                    .filter(|class| class.from.mode == expected && class.to.mode == expected)
                    .map(|class| class.links)
                    .sum::<u64>(),
                8
            );
        }
        block_rank_budget_one(&manifest);
        let expansions = model_store::flat_expansions_on_this_thread();
        let native = build_archived_terms(&manifest, ConstraintMode::Strict).unwrap();
        assert_eq!(native.checks.optical_budgets, flat.optical_budgets);
        let output = tempfile::tempdir().unwrap();
        let sealed =
            build_test_archive(&manifest, output.path(), ConstraintMode::Strict, false).unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        let replay = rebuild_test_archive(
            &manifest,
            replay_dir.path(),
            ConstraintMode::Strict,
            &sealed.seal,
        )
        .unwrap();
        assert_eq!(
            (&sealed.seal.model_id, &sealed.seal.sha256),
            (&replay.model_id, &replay.sha256)
        );
        dir.close().unwrap();
        let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(saved.optical_budgets().unwrap(), flat.optical_budgets);
        assert_eq!(
            resolve_instance_in(&saved.model, "A").term,
            resolve_instance_in(&saved.model, "B").term
        );
        assert_eq!(saved.producer["resolution"], json!(flat.resolution));
        compare_saved_cable_modes(&native.stored, &saved, &flat);
        compare_saved_passive_paths(&saved.model, &flat.fabric.connections);
        assert_eq!(model_store::flat_expansions_on_this_thread(), expansions);
    }
}
fn coupled_stock_path(mode_first: bool, require_low_rate: bool) -> tempfile::TempDir {
    let dir = panel_route(|id| match id {
        "spr.patch.v1" => vec![("fast", 200_000_000_000), ("patch100", 100_000_000_000)],
        "spr.trunk.v1" => vec![("fast", 200_000_000_000), ("trunk100", 100_000_000_000)],
        _ => vec![("fast", 200_000_000_000), ("trunk100", 100_000_000_000)],
    });
    let catalog = dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&catalog).unwrap()).unwrap();
    let components = specs["components"].as_array_mut().unwrap();
    let original = components
        .iter()
        .find(|part| part["id"] == "spr.trunk.v1")
        .unwrap()
        .clone();
    for (stock, mode) in [("test.high.v1", "fast"), ("test.low.v1", "trunk100")] {
        let mut cable = original.clone();
        cable["id"] = json!(stock);
        cable["modes"]
            .as_array_mut()
            .unwrap()
            .retain(|item| item["id"] == mode);
        for terminal in cable["terminals"].as_array_mut().unwrap() {
            terminal["modes"] = json!([mode]);
        }
        components.push(cable);
    }
    components.push(json!({
        "id": "test.request.v1", "revision": "1", "kind": "link_request",
        "source": {"title": "Logical passive stock request", "reference": "fixture", "revision": "1"},
        "interfaces": {
            "a": {"direction": "inout", "granularity": "link",
                  "binding": {"kind": "fixed", "terminals": ["a"]}, "required": true},
            "b": {"direction": "inout", "granularity": "link",
                  "binding": {"kind": "fixed", "terminals": ["b"]}, "required": true}
        },
        "terminals": [{"id": "a", "modes": []}, {"id": "b", "modes": []}],
        "modes": []
    }));
    fs::write(catalog, specs.to_string()).unwrap();
    let source = dir.path().join("design.v");
    let hdl = fs::read_to_string(&source)
        .unwrap()
        .replace("spr.trunk.v1", "test.request.v1");
    fs::write(source, hdl).unwrap();
    let manifest = dir.path().join("design.json");
    let mut doc: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    doc["objectives"] = if mode_first {
        json!(["RT_PREFERRED_MODE", "RT_PREFERRED_CABLE_STOCK"])
    } else {
        json!(["RT_PREFERRED_CABLE_STOCK", "RT_PREFERRED_MODE"])
    };
    fs::write(manifest, doc.to_string()).unwrap();
    append_joint_mode_clause(
        &dir,
        "set_property RT_ALLOWED_CABLE_STOCK {test.high.v1 test.low.v1} [get_cells trunk]",
    );
    append_joint_mode_clause(
        &dir,
        "set_property RT_PREFERRED_CABLE_STOCK {test.high.v1 test.low.v1} [get_cells trunk]",
    );
    append_joint_mode_clause(
        &dir,
        "set_property RT_PREFERRED_MODE {trunk100 fast} [get_nets t]",
    );
    if require_low_rate {
        append_joint_mode_clause(
            &dir,
            "set_property RT_REQUIRE_RATE_BPS 100000000000 [get_nets t]",
        );
    }
    dir
}

#[test]
fn coupled_stock_and_mode_reverse_the_real_passive_winner() {
    use fabric_engine::{model_store, verilog};

    let mut cases = Vec::new();
    for (mode_first, require_low_rate, stock, mode) in [
        (false, false, "test.high.v1", "fast"),
        (true, false, "test.low.v1", "trunk100"),
        (false, true, "test.low.v1", "trunk100"),
    ] {
        let path = coupled_stock_path(mode_first, require_low_rate);
        let manifest = path.path().join("design.json");
        let independent = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
        assert_eq!(independent.link_requests.realizations[0].stock, stock);
        assert_eq!(independent.link_configurations["trunk"].mode, mode);
        assert_eq!(independent.fabric.connections.len(), 1);
        assert_eq!(independent.fabric.connections[0].segment_cable_ids.len(), 3);
        assert_eq!(independent.optical_budgets.classes.len(), 1);
        assert_eq!(independent.resolution.candidates.len(), 2);
        assert_eq!(
            independent
                .resolution
                .candidates
                .iter()
                .filter(|candidate| candidate.feasible)
                .count(),
            if require_low_rate { 1 } else { 2 }
        );
        cases.push((path, independent));
    }
    for (dir, independent) in cases {
        let manifest = dir.path().join("design.json");
        block_rank_budget_one(&manifest);
        let original_expansions = model_store::flat_expansions_on_this_thread();
        let native = build_archived_terms(&manifest, ConstraintMode::Strict).unwrap();
        assert_eq!(native.checks.optical_budgets, independent.optical_budgets);
        let out = tempfile::tempdir().unwrap();
        let sealed =
            build_test_archive(&manifest, out.path(), ConstraintMode::Strict, false).unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        let replay_seal = rebuild_test_archive(
            &manifest,
            replay_dir.path(),
            ConstraintMode::Strict,
            &sealed.seal,
        )
        .unwrap();
        assert_eq!(
            (&sealed.seal.model_id, &sealed.seal.sha256),
            (&replay_seal.model_id, &replay_seal.sha256)
        );
        dir.close().unwrap();
        let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(
            saved.optical_budgets().unwrap(),
            independent.optical_budgets
        );
        assert_eq!(saved.producer["resolution"], json!(independent.resolution));
        assert_eq!(
            saved.producer["preference_assessments"],
            json!(independent.preference_assessments)
        );
        assert_eq!(
            link_requests_for_term_in(&saved, saved.model.root)
                .unwrap()
                .fact,
            independent.link_requests
        );
        assert_eq!(
            saved.producer["ranked_stock_mode_bindings"]
                .as_object()
                .unwrap()
                .len(),
            2
        );
        compare_saved_cable_modes(&native.stored, &saved, &independent);
        compare_saved_passive_paths(&saved.model, &independent.fabric.connections);
        assert_eq!(
            model_store::flat_expansions_on_this_thread(),
            original_expansions
        );
    }
}

fn different_length_optical_stock(mode_first: bool, budget_mdb: u64) -> tempfile::TempDir {
    let dir = coupled_stock_path(mode_first, false);
    let file = dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let configured: Value = serde_json::from_slice(
        &fs::read(root().join("specifications/configured/lane-diversity-800g-2xmpo8.json"))
            .unwrap(),
    )
    .unwrap();
    let duplex = configured["connectors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["id"] == "LcDuplex")
        .unwrap();
    assert_eq!(duplex["mated_pair_loss"]["millidecibels"], 250);
    specs["connectors"] = json!([duplex]);
    for part in specs["components"].as_array_mut().unwrap() {
        match part["kind"].as_str().unwrap() {
            "computer" | "switch" => {
                part["source"]["title"] = json!("Configured optical limits for the test fixture");
                for mode in part["modes"].as_array_mut().unwrap() {
                    mode["max_channel_insertion_loss"] =
                        json!({"value":{"literal":budget_mdb},"unit":"millidecibels"});
                    mode["reach"] = json!({"value":{"literal":50},"unit":"meters"});
                }
            }
            "cable" => {
                part["source"]["title"] = json!("Configured attenuation for the test fixture");
                part["cable"]["attenuation"] =
                    json!({"value":{"literal":100000},"unit":"millidecibels_per_kilometer"});
                if part["id"] == "test.low.v1" {
                    part["facts"]["length"]["value"]["literal"] = json!(6000);
                }
            }
            "panel" => {
                part["source"]["title"] = json!("Configured adapter loss for the test fixture");
                part["panel"]["mated_pairs"] = json!(1);
                part["panel"]["internal_loss"] =
                    json!({"value":{"literal":0},"unit":"millidecibels"});
            }
            _ => {}
        }
    }
    fs::write(file, specs.to_string()).unwrap();
    dir
}

#[test]
fn ranked_stock_paths_recalculate_realized_length_and_loss() {
    use fabric_engine::{model_store, verilog};

    let mut cases = Vec::new();
    for (mode_first, budget, pick, trunk_mm, loss) in [
        (false, 1400, "test.high.v1", 5000, 1200),
        (true, 1400, "test.low.v1", 6000, 1300),
        (true, 1250, "test.high.v1", 5000, 1200),
    ] {
        let dir = different_length_optical_stock(mode_first, budget);
        let manifest = dir.path().join("design.json");
        let independent = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
        assert_eq!(independent.link_requests.realizations[0].stock, pick);
        let [class] = independent.optical_budgets.classes.as_slice() else {
            panic!("expected one optical class")
        };
        assert_eq!(class.loss_mdb, loss);
        assert_eq!(class.budget_mdb, Some(budget));
        assert_eq!(class.length_nm, (trunk_mm + 2000) * 1_000_000);
        assert_eq!(
            class
                .path
                .iter()
                .filter_map(|step| step.length_nm)
                .collect::<Vec<_>>(),
            [1_000_000_000, trunk_mm * 1_000_000, 1_000_000_000]
        );
        assert_eq!(class.margin_mdb, Some((budget - loss) as i64));
        let candidates = &independent.resolution.candidates;
        assert_eq!(candidates.len(), 2);
        assert!(candidates[0].feasible);
        assert_eq!(candidates[1].feasible, budget == 1400);
        if budget == 1250 {
            let rejected = &candidates[1];
            let words = rejected.rejection.as_deref().unwrap();
            assert!(
                words.contains("is over budget") && words.contains("test.low.v1"),
                "{words}"
            );
            assert!(rejected.constraint_failure.is_some());
        }
        cases.push((dir, independent));
    }
    for (dir, independent) in cases {
        let manifest = dir.path().join("design.json");
        block_rank_budget_one(&manifest);
        let expansions = model_store::flat_expansions_on_this_thread();
        let built = build_archived_terms(&manifest, ConstraintMode::Strict).unwrap();
        assert_eq!(built.checks.optical_budgets, independent.optical_budgets);
        let out = tempfile::tempdir().unwrap();
        let sealed =
            build_test_archive(&manifest, out.path(), ConstraintMode::Strict, false).unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        let replay_seal = rebuild_test_archive(
            &manifest,
            replay_dir.path(),
            ConstraintMode::Strict,
            &sealed.seal,
        )
        .unwrap();
        assert_eq!(
            (&sealed.seal.model_id, &sealed.seal.sha256),
            (&replay_seal.model_id, &replay_seal.sha256)
        );
        dir.close().unwrap();

        let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(
            saved.optical_budgets().unwrap(),
            independent.optical_budgets
        );
        assert_eq!(saved.producer["resolution"], json!(independent.resolution));
        assert_eq!(
            saved.producer["preference_assessments"],
            json!(independent.preference_assessments)
        );
        assert_eq!(
            link_requests_for_term_in(&saved, saved.model.root)
                .unwrap()
                .fact,
            independent.link_requests
        );
        compare_saved_cable_modes(&built.stored, &saved, &independent);
        compare_saved_passive_paths(&saved.model, &independent.fabric.connections);
        assert_eq!(model_store::flat_expansions_on_this_thread(), expansions);
    }
}

#[test]
fn ranked_stock_paths_compose_a_local_competing_preference() {
    use fabric_engine::verilog;

    for (mode_first, local_order, pick) in [
        (true, "fast patch100", "test.high.v1"),
        (true, "patch100 fast", "test.low.v1"),
        (false, "patch100 fast", "test.high.v1"),
    ] {
        let dir = different_length_optical_stock(mode_first, 1400);
        append_joint_mode_clause(
            &dir,
            &format!(
                "current_block spr_src_rack {{ set_property RT_PREFERRED_MODE \
                 {{{local_order}}} [get_nets n] }}"
            ),
        );
        let manifest = dir.path().join("design.json");
        let independent = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
        assert_eq!(independent.link_requests.realizations[0].stock, pick);
        let local = independent
            .preference_assessments
            .iter()
            .find(|row| row.target == "SRC/n" && row.cable == "SRC/patch")
            .unwrap();
        assert_eq!(
            local.rank,
            u64::from(!mode_first && local_order == "patch100 fast")
        );
        compare_ranked_stock_scope_archive_with(dir, &independent, 1, 1, |_, saved| {
            use fabric_engine::term_graph::{producer_fact, producer_fact_keys};
            assert_eq!(
                producer_fact(saved, "constraints").unwrap(),
                Some(json!(independent.constraints)),
                "detached inspection must place every named authored clause"
            );
            assert!(producer_fact_keys(saved)
                .iter()
                .any(|key| key == "constraints"));
        });
    }
}

fn compare_ranked_stock_scope_archive(
    dir: tempfile::TempDir,
    independent: &ArchivedDesign,
    declared: usize,
) {
    compare_ranked_stock_scope_archive_with(dir, independent, declared, 1, |_, _| {});
}

fn compare_ranked_stock_scope_archive_with(
    dir: tempfile::TempDir,
    independent: &ArchivedDesign,
    declared: usize,
    placements: u128,
    inspect: impl FnOnce(
        &fabric_engine::model_store::StoredModel,
        &fabric_engine::model_store::StoredModel,
    ),
) {
    use fabric_engine::{model_store, verilog};

    let manifest = dir.path().join("design.json");
    block_rank_budget_one(&manifest);
    let expansions = model_store::flat_expansions_on_this_thread();
    let native = build_archived_terms(&manifest, ConstraintMode::Strict).unwrap();
    assert_eq!(native.checks.optical_budgets, independent.optical_budgets);

    let out = tempfile::tempdir().unwrap();
    let sealed = build_test_archive(&manifest, out.path(), ConstraintMode::Strict, false).unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    let replay_seal = rebuild_test_archive(
        &manifest,
        replay_dir.path(),
        ConstraintMode::Strict,
        &sealed.seal,
    )
    .unwrap();
    assert_eq!(sealed.seal.model_id, replay_seal.model_id);
    assert_eq!(sealed.seal.sha256, replay_seal.sha256);
    dir.close().unwrap();

    let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
    let saved = model_store::physical::load_for_graph(&db).unwrap();
    inspect(&native.stored, &saved);
    assert_eq!(saved.producer["resolution"], json!(independent.resolution));
    assert_eq!(
        saved.producer["preference_assessments"],
        json!(independent.preference_assessments)
    );
    let root = link_requests_for_term_in(&saved, saved.model.root);
    let mut root_requests = Vec::new();
    for request in &independent.link_requests.realizations {
        if let Some((parent, local)) = request.request.rsplit_once('/') {
            let term = resolve_instance_in(&saved.model, parent).term;
            let local_requests = link_requests_for_term_in(&saved, term).unwrap();
            assert_eq!(
                local_requests.fact.encoding,
                independent.link_requests.encoding
            );
            let mut expected = request.clone();
            expected.request = local.to_owned();
            assert!(local_requests.fact.realizations.contains(&expected));
        } else {
            root_requests.push(request.clone());
        }
    }
    if root_requests.is_empty() {
        assert!(root.is_none());
    } else {
        let root = root.expect("independent requests declared at the root");
        assert_eq!(root.fact.encoding, independent.link_requests.encoding);
        assert_eq!(root.fact.realizations, root_requests);
    }
    assert_eq!(
        saved.optical_budgets().unwrap(),
        independent.optical_budgets
    );
    compare_saved_cable_modes(&native.stored, &saved, independent);
    compare_saved_passive_paths(&saved.model, &independent.fabric.connections);

    let blocks = saved.producer["constraint_evaluation"]["blocks"]
        .as_object()
        .unwrap();
    assert_eq!(blocks.len(), declared);
    for block in blocks.values() {
        assert_eq!(block["placements"], placements.to_string());
    }
    assert_eq!(model_store::flat_expansions_on_this_thread(), expansions);
}

#[test]
fn ranked_stock_paths_compose_multiple_declaring_owners() {
    use fabric_engine::verilog;

    for (mode_first, dst_first, dst, src, pick, ranks) in [
        (
            true,
            false,
            "patch100 fast",
            "fast patch100",
            "test.low.v1",
            [0, 1, 0],
        ),
        (
            true,
            true,
            "fast patch100",
            "patch100 fast",
            "test.high.v1",
            [0, 1, 1],
        ),
        (
            false,
            true,
            "patch100 fast",
            "fast patch100",
            "test.high.v1",
            [1, 0, 1],
        ),
    ] {
        let dir = different_length_optical_stock(mode_first, 1400);
        let dst = format!("current_block spr_dst_rack {{ set_property RT_PREFERRED_MODE {{{dst}}} [get_nets s] }}");
        let src = format!("current_block spr_src_rack {{ set_property RT_PREFERRED_MODE {{{src}}} [get_nets n] }}");
        for clause in if dst_first {
            [&dst, &src]
        } else {
            [&src, &dst]
        } {
            append_joint_mode_clause(&dir, clause);
        }
        let manifest = dir.path().join("design.json");
        let independent = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
        assert_eq!(independent.link_requests.realizations[0].stock, pick);
        let reported: Vec<_> = independent
            .preference_assessments
            .iter()
            .filter(|row| row.property.name() == "RT_PREFERRED_MODE")
            .map(|row| (row.target.as_str(), row.cable.as_str(), row.rank))
            .collect();
        assert_eq!(
            reported,
            [
                ("DST/s", "DST/patch", ranks[0]),
                ("SRC/n", "SRC/patch", ranks[1]),
                ("t", "trunk", ranks[2])
            ]
        );
        compare_ranked_stock_scope_archive_with(dir, &independent, 2, 1, |_, saved| {
            use fabric_engine::term_graph::{producer_fact, producer_fact_keys};
            assert_eq!(
                producer_fact(saved, "constraints").unwrap(),
                Some(json!(independent.constraints)),
                "detached inspection must place every named authored clause"
            );
            assert!(producer_fact_keys(saved)
                .iter()
                .any(|key| key == "constraints"));
        });
    }
}

#[test]
fn ranked_stock_paths_follow_an_authored_preference_through_its_export() {
    use fabric_engine::{term_graph::producer_fact, verilog};

    for (mode_first, local, budget, pick, local_rank, loss) in [
        (true, "fast trunk100", 1400, "test.high.v1", 0, 1200),
        (true, "trunk100 fast", 1400, "test.low.v1", 0, 1300),
        (false, "trunk100 fast", 1400, "test.high.v1", 1, 1200),
        (true, "trunk100 fast", 1250, "test.high.v1", 1, 1200),
    ] {
        let dir = different_length_optical_stock(mode_first, budget);
        append_joint_mode_clause(&dir, &format!(
            "current_block spr_src_rack {{ set_property RT_PREFERRED_MODE {{{local}}} [get_nets p] }}"
        ));
        let manifest = dir.path().join("design.json");
        let independent = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
        let local = independent
            .preference_assessments
            .iter()
            .find(|p| p.target == "SRC/p" && p.cable == "trunk")
            .expect("the local exported net selects the same placed stock as root t");
        assert_eq!(local.rank, local_rank);
        assert_eq!(independent.link_requests.realizations[0].stock, pick);
        let [optical] = independent.optical_budgets.classes.as_slice() else {
            panic!("expected one independently selected optical route");
        };
        assert_eq!((optical.loss_mdb, optical.budget_mdb), (loss, Some(budget)));
        assert_eq!(independent.fabric.connections.len(), 1);
        assert_eq!(
            independent.fabric.connections[0].segment_cable_ids,
            ["DST/patch", "trunk", "SRC/patch"]
        );
        if budget == 1250 {
            assert!(!independent.resolution.candidates[1].feasible);
            let words = independent.resolution.candidates[1]
                .rejection
                .as_deref()
                .unwrap();
            assert!(
                words.contains("is over budget") && words.contains("test.low.v1"),
                "{words}"
            );
        }
        compare_ranked_stock_scope_archive_with(dir, &independent, 1, 1, |_, saved| {
            assert_eq!(
                producer_fact(saved, "constrained_net_cables").unwrap(),
                Some(json!({"root": independent.constrained_net_cables, "blocks": {}}))
            );
        });
    }
}

#[test]
fn ranked_stock_paths_follow_an_export_to_another_cable_on_the_same_route() {
    use fabric_engine::{term_graph::producer_fact, verilog};

    let dir = different_length_optical_stock(true, 2200);
    let file = dir.path().join("design.v");
    let text = fs::read_to_string(&file).unwrap();
    assert!(text.contains("spr_src_rack SRC(.p(t));"));
    fs::write(
        file,
        text.replace(
            "module design;",
            r#"
(* rt_spec="spr.src_rack.v1" *) module extension(inout wire front, back);
    spr_panel pp(.front(front), .back(back));
endmodule
module design;"#,
        )
        .replace(
            "spr_src_rack SRC(.p(t));",
            "wire before_extra, after_extra;
         spr_src_rack SRC(.p(before_extra));
         spr_patch extra_patch(.a(before_extra),.b(after_extra));
         extension EXT(.front(after_extra),.back(t));",
        ),
    )
    .unwrap();
    append_joint_mode_clause(
        &dir,
        "set_property RT_POSITION_MM {500 0 0} [get_cells EXT]
         set_property RT_RACK_U 3 [get_cells EXT/pp]
         current_block spr_src_rack { set_property RT_PREFERRED_MODE {fast patch100} [get_nets p] }",
    );
    let manifest = dir.path().join("design.json");
    let flat = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
    assert_eq!(flat.link_requests.realizations[0].stock, "test.high.v1");
    assert!(flat
        .preference_assessments
        .iter()
        .any(|p| p.target == "SRC/p" && p.cable == "extra_patch" && p.rank == 0));
    assert_eq!(flat.fabric.connections.len(), 1);
    assert_eq!(
        flat.fabric.connections[0].segment_cable_ids,
        ["DST/patch", "trunk", "extra_patch", "SRC/patch"]
    );
    compare_ranked_stock_scope_archive_with(dir, &flat, 1, 1, |_, saved| {
        assert_eq!(
            producer_fact(saved, "constrained_net_cables").unwrap(),
            Some(json!({"root": flat.constrained_net_cables, "blocks": {}}))
        );
    });
}

#[test]
fn ranked_stock_inspection_keeps_closed_and_exported_selectors_in_one_scope() {
    use fabric_engine::{term_graph::producer_fact, verilog};

    let dir = different_length_optical_stock(true, 1400);
    append_joint_mode_clause(
        &dir,
        "current_block spr_src_rack {
            set_property RT_PREFERRED_MODE {fast trunk100} [get_nets p]
            set_property RT_PREFERRED_MODE {fast patch100} [get_nets n]
        }",
    );
    let flat = compile_archived(&dir.path().join("design.json"), ConstraintMode::Strict).unwrap();
    assert_eq!(
        flat.constrained_net_cables["SRC/n"],
        ["SRC/patch".to_owned()].into()
    );
    assert_eq!(
        flat.constrained_net_cables["SRC/p"],
        ["trunk".to_owned()].into()
    );
    compare_ranked_stock_scope_archive_with(dir, &flat, 1, 1, |_, saved| {
        let term = resolve_instance_in(&saved.model, "SRC").term.0.to_string();
        let facts = producer_fact(saved, "constrained_net_cables")
            .unwrap()
            .unwrap();
        assert_eq!(facts["blocks"].as_object().unwrap().len(), 1);
        assert_eq!(facts["blocks"][&term], json!({"n": ["patch"]}));
        let mut absolute = flat.constrained_net_cables.clone();
        absolute.remove("SRC/n").unwrap();
        assert_eq!(facts["root"], json!(absolute));
    });
}

#[test]
fn ranked_stock_paths_check_a_separate_direct_route_named_by_a_block() {
    use fabric_engine::verilog;
    let dir = different_length_optical_stock(true, 2200);
    let file = dir.path().join("design.v");
    let text = fs::read_to_string(&file).unwrap();
    assert!(text.contains("module design;"));
    assert!(text.contains("spr_trunk trunk(.a(t), .b(u));"));
    fs::write(file, text.replace(
        "module design;",
        "module spare_src(inout wire p); spr_computer device(.p(p)); endmodule
module design;"
    ).replace(
        "spr_trunk trunk(.a(t), .b(u));",
        "spr_trunk trunk(.a(t), .b(u));
         wire a, b; spare_src unrelated(.p(a)); spr_patch other(.a(a), .b(b)); spr_switch spare(.p(b));"
    )).unwrap();
    append_joint_mode_clause(
        &dir,
        "current_block spare_src { set_property RT_PREFERRED_MODE {fast patch100} [get_nets p] }",
    );
    let manifest = dir.path().join("design.json");
    let flat = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
    assert_eq!(flat.fabric.connections.len(), 2);
    assert!(flat
        .preference_assessments
        .iter()
        .any(|p| p.target == "unrelated/p" && p.cable == "other"));
    compare_ranked_stock_scope_archive_with(dir, &flat, 1, 1, |_, _| {});
}

fn ranked_grouped_lane_project(repeated_default: bool, incompatible: bool) -> tempfile::TempDir {
    let dir = grouped_optical_mode_project(false, incompatible);
    let manifest = dir.path().join("design.json");
    let mut project: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    project["objectives"] = json!(["RT_PREFERRED_MODE"]);
    fs::write(&manifest, project.to_string()).unwrap();
    if repeated_default {
        let hdl = dir.path().join("design.v");
        let source = fs::read_to_string(&hdl).unwrap();
        assert!(source.contains("pair B(); endmodule"));
        fs::write(
            hdl,
            source.replace("pair B(); endmodule", "pair B(); pair C(); endmodule"),
        )
        .unwrap();
        let rules = fs::read_to_string(dir.path().join("constraints.tcl")).unwrap();
        for rule in rules.lines().filter(|rule| rule.contains("[get_cells B/")) {
            append_joint_mode_clause(&dir, &rule.replace("[get_cells B/", "[get_cells C/"));
        }
    }
    append_joint_mode_clause(
        &dir,
        "set_property RT_PREFERRED_MODE {b a} [get_nets {A/SRC/lanes[0]}]",
    );
    dir
}

#[test]
fn ranked_grouped_lane_selects_its_whole_physical_group() {
    use fabric_engine::verilog;
    let dir = ranked_grouped_lane_project(true, false);
    let manifest = dir.path().join("design.json");
    let independent = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
    assert_eq!(independent.fabric.connections.len(), 24);
    assert_eq!(independent.link_configurations.len(), 36);
    let [assessment] = independent.preference_assessments.as_slice() else {
        panic!("expected exactly one named cable assessment")
    };
    assert_eq!(
        (
            assessment.target.as_str(),
            assessment.cable.as_str(),
            assessment.rank
        ),
        ("A/SRC/lanes[0]", "A/SRC/patches[0]/cable", 0)
    );
    for owner in ["A", "B", "C"] {
        for group in 0..2 {
            let expected = if owner == "A" && group == 0 {
                50_000_000_000
            } else {
                100_000_000_000
            };
            for end in ["SRC", "DST"] {
                let path = format!("{owner}/{end}/patches[{group}]/cable");
                assert_eq!(
                    independent.link_configurations[&path].rate_bps,
                    Some(expected),
                    "{path}"
                );
            }
            for trunk in (group * 4)..(group * 4 + 4) {
                let path = format!("{owner}/trunks[{trunk}]/trunk");
                assert_eq!(
                    independent.link_configurations[&path].rate_bps,
                    Some(expected),
                    "{path}"
                );
            }
        }
    }
    let routes = independent.fabric.connections.clone();
    let model = compare_ranked_passive_archive(dir, independent, None);
    compare_saved_passive_paths(&model, &routes);
    let [selected, default, other] = ["A", "B", "C"].map(|name| {
        model.cells[&model.root]
            .iter()
            .find(|cell| cell.name == name)
            .unwrap()
            .child
    });
    assert_ne!(selected, default);
    assert_eq!(default, other);
}

#[test]
fn ranked_grouped_lane_preserves_the_first_incompatible_route() {
    use fabric_engine::verilog;
    let dir = ranked_grouped_lane_project(false, true);
    let manifest = dir.path().join("design.json");
    let independent = format!(
        "{:#}",
        compile_archived(&manifest, ConstraintMode::Strict).unwrap_err()
    );
    assert!(
        independent.contains("no common configured physical mode across passive path"),
        "{independent}"
    );
    block_rank_budget_one(&manifest);
    assert_eq!(term_words(&manifest), independent);
}

fn two_ranked_grouped_components(incompatible: bool) -> tempfile::TempDir {
    let dir = ranked_grouped_lane_project(true, incompatible);
    let hdl = dir.path().join("design.v");
    let source = fs::read_to_string(&hdl).unwrap();
    assert!(source.contains("pair C(); endmodule"));
    fs::write(
        hdl,
        source.replace("pair C(); endmodule", "pair C(); pair D(); endmodule"),
    )
    .unwrap();
    let constraints = dir.path().join("constraints.tcl");
    let text = fs::read_to_string(&constraints).unwrap();
    let (body, first) = text
        .trim_end()
        .rsplit_once('\n')
        .expect("the original preference follows the stock constraints");
    assert!(first.contains("A/SRC/lanes[0]"), "{first}");
    let a = if incompatible {
        first.replace("lanes[0]", "lanes[4]")
    } else {
        first.to_owned()
    };
    // Author B's later source path first.
    let b = "set_property RT_PREFERRED_MODE {b a} [get_nets {B/SRC/lanes[4]}]";
    let d: Vec<_> = body
        .lines()
        .filter(|line| line.contains("[get_cells C/"))
        .map(|line| line.replace("[get_cells C/", "[get_cells D/"))
        .collect();
    assert!(!d.is_empty());
    fs::write(constraints, format!("{body}\n{}\n{b}\n{a}\n", d.join("\n"))).unwrap();
    dir
}

#[test]
fn ranked_grouped_components_choose_independent_physical_routes() {
    use fabric_engine::verilog;
    let dir = two_ranked_grouped_components(false);
    let manifest = dir.path().join("design.json");
    let flat = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
    assert_eq!(flat.fabric.connections.len(), 32);
    assert_eq!(flat.link_configurations.len(), 48);
    assert_eq!(
        flat.preference_assessments
            .iter()
            .map(|row| (row.target.as_str(), row.cable.as_str(), row.rank))
            .collect::<Vec<_>>(),
        [
            ("A/SRC/lanes[0]", "A/SRC/patches[0]/cable", 0),
            ("B/SRC/lanes[4]", "B/SRC/patches[1]/cable", 0)
        ]
    );
    for (owner, group) in [("A", 0), ("B", 1)] {
        for lane in (group * 4)..(group * 4 + 4) {
            assert_eq!(
                flat.link_configurations[&format!("{owner}/trunks[{lane}]/trunk")].rate_bps,
                Some(50_000_000_000)
            );
        }
    }
    assert_eq!(
        flat.link_configurations
            .values()
            .filter(|cable| cable.rate_bps == Some(50_000_000_000))
            .count(),
        12
    );
    assert_eq!(
        flat.link_configurations
            .values()
            .filter(|cable| cable.rate_bps == Some(100_000_000_000))
            .count(),
        36
    );
    let routes = flat.fabric.connections.clone();
    let model = compare_ranked_passive_archive(dir, flat, None);
    compare_saved_passive_paths(&model, &routes);
    let [a, b, c, d] = ["A", "B", "C", "D"].map(|name| {
        let cell = model.cells[&model.root]
            .iter()
            .find(|cell| cell.name == name)
            .unwrap();
        model.variant_term_at(name).unwrap_or(cell.child)
    });
    assert_ne!(a, b);
    assert_ne!(a, c);
    assert_ne!(b, c);
    assert_eq!(c, d);
}

#[test]
fn ranked_grouped_components_preserve_the_first_untouched_failure() {
    use fabric_engine::verilog;
    let dir = two_ranked_grouped_components(true);
    let manifest = dir.path().join("design.json");
    let independent = format!(
        "{:#}",
        compile_archived(&manifest, ConstraintMode::Strict).unwrap_err()
    );
    assert!(
        independent.contains(
            r#"no common configured physical mode across passive path ["A/DST/patches[0]/cable", "A/trunks[0]/trunk", "A/SRC/patches[0]/cable"]"#
        ),
        "{independent}"
    );
    block_rank_budget_one(&manifest);
    assert_eq!(term_words(&manifest), independent);
}

#[test]
fn mixed_ranked_grouped_hard_rate_precedes_soft_choice() {
    use fabric_engine::verilog;
    let dir = two_ranked_grouped_components(false);
    let manifest = dir.path().join("design.json");
    append_joint_mode_clause(
        &dir,
        "set_property RT_REQUIRE_RATE_BPS 100000000000 [get_nets {A/SRC/lanes[2]}]",
    );
    let flat = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
    assert_eq!(
        flat.preference_assessments
            .iter()
            .map(|row| (row.target.as_str(), row.cable.as_str(), row.rank))
            .collect::<Vec<_>>(),
        [
            ("A/SRC/lanes[0]", "A/SRC/patches[0]/cable", 1),
            ("B/SRC/lanes[4]", "B/SRC/patches[1]/cable", 0),
        ]
    );
    assert_eq!(
        flat.link_configurations
            .values()
            .filter(|mode| mode.rate_bps == Some(50_000_000_000))
            .count(),
        6,
    );
    assert_eq!(
        flat.link_configurations
            .values()
            .filter(|mode| mode.rate_bps == Some(100_000_000_000))
            .count(),
        42,
    );
    let routes = flat.fabric.connections.clone();
    let model = compare_ranked_passive_archive(dir, flat, None);
    compare_saved_passive_paths(&model, &routes);
}

#[test]
fn mixed_ranked_grouped_hard_cable_failure_precedes_path_failure() {
    use fabric_engine::verilog;
    let dir = two_ranked_grouped_components(true);
    let manifest = dir.path().join("design.json");
    append_joint_mode_clause(
        &dir,
        "set_property RT_REQUIRE_RATE_BPS 25000000000 [get_nets {B/SRC/lanes[5]}]",
    );
    let flat = format!(
        "{:#}",
        compile_archived(&manifest, ConstraintMode::Strict).unwrap_err()
    );
    assert!(flat.contains("B/SRC/patches[1]/cable"), "{flat}");
    assert!(flat.contains("RT_REQUIRE_RATE_BPS"), "{flat}");
    block_rank_budget_one(&manifest);
    assert_eq!(term_words(&manifest), flat);
}

#[test]
fn mixed_ranked_grouped_preserves_contradictory_path_requirements() {
    use fabric_engine::verilog;
    let dir = two_ranked_grouped_components(false);
    let manifest = dir.path().join("design.json");
    append_joint_mode_clause(
        &dir,
        "set_property RT_REQUIRE_RATE_BPS 100000000000 [get_nets {A/SRC/lanes[2]}]",
    );
    append_joint_mode_clause(
        &dir,
        "set_property RT_REQUIRE_RATE_BPS 50000000000 [get_nets {A/DST/lanes[2]}]",
    );
    let flat = format!(
        "{:#}",
        compile_archived(&manifest, ConstraintMode::Strict).unwrap_err()
    );
    assert!(
        flat.contains(
            r#"no common configured physical mode across passive path ["A/DST/patches[0]/cable", "A/trunks[0]/trunk", "A/SRC/patches[0]/cable"]"#
        ),
        "{flat}"
    );
    block_rank_budget_one(&manifest);
    assert_eq!(term_words(&manifest), flat);
}

fn ranked_divergent_fiber_project() -> tempfile::TempDir {
    let dir = divergent_grouped_optical_modes(true);
    let manifest = dir.path().join("design.json");
    let mut project: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    project["objectives"] = json!(["RT_PREFERRED_MODE"]);
    fs::write(&manifest, project.to_string()).unwrap();
    append_joint_mode_clause(
        &dir,
        "set_property RT_PREFERRED_MODE {b a} [get_nets {A/SRC/lanes[0]}]",
    );
    dir
}

#[test]
fn ranked_grouped_fiber_retains_divergent_unaddressed_routes() {
    use fabric_engine::verilog;
    let dir = ranked_divergent_fiber_project();
    let manifest = dir.path().join("design.json");
    let flat = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
    assert_eq!(flat.fabric.connections.len(), 16);
    assert_eq!(flat.link_configurations.len(), 24);
    assert_eq!(
        flat.preference_assessments
            .iter()
            .map(|row| (row.target.as_str(), row.cable.as_str(), row.rank))
            .collect::<Vec<_>>(),
        [("A/SRC/lanes[0]", "A/SRC/patches[0]/cable", 0)]
    );
    for (name, configured) in &flat.link_configurations {
        let selected = name.starts_with("A/")
            && (name.contains("/patches[0]/")
                || (name.contains("/AA_trunks[") || name.contains("/zz_trunks["))
                    && (name.ends_with("[0]/trunk") || name.ends_with("[1]/trunk")));
        let rate = if selected || name.contains("/AA_trunks[") {
            50_000_000_000
        } else {
            100_000_000_000
        };
        assert_eq!(configured.rate_bps, Some(rate), "{name}");
    }
    let mixed: Vec<_> = flat
        .fabric
        .connections
        .iter()
        .filter(|route| {
            route
                .segment_cable_ids
                .iter()
                .map(|name| flat.link_configurations[name].rate_bps)
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                == 2
        })
        .map(|route| route.src_path.as_str())
        .collect();
    assert_eq!(
        mixed,
        [
            "A/DST/leaf/p4",
            "A/DST/leaf/p6",
            "B/DST/leaf/p0",
            "B/DST/leaf/p2",
            "B/DST/leaf/p4",
            "B/DST/leaf/p6"
        ]
    );
    let routes = flat.fabric.connections.clone();
    let model = compare_ranked_passive_archive(dir, flat, Some("A/SRC/patches[1]/cable"));
    compare_saved_passive_paths(&model, &routes);
}

#[test]
fn ranked_grouped_fiber_rejects_an_impossible_required_rate_with_divergent_defaults() {
    use fabric_engine::verilog;
    let dir = ranked_divergent_fiber_project();
    let manifest = dir.path().join("design.json");
    append_joint_mode_clause(
        &dir,
        "set_property RT_REQUIRE_RATE_BPS 25000000000 [get_nets {A/SRC/lanes[2]}]",
    );
    let flat = format!(
        "{:#}",
        compile_archived(&manifest, ConstraintMode::Strict).unwrap_err()
    );
    assert!(
        flat.contains("no compatible configured mode/rate satisfies hard requirements on cable A/SRC/patches[0]/cable"),
        "{flat}"
    );
    block_rank_budget_one(&manifest);
    assert_eq!(term_words(&manifest), flat);
}

fn ranked_fiber_with_scalar_route(
    modes: impl Fn(&str) -> Vec<(&'static str, u64)>,
) -> tempfile::TempDir {
    let dir = ranked_divergent_fiber_project();
    let scalar = panel_route(modes);
    let hdl = dir.path().join("design.v");
    let grouped = fs::read_to_string(&hdl).unwrap();
    assert!(grouped.contains("pair B(); endmodule"));
    let scalar_hdl = fs::read_to_string(scalar.path().join("design.v"))
        .unwrap()
        .replace("module design;", "module scalar_route;");
    fs::write(
        hdl,
        format!(
            "{scalar_hdl}\n{}",
            grouped.replace(
                "pair B(); endmodule",
                "pair B(); scalar_route Z(); endmodule"
            )
        ),
    )
    .unwrap();
    let file = dir.path().join("devices.json");
    let mut catalog: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let scalar_catalog: Value =
        serde_json::from_slice(&fs::read(scalar.path().join("devices.json")).unwrap()).unwrap();
    catalog["components"].as_array_mut().unwrap().extend(
        scalar_catalog["components"]
            .as_array()
            .unwrap()
            .iter()
            .cloned(),
    );
    fs::write(file, catalog.to_string()).unwrap();
    let rules = fs::read_to_string(scalar.path().join("constraints.tcl")).unwrap();
    append_joint_mode_clause(&dir, &rules.replace("[get_cells ", "[get_cells Z/"));
    dir
}

fn incompatible_ranked_fiber_with_scalar_route() -> tempfile::TempDir {
    ranked_fiber_with_scalar_route(|id| match id {
        "spr.patch.v1" => vec![("fast", 100_000_000_000)],
        "spr.trunk.v1" => vec![("slow", 50_000_000_000)],
        _ => vec![("fast", 100_000_000_000), ("slow", 50_000_000_000)],
    })
}

#[test]
fn ranked_grouped_fiber_does_not_accept_an_unproved_scalar_path() {
    use fabric_engine::verilog;
    let dir = incompatible_ranked_fiber_with_scalar_route();
    let manifest = dir.path().join("design.json");
    let flat = format!(
        "{:#}",
        compile_archived(&manifest, ConstraintMode::Strict).unwrap_err()
    );
    assert!(
        flat.contains("no common configured physical mode across passive path"),
        "{flat}"
    );
    block_rank_budget_one(&manifest);
    let result = term_words(&manifest);
    assert_ne!(
        result, "builds",
        "accepted an unproved incompatible scalar path"
    );
    assert!(
        result.contains("no common configured physical mode across passive path"),
        "{result}"
    );
}

#[test]
fn ranked_mixed_components_choose_independent_grouped_and_scalar_paths() {
    use fabric_engine::verilog;
    for (order, mode, rate) in [
        ("slow fast", "slow", 50_000_000_000),
        ("fast slow", "fast", 100_000_000_000),
    ] {
        let dir = ranked_fiber_with_scalar_route(|_| {
            vec![("fast", 100_000_000_000), ("slow", 50_000_000_000)]
        });
        append_joint_mode_clause(
            &dir,
            &format!("set_property RT_PREFERRED_MODE {{{order}}} [get_nets Z/t]"),
        );
        let manifest = dir.path().join("design.json");
        let flat = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
        assert_eq!(flat.fabric.connections.len(), 17);
        assert_eq!(flat.link_configurations.len(), 27);
        assert_eq!(
            flat.preference_assessments
                .iter()
                .map(|row| (row.target.as_str(), row.cable.as_str(), row.rank))
                .collect::<Vec<_>>(),
            [
                ("A/SRC/lanes[0]", "A/SRC/patches[0]/cable", 0),
                ("Z/t", "Z/trunk", 0)
            ]
        );
        for path in ["Z/DST/patch", "Z/trunk", "Z/SRC/patch"] {
            let cable = &flat.link_configurations[path];
            assert_eq!((cable.mode.as_str(), cable.rate_bps), (mode, Some(rate)));
        }
        for (path, rate) in [
            ("A/SRC/patches[0]/cable", 50_000_000_000),
            ("A/SRC/patches[1]/cable", 100_000_000_000),
            ("B/SRC/patches[0]/cable", 100_000_000_000),
            ("B/AA_trunks[0]/trunk", 50_000_000_000),
        ] {
            assert_eq!(
                flat.link_configurations[path].rate_bps,
                Some(rate),
                "{path}"
            );
        }
        let routes = flat.fabric.connections.clone();
        let model = compare_ranked_passive_archive(dir, flat, None);
        compare_saved_passive_paths(&model, &routes);
    }
}

#[test]
fn ranked_mixed_components_preserve_the_exact_scalar_path_failure() {
    use fabric_engine::verilog;
    let dir = incompatible_ranked_fiber_with_scalar_route();
    append_joint_mode_clause(
        &dir,
        "set_property RT_PREFERRED_MODE {slow fast} [get_nets Z/t]",
    );
    let manifest = dir.path().join("design.json");
    let flat = format!(
        "{:#}",
        compile_archived(&manifest, ConstraintMode::Strict).unwrap_err()
    );
    assert!(
        flat.contains("no common configured physical mode across passive path"),
        "{flat}"
    );
    block_rank_budget_one(&manifest);
    assert_eq!(term_words(&manifest), flat);
}

fn ranked_fiber_with_direct_binary() -> tempfile::TempDir {
    let dir = ranked_fiber_with_scalar_route(|_| {
        vec![("fast", 100_000_000_000), ("slow", 50_000_000_000)]
    });
    let file = dir.path().join("design.v");
    let hdl = fs::read_to_string(&file).unwrap();
    let hdl = hdl.replace(
        "wire n, f;\n    spr_computer node(.p(n));\n    spr_panel pp(.front(f), .back(p));\n    spr_patch patch(.a(n), .b(f));",
        "spr_computer node(.p(p));",
    ).replace(
        "wire s, b;\n    spr_switch leaf(.p(s));\n    spr_panel pp(.front(p), .back(b));\n    spr_patch patch(.a(b), .b(s));",
        "spr_switch leaf(.p(p));",
    );
    fs::write(file, hdl).unwrap();
    let file = dir.path().join("constraints.tcl");
    let tcl = fs::read_to_string(&file).unwrap();
    let tcl = tcl
        .replace("set_property RT_RACK_U 3 [get_cells Z/SRC/pp]\n", "")
        .replace("set_property RT_RACK_U 3 [get_cells Z/DST/pp]\n", "");
    fs::write(file, tcl).unwrap();
    dir
}

fn ranked_fiber_with_direct_harness() -> tempfile::TempDir {
    let dir = ranked_divergent_fiber_project();
    let harness = root().join("tests/fixtures/verilog/cable-harness");
    let file = dir.path().join("design.v");
    let grouped = fs::read_to_string(&file).unwrap();
    let assembly = fs::read_to_string(harness.join("design.v"))
        .unwrap()
        .replace("module design;", "module harness_owner;");
    assert!(grouped.contains("pair B(); endmodule"));
    fs::write(
        file,
        format!(
            "{assembly}\n{}",
            grouped.replace(
                "pair B(); endmodule",
                "pair B(); harness_owner Z(); endmodule"
            )
        ),
    )
    .unwrap();
    let file = dir.path().join("devices.json");
    let mut catalog: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let mut assembly: Value =
        serde_json::from_slice(&fs::read(harness.join("devices.json")).unwrap()).unwrap();
    for part in assembly["components"].as_array_mut().unwrap() {
        let mut mode = part["modes"][0].clone();
        mode["id"] = json!("second50");
        mode["rate_bps"]["literal"] = json!(50_000_000_000u64);
        part["modes"].as_array_mut().unwrap().push(mode);
        for terminal in part["terminals"].as_array_mut().unwrap() {
            terminal["modes"]
                .as_array_mut()
                .unwrap()
                .push(json!("second50"));
        }
    }
    catalog["components"]
        .as_array_mut()
        .unwrap()
        .append(assembly["components"].as_array_mut().unwrap());
    fs::write(file, catalog.to_string()).unwrap();
    dir
}

#[test]
fn ranked_grouped_paths_and_direct_binaries_choose_independent_modes() {
    compare_grouped_paths_with_direct_cable(
        ranked_fiber_with_direct_binary,
        ["Z/t", "Z/u"],
        "Z/trunk",
        ["slow", "fast"],
        17,
    );
}

#[test]
fn ranked_grouped_paths_and_direct_harnesses_choose_independent_modes() {
    compare_grouped_paths_with_direct_cable(
        ranked_fiber_with_direct_harness,
        ["Z/face[0]", "Z/host[1]"],
        "Z/harness",
        ["second50", "eth100"],
        20,
    );
}

fn compare_grouped_paths_with_direct_cable(
    fixture: fn() -> tempfile::TempDir,
    [first, second]: [&str; 2],
    name: &str,
    [low, high]: [&str; 2],
    paths: usize,
) {
    use fabric_engine::{
        build::routes::{harness_unit, ModelSource},
        verilog,
    };
    for (preferred, other, rate) in [(low, high, 50_000_000_000), (high, low, 100_000_000_000)] {
        let dir = fixture();
        append_joint_mode_clause(
            &dir,
            &format!(
                "set_property RT_PREFERRED_MODE {{{preferred} {other}}} [get_nets {{{first}}}]\n\
             set_property RT_PREFERRED_MODE {{{other} {preferred}}} [get_nets {{{second}}}]"
            ),
        );
        let manifest = dir.path().join("design.json");
        let flat = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
        assert_eq!(flat.fabric.connections.len(), paths);
        assert_eq!(flat.link_configurations.len(), 25);
        let cable = &flat.link_configurations[name];
        assert_eq!(
            (cable.mode.as_str(), cable.rate_bps),
            (preferred, Some(rate))
        );
        assert_eq!(
            flat.preference_assessments
                .iter()
                .map(|row| (row.target.as_str(), row.cable.as_str(), row.rank))
                .collect::<Vec<_>>(),
            [
                ("A/SRC/lanes[0]", "A/SRC/patches[0]/cable", 0),
                (first, name, 0),
                (second, name, 1)
            ]
        );
        for (name, rate) in [
            ("A/SRC/patches[0]/cable", 50_000_000_000),
            ("A/SRC/patches[1]/cable", 100_000_000_000),
            ("B/SRC/patches[0]/cable", 100_000_000_000),
            ("B/AA_trunks[0]/trunk", 50_000_000_000),
        ] {
            assert_eq!(
                flat.link_configurations[name].rate_bps,
                Some(rate),
                "{name}"
            );
        }
        let routes = flat.fabric.connections.clone();
        let assemblies = flat.fabric.cable_assemblies.clone();
        let _ = (other, rate);
        compare_ranked_passive_archive_with(dir, flat, None, |_, saved| {
            let model = &saved.model;
            if assemblies.is_empty() {
                compare_saved_passive_paths(model, &routes);
                return;
            }
            let [assembly] = assemblies.as_slice() else {
                panic!("expected one assembly");
            };
            assert_eq!(assembly.id, name);
            let source = ModelSource::new(model, model);
            let path = resolve_instance_in(model, name)
                .chain
                .iter()
                .map(|&(_, cell)| cell)
                .collect::<Vec<_>>();
            let actual = harness_unit(&source, &path).unwrap();
            assert_eq!(actual.routes.cable_assemblies, assemblies);
            let (legs, ordinary): (Vec<_>, Vec<_>) = routes
                .into_iter()
                .partition(|route| route.segment_cable_ids == [name]);
            assert_eq!(actual.routes.connections, legs);
            compare_saved_passive_paths(model, &ordinary);
        });
    }
}

#[test]
fn ranked_grouped_paths_keep_direct_cable_failures_in_cable_order() {
    use fabric_engine::verilog;
    for (dir, first, second, low, cable) in [
        (
            ranked_fiber_with_direct_binary(),
            "Z/t",
            "Z/u",
            "slow",
            "Z/trunk",
        ),
        (
            ranked_fiber_with_direct_harness(),
            "Z/face[0]",
            "Z/host[1]",
            "second50",
            "Z/harness",
        ),
    ] {
        let manifest = dir.path().join("design.json");
        append_joint_mode_clause(
            &dir,
            "set_property RT_REQUIRE_RATE_BPS 100000000000 [get_nets {A/SRC/lanes[2]}]\n\
             set_property RT_REQUIRE_RATE_BPS 50000000000 [get_nets {A/DST/lanes[2]}]",
        );
        let grouped = format!(
            "{:#}",
            compile_archived(&manifest, ConstraintMode::Strict).unwrap_err()
        );
        assert!(
            grouped.contains("no common configured physical mode across passive path")
                || grouped.contains(
                    "cable A/DST/patches[0]/cable does not close with compatible mated endpoints"
                ),
            "{grouped}"
        );
        append_joint_mode_clause(
            &dir,
            &format!(
                "set_property RT_REQUIRE_MODE {low} [get_nets {{{first}}}]\n\
             set_property RT_REQUIRE_RATE_BPS 100000000000 [get_nets {{{second}}}]"
            ),
        );
        let flat = format!(
            "{:#}",
            compile_archived(&manifest, ConstraintMode::Strict).unwrap_err()
        );
        assert!(
            flat.contains(cable) && flat.contains(first) && flat.contains(second),
            "{flat}"
        );
        assert!(
            !flat.contains("no common configured physical mode across passive path"),
            "{flat}"
        );
        block_rank_budget_one(&manifest);
        assert_eq!(term_words(&manifest), flat);

        // The grouped cable itself now fails. Its earlier physical name
        // must beat the direct failure that was evaluated first.
        append_joint_mode_clause(
            &dir,
            "set_property RT_MIN_RATE_BPS 200000000000 [get_nets {A/DST/lanes[2]}]",
        );
        let mut source: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        source.as_object_mut().unwrap().remove("resource_budgets");
        fs::write(&manifest, source.to_string()).unwrap();
        let flat = format!(
            "{:#}",
            compile_archived(&manifest, ConstraintMode::Strict).unwrap_err()
        );
        assert!(
            flat.contains(
                "conflicting exact mode/rate requirements on cable A/DST/patches[0]/cable"
            ),
            "{flat}"
        );
        block_rank_budget_one(&manifest);
        assert_eq!(term_words(&manifest), flat);
    }
}

fn scoped_ranked_grouped_and_direct_paths() -> tempfile::TempDir {
    let dir = ranked_fiber_with_direct_binary();
    let file = dir.path().join("design.v");
    let source = fs::read_to_string(&file).unwrap();
    assert!(source.contains("pair B(); scalar_route Z(); endmodule"));
    let source = source.replace(
        "pair B(); scalar_route Z(); endmodule",
        "pair B(); endmodule",
    );
    let (pair, root) = source.split_once("\nmodule design;").unwrap();
    let (pair, end) = pair.rsplit_once("endmodule").unwrap();
    fs::write(
        &file,
        format!("{pair}scalar_route Z();\nendmodule{end}\nmodule design;{root}"),
    )
    .unwrap();
    let file = dir.path().join("constraints.tcl");
    let tcl = fs::read_to_string(&file).unwrap();
    let source = tcl
        .lines()
        .filter(|line| !line.contains("RT_PREFERRED_MODE"))
        .flat_map(|line| {
            if line.contains("[get_cells Z/") {
                vec![
                    line.replace("get_cells Z/", "get_cells A/Z/"),
                    line.replace("get_cells Z/", "get_cells B/Z/"),
                ]
            } else {
                vec![line.to_owned()]
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(file, source + "\n").unwrap();
    append_joint_mode_clause(
        &dir,
        "current_block pair {\n\
         set_property RT_PREFERRED_MODE {b a} [get_nets {SRC/lanes[0]}]\n\
         set_property RT_PREFERRED_MODE {slow fast} [get_nets Z/t]\n\
         }",
    );
    dir
}

#[test]
fn ranked_closed_group_and_direct_cable_are_selected_for_repeated_declaring_block() {
    for overridden in [false, true] {
        check_ranked_grouped_declaring_block(overridden);
    }
}

fn check_ranked_grouped_declaring_block(overridden: bool) {
    use fabric_engine::verilog;
    let dir = scoped_ranked_grouped_and_direct_paths();
    if overridden {
        append_joint_mode_clause(
            &dir,
            "set_property RT_REQUIRE_RATE_BPS 100000000000 [get_nets B/Z/u]",
        );
    }
    let manifest = dir.path().join("design.json");
    let flat = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
    assert_eq!(flat.fabric.connections.len(), 18);
    assert_eq!(flat.link_configurations.len(), 26);
    assert_eq!(
        flat.preference_assessments
            .iter()
            .map(|row| (row.target.as_str(), row.cable.as_str(), row.rank))
            .collect::<Vec<_>>(),
        [
            ("A/SRC/lanes[0]", "A/SRC/patches[0]/cable", 0),
            ("A/Z/t", "A/Z/trunk", 0),
            ("B/SRC/lanes[0]", "B/SRC/patches[0]/cable", 0),
            ("B/Z/t", "B/Z/trunk", u64::from(overridden)),
        ],
    );
    for prefix in ["A", "B"] {
        for (path, rate) in [
            ("SRC/patches[0]/cable", 50_000_000_000),
            ("SRC/patches[1]/cable", 100_000_000_000),
            (
                "Z/trunk",
                if overridden && prefix == "B" {
                    100_000_000_000
                } else {
                    50_000_000_000
                },
            ),
        ] {
            let path = format!("{prefix}/{path}");
            assert_eq!(
                flat.link_configurations[&path].rate_bps,
                Some(rate),
                "{path}"
            );
        }
    }
    let routes = flat.fabric.connections.clone();
    let model = compare_ranked_passive_archive(dir, flat, None);
    compare_saved_passive_paths(&model, &routes);
}

#[test]
fn ranked_scoped_groups_keep_cable_and_path_failure_order_with_indexed_owners() {
    use fabric_engine::verilog;

    for (rules, first) in [
        (
            "set_property RT_REQUIRE_RATE_BPS 100000000000 [get_nets {SRC/lanes[2]}]\n\
             set_property RT_REQUIRE_RATE_BPS 50000000000 [get_nets {DST/lanes[2]}]",
            r#"no common configured physical mode across passive path ["owners[2]/member/DST/patches[0]/cable""#,
        ),
        (
            "set_property RT_REQUIRE_MODE slow [get_nets Z/t]\n\
             set_property RT_REQUIRE_RATE_BPS 100000000000 [get_nets Z/u]",
            "no compatible configured mode/rate satisfies hard requirements on cable owners[10]/member/Z/trunk",
        ),
    ] {
        let dir = scoped_ranked_grouped_and_direct_paths();
        let file = dir.path().join("design.v");
        let source = fs::read_to_string(&file).unwrap();
        let old = "module design; pair A(); pair B(); endmodule";
        assert!(source.contains(old));
        fs::write(file, source.replace(old,
            "module design; genvar i; generate for (i=2; i<=10; i=i+8) begin: owners pair member(); end endgenerate endmodule"
        )).unwrap();
        let file = dir.path().join("constraints.tcl");
        let tcl = fs::read_to_string(&file).unwrap();
        let positioned = tcl.lines().map(|line| {
            for (alias, index) in [("A/", 2), ("B/", 10)] {
                if let Some((prefix, target)) = line.split_once(&format!("[get_cells {alias}")) {
                    let target = target.strip_suffix(']').unwrap();
                    return format!("{prefix}[get_cells {{owners[{index}]/member/{target}}}]");
                }
            }
            line.to_owned()
        }).collect::<Vec<_>>().join("\n");
        fs::write(file, positioned + "\n").unwrap();
        append_joint_mode_clause(&dir, &format!("current_block pair {{\n{rules}\n}}"));
        let manifest = dir.path().join("design.json");
        let flat = format!("{:#}", compile_archived(&manifest, ConstraintMode::Strict).unwrap_err());
        assert!(flat.contains(first), "{flat}");
        block_rank_budget_one(&manifest);
        assert_eq!(term_words(&manifest), flat);
    }
}

#[test]
fn ranked_scoped_groups_do_not_cover_an_unproved_grouped_sibling() {
    use fabric_engine::verilog;
    let dir = scoped_ranked_grouped_and_direct_paths();
    let stock = root().join("tests/fixtures/verilog/lane-trace-panels");
    let file = dir.path().join("design.v");
    let source = fs::read_to_string(&file).unwrap();
    let outside = fs::read_to_string(stock.join("design.v"))
        .unwrap()
        .replace("ltp_", "outside_")
        .replace("ltp.", "outside.")
        .replace("module design;", "module outside;");
    fs::write(
        file,
        format!(
            "{outside}\n{}",
            source.replace("pair B(); endmodule", "pair B(); outside X(); endmodule")
        ),
    )
    .unwrap();
    let file = dir.path().join("devices.json");
    let mut catalog: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let parts = catalog["components"].as_array_mut().unwrap();
    let mut outside = parts
        .iter()
        .filter(|part| part["id"].as_str().unwrap().starts_with("ltp."))
        .cloned()
        .collect::<Vec<_>>();
    for part in &mut outside {
        let id = part["id"].as_str().unwrap().replacen("ltp.", "outside.", 1);
        part["id"] = json!(id);
        if part["kind"] == "cable" {
            part["modes"].as_array_mut().unwrap().truncate(1);
            for terminal in part["terminals"].as_array_mut().unwrap() {
                terminal["modes"] = json!(["a"]);
            }
        }
    }
    parts.extend(outside);
    fs::write(file, catalog.to_string()).unwrap();
    append_joint_mode_clause(
        &dir,
        &fs::read_to_string(stock.join("constraints.tcl"))
            .unwrap()
            .replace("[get_cells ", "[get_cells X/"),
    );

    let manifest = dir.path().join("design.json");
    let flat = format!(
        "{:#}",
        compile_archived(&manifest, ConstraintMode::Strict).unwrap_err()
    );
    assert!(
        flat.contains("no common configured physical mode across passive path"),
        "{flat}"
    );
    block_rank_budget_one(&manifest);
    let native = term_words(&manifest);
    assert!(
        native.contains("no common configured physical mode across passive path"),
        "{native}"
    );
}

#[test]
fn mixed_passive_cable_bridge_units_match_independent_graph_ir() {
    use fabric_engine::verilog;
    for order in ["slow fast", "fast slow"] {
        let project = ranked_fiber_with_scalar_route(|_| {
            vec![("fast", 100_000_000_000), ("slow", 50_000_000_000)]
        });
        append_joint_mode_clause(
            &project,
            &format!("set_property RT_PREFERRED_MODE {{{order}}} [get_nets Z/t]"),
        );
        let dir = project.path();
        let hdl = dir.join("design.v");
        let authored = fs::read_to_string(&hdl).unwrap();
        assert!(authored.contains("pair B(); "));
        fs::write(hdl, authored.replace("pair B(); ", "")).unwrap();
        let tcl = dir.join("constraints.tcl");
        let authored = fs::read_to_string(&tcl).unwrap();
        let scopes = authored
            .lines()
            .filter(|line| !line.contains("[get_cells B/"))
            .collect::<Vec<_>>()
            .join("\n");
        fs::write(tcl, scopes + "\n").unwrap();
        let grouped: Vec<_> = (0..8).map(|pin| format!("A/SRC/node/p[{pin}]")).collect();
        for (domain, pins) in [
            ("grouped", grouped),
            ("scalar", vec!["Z/SRC/node/p".into()]),
        ] {
            let members = pins
                .into_iter()
                .map(|path| format!("{{*}}[get_pins {{{path}}}]"))
                .collect::<Vec<_>>()
                .join(" ");
            append_joint_mode_clause(
                &project,
                &format!("create_network_domain {domain}\nset_property RT_REACHABILITY_TERMINALS [list {members}] [get_domains {domain}]"),
            );
        }
        let manifest = dir.join("design.json");
        let flat = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
        let scope = fabric_engine::native_reachability_scope_contract(&flat.fabric).unwrap();
        let (reference, _graph_dir) =
            fabric_verify::generators::build_graph_from_def_with_scope(&flat.fabric, scope)
                .unwrap();
        let (expected, _) = fabric_verify::design_validation::with_design_validation(
            fabric_verify::design_validation::DesignCheckInputs {
                fabric: &flat.fabric,
                producer: &Default::default(),
            },
            reference,
            Default::default(),
            |mut report| {
                let total = report.summary().total as usize;
                let row = report
                    .page(None, total)?
                    .items
                    .into_iter()
                    .find(|row| row.check.check_name() == "graph.no_bridges")
                    .expect("independent bridge finding");
                Ok(serde_json::to_value(row.check)?)
            },
        )
        .unwrap();
        assert_eq!(expected["details"]["endpoint_attachment_cable_bridges"], 9);
        assert_eq!(expected["details"]["shared_risk_segments"], 4);
        block_rank_budget_one(&manifest);
        let built = build_archived_terms(&manifest, ConstraintMode::Strict).unwrap();
        let actual = serde_json::to_value(
            built
                .checks
                .report
                .checks()
                .iter()
                .find(|c| c.check_name() == "graph.no_bridges")
                .expect("archived bridge finding"),
        )
        .unwrap();
        assert_eq!(actual, expected, "{order}");
    }
}

fn repeated_exported_stock_scope(
    mode_first: bool,
    budget: u64,
    preference: &str,
) -> tempfile::TempDir {
    let dir = different_length_optical_stock(mode_first, budget);
    let file = dir.path().join("design.v");
    let source = fs::read_to_string(&file).unwrap();
    assert!(source.contains("spr_src_rack SRC(.p(t));"));
    assert!(source.contains("spr_dst_rack DST(.p(u));"));
    let source = source
        .replace(
            "module design;",
            "module room(inout wire p); spr_src_rack rack(.p(p)); endmodule\nmodule design;",
        )
        .replace("spr_src_rack SRC(.p(t));", "room SRC(.p(t));")
        .replace("spr_dst_rack DST(.p(u));", "room DST(.p(u));");
    fs::write(file, source).unwrap();
    let file = dir.path().join("constraints.tcl");
    let tcl = fs::read_to_string(&file).unwrap();
    let tcl = tcl
        .replace("get_cells SRC/", "get_cells SRC/rack/")
        .replace("get_cells DST/", "get_cells DST/rack/")
        .replace("get_cells SRC]", "get_cells SRC/rack]")
        .replace("get_cells DST]", "get_cells DST/rack]")
        .replace("DST/rack/leaf", "DST/rack/node");
    fs::write(file, tcl).unwrap();
    append_joint_mode_clause(&dir, &format!(
        "current_block spr_src_rack {{ set_property RT_PREFERRED_MODE {{{preference}}} [get_nets p] }}"
    ));
    dir
}

#[test]
fn ranked_stock_replays_both_placed_owner_exports() {
    use fabric_engine::verilog;

    for (mode_first, preference, budget, expected_stock, expected_rank) in [
        (true, "fast trunk100", 1400, "test.high.v1", 0),
        (true, "trunk100 fast", 1400, "test.low.v1", 0),
        (false, "trunk100 fast", 1400, "test.high.v1", 1),
        (true, "trunk100 fast", 1250, "test.high.v1", 1),
    ] {
        let dir = repeated_exported_stock_scope(mode_first, budget, preference);
        let manifest = dir.path().join("design.json");
        let flat = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
        assert_eq!(flat.link_requests.realizations[0].stock, expected_stock);
        assert_eq!(flat.fabric.connections.len(), 1);
        assert_eq!(
            flat.fabric.connections[0].segment_cable_ids,
            ["DST/rack/patch", "trunk", "SRC/rack/patch"]
        );
        let attached = flat
            .preference_assessments
            .iter()
            .filter(|row| row.target.ends_with("/rack/p"))
            .map(|row| (row.target.as_str(), row.cable.as_str(), row.rank))
            .collect::<Vec<_>>();
        assert_eq!(
            attached,
            [
                ("DST/rack/p", "trunk", expected_rank),
                ("SRC/rack/p", "trunk", expected_rank),
            ]
        );
        assert_eq!(flat.resolution.candidates.len(), 2);
        assert_eq!(flat.resolution.candidates[1].feasible, budget == 1400);
        if budget == 1250 {
            let loser = &flat.resolution.candidates[1];
            assert!(loser.constraint_failure.is_some());
            assert!(loser
                .rejection
                .as_deref()
                .unwrap()
                .contains("is over budget"));
        }
        compare_ranked_stock_scope_archive_with(dir, &flat, 1, 2, |_, saved| {
            let dst = resolve_instance_in(&saved.model, "DST/rack");
            let src = resolve_instance_in(&saved.model, "SRC/rack");
            assert_ne!(dst.chain, src.chain);
            assert_eq!(dst.term, src.term, "one shared declaration definition");
            assert_eq!(saved.model.placement_counts[&dst.term], 2);
            assert_eq!(
                fabric_engine::term_graph::producer_fact(saved, "constrained_net_cables").unwrap(),
                Some(json!({"root": flat.constrained_net_cables, "blocks": {}}))
            );
            assert_eq!(
                resolve_instance_in(&saved.model, "DST/rack/patch").term,
                resolve_instance_in(&saved.model, "SRC/rack/patch").term,
                "one proved shared cable override"
            );
        });
    }
}

fn multi_route_stock(mode_first: bool, budget: u64, second_fast_first: bool) -> tempfile::TempDir {
    let dir = different_length_optical_stock(mode_first, budget);
    let file = dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let switch = specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|part| part["id"] == "spr.switch.v1")
        .unwrap();
    let mut second = switch["terminals"][0].clone();
    second["id"] = json!("p1");
    second["logical_index"] = json!(1);
    switch["terminals"].as_array_mut().unwrap().push(second);
    switch["interfaces"]["p"]["binding"]["terminals"] = json!(["p0", "p1"]);
    fs::write(file, specs.to_string()).unwrap();

    let file = dir.path().join("design.v");
    let old = fs::read_to_string(&file).unwrap().replace(
        "module spr_switch(inout wire p)",
        "module spr_switch(inout wire [1:0] p)",
    );
    let (prefix, _) = old.split_once("(* rt_spec=\"spr.dst_rack.v1\" *)").unwrap();
    fs::write(
        file,
        format!(
            r#"{prefix}
(* rt_spec="spr.dst_rack.v1" *) module spr_dst_rack(inout wire [1:0] p);
    wire [1:0] s, b;
    spr_switch leaf(.p(s));
    spr_panel pp0(.front(p[0]), .back(b[0]));
    spr_panel pp1(.front(p[1]), .back(b[1]));
    spr_patch patch0(.a(b[0]), .b(s[0]));
    spr_patch patch1(.a(b[1]), .b(s[1]));
endmodule
module design;
    wire a, b, x, y;
    spr_src_rack A(.p(a));
    spr_src_rack B(.p(b));
    spr_dst_rack DST(.p({{y,x}}));
    spr_trunk first(.a(a), .b(x));
    spr_trunk second(.a(b), .b(y));
endmodule
"#
        ),
    )
    .unwrap();
    let second = if second_fast_first {
        "fast trunk100"
    } else {
        "trunk100 fast"
    };
    fs::write(
        dir.path().join("constraints.tcl"),
        format!(
            r#"
set_property RT_POSITION_MM {{0 0 0}} [get_cells A]
set_property RT_POSITION_MM {{2000 0 0}} [get_cells B]
set_property RT_POSITION_MM {{1000 0 0}} [get_cells DST]
set_property RT_RACK_U 1 [get_cells A/node]
set_property RT_RACK_U 1 [get_cells B/node]
set_property RT_RACK_U 1 [get_cells DST/leaf]
set_property RT_RACK_U 3 [get_cells A/pp]
set_property RT_RACK_U 3 [get_cells B/pp]
set_property RT_RACK_U 3 [get_cells DST/pp0]
set_property RT_RACK_U 4 [get_cells DST/pp1]
set_property RT_ALLOWED_CABLE_STOCK {{test.high.v1 test.low.v1}} [get_cells first]
set_property RT_ALLOWED_CABLE_STOCK {{test.high.v1 test.low.v1}} [get_cells second]
set_property RT_PREFERRED_CABLE_STOCK {{test.high.v1 test.low.v1}} [get_cells first]
set_property RT_PREFERRED_CABLE_STOCK {{test.high.v1 test.low.v1}} [get_cells second]
set_property RT_PREFERRED_MODE {{trunk100 fast}} [get_nets a]
set_property RT_PREFERRED_MODE {{{second}}} [get_nets b]
"#
        ),
    )
    .unwrap();
    dir
}

#[test]
fn several_ranked_stock_routes_replay_complete_ordered_candidates() {
    use fabric_engine::verilog;

    const HIGH: &str = "test.high.v1";
    const LOW: &str = "test.low.v1";
    let cases = [
        (true, 1250, false, [HIGH, HIGH], 1),
        (false, 1400, false, [HIGH, HIGH], 4),
        (true, 1400, true, [LOW, HIGH], 4),
        (true, 1400, false, [LOW, LOW], 4),
    ];
    let mut expected = Vec::new();
    for (mode_first, budget, second_fast_first, selection, feasible) in cases {
        let dir = multi_route_stock(mode_first, budget, second_fast_first);
        let manifest = dir.path().join("design.json");
        let independent = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
        assert_eq!(independent.fabric.connections.len(), 2);
        assert!(independent
            .fabric
            .connections
            .iter()
            .all(|row| row.segment_cable_ids.len() == 3));
        assert_eq!(
            independent
                .link_requests
                .realizations
                .iter()
                .map(|r| r.stock.as_str())
                .collect::<Vec<_>>(),
            selection
        );
        assert_eq!(independent.resolution.candidates.len(), 4);
        assert_eq!(
            independent
                .resolution
                .candidates
                .iter()
                .filter(|r| r.feasible)
                .count(),
            feasible
        );
        if budget == 1250 {
            assert!(independent.resolution.candidates[1]
                .rejection
                .as_deref()
                .unwrap()
                .contains("B/node"));
            assert!(independent.resolution.candidates[2]
                .rejection
                .as_deref()
                .unwrap()
                .contains("A/node"));
            assert!(independent.resolution.candidates[3]
                .rejection
                .as_deref()
                .unwrap()
                .contains("A/node"));
        }
        expected.push((dir, independent));
    }
    for (dir, independent) in expected {
        let same = independent.link_requests.realizations[0].stock
            == independent.link_requests.realizations[1].stock;
        compare_ranked_stock_scope_archive_with(dir, &independent, 0, 1, |_, saved| {
            assert_eq!(
                resolve_instance_in(&saved.model, "first").term
                    == resolve_instance_in(&saved.model, "second").term,
                same
            );
            let bindings = &saved.producer["ranked_stock_mode_bindings"];
            assert_eq!(bindings["first"], bindings["second"]);
            assert_eq!(bindings["first"].as_object().unwrap().len(), 2);
            if same {
                assert_eq!(independent.optical_budgets.classes.len(), 1);
                assert_eq!(independent.optical_budgets.classes[0].links, 2);
                assert!(independent.optical_budgets.classes[0]
                    .worst_link
                    .starts_with("A/node/"));
            } else {
                assert_eq!(independent.optical_budgets.classes.len(), 2);
            }
        });
    }
}

fn repeated_multi_route_stock(mixed: bool) -> tempfile::TempDir {
    let dir = multi_route_stock(false, 1400, false);
    if mixed {
        let file = dir.path().join("constraints.tcl");
        let old = fs::read_to_string(&file).unwrap();
        fs::write(
            file,
            old.replace(
                "RT_PREFERRED_CABLE_STOCK {test.high.v1 test.low.v1} [get_cells first]",
                "RT_PREFERRED_CABLE_STOCK {test.low.v1 test.high.v1} [get_cells first]",
            ),
        )
        .unwrap();
    }
    append_joint_mode_clause(
        &dir,
        "current_block spr_src_rack { set_property RT_PREFERRED_MODE {fast patch100} [get_nets n] }",
    );
    dir
}

fn compare_repeated_author_inspection(
    saved: &fabric_engine::model_store::StoredModel,
    independent: &ArchivedDesign,
) {
    use fabric_engine::term_graph::{hierarchy_inspection, producer_fact};
    use fabric_verilog::constraints::{ConstraintObligation, ConstraintSet};
    use std::collections::{BTreeMap, BTreeSet};

    let capture = producer_fact(saved, "constraint_evaluation")
        .unwrap()
        .unwrap();
    let blocks = capture["blocks"].as_object().unwrap();
    assert_eq!(blocks.len(), 1);
    let (author, scope) = blocks.iter().next().unwrap();
    let (terms, provenance) = hierarchy_inspection(saved).unwrap();
    provenance.unwrap();
    let root = terms["root_term"].to_string();
    let definitions = &terms["definitions"];
    let placing_terms: BTreeSet<String> =
        if let Some(bindings) = capture["passive_mode_scopes"][author].as_array() {
            bindings
                .iter()
                .map(|binding| {
                    let id = binding["term"].to_string();
                    assert_eq!(definitions[&id]["label"], binding["definition"]);
                    id
                })
                .collect()
        } else {
            assert_eq!(definitions[author]["label"], scope["definition"]);
            [author.clone()].into()
        };
    let mut placed: Vec<_> = definitions[&root]["cells"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|cell| {
            let term = cell["term"].to_string();
            placing_terms
                .contains(&term)
                .then(|| (cell["name"].as_str().unwrap(), term))
        })
        .collect();
    placed.sort();
    assert_eq!(
        placed.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
        ["A", "B"]
    );
    assert_eq!(scope["placements"], placed.len().to_string());
    for term in placing_terms {
        let population = placed.iter().filter(|(_, id)| *id == term).count();
        assert_eq!(definitions[&term]["placements"], population.to_string());
    }

    let mut constraints: ConstraintSet = serde_json::from_value(capture["root"].clone()).unwrap();
    let cables = producer_fact(saved, "constrained_net_cables")
        .unwrap()
        .unwrap();
    let mut placed_cables: BTreeMap<String, BTreeSet<String>> =
        serde_json::from_value(cables["root"].clone()).unwrap();
    for (path, term) in placed {
        for entry in scope["obligations"].as_array().unwrap() {
            let mut clause: ConstraintObligation =
                serde_json::from_value(entry["obligation"].clone()).unwrap();
            clause.target = format!("{path}/{}", clause.target);
            clause.scope = Some(path.to_owned());
            constraints.obligations.push(clause);
        }
        for (net, ids) in cables["blocks"][&term].as_object().unwrap() {
            let ids = ids
                .as_array()
                .unwrap()
                .iter()
                .map(|id| format!("{path}/{}", id.as_str().unwrap()))
                .collect();
            assert!(placed_cables.insert(format!("{path}/{net}"), ids).is_none());
        }
    }
    constraints
        .obligations
        .sort_by(|a, b| (&a.target, a.kind, a.property).cmp(&(&b.target, b.kind, b.property)));
    assert_eq!(constraints, independent.constraints);
    assert_eq!(placed_cables, independent.constrained_net_cables);
    assert_eq!(
        producer_fact(saved, "hierarchy_context").unwrap(),
        Some(json!(independent.hierarchy_context)),
    );
}

#[test]
fn repeated_ranked_inspection_follows_each_export_to_its_ancestor_cable() {
    use fabric_engine::{term_graph::producer_fact, verilog};

    for (fork, reversed) in [(false, false), (true, false), (true, true)] {
        let dir = repeated_multi_route_stock(false);
        let rules = dir.path().join("constraints.tcl");
        let source = dir.path().join("design.v");
        let mut tcl = fs::read_to_string(&rules).unwrap();
        tcl = tcl.replace(
            "RT_PREFERRED_MODE {fast patch100} [get_nets n]",
            "RT_PREFERRED_MODE {fast trunk100} [get_nets p]",
        );
        if fork {
            let hdl = fs::read_to_string(&source).unwrap();
            let (header, root) = hdl.split_once("module design;").unwrap();
            let (a, b) = if reversed { ("b", "a") } else { ("a", "b") };
            fs::write(
                &source,
                format!(
                    "{header}
module exported_pair(inout wire a,b);
    spr_src_rack A(.p({a}));
    spr_src_rack B(.p({b}));
endmodule
module design;{}",
                    root.replace("spr_src_rack A(.p(a));", "exported_pair west(.a(a),.b(b));")
                        .replace("spr_src_rack B(.p(b));", "")
                ),
            )
            .unwrap();
            for name in ["A", "B"] {
                tcl = tcl.replace(
                    &format!("[get_cells {name}"),
                    &format!("[get_cells west/{name}"),
                );
            }
        }
        fs::write(rules, tcl).unwrap();
        let flat =
            compile_archived(&dir.path().join("design.json"), ConstraintMode::Strict).unwrap();
        let prefix = if fork { "west/" } else { "" };
        let (first, second) = if reversed {
            ("second", "first")
        } else {
            ("first", "second")
        };
        assert_eq!(
            flat.constrained_net_cables[&format!("{prefix}A/p")],
            [first.to_owned()].into()
        );
        assert_eq!(
            flat.constrained_net_cables[&format!("{prefix}B/p")],
            [second.to_owned()].into()
        );
        compare_ranked_stock_scope_archive_with(dir, &flat, 1, 2, |_, saved| {
            assert_eq!(
                resolve_instance_in(&saved.model, &format!("{prefix}A")).term,
                resolve_instance_in(&saved.model, &format!("{prefix}B")).term
            );
            assert_eq!(
                producer_fact(saved, "constrained_net_cables").unwrap(),
                Some(json!({"root": flat.constrained_net_cables, "blocks": {}}))
            );
        });
    }
}

#[test]
fn several_ranked_stock_routes_share_repeated_declaring_type() {
    use fabric_engine::verilog;

    for mixed in [false, true] {
        let dir = repeated_multi_route_stock(mixed);
        let independent =
            compile_archived(&dir.path().join("design.json"), ConstraintMode::Strict).unwrap();
        for (net, cable, rank) in [("A/n", "A/patch", u64::from(mixed)), ("B/n", "B/patch", 0)] {
            assert!(independent
                .preference_assessments
                .iter()
                .any(|row| row.target == net && row.cable == cable && row.rank == rank));
        }
        compare_ranked_stock_scope_archive_with(dir, &independent, 1, 2, |_, saved| {
            use fabric_engine::term_graph::{producer_fact, producer_fact_keys};
            assert!(independent
                .constraints
                .obligations
                .iter()
                .any(|clause| clause.scope.is_some()));
            assert!(producer_fact(saved, "constraints").unwrap().is_none());
            assert!(!producer_fact_keys(saved)
                .iter()
                .any(|key| key == "constraints"));
            compare_repeated_author_inspection(saved, &independent);
            assert_eq!(
                resolve_instance_in(&saved.model, "A").term
                    == resolve_instance_in(&saved.model, "B").term,
                !mixed,
            );
        });
    }
}

fn two_requests_on_one_route() -> tempfile::TempDir {
    let dir = different_length_optical_stock(false, 2400);
    let source = dir.path().join("design.v");
    let old = fs::read_to_string(&source).unwrap();
    assert!(old.contains("spr_patch patch(.a(n), .b(f));"));
    fs::write(
        &source,
        old.replace(
            "spr_patch patch(.a(n), .b(f));",
            "spr_trunk patch(.a(n), .b(f));",
        ),
    )
    .unwrap();
    append_joint_mode_clause(
        &dir,
        "set_property RT_ALLOWED_CABLE_STOCK {test.high.v1 test.low.v1} [get_cells SRC/patch]",
    );
    append_joint_mode_clause(
        &dir,
        "set_property RT_PREFERRED_CABLE_STOCK {test.low.v1 test.high.v1} [get_cells SRC/patch]",
    );
    append_joint_mode_clause(
        &dir,
        "set_property RT_PREFERRED_MODE {fast trunk100} [get_nets SRC/n]",
    );
    dir
}

#[test]
fn several_ranked_stocks_share_one_reciprocal_passive_route() {
    use fabric_engine::verilog;

    let dir = two_requests_on_one_route();
    let manifest = dir.path().join("design.json");
    let independent = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
    assert_eq!(independent.fabric.connections.len(), 1);
    assert_eq!(independent.resolution.candidates.len(), 4);
    for (ordinal, candidate) in independent.resolution.candidates.iter().enumerate() {
        assert_eq!(candidate.feasible, ordinal == 0 || ordinal == 3);
        if !candidate.feasible {
            assert!(candidate
                .rejection
                .as_deref()
                .unwrap()
                .contains("no common configured physical mode across passive path"));
        }
    }
    assert_eq!(
        independent.optical_budgets.classes[0].length_nm,
        13_000_000_000
    );
    compare_ranked_stock_scope_archive_with(dir, &independent, 0, 1, |_, _| {});
}

fn equal_length_multi_route_stock(low_budget: u64) -> tempfile::TempDir {
    let dir = multi_route_stock(true, 1250, false);
    let file = dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    for part in specs["components"].as_array_mut().unwrap() {
        if part["id"] == "test.low.v1" {
            part["facts"]["length"]["value"]["literal"] = json!(5000);
        }
        if matches!(part["kind"].as_str(), Some("computer" | "switch")) {
            let mode = part["modes"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|mode| mode["id"] == "trunk100")
                .unwrap();
            mode["max_channel_insertion_loss"] = json!({
                "value":{"literal":low_budget}, "unit":"millidecibels"
            });
        }
    }
    fs::write(file, specs.to_string()).unwrap();
    dir
}

#[test]
fn equal_length_ranked_stocks_still_have_calibrated_optics() {
    use fabric_engine::verilog;

    for (low_budget, stock, count) in [(1250, "test.low.v1", 4), (1150, "test.high.v1", 1)] {
        let dir = equal_length_multi_route_stock(low_budget);
        let manifest = dir.path().join("design.json");
        let independent = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
        assert_eq!(independent.resolution.candidates.len(), 4);
        assert_eq!(
            independent
                .resolution
                .candidates
                .iter()
                .filter(|c| c.feasible)
                .count(),
            count
        );
        assert!(independent
            .link_requests
            .realizations
            .iter()
            .all(|r| r.stock == stock));
        let [class] = independent.optical_budgets.classes.as_slice() else {
            panic!("expected one mode class")
        };
        assert_eq!(
            (class.loss_mdb, class.budget_mdb, class.links),
            (1200, Some(1250), 2)
        );
        assert_eq!(class.length_nm, 7_000_000_000);
        if low_budget < 1200 {
            let failure = &independent.resolution.candidates[1];
            let words = failure.rejection.as_deref().unwrap();
            assert!(
                words.contains("B/node") && words.contains("is over budget"),
                "{words}"
            );
            assert!(failure.constraint_failure.is_some());
        }
        compare_ranked_stock_scope_archive(dir, &independent, 0);
    }
}

fn stocked_and_fixed_passive_routes() -> tempfile::TempDir {
    let dir = multi_route_stock(true, 1400, false);
    let source = dir.path().join("design.v");
    let old = fs::read_to_string(&source).unwrap();
    assert!(old.contains("spr_trunk second(.a(b), .b(y));"));
    let fixed =
        "(* blackbox, rt_spec=\"spr.trunk.v1\" *) module spr_fixed(inout wire a, b); endmodule\n";
    fs::write(
        &source,
        format!(
            "{fixed}{}",
            old.replace("spr_trunk second(", "spr_fixed second(")
        ),
    )
    .unwrap();
    let rules = dir.path().join("constraints.tcl");
    let old = fs::read_to_string(&rules).unwrap();
    let remaining: Vec<_> = old
        .lines()
        .filter(|row| !row.contains("[get_cells second]"))
        .collect();
    assert_eq!(old.lines().count() - remaining.len(), 2);
    fs::write(rules, format!("{}\n", remaining.join("\n"))).unwrap();
    dir
}

#[test]
fn stocked_and_fixed_passive_routes_keep_the_same_ordered_modes() {
    use fabric_engine::verilog;

    for hard in [false, true] {
        let dir = stocked_and_fixed_passive_routes();
        if hard {
            append_joint_mode_clause(&dir, "set_property RT_REQUIRE_MODE fast [get_nets b]");
        }
        let manifest = dir.path().join("design.json");
        let independent = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
        assert_eq!(independent.fabric.connections.len(), 2);
        assert_eq!(independent.link_requests.realizations.len(), 1);
        assert_eq!(
            independent.link_requests.realizations[0].stock,
            "test.low.v1"
        );
        assert_eq!(independent.resolution.candidates.len(), 2);
        assert!(independent
            .resolution
            .candidates
            .iter()
            .all(|candidate| candidate.feasible));
        assert_eq!(independent.link_configurations["first"].mode, "trunk100");
        assert_eq!(
            independent.link_configurations["second"].mode,
            if hard { "fast" } else { "trunk100" }
        );
        assert_eq!(independent.optical_budgets.classes.len(), 2);
        compare_ranked_stock_scope_archive_with(dir, &independent, 0, 1, |_, saved| {
            use fabric_engine::term_graph::{producer_fact, producer_fact_keys};
            assert_eq!(
                producer_fact(saved, "constraints").unwrap(),
                Some(json!(independent.constraints)),
                "detached inspection must disclose the complete authored constraints"
            );
            assert!(producer_fact_keys(saved)
                .iter()
                .any(|key| key == "constraints"));
        });
    }
}

#[test]
fn stocked_and_fixed_passive_routes_preserve_fixed_route_rejections() {
    use fabric_engine::{verilog, verilog_resolution::ResolutionFailure};

    let dir = stocked_and_fixed_passive_routes();
    append_joint_mode_clause(
        &dir,
        "set_property RT_REQUIRE_MODE unavailable [get_nets b]",
    );
    let manifest = dir.path().join("design.json");
    let independent = compile_archived(&manifest, ConstraintMode::Strict)
        .err()
        .unwrap();
    let Some(ResolutionFailure::Infeasible(expected)) =
        independent.downcast_ref::<ResolutionFailure>()
    else {
        panic!("{independent:#}");
    };
    assert_eq!(expected.len(), 2);
    for row in expected {
        let words = row.rejection.as_deref().unwrap();
        assert!(
            words.contains("cable second") && words.contains("unavailable"),
            "{words}"
        );
        assert!(row.constraint_failure.is_some());
    }
    block_rank_budget_one(&manifest);
    let actual = build_archived_terms(&manifest, ConstraintMode::Strict)
        .err()
        .unwrap();
    let Some(ResolutionFailure::Infeasible(actual)) = actual.downcast_ref::<ResolutionFailure>()
    else {
        panic!("{actual:#}");
    };
    assert_eq!(json!(actual), json!(expected));
}

fn maximum_length_stock(maximum: u64, stated: bool) -> tempfile::TempDir {
    let dir = if stated {
        different_length_optical_stock(true, 1400)
    } else {
        let dir = coupled_stock_path(true, false);
        let file = dir.path().join("devices.json");
        let mut specs: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        for cable in specs["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .filter(|part| matches!(part["id"].as_str(), Some("test.high.v1" | "test.low.v1")))
        {
            cable["facts"]
                .as_object_mut()
                .unwrap()
                .remove("length")
                .unwrap();
        }
        fs::write(file, specs.to_string()).unwrap();
        dir
    };
    append_joint_mode_clause(
        &dir,
        &format!("set_property RT_MAX_LENGTH_MM {maximum} [get_nets t]"),
    );
    dir
}

#[test]
fn ranked_stock_cable_max_length_allows_its_exact_boundary() {
    use fabric_engine::verilog;

    for (maximum, stock, feasible) in [(5_000, "test.high.v1", 1), (6_000, "test.low.v1", 2)] {
        let dir = maximum_length_stock(maximum, true);
        let manifest = dir.path().join("design.json");
        let independent = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
        assert_eq!(independent.link_requests.realizations[0].stock, stock);
        assert_eq!(
            independent
                .resolution
                .candidates
                .iter()
                .filter(|candidate| candidate.feasible)
                .count(),
            feasible
        );
        if maximum == 5_000 {
            let words = independent.resolution.candidates[1]
                .rejection
                .as_deref()
                .unwrap();
            assert!(
                words.contains("RT_MAX_LENGTH_MM") && words.contains("cable trunk"),
                "{words}"
            );
        }
        compare_ranked_stock_scope_archive_with(dir, &independent, 0, 1, |_, saved| {
            use fabric_engine::term_graph::{producer_fact, producer_fact_keys};
            assert_eq!(
                producer_fact(saved, "constraints").unwrap(),
                Some(json!(independent.constraints)),
                "detached inspection must disclose the complete authored constraints"
            );
            assert!(producer_fact_keys(saved)
                .iter()
                .any(|key| key == "constraints"));
        });
    }
}

#[test]
fn ranked_stock_cable_max_length_preserves_absent_length_and_infeasibility() {
    use fabric_engine::{verilog, verilog_resolution::ResolutionFailure};
    use fabric_verilog::constraint_diagnostics::{ConstraintFailure, ConstraintFailureClass};

    for stated in [true, false] {
        let dir = maximum_length_stock(4999, stated);
        let manifest = dir.path().join("design.json");
        let independent = compile_archived(&manifest, ConstraintMode::Strict)
            .err()
            .expect("length rule should reject independently");
        block_rank_budget_one(&manifest);
        let actual = build_archived_terms(&manifest, ConstraintMode::Strict)
            .err()
            .expect("length rule should reject normally");
        if stated {
            let Some(ResolutionFailure::Infeasible(expected)) =
                independent.downcast_ref::<ResolutionFailure>()
            else {
                panic!("{independent:#}")
            };
            assert_eq!(expected.len(), 2);
            let Some(ResolutionFailure::Infeasible(actual)) =
                actual.downcast_ref::<ResolutionFailure>()
            else {
                panic!("{actual:#}")
            };
            assert_eq!(json!(actual), json!(expected));
        } else {
            assert_eq!(
                fabric_engine::verilog_diagnostics::cause_and_context(&actual),
                fabric_engine::verilog_diagnostics::cause_and_context(&independent),
            );
            let expected = independent
                .downcast_ref::<ConstraintFailure>()
                .unwrap_or_else(|| panic!("{independent:#}"));
            assert_eq!(expected.class, ConstraintFailureClass::IncompleteFacts);
            let actual = actual
                .downcast_ref::<ConstraintFailure>()
                .unwrap_or_else(|| panic!("{actual:#}"));
            assert_eq!(json!(actual), json!(expected));
        }
    }
}

fn direct_stock_route(budget: u64, reverse: bool) -> tempfile::TempDir {
    let dir = different_length_optical_stock(true, budget);
    let file = dir.path().join("design.v");
    let old = fs::read_to_string(&file).unwrap();
    let (prefix, _) = old.split_once("(* rt_spec=\"spr.src_rack.v1\" *)").unwrap();
    let ports = if reverse {
        ".a(u), .b(t)"
    } else {
        ".a(t), .b(u)"
    };
    fs::write(
        file,
        format!(
            r#"{prefix}
(* rt_spec="spr.src_rack.v1" *) module spr_src_rack(inout wire p);
    spr_computer node(.p(p));
endmodule
(* rt_spec="spr.dst_rack.v1" *) module spr_dst_rack(inout wire p);
    spr_switch leaf(.p(p));
endmodule
module design;
    wire t, u;
    spr_src_rack SRC(.p(t));
    spr_dst_rack DST(.p(u));
    spr_trunk trunk({ports});
endmodule
"#
        ),
    )
    .unwrap();
    let rules = dir.path().join("constraints.tcl");
    let old = fs::read_to_string(&rules).unwrap();
    let kept = old.lines().filter(|line| !line.contains("/pp]"));
    fs::write(
        rules,
        kept.flat_map(|line| [line, "\n"]).collect::<String>(),
    )
    .unwrap();
    dir
}

fn mixed_direct_and_compound_stock(budget: u64) -> tempfile::TempDir {
    let dir = multi_route_stock(true, budget, false);
    let file = dir.path().join("design.v");
    let old = fs::read_to_string(&file).unwrap();
    let design = old
        .replace(
            "spr_switch leaf(.p(s));",
            "spr_switch leaf(.p({p[1],s[0]}));",
        )
        .replace("    spr_panel pp1(.front(p[1]), .back(b[1]));\n", "")
        .replace("    spr_patch patch1(.a(b[1]), .b(s[1]));\n", "")
        .replace("spr_src_rack B(.p(b));", "spr_direct_rack B(.p(b));")
        .replace(
            "spr_trunk second(.a(b), .b(y));",
            "spr_trunk second(.a(y), .b(b));",
        )
        .replace(
            "module design;",
            r#"(* rt_spec="spr.src_rack.v1" *) module spr_direct_rack(inout wire p);
    spr_computer node(.p(p));
endmodule
module design;"#,
        );
    fs::write(file, design).unwrap();
    let rules = dir.path().join("constraints.tcl");
    let old = fs::read_to_string(&rules).unwrap();
    let kept = old
        .lines()
        .filter(|line| !line.contains("B/pp]") && !line.contains("DST/pp1]"));
    fs::write(
        rules,
        kept.flat_map(|line| [line, "\n"]).collect::<String>(),
    )
    .unwrap();
    dir
}

#[test]
fn ranked_stock_direct_routes_preserve_the_authored_face_and_optical_budget() {
    use fabric_engine::verilog;
    let mut fixtures = Vec::new();
    for (budget, reverse, stock, feasible) in [
        (550, false, "test.high.v1", 1),
        (700, true, "test.low.v1", 2),
    ] {
        let dir = direct_stock_route(budget, reverse);
        let independent =
            compile_archived(&dir.path().join("design.json"), ConstraintMode::Strict).unwrap();
        let [route] = independent.fabric.connections.as_slice() else {
            panic!("expected the actual direct route")
        };
        assert_eq!(route.segment_cable_ids, ["trunk"]);
        assert_eq!(route.src_path.starts_with("DST/leaf"), reverse);
        assert_eq!(independent.link_requests.realizations[0].stock, stock);
        assert_eq!(
            independent
                .resolution
                .candidates
                .iter()
                .filter(|r| r.feasible)
                .count(),
            feasible
        );
        let [optic] = independent.optical_budgets.classes.as_slice() else {
            panic!("expected one optical class")
        };
        assert_eq!(optic.loss_mdb, if reverse { 600 } else { 500 });
        assert_eq!(
            optic.worst_link,
            format!("{} -> {}", route.src_path, route.dst_path)
        );
        fixtures.push((dir, independent));
    }
    for (dir, independent) in fixtures {
        compare_ranked_stock_scope_archive_with(dir, &independent, 0, 1, |_, _| {});
    }
}

#[test]
fn ranked_stock_direct_routes_compose_with_panel_routes() {
    use fabric_engine::verilog;
    let mut fixtures = Vec::new();
    for (budget, selections, feasible) in [
        (1250, ["test.high.v1", "test.low.v1"], 2),
        (1400, ["test.low.v1", "test.low.v1"], 4),
    ] {
        let dir = mixed_direct_and_compound_stock(budget);
        let independent =
            compile_archived(&dir.path().join("design.json"), ConstraintMode::Strict).unwrap();
        assert_eq!(independent.fabric.connections.len(), 2);
        let binary = independent
            .fabric
            .connections
            .iter()
            .find(|row| row.segment_cable_ids == ["second"])
            .unwrap();
        assert_eq!(binary.src_path, "DST/leaf/p1");
        assert_eq!(binary.dst_path, "B/node/nic0");
        assert!(independent
            .fabric
            .connections
            .iter()
            .any(|row| row.segment_cable_ids.len() == 3));
        assert_eq!(
            independent
                .link_requests
                .realizations
                .iter()
                .map(|r| r.stock.as_str())
                .collect::<Vec<_>>(),
            selections
        );
        assert_eq!(
            independent
                .resolution
                .candidates
                .iter()
                .filter(|r| r.feasible)
                .count(),
            feasible
        );
        assert_eq!(independent.optical_budgets.classes.len(), 2);
        fixtures.push((dir, independent));
    }
    for (dir, independent) in fixtures {
        compare_ranked_stock_scope_archive_with(dir, &independent, 0, 1, |_, _| {});
    }
}

fn direct_stock_with_unknown_length() -> tempfile::TempDir {
    let dir = direct_stock_route(700, false);
    let file = dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    for part in specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .filter(|part| matches!(part["id"].as_str(), Some("test.high.v1" | "test.low.v1")))
    {
        part["facts"]["length"]["value"] = json!({"unknown": "scanner did not retain a length"});
    }
    fs::write(file, specs.to_string()).unwrap();
    dir
}

#[test]
fn ranked_stock_direct_route_keeps_explicit_unknown_length() {
    use fabric_engine::verilog;
    let dir = direct_stock_with_unknown_length();
    let file = dir.path().join("design.json");
    let independent = compile_archived(&file, ConstraintMode::Strict).unwrap();
    assert_eq!(
        independent.link_requests.realizations[0].stock,
        "test.low.v1"
    );
    let [route] = independent.fabric.connections.as_slice() else {
        panic!("expected one direct route")
    };
    assert_eq!(route.length_nm, None);
    assert_eq!(
        route.length_unknown.as_deref(),
        Some("scanner did not retain a length")
    );
    assert!(independent.optical_budgets.classes[0]
        .unstated
        .iter()
        .any(|row| row.term == "length"));
    compare_ranked_stock_scope_archive(dir, &independent, 0);
}

fn direct_copper_stock_route() -> tempfile::TempDir {
    let dir = direct_stock_route(700, true);
    let file = dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let authored: Value = serde_json::from_slice(
        &fs::read(root().join("tests/fixtures/verilog/authored-copper/devices.json")).unwrap(),
    )
    .unwrap();
    let header = authored["connectors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "Hdr1")
        .unwrap();
    specs["connectors"] = json!([header]);
    for part in specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .filter(|part| matches!(part["kind"].as_str(), Some("computer" | "switch" | "cable")))
    {
        for terminal in part["terminals"].as_array_mut().unwrap() {
            terminal["connector"] = json!("Hdr1");
        }
        for mode in part["modes"].as_array_mut().unwrap() {
            mode["protocol"] = json!("uart");
            mode["rate_bps"]["literal"] = json!(if mode["id"] == "fast" {
                5_000_000
            } else {
                2_500_000
            });
            mode.as_object_mut()
                .unwrap()
                .remove("max_channel_insertion_loss");
            mode.as_object_mut().unwrap().remove("reach");
        }
        if part["kind"] == "cable" {
            let cable = part["cable"].as_object_mut().unwrap();
            cable.insert("medium".into(), json!("copper"));
            cable.insert("positions".into(), json!({"literal": 3}));
            cable.remove("attenuation");
            cable.remove("fiber_strands");
        }
    }
    fs::write(file, specs.to_string()).unwrap();
    append_joint_mode_clause(&dir, "set_property RT_MAX_LENGTH_MM 5000 [get_nets t]");
    dir
}

#[test]
fn ranked_stock_direct_copper_uses_exact_length_without_an_optical_class() {
    use fabric_engine::verilog;
    let dir = direct_copper_stock_route();
    let file = dir.path().join("design.json");
    let independent = compile_archived(&file, ConstraintMode::Strict).unwrap();
    assert_eq!(
        independent.link_requests.realizations[0].stock,
        "test.high.v1"
    );
    assert_eq!(
        independent.fabric.connections[0].length_nm.unwrap().nm(),
        5_000_000_000
    );
    assert_eq!(
        independent.fabric.connections[0].medium,
        fabric_model::CableMedium::Copper
    );
    assert!(independent.optical_budgets.classes.is_empty());
    assert!(independent.resolution.candidates[1]
        .rejection
        .as_deref()
        .unwrap()
        .contains("RT_MAX_LENGTH_MM"));
    compare_ranked_stock_scope_archive_with(dir, &independent, 0, 1, |_, _| {});
}

fn direct_stock_with_mixed_lengths() -> tempfile::TempDir {
    let dir = direct_stock_with_unknown_length();
    let file = dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let high = specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|part| part["id"] == "test.high.v1")
        .unwrap();
    high["facts"]["length"]["value"] = json!({"literal": 5000});
    fs::write(file, specs.to_string()).unwrap();
    dir
}

#[test]
fn ranked_stock_direct_route_compares_known_and_unknown_alternatives() {
    use fabric_engine::verilog;
    let dir = direct_stock_with_mixed_lengths();
    let manifest = dir.path().join("design.json");
    let independent = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
    assert_eq!(
        independent.link_requests.realizations[0].stock,
        "test.low.v1"
    );
    assert_eq!(independent.fabric.connections[0].length_nm, None);
    assert!(independent
        .resolution
        .candidates
        .iter()
        .all(|candidate| candidate.feasible));
    compare_ranked_stock_scope_archive_with(dir, &independent, 0, 1, |_, _| {});
}

fn direct_stock_without_optical_limits() -> tempfile::TempDir {
    let dir = direct_stock_route(700, false);
    let file = dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    for part in specs["components"].as_array_mut().unwrap() {
        if part["id"] == "test.low.v1" {
            part["facts"]["length"]["value"]["literal"] = json!(5000);
        }
        if matches!(part["kind"].as_str(), Some("computer" | "switch")) {
            for mode in part["modes"].as_array_mut().unwrap() {
                mode.as_object_mut().unwrap().remove("reach");
                mode.as_object_mut()
                    .unwrap()
                    .remove("max_channel_insertion_loss");
            }
        }
    }
    fs::write(file, specs.to_string()).unwrap();
    dir
}

#[test]
fn ranked_stock_direct_route_authenticates_length_without_declared_optical_limits() {
    use fabric_engine::verilog;

    let dir = direct_stock_without_optical_limits();
    let manifest = dir.path().join("design.json");
    let independent = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
    assert_eq!(
        independent.fabric.connections[0].length_nm.unwrap().nm(),
        5_000_000_000
    );
    compare_ranked_stock_scope_archive(dir, &independent, 0);
}

#[test]
fn ranked_stock_direct_route_checks_an_unknown_length_against_an_authored_limit() {
    use fabric_engine::{verilog, verilog_diagnostics::cause_and_context};
    use fabric_verilog::constraint_diagnostics::{ConstraintFailure, ConstraintFailureClass};

    let dir = direct_stock_with_mixed_lengths();
    append_joint_mode_clause(&dir, "set_property RT_MAX_LENGTH_MM 5000 [get_nets t]");
    let manifest = dir.path().join("design.json");
    let independent = compile_archived(&manifest, ConstraintMode::Strict)
        .err()
        .unwrap();
    let failure = independent.downcast_ref::<ConstraintFailure>().unwrap();
    assert_eq!(failure.class, ConstraintFailureClass::IncompleteFacts);
    assert!(failure
        .to_string()
        .contains("scanner did not retain a length"));
    block_rank_budget_one(&manifest);
    let actual = build_archived_terms(&manifest, ConstraintMode::Strict)
        .err()
        .unwrap();
    assert_eq!(cause_and_context(&actual), cause_and_context(&independent));
    assert_eq!(
        json!(actual.downcast_ref::<ConstraintFailure>().unwrap()),
        json!(failure)
    );
}

fn stock_with_unaddressed_route(block_preference: bool) -> tempfile::TempDir {
    let dir = stocked_and_fixed_passive_routes();
    let rules = dir.path().join("constraints.tcl");
    let original = fs::read_to_string(&rules).unwrap();
    let without_root = original
        .lines()
        .filter(|line| !line.contains("[get_nets b]"));
    fs::write(
        &rules,
        without_root
            .flat_map(|line| [line, "\n"])
            .collect::<String>(),
    )
    .unwrap();
    if block_preference {
        let file = dir.path().join("design.v");
        let old = fs::read_to_string(&file).unwrap();
        let start = old.find("(* rt_spec=\"spr.src_rack.v1\" *)").unwrap();
        let end = old[start..].find("endmodule").unwrap() + start + "endmodule".len();
        let fixed = old[start..end].replace("module spr_src_rack", "module spr_fixed_src_rack");
        let hdl = old
            .replace("module design;", &format!("{fixed}\nmodule design;"))
            .replace("spr_src_rack B(", "spr_fixed_src_rack B(");
        fs::write(file, hdl).unwrap();
        append_joint_mode_clause(&dir, "current_block spr_fixed_src_rack { set_property RT_PREFERRED_MODE {trunk100 fast} [get_nets p] }");
    }
    dir
}

#[test]
fn ranked_stock_routes_cover_unnamed_or_block_only_routes() {
    use fabric_engine::verilog;
    let mut cases = Vec::new();
    for block in [false, true] {
        let dir = stock_with_unaddressed_route(block);
        let manifest = dir.path().join("design.json");
        let independent = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
        assert_eq!(independent.fabric.connections.len(), 2);
        assert_eq!(
            independent.link_requests.realizations[0].stock,
            "test.low.v1"
        );
        assert_eq!(independent.resolution.candidates.len(), 2);
        assert!(independent.resolution.candidates.iter().all(|r| r.feasible));
        assert_eq!(
            independent.link_configurations["second"].mode,
            if block { "trunk100" } else { "fast" }
        );
        assert!(independent
            .preference_assessments
            .iter()
            .all(|row| row.target != "b"));
        assert_eq!(
            independent
                .preference_assessments
                .iter()
                .filter(|row| row.target == "B/p" && row.cable == "second" && row.rank == 0)
                .count(),
            usize::from(block)
        );
        cases.push((dir, independent, block));
    }
    for (dir, independent, block) in cases {
        compare_ranked_stock_scope_archive(dir, &independent, usize::from(block));
    }
}

fn stock_with_block_only_modes() -> tempfile::TempDir {
    let dir = stock_with_unaddressed_route(true);
    let rules = dir.path().join("constraints.tcl");
    let original = fs::read_to_string(&rules).unwrap();
    let local_only = original
        .lines()
        .filter(|line| !line.contains("[get_nets a]"));
    fs::write(
        rules,
        local_only.flat_map(|line| [line, "\n"]).collect::<String>(),
    )
    .unwrap();
    dir
}

#[test]
fn ranked_stock_routes_support_only_block_mode_clauses() {
    use fabric_engine::verilog;
    let dir = stock_with_block_only_modes();
    let manifest = dir.path().join("design.json");
    let independent = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
    assert_eq!(
        independent.link_requests.realizations[0].stock,
        "test.high.v1"
    );
    let modes: Vec<_> = independent
        .preference_assessments
        .iter()
        .filter(|row| row.property.name() == "RT_PREFERRED_MODE")
        .collect();
    let [selected] = modes.as_slice() else {
        panic!("expected one local mode assessment: {modes:?}")
    };
    assert_eq!(
        (
            selected.target.as_str(),
            selected.cable.as_str(),
            selected.rank
        ),
        ("B/p", "second", 0)
    );
    compare_ranked_stock_scope_archive_with(dir, &independent, 1, 1, |_, _| {});
}

fn stock_with_both_block_and_default_routes() -> tempfile::TempDir {
    let dir = stock_with_unaddressed_route(true);
    let file = dir.path().join("design.v");
    let old = fs::read_to_string(&file).unwrap();
    let hdl = old.replace("[1:0]", "[2:0]")
        .replace("wire a, b, x, y;", "wire a, b, c, x, y, z;")
        .replace("spr_dst_rack DST(.p({y,x}));", "spr_src_rack C(.p(c));\n    spr_dst_rack DST(.p({z,y,x}));")
        .replace("spr_fixed second(.a(b), .b(y));", "spr_fixed second(.a(b), .b(y));\n    spr_fixed third(.a(c), .b(z));")
        .replace("spr_panel pp1(.front(p[1]), .back(b[1]));", "spr_panel pp1(.front(p[1]), .back(b[1]));\n    spr_panel pp2(.front(p[2]), .back(b[2]));")
        .replace("spr_patch patch1(.a(b[1]), .b(s[1]));", "spr_patch patch1(.a(b[1]), .b(s[1]));\n    spr_patch patch2(.a(b[2]), .b(s[2]));");
    fs::write(&file, hdl).unwrap();
    let file = dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    for part in specs["components"].as_array_mut().unwrap() {
        if part["id"] == "spr.switch.v1" {
            let mut third = part["terminals"][0].clone();
            third["id"] = json!("p2");
            third["logical_index"] = json!(2);
            part["terminals"].as_array_mut().unwrap().push(third);
            part["interfaces"]["p"]["binding"]["terminals"] = json!(["p0", "p1", "p2"]);
        }
        if part["id"] == "spr.trunk.v1" {
            part["facts"]["length"]["value"] = json!({"unknown":"fixed-route length not recorded"});
        }
    }
    fs::write(file, specs.to_string()).unwrap();
    append_joint_mode_clause(&dir, "set_property RT_POSITION_MM {3000 0 0} [get_cells C]\nset_property RT_RACK_U 1 [get_cells C/node]\nset_property RT_RACK_U 3 [get_cells C/pp]\nset_property RT_RACK_U 5 [get_cells DST/pp2]");
    dir
}

#[test]
fn ranked_stock_routes_keep_block_seeds_and_the_unmentioned_remainder() {
    use fabric_engine::verilog;
    let dir = stock_with_both_block_and_default_routes();
    let manifest = dir.path().join("design.json");
    let independent = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
    assert_eq!(independent.fabric.connections.len(), 3);
    assert_eq!(
        independent.link_requests.realizations[0].stock,
        "test.low.v1"
    );
    assert_eq!(independent.link_configurations["second"].mode, "trunk100");
    assert_eq!(independent.link_configurations["third"].mode, "fast");
    assert_eq!(
        independent
            .fabric
            .connections
            .iter()
            .filter(|r| r.length_nm.is_none()
                && r.length_unknown
                    .as_deref()
                    .is_some_and(|reason| reason.contains("fixed-route length not recorded")))
            .count(),
        2
    );
    compare_ranked_stock_scope_archive_with(dir, &independent, 1, 1, |_, _| {});
}
fn stocked_route_with_repeated_installed_paths(
    unknown_length: bool,
    installed_mm: u64,
) -> tempfile::TempDir {
    let dir = different_length_optical_stock(true, 1400);
    let source = dir.path().join("design.v");
    let original = fs::read_to_string(&source).unwrap();
    let installed = r#"
(* blackbox, rt_spec="spr.trunk.v1" *) module installed_trunk(inout wire a, b); endmodule
module installed_route;
    wire a, b;
    spr_src_rack left_rack(.p(a));
    spr_dst_rack right_rack(.p(b));
    installed_trunk fixed_cable(.a(a), .b(b));
endmodule
"#;
    let authored = original
        .replace("module design;", &format!("{installed}\nmodule design;"))
        .replace(
            "    wire t, u;",
            "
    genvar i;
    generate for (i = 2; i <= 10; i = i + 8) begin : backups
        installed_route route();
    end endgenerate
    wire t, u;",
        );
    assert!(authored.contains("installed_route route();"));
    fs::write(&source, authored).unwrap();
    for (index, x) in [(2, 10000), (10, 20000)] {
        let left = format!("backups[{index}]/route/left_rack");
        let right = format!("backups[{index}]/route/right_rack");
        append_joint_mode_clause(
            &dir,
            &format!(
                "set_property RT_POSITION_MM {{{x} 0 0}} [get_cells {{{left}}}]\n\
             set_property RT_POSITION_MM {{{} 0 0}} [get_cells {{{right}}}]\n\
             set_property RT_RACK_U 1 [get_cells {{{left}/node}}]\n\
             set_property RT_RACK_U 3 [get_cells {{{left}/pp}}]\n\
             set_property RT_RACK_U 1 [get_cells {{{right}/leaf}}]\n\
             set_property RT_RACK_U 3 [get_cells {{{right}/pp}}]",
                x + 1000
            ),
        );
    }
    let file = dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let part = specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|part| part["id"] == "spr.trunk.v1")
        .unwrap();
    part["facts"]["length"]["value"] = if unknown_length {
        json!({"unknown":"installed backup length is unrecorded"})
    } else {
        json!({"literal":installed_mm})
    };
    fs::write(file, specs.to_string()).unwrap();
    dir
}

#[test]
fn ranked_stock_counts_repeated_unmentioned_optical_paths() {
    use fabric_engine::verilog;
    let mut cases = Vec::new();
    for (unknown, calibrated) in [(false, true), (true, true), (false, false)] {
        let dir = stocked_route_with_repeated_installed_paths(unknown, 5000);
        if !calibrated {
            let file = dir.path().join("devices.json");
            let mut specs: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
            for part in specs["components"].as_array_mut().unwrap() {
                if part["id"] == "test.low.v1" {
                    part["facts"]["length"]["value"]["literal"] = json!(5000);
                }
                if matches!(part["kind"].as_str(), Some("computer" | "switch")) {
                    for mode in part["modes"].as_array_mut().unwrap() {
                        mode.as_object_mut().unwrap().remove("reach");
                        mode.as_object_mut()
                            .unwrap()
                            .remove("max_channel_insertion_loss");
                    }
                }
            }
            fs::write(file, specs.to_string()).unwrap();
        }
        let manifest = dir.path().join("design.json");
        let expected = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
        assert_eq!(expected.link_requests.realizations[0].stock, "test.low.v1");
        assert_eq!(expected.fabric.connections.len(), 3);
        let repeated = expected
            .optical_budgets
            .classes
            .iter()
            .find(|class| class.links == 2)
            .expect("one repeated optical class");
        assert!(
            repeated.worst_link.contains("backups[10]"),
            "{}",
            repeated.worst_link
        );
        assert_eq!(
            expected
                .fabric
                .connections
                .iter()
                .filter(|path| path
                    .length_unknown
                    .as_ref()
                    .is_some_and(|reason| reason.contains("installed backup length is unrecorded")))
                .count(),
            if unknown { 2 } else { 0 }
        );
        cases.push((dir, expected));
    }
    for (dir, expected) in cases {
        compare_ranked_stock_scope_archive_with(dir, &expected, 0, 1, |_, saved| {
            let first = resolve_instance_in(&saved.model, "backups[2]/route/fixed_cable");
            let other = resolve_instance_in(&saved.model, "backups[10]/route/fixed_cable");
            assert_eq!(other.chain.last(), first.chain.last());
            assert_eq!(other.term, first.term);
        });
    }
}

#[test]
fn missing_trunk_attenuation_affects_only_the_routes_using_that_stock() {
    use fabric_engine::verilog;
    use fabric_model::optical::LinkState;

    for missing_attenuation in [false, true] {
        let dir = stocked_route_with_repeated_installed_paths(false, 5000);
        if missing_attenuation {
            let file = dir.path().join("devices.json");
            let mut specs: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
            let fixed = specs["components"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|part| part["id"] == "spr.trunk.v1")
                .unwrap();
            assert!(fixed["cable"]
                .as_object_mut()
                .unwrap()
                .remove("attenuation")
                .is_some());
            fs::write(file, serde_json::to_vec(&specs).unwrap()).unwrap();
        }
        let manifest = dir.path().join("design.json");
        let reference = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
        for (cable, mode, rate) in [
            ("trunk", "trunk100", 100_000_000_000),
            ("backups[2]/route/fixed_cable", "fast", 200_000_000_000),
            ("backups[10]/route/fixed_cable", "fast", 200_000_000_000),
        ] {
            let configured = &reference.link_configurations[cable];
            assert_eq!(
                (configured.mode.as_str(), configured.rate_bps),
                (mode, Some(rate)),
                "{cable}"
            );
        }

        // Each route has two 1 m patches and two 250 mdB adapters. The fixed trunk
        // is 5 m, the selected trunk is 6 m, and every stated loss is 100 mdB/m.
        let classes = &reference.optical_budgets.classes;
        assert_eq!(classes.len(), 2);
        for (stock, count, meters) in [("spr.trunk.v1", 2, 5), ("test.low.v1", 1, 6)] {
            let class = classes
                .iter()
                .find(|class| class.path.iter().any(|step| step.specification == stock))
                .unwrap();
            let unknown = missing_attenuation && stock == "spr.trunk.v1";
            let loss = 2 * 250 + 2 * 100 + if unknown { 0 } else { meters * 100 };
            assert_eq!(class.links, count);
            assert_eq!(class.length_nm, (meters + 2) * 1_000_000_000);
            assert_eq!(class.budget_mdb, Some(1400));
            assert_eq!(class.loss_mdb, loss);
            assert_eq!(
                class.state,
                if unknown {
                    LinkState::Unknown
                } else {
                    LinkState::WithinBudget
                }
            );
            assert_eq!(class.margin_mdb, (!unknown).then_some(1400 - loss as i64));
            let missing: Vec<_> = class
                .unstated
                .iter()
                .filter(|term| term.term == "attenuation")
                .map(|term| term.component.as_str())
                .collect();
            assert_eq!(missing, if unknown { vec![stock] } else { vec![] });
        }
        compare_ranked_stock_scope_archive(dir, &reference, 0);
    }
}

#[test]
fn ranked_stock_repeated_optical_failure_names_the_bytewise_first_route() {
    use fabric_engine::{verilog, verilog_diagnostics::cause_and_context};

    let dir = stocked_route_with_repeated_installed_paths(false, 9000);
    let manifest = dir.path().join("design.json");
    let independent = compile_archived(&manifest, ConstraintMode::Strict)
        .err()
        .expect("the repeated optical path must exceed its budget");
    let words = format!("{independent:#}");
    assert!(
        words.contains("is over budget") && words.contains("backups[10]"),
        "{words}"
    );
    block_rank_budget_one(&manifest);
    let term = build_archived_terms(&manifest, ConstraintMode::Strict)
        .err()
        .expect("the normalized search admitted an over-budget path");
    assert_eq!(cause_and_context(&term), cause_and_context(&independent));
}
fn grouped_stock_on_one_optical_lane(
    mode_first: bool,
    limit: bool,
    unknown: bool,
) -> tempfile::TempDir {
    let dir = ranked_grouped_lane_project(false, false);
    let hdl = dir.path().join("design.v");
    let source = fs::read_to_string(&hdl).unwrap();
    assert!(source.contains("for (i = 0; i < 8;"));
    assert!(source.contains("module design; pair A(); pair B(); endmodule"));
    let source = source
        .replace("module pair;", r#"(* blackbox, rt_spec="test.group.request.v1" *) module ltp_request(inout wire a, b); endmodule
module pair;"#)
        .replace("    genvar i;", "    ltp_request chosen_trunk(.a(t[0]), .b(u[0]));\n    genvar i;")
        .replace("for (i = 0; i < 8;", "for (i = 1; i < 8;")
        .replace("module design; pair A(); pair B(); endmodule", "module design; pair A(); endmodule");
    fs::write(&hdl, source).unwrap();

    let tcl = dir.path().join("constraints.tcl");
    let rules = fs::read_to_string(&tcl).unwrap();
    let rules = rules
        .lines()
        .filter(|line| !line.contains("[get_cells B/"))
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(&tcl, format!("{rules}\n")).unwrap();
    append_joint_mode_clause(&dir,
        "set_property RT_ALLOWED_CABLE_STOCK {test.group.fast.v1 test.group.slow.v1} [get_cells A/chosen_trunk]\nset_property RT_PREFERRED_CABLE_STOCK {test.group.fast.v1 test.group.slow.v1} [get_cells A/chosen_trunk]");

    append_joint_mode_clause(
        &dir,
        "set_property RT_PREFERRED_MODE {a b} [get_nets {A/t[0]}]",
    );
    if limit {
        append_joint_mode_clause(
            &dir,
            "set_property RT_MAX_LENGTH_MM 6000 [get_nets {A/t[0]}]",
        );
    }
    let file = dir.path().join("devices.json");
    let mut catalog: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let components = catalog["components"].as_array_mut().unwrap();
    let template = components
        .iter()
        .find(|entry| entry["id"] == "ltp.trunk.v1")
        .unwrap()
        .clone();
    for (id, mode) in [("test.group.fast.v1", "b"), ("test.group.slow.v1", "a")] {
        let mut entry = template.clone();
        entry["id"] = json!(id);
        if mode == "a" {
            entry["facts"]["length"]["value"] = if unknown {
                json!({"unknown":"backup LC stock length was not recorded"})
            } else {
                json!({"literal":7000})
            };
        }
        entry["modes"]
            .as_array_mut()
            .unwrap()
            .retain(|declared| declared["id"] == mode);
        for terminal in entry["terminals"].as_array_mut().unwrap() {
            terminal["modes"] = json!([mode]);
        }
        components.push(entry);
    }
    let request = json!({
        "id": "test.group.request.v1", "revision": "1", "kind": "link_request",
        "source": template["source"], "interfaces": template["interfaces"],
        "terminals": [{"id":"a","modes":[]},{"id":"b","modes":[]}], "modes": []
    });
    components.push(request);
    fs::write(&file, catalog.to_string()).unwrap();

    let file = dir.path().join("design.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let mut objectives = ["RT_PREFERRED_MODE", "RT_PREFERRED_CABLE_STOCK"];
    if !mode_first {
        objectives.reverse();
    }
    manifest["objectives"] = json!(objectives);
    fs::write(&file, manifest.to_string()).unwrap();
    dir
}

#[test]
fn ranked_stock_in_a_grouped_component_keeps_physical_lane_vote_order() {
    use fabric_engine::verilog;
    let mut cases = Vec::new();
    for (mode_first, limit, unknown) in [
        (false, false, false),
        (true, false, false),
        (true, true, false),
        (true, false, true),
    ] {
        let dir = grouped_stock_on_one_optical_lane(mode_first, limit, unknown);
        let manifest = dir.path().join("design.json");
        let independent = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
        assert_eq!(independent.fabric.connections.len(), 8);
        assert_eq!(independent.link_configurations.len(), 12);
        assert_eq!(
            independent
                .optical_budgets
                .classes
                .iter()
                .map(|class| class.links)
                .sum::<u64>(),
            8
        );
        let [actual] = independent.link_requests.realizations.as_slice() else {
            panic!("expected exactly one stock request")
        };
        assert_eq!(actual.request, "A/chosen_trunk");
        let slow = mode_first && !limit;
        assert_eq!(
            actual.stock,
            if slow {
                "test.group.slow.v1"
            } else {
                "test.group.fast.v1"
            }
        );
        assert_eq!(
            independent.link_configurations["A/chosen_trunk"].mode,
            if slow { "a" } else { "b" }
        );
        // Even the fast trunk need not leave its first vote on the shared MPO cable.
        assert_eq!(
            independent.link_configurations["A/SRC/patches[0]/cable"].mode,
            "b"
        );
        let [fast, slow] = independent.resolution.candidates.as_slice() else {
            panic!("expected both independently considered stocks")
        };
        assert!(fast.feasible);
        assert_eq!(slow.feasible, !limit);
        if limit {
            assert!(
                slow.rejection.as_ref().is_some_and(|words| {
                    words.contains("A/chosen_trunk") && words.contains("6000")
                }),
                "{:?}",
                slow.rejection
            );
            assert!(slow.constraint_failure.is_some());
        }
        assert_eq!(
            independent
                .fabric
                .connections
                .iter()
                .filter(|path| {
                    path.length_unknown
                        .as_ref()
                        .is_some_and(|why| why.contains("backup LC stock length was not recorded"))
                })
                .count(),
            usize::from(unknown)
        );
        cases.push((dir, independent));
    }
    for (dir, independent) in cases {
        compare_ranked_stock_scope_archive_with(dir, &independent, 0, 1, |_, saved| {
            let prove =
                fabric_engine::term_graph::direct_lengths::saved_routed_connector_invariants;
            assert!(
                prove(saved).unwrap(),
                "grouped routes retain independent connector evidence with known or explicitly unknown stock"
            );
            if let Some((key, _)) = saved.model.rows.iter().find(|(key, row)| {
                key.table == fabric_model::normalized::Table::CableTypes
                    && row["length_unknown"].is_string()
            }) {
                for (length, reason) in [
                    (Value::Null, Value::Null),
                    (Value::Null, json!("  ")),
                    (json!(1_000_000), json!("unmeasured")),
                    (json!(0), Value::Null),
                ] {
                    let mut invalid = saved.clone();
                    let row = invalid.model.rows.get_mut(key).unwrap();
                    row["length_nm"] = length;
                    row["length_unknown"] = reason;
                    assert!(!prove(&invalid).unwrap());
                }
            }
        });
    }
}
fn stocked_paths_with_one_repeated_override() -> tempfile::TempDir {
    let dir = stocked_route_with_repeated_installed_paths(false, 5000);
    let hdl = dir.path().join("design.v");
    let original = fs::read_to_string(&hdl).unwrap();
    assert!(original.contains("i = i + 8"));
    fs::write(&hdl, original.replace("i = i + 8", "i = i + 4")).unwrap();
    let tcl = dir.path().join("constraints.tcl");
    let rules = fs::read_to_string(&tcl).unwrap();
    for rule in rules.lines().filter(|rule| rule.contains("backups[2]")) {
        append_joint_mode_clause(
            &dir,
            &rule
                .replace("backups[2]", "backups[6]")
                .replace("{10000 0 0}", "{15000 0 0}")
                .replace("{11000 0 0}", "{16000 0 0}"),
        );
    }
    append_joint_mode_clause(
        &dir,
        "set_property RT_PREFERRED_MODE {trunk100 fast} [get_nets {backups[2]/route/a}]",
    );
    dir
}

#[test]
fn ranked_stock_retains_one_override_and_counts_the_repeated_remainder() {
    use fabric_engine::verilog;
    let dir = stocked_paths_with_one_repeated_override();
    let manifest = dir.path().join("design.json");
    let independent = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
    assert_eq!(independent.fabric.connections.len(), 4);
    assert_eq!(
        independent.link_requests.realizations[0].stock,
        "test.low.v1"
    );
    for (index, mode) in [(2, "trunk100"), (6, "fast"), (10, "fast")] {
        assert_eq!(
            independent.link_configurations[&format!("backups[{index}]/route/fixed_cable")].mode,
            mode
        );
    }
    assert!(independent
        .optical_budgets
        .classes
        .iter()
        .any(|class| { class.links == 2 && class.worst_link.contains("backups[10]") }));
    assert_eq!(
        independent
            .resolution
            .candidates
            .iter()
            .filter(|c| c.feasible)
            .count(),
        2
    );
    compare_ranked_stock_scope_archive_with(dir, &independent, 0, 1, |_, saved| {
        let default =
            |index| resolve_instance_in(&saved.model, &format!("backups[{index}]/route")).term;
        assert_eq!(default(6), default(10));
        assert_ne!(default(2), default(6));
    });
}
fn stocked_with_two_unmentioned_cross_owner_paths() -> tempfile::TempDir {
    let dir = stock_with_both_block_and_default_routes();
    let file = dir.path().join("constraints.tcl");
    let scopes = fs::read_to_string(&file).unwrap();
    let rules = scopes
        .lines()
        .filter(|line| !line.contains("current_block spr_fixed_src_rack"));
    fs::write(
        file,
        rules.flat_map(|line| [line, "\n"]).collect::<String>(),
    )
    .unwrap();
    dir
}

#[test]
fn ranked_stock_reconstructs_two_unmentioned_cross_owner_paths() {
    use fabric_engine::verilog;
    let dir = stocked_with_two_unmentioned_cross_owner_paths();
    let manifest = dir.path().join("design.json");
    let independent = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
    assert_eq!(independent.fabric.connections.len(), 3);
    assert_eq!(
        independent.link_requests.realizations[0].stock,
        "test.low.v1"
    );
    assert_eq!(independent.link_configurations["second"].mode, "fast");
    assert_eq!(independent.link_configurations["third"].mode, "fast");
    assert_eq!(
        independent
            .fabric
            .connections
            .iter()
            .filter(|r| {
                r.segment_cable_ids.len() == 3
                    && r.length_unknown
                        .as_ref()
                        .is_some_and(|why| why.contains("fixed-route length not recorded"))
            })
            .count(),
        2
    );
    compare_ranked_stock_scope_archive(dir, &independent, 0);
}
fn stocked_paths_cross_unmentioned_children_below_root() -> tempfile::TempDir {
    let dir = stocked_with_two_unmentioned_cross_owner_paths();
    let file = dir.path().join("design.v");
    let original = fs::read_to_string(&file).unwrap();
    assert!(original.contains("module design;"));
    fs::write(
        &file,
        original.replace("module design;", "module aisle;")
            + "\nmodule design; aisle row(); endmodule\n",
    )
    .unwrap();
    let tcl = dir.path().join("constraints.tcl");
    let original = fs::read_to_string(&tcl).unwrap();
    assert!(!original.contains("[get_cells {") && !original.contains("[get_nets {"));
    fs::write(
        tcl,
        original
            .replace("[get_cells ", "[get_cells row/")
            .replace("[get_nets ", "[get_nets row/"),
    )
    .unwrap();
    dir
}

#[test]
fn ranked_stock_reconstructs_cross_owner_routes_below_the_selected_scope() {
    use fabric_engine::verilog;
    let dir = stocked_paths_cross_unmentioned_children_below_root();
    let manifest = dir.path().join("design.json");
    let independent = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
    assert_eq!(independent.fabric.connections.len(), 3);
    assert_eq!(
        independent.link_requests.realizations[0].request,
        "row/first"
    );
    assert_eq!(
        independent.link_requests.realizations[0].stock,
        "test.low.v1"
    );
    for cable in ["row/second", "row/third"] {
        assert_eq!(independent.link_configurations[cable].mode, "fast");
    }
    assert!(independent.fabric.connections.iter().all(|route| {
        route.segment_cable_ids.len() == 3
            && route.src_path.starts_with("row/")
            && route.dst_path.starts_with("row/")
    }));
    compare_ranked_stock_scope_archive_with(dir, &independent, 0, 1, |_, _| {});
}
fn stocked_route_with_repeated_multi_route_owners(
    unknown: bool,
    second_mm: u64,
) -> tempfile::TempDir {
    let dir = stocked_route_with_repeated_installed_paths(false, 5000);
    let hdl = dir.path().join("design.v");
    let original = fs::read_to_string(&hdl).unwrap();
    assert!(original.contains("installed_trunk fixed_cable(.a(a), .b(b));"));
    let model = original
        .replace("module installed_route;", r#"(* blackbox, rt_spec="test.spare.second.v1" *) module installed_other(inout wire a, b); endmodule
module installed_route;"#)
        .replace("    installed_trunk fixed_cable(.a(a), .b(b));",
                 "    installed_trunk fixed_cable(.a(a), .b(b));\n    wire c, d;\n    spr_src_rack other_left(.p(c));\n    spr_dst_rack other_right(.p(d));\n    installed_other other_cable(.a(c), .b(d));");
    fs::write(&hdl, model).unwrap();
    for (index, x) in [(2, 12000), (10, 22000)] {
        let left = format!("backups[{index}]/route/other_left");
        let right = format!("backups[{index}]/route/other_right");
        append_joint_mode_clause(
            &dir,
            &format!(
                "set_property RT_POSITION_MM {{{x} 0 0}} [get_cells {{{left}}}]\n\
             set_property RT_POSITION_MM {{{} 0 0}} [get_cells {{{right}}}]\n\
             set_property RT_RACK_U 1 [get_cells {{{left}/node}}]\n\
             set_property RT_RACK_U 3 [get_cells {{{left}/pp}}]\n\
             set_property RT_RACK_U 1 [get_cells {{{right}/leaf}}]\n\
             set_property RT_RACK_U 3 [get_cells {{{right}/pp}}]",
                x + 1000
            ),
        );
    }
    let file = dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let rows = specs["components"].as_array_mut().unwrap();
    let mut part = rows
        .iter()
        .find(|part| part["id"] == "spr.trunk.v1")
        .unwrap()
        .clone();
    part["id"] = json!("test.spare.second.v1");
    part["facts"]["length"]["value"] = if unknown {
        json!({"unknown":"second installed route has no recorded length"})
    } else {
        json!({"literal":second_mm})
    };
    rows.push(part);
    fs::write(file, specs.to_string()).unwrap();
    dir
}

#[test]
fn ranked_stock_counts_several_routes_in_one_unaddressed_definition() {
    use fabric_engine::verilog;
    let mut cases = Vec::new();
    for unknown in [false, true] {
        let dir = stocked_route_with_repeated_multi_route_owners(unknown, 6500);
        let manifest = dir.path().join("design.json");
        let independent = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
        assert_eq!(independent.fabric.connections.len(), 5);
        assert_eq!(
            independent.link_requests.realizations[0].stock,
            "test.low.v1"
        );
        assert_eq!(
            independent
                .optical_budgets
                .classes
                .iter()
                .filter(|class| class.links == 2 && class.worst_link.contains("backups[10]"))
                .count(),
            2
        );
        assert_eq!(
            independent
                .fabric
                .connections
                .iter()
                .filter(|route| route
                    .length_unknown
                    .as_ref()
                    .is_some_and(|reason| reason.contains("second installed route")))
                .count(),
            if unknown { 2 } else { 0 }
        );
        cases.push((dir, independent));
    }
    for (dir, independent) in cases {
        compare_ranked_stock_scope_archive_with(dir, &independent, 0, 1, |_, saved| {
            let other = |index| {
                resolve_instance_in(&saved.model, &format!("backups[{index}]/route/other_cable"))
            };
            let two = other(2);
            let ten = other(10);
            assert_eq!(two.term, ten.term);
            assert_eq!(two.chain.last(), ten.chain.last());
        });
    }
}

#[test]
fn ranked_stock_checks_a_later_component_in_each_repeated_owner() {
    use fabric_engine::{verilog, verilog_diagnostics::cause_and_context};

    let dir = stocked_route_with_repeated_multi_route_owners(false, 9000);
    let manifest = dir.path().join("design.json");
    let independent = compile_archived(&manifest, ConstraintMode::Strict)
        .err()
        .expect("the second component exceeds its budget");
    let words = format!("{independent:#}");
    assert!(
        words.contains("is over budget")
            && words.contains("backups[10]")
            && words.contains("other_left"),
        "{words}"
    );
    block_rank_budget_one(&manifest);
    let term = build_archived_terms(&manifest, ConstraintMode::Strict)
        .err()
        .expect("the normalized build admitted the second component over budget");
    assert_eq!(cause_and_context(&term), cause_and_context(&independent));
}

#[test]
fn ranked_stock_counts_repeated_shared_lane_components_in_one_definition() {
    use fabric_engine::verilog;

    let dir = grouped_stock_on_one_optical_lane(false, false, false);
    let source = dir.path().join("design.v");
    let original = fs::read_to_string(&source).unwrap();
    let start = original.find("module pair;").unwrap();
    let end = original[start..].find("endmodule").unwrap() + start + "endmodule".len();
    let default = original[start..end]
        .replace("module pair;", "module installed_pair;")
        .replace("ltp_request chosen_trunk", "ltp_trunk chosen_trunk");
    let root = "module design; pair A(); endmodule";
    assert!(original.contains(root));
    fs::write(&source, original.replace(
        root,
        &format!("{default}\nmodule design; pair A(); installed_pair B(); installed_pair C(); endmodule"),
    )).unwrap();
    let tcl = dir.path().join("constraints.tcl");
    let original = fs::read_to_string(&tcl).unwrap();
    for rule in original.lines().filter(|line| {
        line.contains("[get_cells A/")
            && (line.contains("RT_POSITION_MM") || line.contains("RT_RACK_U"))
    }) {
        append_joint_mode_clause(&dir, &rule.replace("[get_cells A/", "[get_cells B/"));
        append_joint_mode_clause(&dir, &rule.replace("[get_cells A/", "[get_cells C/"));
    }
    let manifest = dir.path().join("design.json");
    let independent = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
    assert_eq!(independent.fabric.connections.len(), 24);
    assert_eq!(independent.link_configurations.len(), 36);
    assert_eq!(
        independent.link_requests.realizations[0].stock,
        "test.group.fast.v1"
    );
    compare_ranked_stock_scope_archive_with(dir, &independent, 0, 1, |_, saved| {
        assert_eq!(
            resolve_instance_in(&saved.model, "B").term,
            resolve_instance_in(&saved.model, "C").term
        );
    });
}
fn repeated_path_with_hard_exported_clauses(rate: u64) -> tempfile::TempDir {
    let dir = ranked_path_across_declaring_blocks("patch100 fast", "patch100 fast", false);
    let source = dir.path().join("design.v");
    let original = fs::read_to_string(&source).unwrap();
    let hdl = original.replace("module design;", "module paired_racks;")
        + "
module design;
    genvar i;
    generate for (i = 2; i <= 10; i = i + 8) begin: rows
        paired_racks pair();
    end endgenerate
endmodule
";
    fs::write(&source, hdl).unwrap();
    let file = dir.path().join("constraints.tcl");
    let script = fs::read_to_string(&file).unwrap();
    let (positions, preferences) = script.split_at(script.find("current_block").unwrap());
    fs::write(&file, preferences).unwrap();
    for (index, x) in [(2, 2000), (10, 4000)] {
        let scope = format!("rows[{index}]/pair");
        for (assignment, target) in positions
            .lines()
            .filter_map(|row| row.split_once("[get_cells "))
        {
            let target = target.strip_suffix(']').expect("a fixture cell selector");
            let assignment = assignment
                .replace("{0 0 0}", &format!("{{{x} 0 0}}"))
                .replace("{1000 0 0}", &format!("{{{} 0 0}}", x + 1000));
            append_joint_mode_clause(
                &dir,
                &format!("{assignment}[get_cells {{{scope}/{target}}}]"),
            );
        }
        append_joint_mode_clause(&dir, &format!(
            "create_network_domain row_{index}\nset_property RT_REACHABILITY_TERMINALS [get_pins {{{scope}/SRC/node/p}}] [get_domains row_{index}]"));
    }
    append_joint_mode_clause(
        &dir,
        "current_block spr_src_rack {set_property RT_REQUIRE_MODE trunk100 [get_nets p]}",
    );
    append_joint_mode_clause(
        &dir,
        &format!(
            "current_block spr_dst_rack {{set_property RT_REQUIRE_RATE_BPS {rate} [get_nets p]}}"
        ),
    );
    dir
}

#[test]
fn repeated_exported_blocks_jointly_check_hard_mode_and_rate() {
    use fabric_engine::{verilog, verilog_diagnostics::cause_and_context};

    let rejected = repeated_path_with_hard_exported_clauses(200_000_000_000);
    let manifest = rejected.path().join("design.json");
    let independent = compile_archived(&manifest, ConstraintMode::Strict)
        .err()
        .expect("the independent compiler must reject the conflict");
    let text = format!("{independent:#}");
    assert!(
        text.contains("no compatible configured mode/rate satisfies hard requirements on cable rows[10]/pair/trunk")
            && text.contains("rows[10]/pair/DST/p at constraints.tcl:24")
            && text.contains("rows[10]/pair/SRC/p at constraints.tcl:23"),
        "{text}"
    );

    let dir = repeated_path_with_hard_exported_clauses(100_000_000_000);
    let manifest = dir.path().join("design.json");
    let independent_positive = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
    assert_eq!(independent_positive.fabric.connections.len(), 2);
    for owner in ["rows[2]/pair", "rows[10]/pair"] {
        assert_eq!(
            independent_positive.link_configurations[&format!("{owner}/trunk")].mode,
            "trunk100"
        );
        assert_eq!(
            independent_positive.link_configurations[&format!("{owner}/trunk")].rate_bps,
            Some(100_000_000_000)
        );
    }
    compare_ranked_passive_archive_with(dir, independent_positive, None, |_, saved| {
        let left = resolve_instance_in(&saved.model, "rows[2]/pair/trunk");
        let right = resolve_instance_in(&saved.model, "rows[10]/pair/trunk");
        let &(owner, index) = left.chain.last().unwrap();
        assert_eq!(right.chain.last(), Some(&(owner, index)));
        assert_eq!(left.term, right.term);
    });
    block_rank_budget_one(&rejected.path().join("design.json"));
    let actual = build_archived_terms(&rejected.path().join("design.json"), ConstraintMode::Strict)
        .err()
        .unwrap();
    assert_eq!(cause_and_context(&actual), cause_and_context(&independent));
}

#[test]
fn ranked_stock_replays_exported_members_of_the_root_net_set() {
    use fabric_engine::{model_store, term_graph, verilog};

    for (mode_first, preferred, optic_budget, expected_stock, expected_rank) in [
        (true, "fast trunk100", 1400, "test.high.v1", 0),
        (true, "trunk100 fast", 1400, "test.low.v1", 0),
        (false, "trunk100 fast", 1400, "test.high.v1", 1),
        (true, "trunk100 fast", 1250, "test.high.v1", 1),
    ] {
        let dir = repeated_exported_stock_scope(mode_first, optic_budget, preferred);
        let tcl = dir.path().join("constraints.tcl");
        let cable = if mode_first { "trunk" } else { "A_cable" };
        if !mode_first {
            let hdl = dir.path().join("design.v");
            let original = fs::read_to_string(&hdl).unwrap();
            let renamed = original.replace("spr_trunk trunk(", "spr_trunk A_cable(");
            assert_ne!(renamed, original);
            fs::write(hdl, renamed).unwrap();
        }
        let rule = format!(
            "current_block spr_src_rack {{ set_property RT_PREFERRED_MODE {{{preferred}}} [get_nets p] }}"
        );
        let source = fs::read_to_string(&tcl).unwrap();
        assert_eq!(source.matches(&rule).count(), 1);
        let source = source.replace("[get_cells trunk]", &format!("[get_cells {cable}]"));
        fs::write(
            &tcl,
            source.replace(
                &rule,
                &format!(
                    "set_property RT_PREFERRED_MODE {{{preferred}}} [get_nets -regexp {{^(DST|SRC)/rack/p$}}]"
                ),
            ),
        )
        .unwrap();

        let manifest = dir.path().join("design.json");
        let flat = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
        let attached = flat
            .preference_assessments
            .iter()
            .filter(|row| row.target.ends_with("/rack/p"))
            .map(|row| (row.target.as_str(), row.cable.as_str(), row.rank))
            .collect::<Vec<_>>();
        assert_eq!(
            attached,
            [
                ("DST/rack/p", cable, expected_rank),
                ("SRC/rack/p", cable, expected_rank),
            ]
        );
        assert_eq!(flat.link_requests.realizations[0].stock, expected_stock);

        block_rank_budget_one(&manifest);
        let out = tempfile::tempdir().unwrap();
        let sealed =
            build_test_archive(&manifest, out.path(), ConstraintMode::Strict, false).unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        let replay_seal = rebuild_test_archive(
            &manifest,
            replay_dir.path(),
            ConstraintMode::Strict,
            &sealed.seal,
        )
        .unwrap();
        assert_eq!(sealed.seal.model_id, replay_seal.model_id);
        assert_eq!(sealed.seal.sha256, replay_seal.sha256);
        dir.close().unwrap();

        let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(
            term_graph::producer_fact(&saved, "constraints").unwrap(),
            Some(json!(flat.constraints)),
        );
        assert_eq!(saved.producer["resolution"], json!(flat.resolution));
        assert_eq!(
            saved.producer["preference_assessments"],
            json!(flat.preference_assessments)
        );
        assert_eq!(saved.optical_budgets().unwrap(), flat.optical_budgets);
        assert_eq!(
            link_requests_for_term_in(&saved, saved.model.root)
                .unwrap()
                .fact,
            flat.link_requests
        );
        let cables = term_graph::producer_fact(&saved, "constrained_net_cables")
            .unwrap()
            .unwrap();
        let root = saved.model.root.0.to_string();
        let refs = cables["sets"][root].as_object().unwrap();
        assert_eq!(refs.len(), 1);
        let selected = refs.values().next().unwrap().as_str().unwrap();
        let mut all = cables["root"].as_object().unwrap().clone();
        let node = &cables["nodes"][selected];
        assert_eq!(node["runs"], json!([]));
        all.extend(node["cables"].as_object().unwrap().clone());
        assert_eq!(json!(all), json!(flat.constrained_net_cables));

        let capture = &saved.producer["constraint_evaluation"];
        let entries = capture["blocks"][saved.model.root.0.to_string()]["obligations"]
            .as_array()
            .unwrap();
        let [entry] = entries.as_slice() else {
            panic!("expected one retained root selector clause");
        };
        assert_eq!(
            entry["target_set"]["digest"],
            refs.keys().next().unwrap().as_str()
        );
        use fabric_verilog::constraints::{ConstraintObligation, ConstraintSet};
        let mut placed: ConstraintSet = serde_json::from_value(capture["root"].clone()).unwrap();
        let rule: ConstraintObligation =
            serde_json::from_value(entry["obligation"].clone()).unwrap();
        for alias in node["cables"].as_object().unwrap().keys() {
            let mut clause = rule.clone();
            clause.target = alias.clone();
            placed.obligations.push(clause);
        }
        placed
            .obligations
            .sort_by(|l, r| (&l.target, l.kind, l.property).cmp(&(&r.target, r.kind, r.property)));
        assert_eq!(placed, flat.constraints);
    }
}

#[test]
fn ranked_stock_routes_match_a_root_net_set_covering_two_requests() {
    use fabric_engine::{model_store, term_graph, verilog};

    let dir = repeated_multi_route_stock(false);
    let tcl = dir.path().join("constraints.tcl");
    let source = fs::read_to_string(&tcl).unwrap();
    let local = "current_block spr_src_rack { set_property RT_PREFERRED_MODE {fast patch100} [get_nets n] }";
    assert_eq!(source.matches(local).count(), 1);
    fs::write(
        &tcl,
        source.replace(
            local,
            "set_property RT_PREFERRED_MODE {fast trunk100} [get_nets -regexp {^(A|B)/p$}]",
        ),
    )
    .unwrap();
    let manifest = dir.path().join("design.json");
    let flat = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
    assert_eq!(
        flat.constrained_net_cables["A/p"],
        ["first".to_owned()].into()
    );
    assert_eq!(
        flat.constrained_net_cables["B/p"],
        ["second".to_owned()].into()
    );
    assert_eq!(flat.link_requests.realizations.len(), 2);

    block_rank_budget_one(&manifest);
    let out = tempfile::tempdir().unwrap();
    build_test_archive(&manifest, out.path(), ConstraintMode::Strict, false).unwrap();
    dir.close().unwrap();
    let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    assert_eq!(saved.producer["resolution"], json!(flat.resolution));
    assert_eq!(
        saved.producer["preference_assessments"],
        json!(flat.preference_assessments)
    );
    let fact = term_graph::producer_fact(&saved, "constrained_net_cables")
        .unwrap()
        .unwrap();
    let root = saved.model.root.0.to_string();
    let refs = fact["sets"][root].as_object().unwrap();
    assert_eq!(refs.len(), 1);
    let node = refs.values().next().unwrap().as_str().unwrap();
    let mut bindings = fact["root"].as_object().unwrap().clone();
    bindings.extend(fact["nodes"][node]["cables"].as_object().unwrap().clone());
    assert_eq!(json!(bindings), json!(flat.constrained_net_cables));
}

fn ranked_fixed_segment_set(nested: bool, bad_mode: bool) -> tempfile::TempDir {
    let dir = repeated_exported_stock_scope(true, 1400, "fast trunk100");
    let tcl = dir.path().join("constraints.tcl");
    let base = fs::read_to_string(&tcl).unwrap();
    let scoped = "current_block spr_src_rack { set_property RT_PREFERRED_MODE {fast trunk100} [get_nets p] }";
    assert_eq!(base.matches(scoped).count(), 1);
    let selector = if nested {
        let file = dir.path().join("design.v");
        let mut hdl = fs::read_to_string(&file).unwrap();
        let old = "    spr_computer node(.p(n));";
        assert_eq!(hdl.matches(old).count(), 1);
        hdl = hdl.replace(
            old,
            "    spr_computer node(.p(n));\n    fork branches(.p(n));",
        );
        hdl.push_str(concat!(
            "\nmodule tap(inout wire p); endmodule\n",
            "module bank(inout wire p); tap a(.p(p)); tap b(.p(p)); endmodule\n",
            "module fork(inout wire p); bank branch0(.p(p)); bank branch1(.p(p)); endmodule\n",
        ));
        fs::write(file, hdl).unwrap();
        "^(DST|SRC)/rack/(n|branches/branch[01]/[ab]/p)$"
    } else {
        "^(DST|SRC)/rack/n$"
    };
    let rule = if bad_mode {
        format!("set_property RT_REQUIRE_MODE trunk100 [get_nets -regexp {{{selector}}}]")
    } else {
        format!(
            "set_property RT_PREFERRED_MODE {{fast patch100}} [get_nets -regexp {{{selector}}}]"
        )
    };
    fs::write(&tcl, base.replace(scoped, &rule)).unwrap();
    dir
}

#[test]
fn ranked_stock_net_sets_select_ordinary_cables() {
    assert_ranked_fixed_segment_set(false);
}

#[test]
fn ranked_stock_net_sets_select_shared_nested_aliases() {
    assert_ranked_fixed_segment_set(true);
}

fn assert_ranked_fixed_segment_set(nested: bool) {
    use fabric_engine::{model_store, term_graph, verilog};

    let source = ranked_fixed_segment_set(nested, false);
    let manifest = source.path().join("design.json");
    let flat = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
    let count = if nested { 10 } else { 2 };
    let targets = flat
        .preference_assessments
        .iter()
        .filter(|assessment| assessment.target.contains("/rack/"))
        .collect::<Vec<_>>();
    assert_eq!(targets.len(), count);
    assert_eq!(flat.resolution.candidates.len(), 2);
    assert_eq!(flat.link_requests.realizations[0].stock, "test.high.v1");
    for target in targets {
        let (owner, _) = target.target.split_once('/').unwrap();
        assert_eq!(target.cable, format!("{owner}/rack/patch"));
        assert_eq!(target.rank, 0);
    }

    block_rank_budget_one(&manifest);
    let expansions = model_store::flat_expansions_on_this_thread();
    let native = build_archived_terms(&manifest, ConstraintMode::Strict).unwrap();
    assert_eq!(native.checks.optical_budgets, flat.optical_budgets);
    let out = tempfile::tempdir().unwrap();
    let sealed = build_test_archive(&manifest, out.path(), ConstraintMode::Strict, false).unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    let replay_seal = rebuild_test_archive(
        &manifest,
        replay_dir.path(),
        ConstraintMode::Strict,
        &sealed.seal,
    )
    .unwrap();
    assert_eq!(sealed.seal.model_id, replay_seal.model_id);
    assert_eq!(sealed.seal.sha256, replay_seal.sha256);
    source.close().unwrap();
    let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    assert_eq!(
        term_graph::producer_fact(&saved, "constraints").unwrap(),
        Some(json!(flat.constraints)),
    );
    assert_eq!(saved.producer["resolution"], json!(flat.resolution));
    assert_eq!(
        saved.producer["preference_assessments"],
        json!(flat.preference_assessments)
    );
    assert_eq!(saved.optical_budgets().unwrap(), flat.optical_budgets);
    assert_eq!(
        link_requests_for_term_in(&saved, saved.model.root)
            .unwrap()
            .fact,
        flat.link_requests
    );
    compare_saved_cable_modes(&native.stored, &saved, &flat);
    compare_saved_passive_paths(&saved.model, &flat.fabric.connections);
    let cables = term_graph::producer_fact(&saved, "constrained_net_cables")
        .unwrap()
        .unwrap();
    let root = saved.model.root.0.to_string();
    let sets = cables["sets"][root].as_object().unwrap();
    assert_eq!(sets.len(), 1);
    let mut bindings = cables["root"].as_object().unwrap().clone();
    collect_ranked_selector_bindings(
        &saved.model,
        &cables,
        sets.values().next().unwrap().as_str().unwrap(),
        "",
        &mut bindings,
    );
    assert_eq!(json!(bindings), json!(flat.constrained_net_cables));
    let inventory = cables["members"].as_object();
    if nested {
        assert_eq!(inventory.unwrap().len(), 4);
    } else {
        assert!(inventory.is_none());
    }
    assert_eq!(model_store::flat_expansions_on_this_thread(), expansions);
}

fn collect_ranked_selector_bindings(
    model: &fabric_model::normalized::Model,
    deps: &Value,
    digest: &str,
    prefix: &str,
    bindings: &mut serde_json::Map<String, Value>,
) {
    use fabric_model::normalized::{join, TermKey};

    fn runs<'a>(
        model: &'a fabric_model::normalized::Model,
        node: &'a Value,
    ) -> impl Iterator<Item = (&'a str, &'a str)> {
        let term = TermKey(u32::try_from(node["term"].as_u64().unwrap()).unwrap());
        node["runs"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(move |run| {
                let start = usize::try_from(run[0][0].as_u64().unwrap()).unwrap();
                let end = usize::try_from(run[0][1].as_u64().unwrap()).unwrap();
                model.cells_of(term)[start..end]
                    .iter()
                    .map(move |cell| (cell.name.as_str(), run[1].as_str().unwrap()))
            })
    }

    fn aliases(
        model: &fabric_model::normalized::Model,
        members: &Value,
        digest: &str,
        prefix: &str,
        mut visit: &mut dyn FnMut(String),
    ) {
        let node = &members[digest];
        for alias in node["aliases"].as_array().unwrap() {
            visit(join(prefix, alias.as_str().unwrap()));
        }
        for (name, child) in runs(model, node) {
            aliases(model, members, child, &join(prefix, name), &mut visit);
        }
    }

    let node = &deps["nodes"][digest];
    let placed = |cables: &Value| {
        json!(cables
            .as_array()
            .unwrap()
            .iter()
            .map(|c| join(prefix, c.as_str().unwrap()))
            .collect::<Vec<_>>())
    };
    for (target, cables) in node["cables"].as_object().unwrap() {
        assert!(bindings
            .insert(join(prefix, target), placed(cables))
            .is_none());
    }
    if let Some(groups) = node["groups"].as_array() {
        for group in groups {
            let cables = placed(&group["cables"]);
            aliases(
                model,
                &deps["members"],
                group["members"].as_str().unwrap(),
                prefix,
                &mut |target| assert!(bindings.insert(target, cables.clone()).is_none()),
            );
        }
    }
    for (name, child) in runs(model, node) {
        collect_ranked_selector_bindings(model, deps, child, &join(prefix, name), bindings);
    }
}

#[test]
fn ranked_stock_net_sets_reject_an_incompatible_installed_segment() {
    use fabric_engine::{verilog, verilog_resolution::ResolutionFailure};

    let source = ranked_fixed_segment_set(true, true);
    let manifest = source.path().join("design.json");
    let independent = compile_archived(&manifest, ConstraintMode::Strict)
        .err()
        .expect("patch cables cannot take the trunk-only mode");
    let candidates = |error: &anyhow::Error| {
        let Some(ResolutionFailure::Infeasible(candidates)) = error.downcast_ref() else {
            panic!("{error:#}");
        };
        assert_eq!(candidates.len(), 2);
        assert!(candidates.iter().all(|candidate| {
            !candidate.feasible
                && candidate.constraint_failure.is_some()
                && candidate
                    .rejection
                    .as_ref()
                    .unwrap()
                    .contains("DST/rack/patch")
        }));
        json!(candidates)
    };
    let expected = candidates(&independent);
    block_rank_budget_one(&manifest);
    let actual = build_archived_terms(&manifest, ConstraintMode::Strict)
        .err()
        .expect("incompatible selected cables must reject both stock choices");
    assert_eq!(candidates(&actual), expected);
}

fn ranked_installed_mode_set(nested: bool, named: bool) -> tempfile::TempDir {
    let dir = ranked_fixed_segment_set(nested, false);
    let hdl = dir.path().join("design.v");
    let original = fs::read_to_string(&hdl).unwrap();
    assert_eq!(original.matches("test.request.v1").count(), 1);
    fs::write(hdl, original.replace("test.request.v1", "spr.trunk.v1")).unwrap();
    let tcl = dir.path().join("constraints.tcl");
    let original = fs::read_to_string(&tcl).unwrap();
    let clauses = original
        .lines()
        .filter(|line| !line.contains("CABLE_STOCK") && (named || !line.contains("[get_nets t]")))
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(tcl, clauses).unwrap();
    let manifest = dir.path().join("design.json");
    let mut doc: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    doc["objectives"] = json!(["RT_PREFERRED_MODE"]);
    fs::write(&manifest, doc.to_string()).unwrap();
    dir
}

#[test]
fn mode_only_ranked_net_sets_keep_every_selected_alias_after_reopening() {
    use fabric_engine::{model_store, term_graph, verilog};

    for (nested, named) in [(false, true), (true, true), (true, false)] {
        let dir = ranked_installed_mode_set(nested, named);
        let manifest = dir.path().join("design.json");
        let flat = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
        assert!(flat.link_requests.realizations.is_empty());
        assert_eq!(flat.resolution.candidates.len(), 1);
        assert_eq!(
            flat.preference_assessments.len(),
            if nested { 10 } else { 2 } + usize::from(named)
        );
        for cable in ["trunk", "SRC/rack/patch", "DST/rack/patch"] {
            assert_eq!(flat.link_configurations[cable].mode, "fast", "{cable}");
        }
        assert_eq!(
            flat.constrained_net_cables["DST/rack/n"],
            ["DST/rack/patch".to_owned()].into()
        );
        block_rank_budget_one(&manifest);
        let before = model_store::flat_expansions_on_this_thread();
        let native = build_archived_terms(&manifest, ConstraintMode::Strict).unwrap();
        let out = tempfile::tempdir().unwrap();
        let sealed =
            build_test_archive(&manifest, out.path(), ConstraintMode::Strict, false).unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        let replay_seal = rebuild_test_archive(
            &manifest,
            replay_dir.path(),
            ConstraintMode::Strict,
            &sealed.seal,
        )
        .unwrap();
        assert_eq!(
            (sealed.seal.model_id.clone(), &sealed.seal.sha256),
            (replay_seal.model_id, &replay_seal.sha256)
        );
        dir.close().unwrap();

        let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(
            term_graph::producer_fact(&saved, "constraints").unwrap(),
            Some(json!(flat.constraints)),
        );
        assert_eq!(saved.producer["resolution"], json!(flat.resolution));
        assert_eq!(
            saved.producer["preference_assessments"],
            json!(flat.preference_assessments)
        );
        assert_eq!(saved.optical_budgets().unwrap(), flat.optical_budgets);
        compare_saved_cable_modes(&native.stored, &saved, &flat);
        compare_saved_passive_paths(&saved.model, &flat.fabric.connections);
        let cables = term_graph::producer_fact(&saved, "constrained_net_cables")
            .unwrap()
            .unwrap();
        let root = saved.model.root.0.to_string();
        let sets = cables["sets"][root].as_object().unwrap();
        assert_eq!(sets.len(), 1);
        let mut bindings = cables["root"].as_object().unwrap().clone();
        collect_ranked_selector_bindings(
            &saved.model,
            &cables,
            sets.values().next().unwrap().as_str().unwrap(),
            "",
            &mut bindings,
        );
        assert_eq!(json!(bindings), json!(flat.constrained_net_cables));

        if nested {
            let mut unproved = saved.clone();
            let assessments = unproved.producer.get_mut("preference_assessments").unwrap();
            let row = assessments
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|row| row["target"] == "DST/rack/branches/branch0/a/p")
                .unwrap();
            row["target"] = json!("OTHER/rack/branches/branch0/a/p");
            assert_eq!(
                term_graph::producer_fact(&unproved, "constraints").unwrap(),
                None
            );
            assert_eq!(
                term_graph::producer_fact(&unproved, "constrained_net_cables").unwrap(),
                Some(cables),
            );
        }
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    }
}

#[test]
fn ranked_net_sets_disclose_hard_clauses_when_every_member_is_named() {
    use fabric_engine::{model_store, term_graph, verilog};
    use fabric_verilog::constraints::ConstraintProperty;

    let selector = "^(DST|SRC)/rack/(n|branches/branch[01]/[ab]/p)$";
    for all_named in [true, false] {
        let source = ranked_fixed_segment_set(true, false);
        let tcl = source.path().join("constraints.tcl");
        let mut text = fs::read_to_string(&tcl).unwrap();
        assert_eq!(text.matches(selector).count(), 1);
        if !all_named {
            text = text.replace(selector, "^DST/rack/(n|branches/branch[01]/[ab]/p)$");
        }
        let hard = [
            ("RT_REQUIRE_MODE", "fast", ConstraintProperty::RequireMode),
            (
                "RT_REQUIRE_RATE_BPS",
                "200000000000",
                ConstraintProperty::RequireRateBps,
            ),
            (
                "RT_MIN_RATE_BPS",
                "100000000000",
                ConstraintProperty::MinRateBps,
            ),
            ("RT_MAX_LENGTH_MM", "1000", ConstraintProperty::MaxLengthMm),
        ];
        for (name, value, _) in hard {
            text.push_str(&format!(
                "set_property {name} {value} [get_nets -regexp {{{selector}}}]\n"
            ));
        }
        fs::write(tcl, text).unwrap();

        let manifest = source.path().join("design.json");
        let flat = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
        for (_, _, property) in hard {
            assert_eq!(
                flat.constraints
                    .obligations
                    .iter()
                    .filter(|clause| clause.property == property)
                    .count(),
                10
            );
        }
        assert_eq!(
            flat.constraints.obligations.len(),
            if all_named { 59 } else { 54 }
        );
        assert_eq!(flat.link_requests.realizations[0].stock, "test.high.v1");
        assert_eq!(flat.resolution.candidates.len(), 2);
        assert!(!flat.resolution.candidates[1].feasible);
        block_rank_budget_one(&manifest);

        let out = tempfile::tempdir().unwrap();
        let sealed =
            build_test_archive(&manifest, out.path(), ConstraintMode::Strict, false).unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        let replay_seal = rebuild_test_archive(
            &manifest,
            replay_dir.path(),
            ConstraintMode::Strict,
            &sealed.seal,
        )
        .unwrap();
        assert_eq!(replay_seal.sha256, sealed.seal.sha256);
        source.close().unwrap();
        let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(saved.producer["resolution"], json!(flat.resolution));
        assert_eq!(
            saved.producer["preference_assessments"],
            json!(flat.preference_assessments)
        );
        assert_eq!(
            term_graph::producer_fact(&saved, "constraints").unwrap(),
            all_named.then(|| json!(flat.constraints)),
        );
        let cables = term_graph::producer_fact(&saved, "constrained_net_cables")
            .unwrap()
            .unwrap();
        assert!(!cables["members"].as_object().unwrap().is_empty());
        assert_eq!(cables["root"]["t"], json!(["trunk"]));
        let root = saved.model.root.0.to_string();
        let captured = &saved.producer["constraint_evaluation"]["blocks"][&root]["obligations"];
        for entry in captured.as_array().unwrap() {
            let selector = entry["target_set"]["digest"].as_str().unwrap();
            let digest = cables["sets"][&root][selector].as_str().unwrap();
            let mut actual = serde_json::Map::new();
            collect_ranked_selector_bindings(&saved.model, &cables, digest, "", &mut actual);
            let authored: fabric_verilog::constraints::ConstraintObligation =
                serde_json::from_value(entry["obligation"].clone()).unwrap();
            let expected: serde_json::Map<String, Value> = flat
                .constraints
                .obligations
                .iter()
                .filter(|clause| {
                    clause.property == authored.property && clause.target.contains("/rack/")
                })
                .map(|clause| {
                    (
                        clause.target.clone(),
                        json!(flat.constrained_net_cables[&clause.target]),
                    )
                })
                .collect();
            assert_eq!(actual, expected, "{:?}", authored.property);
        }
        if all_named {
            let mut exchanged = saved.clone();
            let clauses = exchanged.producer.get_mut("constraint_evaluation").unwrap()["blocks"]
                [root]["obligations"]
                .as_array_mut()
                .unwrap();
            let hard = clauses
                .iter_mut()
                .find(|entry| entry["obligation"]["property"] == "RequireMode")
                .unwrap();
            // Drop one original alias and add the separately named trunk net.
            // Both names already have assessments and the count stays ten.
            hard["target_set"]["pattern"] = json!(
                "^(DST/rack/(n|branches/branch[01]/[ab]/p)|SRC/rack/branches/branch[01]/[ab]/p|t)$"
            );
            let rejected = term_graph::producer_fact(&exchanged, "constraints").unwrap_err();
            assert!(format!("{rejected:#}").contains("does not rebuild from its pattern"));
        }
    }
}

#[test]
fn ranked_hard_net_sets_keep_their_unlisted_membership_as_classes() {
    use fabric_engine::{model_store, term_graph, verilog};

    let source = ranked_fixed_segment_set(true, false);
    let tcl = source.path().join("constraints.tcl");
    let original = fs::read_to_string(&tcl).unwrap();
    let preference = "RT_PREFERRED_MODE {fast patch100}";
    assert_eq!(original.matches(preference).count(), 1);
    fs::write(tcl, original.replace(preference, "RT_REQUIRE_MODE fast")).unwrap();
    let manifest = source.path().join("design.json");
    let flat = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
    assert_eq!(flat.preference_assessments.len(), 2);
    assert_eq!(
        flat.preference_assessments
            .iter()
            .filter(|assessment| {
                assessment.property
                    == fabric_verilog::constraints::ConstraintProperty::PreferredMode
            })
            .map(|assessment| assessment.target.as_str())
            .collect::<Vec<_>>(),
        ["t"],
    );
    assert_eq!(flat.constrained_net_cables.len(), 11);
    assert_eq!(flat.link_requests.realizations[0].stock, "test.high.v1");

    block_rank_budget_one(&manifest);
    let out = tempfile::tempdir().unwrap();
    build_test_archive(&manifest, out.path(), ConstraintMode::Strict, false).unwrap();
    source.close().unwrap();
    let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    assert_eq!(
        term_graph::producer_fact(&saved, "constraints").unwrap(),
        None
    );
    let cables = term_graph::producer_fact(&saved, "constrained_net_cables")
        .unwrap()
        .unwrap();
    let root = saved.model.root.0.to_string();
    let sets = cables["sets"][root].as_object().unwrap();
    let mut bindings = cables["root"].as_object().unwrap().clone();
    collect_ranked_selector_bindings(
        &saved.model,
        &cables,
        sets.values().next().unwrap().as_str().unwrap(),
        "",
        &mut bindings,
    );
    assert_eq!(json!(bindings), json!(flat.constrained_net_cables));
    assert_eq!(cables["members"].as_object().unwrap().len(), 4);
}

fn stocked_route_with_mixed_closing_owners(unknown: bool, second_mm: u64) -> tempfile::TempDir {
    let dir = stocked_route_with_repeated_multi_route_owners(unknown, second_mm);
    let file = dir.path().join("design.v");
    let hdl = fs::read_to_string(&file).unwrap();
    let local = concat!(
        "    wire c, d;\n",
        "    spr_src_rack other_left(.p(c));\n",
        "    spr_dst_rack other_right(.p(d));\n",
        "    installed_other other_cable(.a(c), .b(d));",
    );
    assert_eq!(hdl.matches(local).count(), 1);
    let hdl = hdl.replace(local, "    enclosed_route inner();")
        + &format!("\nmodule enclosed_route;\n{local}\nendmodule\n");
    fs::write(&file, hdl).unwrap();
    let file = dir.path().join("constraints.tcl");
    let script = fs::read_to_string(&file).unwrap();
    assert!(script.contains("/route/other_left"));
    assert!(script.contains("/route/other_right"));
    fs::write(
        &file,
        script.replace("/route/other_", "/route/inner/other_"),
    )
    .unwrap();
    dir
}

#[test]
fn ranked_stock_counts_local_and_descendant_closures_in_one_installed_type() {
    use fabric_engine::{verilog, verilog_diagnostics::cause_and_context};

    let over = stocked_route_with_mixed_closing_owners(false, 9000);
    let manifest = over.path().join("design.json");
    let independent_over = compile_archived(&manifest, ConstraintMode::Strict)
        .err()
        .expect("the independent compiler must reject the descendant path's optical budget");
    let words = format!("{independent_over:#}");
    assert!(
        words.contains("is over budget") && words.contains("backups[10]/route/inner/other_left"),
        "{words}"
    );

    for unknown in [false, true] {
        let dir = stocked_route_with_mixed_closing_owners(unknown, 6500);
        let independent =
            compile_archived(&dir.path().join("design.json"), ConstraintMode::Strict).unwrap();
        assert_eq!(independent.fabric.connections.len(), 5);
        assert_eq!(independent.link_configurations.len(), 15);
        assert_eq!(
            independent.link_requests.realizations[0].stock,
            "test.low.v1"
        );
        for index in [2, 10] {
            for local in ["fixed_cable", "inner/other_cable"] {
                let cable = format!("backups[{index}]/route/{local}");
                assert_eq!(independent.link_configurations[&cable].mode, "fast");
            }
        }
        assert_eq!(
            independent
                .fabric
                .connections
                .iter()
                .filter(|path| {
                    path.length_unknown
                        .as_ref()
                        .is_some_and(|reason| reason.contains("second installed route"))
                })
                .count(),
            if unknown { 2 } else { 0 }
        );
        compare_ranked_stock_scope_archive_with(dir, &independent, 0, 1, |_, saved| {
            for local in ["fixed_cable", "inner/other_cable"] {
                let left = resolve_instance_in(&saved.model, &format!("backups[2]/route/{local}"));
                let right =
                    resolve_instance_in(&saved.model, &format!("backups[10]/route/{local}"));
                assert_eq!(left.term, right.term);
                assert_eq!(left.chain.last(), right.chain.last());
            }
        });
    }
    block_rank_budget_one(&manifest);
    let actual = build_archived_terms(&manifest, ConstraintMode::Strict)
        .err()
        .expect("the normalized producer must reject the descendant path's optical budget");
    assert_eq!(
        cause_and_context(&actual),
        cause_and_context(&independent_over)
    );
}

#[test]
fn ranked_stock_counts_both_siblings_of_an_untouched_wrapped_type() {
    use fabric_engine::verilog;

    let dir = stocked_route_with_repeated_installed_paths(false, 5000);
    let file = dir.path().join("design.v");
    let original = fs::read_to_string(&file).unwrap();
    assert_eq!(original.matches("installed_route route();").count(), 1);
    let hdl = original.replace("installed_route route();", "installed_wrapper route();")
        + "\nmodule installed_wrapper; installed_route east(); installed_route west(); endmodule\n";
    fs::write(&file, hdl).unwrap();

    let file = dir.path().join("constraints.tcl");
    let original = fs::read_to_string(&file).unwrap();
    let mut script = String::new();
    for line in original.lines() {
        if line.contains("backups[") {
            script.push_str(&line.replace("/route/", "/route/east/"));
            script.push('\n');
            let west = line
                .replace("/route/", "/route/west/")
                .replace("{10000 0 0}", "{14000 0 0}")
                .replace("{11000 0 0}", "{15000 0 0}")
                .replace("{20000 0 0}", "{24000 0 0}")
                .replace("{21000 0 0}", "{25000 0 0}");
            script.push_str(&west);
        } else {
            script.push_str(line);
        }
        script.push('\n');
    }
    fs::write(file, script).unwrap();
    let manifest = dir.path().join("design.json");
    let expected = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
    assert_eq!(expected.fabric.connections.len(), 5);
    assert_eq!(expected.link_configurations.len(), 15);
    assert_eq!(expected.link_requests.realizations[0].stock, "test.low.v1");
    assert_eq!(
        expected
            .optical_budgets
            .classes
            .iter()
            .filter(|class| class.links == 4)
            .count(),
        1
    );
    compare_ranked_stock_scope_archive_with(dir, &expected, 0, 1, |_, saved| {
        let at = |name| resolve_instance_in(&saved.model, name).term;
        assert_eq!(at("backups[2]/route/east"), at("backups[10]/route/west"));
    });
}

fn stocked_paths_with_named_domains(hop_bound: bool, missing_last: bool) -> tempfile::TempDir {
    let dir = stocked_route_with_mixed_closing_owners(false, 6500);
    let mut members = vec!["SRC/node/p".to_owned()];
    for index in [2, 10] {
        let owner = format!("backups[{index}]/route");
        members.push(format!("{owner}/left_rack/node/p"));
        members.push(format!("{owner}/inner/other_left/node/p"));
    }
    if missing_last {
        members.pop().unwrap();
    }
    for (index, name) in members.into_iter().enumerate() {
        append_joint_mode_clause(
            &dir,
            &format!("create_network_domain circuit_{index}\nset_property RT_REACHABILITY_TERMINALS [get_pins {{{name}}}] [get_domains circuit_{index}]"),
        );
    }
    if hop_bound {
        append_joint_mode_clause(
            &dir,
            "set_property RT_MAX_HOP_COUNT 100 [get_domains circuit_0]",
        );
    }
    dir
}

#[test]
fn ranked_stock_composes_with_explicit_domain_memberships() {
    use fabric_engine::{build::domains, verilog};

    let incomplete = stocked_paths_with_named_domains(false, true);
    let manifest = incomplete.path().join("design.json");
    let fault = match compile_archived(&manifest, ConstraintMode::Strict) {
        Ok(flat) => flat
            .fabric
            .validate_required_reachability_domains()
            .unwrap_err(),
        Err(error) => format!("{error:#}"),
    };
    let key = "explicit reachability domains omit NIC terminals: ";
    let omission = fault
        .split_once(key)
        .expect("the independent omission verdict")
        .1;
    assert!(
        omission.contains("backups[10]/route/inner/other_left/node/nic0"),
        "{fault}"
    );

    let dir = stocked_paths_with_named_domains(false, false);
    let independent =
        compile_archived(&dir.path().join("design.json"), ConstraintMode::Strict).unwrap();
    fabric_engine::native_reachability_scope_contract(&independent.fabric).unwrap();
    let expected = independent.fabric.required_reachability_domains.clone();
    assert_eq!(expected.len(), 5);
    assert!(expected.values().all(|members| members.len() == 1));
    assert_eq!(
        independent.link_requests.realizations[0].stock,
        "test.low.v1"
    );
    compare_ranked_stock_scope_archive_with(dir, &independent, 0, 1, |_, saved| {
        for (name, terminals) in &expected {
            let (domain, members) = domains::inspect_domain(&saved.model, &saved.model, name, 1)
                .unwrap()
                .expect("missing named saved domain");
            assert_eq!(&domain.name, name);
            assert_eq!(&members, terminals);
        }
    });
    let manifest = incomplete.path().join("design.json");
    block_rank_budget_one(&manifest);
    let native = term_words(&manifest);
    assert_eq!(
        native
            .split_once(key)
            .expect("the normalized omission verdict")
            .1,
        omission
    );
}

#[test]
fn ranked_stock_composes_with_an_authored_domain_hop_bound() {
    use fabric_engine::{build::hop_bound::HopClause, verilog};
    use fabric_verilog::constraints::ConstraintProperty;

    let dir = stocked_paths_with_named_domains(true, false);
    let independent =
        compile_archived(&dir.path().join("design.json"), ConstraintMode::Strict).unwrap();
    let cap = independent
        .constraints
        .obligations
        .iter()
        .find(|clause| clause.property == ConstraintProperty::MaxHopCount)
        .map(HopClause::from)
        .unwrap();
    assert_eq!(cap.authored_cap, Some(100));
    assert_eq!(
        independent.fabric.required_reachability_domains["domain:circuit_0"],
        ["SRC/node/nic0"]
    );
    compare_ranked_stock_scope_archive_with(dir, &independent, 0, 1, |_, saved| {
        let bounds: Vec<fabric_engine::build::hop_bound::HopFact> = serde_json::from_str(
            saved
                .graph
                .term_fact(
                    i64::from(saved.model.root.0),
                    fabric_engine::model_store::HOP_BOUNDS_FACT,
                )
                .unwrap(),
        )
        .unwrap();
        let mut matching = bounds
            .iter()
            .filter(|bound| bound.scope == "domain:circuit_0");
        let bound = matching.next().expect("the saved authored domain bound");
        assert!(matching.next().is_none());
        assert_eq!(bound.terminals, 1);
        assert_eq!(bound.max, 100);
        assert!(bound.clauses.contains(&cap), "{bound:?}");
    });
}

#[test]
fn ranked_stock_keeps_the_hop_failure_for_disconnected_domain_members() {
    use fabric_engine::{verilog, verilog_resolution::ResolutionFailure};

    let dir = stocked_paths_with_named_domains(true, false);
    let script = dir.path().join("constraints.tcl");
    let original = fs::read_to_string(&script).unwrap();
    let recorded = original
        .replace(
            "[get_pins {SRC/node/p}]",
            "[concat [get_pins {SRC/node/p}] [get_pins {backups[2]/route/left_rack/node/p}]]",
        )
        .replace(
            concat!(
                "create_network_domain circuit_1\n",
                "set_property RT_REACHABILITY_TERMINALS [get_pins {backups[2]/route/left_rack/node/p}] [get_domains circuit_1]\n",
            ),
            "",
        );
    assert!(!recorded.contains("circuit_1"));
    fs::write(script, recorded).unwrap();
    let manifest = dir.path().join("design.json");
    let independent = compile_archived(&manifest, ConstraintMode::Strict).unwrap_err();
    let candidates = |error: &anyhow::Error| {
        let Some(ResolutionFailure::Infeasible(outcomes)) =
            error.downcast_ref::<ResolutionFailure>()
        else {
            panic!("expected the ordered physical rejections: {error:#}");
        };
        serde_json::to_value(outcomes).unwrap()
    };
    let expected = candidates(&independent);
    assert_eq!(expected.as_array().unwrap().len(), 2);
    assert!(
        independent.to_string().contains("unreachable"),
        "{independent:#}"
    );
    block_rank_budget_one(&manifest);
    let native = build_archived_terms(&manifest, ConstraintMode::Strict).unwrap_err();
    assert_eq!(candidates(&native), expected);
}

#[test]
fn ranked_stock_preserves_invalid_domain_membership_error_kind() {
    use fabric_engine::{build::uncomposed::Uncomposed, verilog};

    let omitted = stocked_paths_with_named_domains(false, true);
    let overlap = stocked_paths_with_named_domains(false, false);
    append_joint_mode_clause(
        &overlap,
        "create_network_domain collision\nset_property RT_REACHABILITY_TERMINALS [get_pins SRC/node/p] [get_domains collision]",
    );
    for (dir, expected) in [
        (omitted, "explicit reachability domains omit NIC terminals"),
        (
            overlap,
            "invalid or overlapping reachability terminal SRC/node/nic0",
        ),
    ] {
        let manifest = dir.path().join("design.json");
        let independent = compile_archived(&manifest, ConstraintMode::Strict).unwrap_err();
        let reference = independent.downcast_ref::<fabric_graph::GraphError>();
        assert!(
            matches!(reference, Some(fabric_graph::GraphError::BuilderError(_))),
            "{independent:#}"
        );
        assert!(
            independent.root_cause().to_string().contains(expected),
            "{independent:#}"
        );
        block_rank_budget_one(&manifest);
        let term = build_archived_terms(&manifest, ConstraintMode::Strict).unwrap_err();
        assert_eq!(
            term.root_cause().to_string(),
            independent.root_cause().to_string()
        );
        assert!(
            matches!(
                term.downcast_ref::<fabric_graph::GraphError>(),
                Some(fabric_graph::GraphError::BuilderError(_))
            ),
            "{term:#}"
        );
        assert!(!term.is::<Uncomposed>(), "{term:#}");
    }
}

fn stocked_route_with_partly_occupied_child(overlap: bool) -> tempfile::TempDir {
    let dir = stocked_route_with_mixed_closing_owners(false, 6500);
    let file = dir.path().join("design.v");
    let text = fs::read_to_string(&file).unwrap();
    let left = "    spr_src_rack left_rack(.p(a));\n";
    assert_eq!(text.matches(left).count(), 1);
    let text = text
        .replace(left, "")
        .replace(
            "enclosed_route inner();",
            "enclosed_route inner(.outside(a));",
        )
        .replace(
            "module enclosed_route;",
            "module enclosed_route(inout wire outside);\n    spr_src_rack left_rack(.p(outside));",
        );
    let text = if overlap {
        assert_eq!(
            text.matches("installed_other other_cable(.a(c), .b(d));")
                .count(),
            1
        );
        text.replace(
            "installed_other other_cable(.a(c), .b(d));",
            "installed_other other_cable(.a(outside), .b(d));",
        )
    } else {
        text
    };
    fs::write(file, text).unwrap();
    let file = dir.path().join("constraints.tcl");
    let text = fs::read_to_string(&file).unwrap();
    fs::write(
        file,
        text.replace("/route/left_rack", "/route/inner/left_rack"),
    )
    .unwrap();
    append_joint_mode_clause(
        &dir,
        "set_property RT_PREFERRED_MODE {trunk100 fast} [get_nets {backups[2]/route/a}]",
    );
    dir
}

#[test]
fn ranked_stock_counts_an_exterior_path_and_its_childs_closed_complement() {
    use fabric_engine::verilog;
    use std::collections::BTreeSet;

    let bad = stocked_route_with_partly_occupied_child(true);
    let manifest = bad.path().join("design.json");
    let conflict = compile_archived(&manifest, ConstraintMode::Strict)
        .err()
        .expect("two physical cables cannot claim the exterior net");
    let independent_error = conflict.root_cause().to_string();
    assert!(
        (independent_error.contains("requires exactly one physical endpoint, got 2")
            && independent_error.contains("inner/other_cable/a"))
            || conflict.is::<fabric_engine::build::uncomposed::Uncomposed>(),
        "{conflict:#}"
    );
    block_rank_budget_one(&bad.path().join("design.json"));
    let actual = build_archived_terms(&bad.path().join("design.json"), ConstraintMode::Strict)
        .err()
        .expect("overlapping physical routes must not publish");
    assert!(
        actual.root_cause().to_string() == independent_error
            || actual.is::<fabric_engine::build::uncomposed::Uncomposed>(),
        "{actual:#}"
    );

    let dir = stocked_route_with_partly_occupied_child(false);
    let manifest = dir.path().join("design.json");
    let independent = compile_archived(&manifest, ConstraintMode::Strict).unwrap();
    assert_eq!(independent.fabric.connections.len(), 5);
    assert_eq!(independent.link_configurations.len(), 15);
    assert_eq!(
        independent.link_requests.realizations[0].stock,
        "test.low.v1"
    );
    for (index, mode) in [(2, "trunk100"), (10, "fast")] {
        let scope = format!("backups[{index}]/route");
        let exterior = format!("{scope}/fixed_cable");
        let interior = format!("{scope}/inner/other_cable");
        for (cable, actual) in [(&exterior, mode), (&interior, "fast")] {
            assert_eq!(independent.link_configurations[cable].mode, actual);
        }
        let route_for = |cable: &String| {
            independent
                .fabric
                .connections
                .iter()
                .find(|route| route.segment_cable_ids.contains(cable))
                .unwrap()
        };
        let external = route_for(&exterior);
        let closed = route_for(&interior);
        assert_eq!(
            external
                .segment_cable_ids
                .iter()
                .cloned()
                .collect::<BTreeSet<_>>(),
            [
                exterior,
                format!("{scope}/inner/left_rack/patch"),
                format!("{scope}/right_rack/patch"),
            ]
            .into()
        );
        assert_eq!(
            closed
                .segment_cable_ids
                .iter()
                .cloned()
                .collect::<BTreeSet<_>>(),
            [
                interior,
                format!("{scope}/inner/other_left/patch"),
                format!("{scope}/inner/other_right/patch"),
            ]
            .into()
        );
        assert!(external
            .segment_cable_ids
            .iter()
            .all(|id| !closed.segment_cable_ids.contains(id)));
    }
    compare_ranked_stock_scope_archive(dir, &independent, 0);
}
