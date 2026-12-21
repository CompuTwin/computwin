//! Operating modes which depend on the placed cable's peers or its bandwidth constraints.
use super::*;
use crate::build::{bandwidth::LinkModes, parts::Bound, term_build::Checks, BuildCx};
use crate::term_graph::{folds, ConfiguredClass};
use serde::{Deserialize, Serialize};

const FACT: &str = "cable_mode_choices";

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Choices {
    regions: Vec<Region>,
    /// The selected mode of cables of this type which no closed route traverses.
    unconnected: Option<String>,
}

/// Each coordinate selects a child cell, relative to one placement of the owning definition.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Region {
    cable_type: u32,
    axes: Vec<u64>,
    path: Vec<(i64, Vec<i64>)>,
    mode: String,
}

pub fn write_cable_choices(
    db: &Connection,
    cx: &BuildCx<'_>,
    checks: &Checks,
    objectives: &[String],
) -> Result<()> {
    let mut fixed = BTreeSet::new();
    let mut needs_routes = false;
    for term in cx.ids().keys() {
        if let Some(bound) = cx.get::<Bound>(term)?.as_ref() {
            if bound.cable.is_some() {
                if bound.modes.len() > 1 && cx.required_cable_mode(term).is_none() {
                    needs_routes = true;
                } else {
                    fixed.insert(term);
                }
            }
        }
    }
    if !needs_routes {
        return Ok(());
    }
    let (stored, _) = load_installed_facts(db, |_| false)?;
    let paths = folds::cable_paths_of(&stored)?;
    let chosen = folds::placed_cable_modes(
        cx,
        &stored,
        &paths,
        &LinkModes::new(cx)?,
        checks.bandwidth_resolved.as_ref(),
        Some(objectives),
        Some(&fixed),
        BTreeMap::new(),
    )?;
    let mut by_owner = BTreeMap::<TermKey, Choices>::new();
    for row in chosen.runs {
        by_owner.entry(row.owner).or_default().regions.push(Region {
            cable_type: row.ty.0,
            axes: row.shape.dim,
            path: row
                .shape
                .cols
                .into_iter()
                .map(|col| (col.base, col.coef))
                .collect(),
            mode: row.mode,
        });
    }
    for (ty, (mode, _)) in chosen.free {
        by_owner.entry(ty).or_default().unconnected = Some(mode);
    }
    let mut insert = db.prepare_cached("insert into definition_assessment values(?,?,?)")?;
    for (term, choices) in by_owner {
        insert.execute(params![term.0, FACT, serde_json::to_string(&choices)?])?;
    }
    Ok(())
}

pub(super) fn check_selected_modes(
    stored: &StoredModel,
    choices: &crate::build::port_pools::CableChoices,
) -> Result<()> {
    use fabric_model::affine::{AffN, FamilyN};
    use fabric_verilog::constraints::ConstraintProperty;
    let assessments: Vec<crate::verilog_constraints::PreferenceAssessment> = stored
        .producer
        .get("preference_assessments")
        .map(|rows| serde_json::from_value(rows.clone()))
        .transpose()?
        .unwrap_or_default();
    ensure!(
        assessments
            .into_iter()
            .filter(|a| a.property == ConstraintProperty::PreferredMode)
            .eq(choices.assessments.iter().cloned()),
        "persisted mode assessments differ from the selected physical configuration"
    );
    let types = LinkModes::new_stored(stored)?;
    let mut resolver = ModelResolver::new(&stored.model);
    let mut by_owner = BTreeMap::<TermKey, Choices>::new();
    for (path, expected) in &choices.modes {
        let at = resolver.resolve_instance(path)?;
        let ty = at.term;
        let cells: Vec<_> = at.chain.iter().map(|&(_, c)| c).collect();
        let mut found: Option<String> = None;
        for (depth, &(owner, _)) in at.chain.iter().enumerate() {
            if let std::collections::btree_map::Entry::Vacant(entry) = by_owner.entry(owner) {
                let value = stored
                    .graph
                    .term_fact(i64::from(owner.0), FACT)
                    .map(serde_json::from_str)
                    .transpose()?
                    .unwrap_or_default();
                entry.insert(value);
            }
            for region in by_owner[&owner]
                .regions
                .iter()
                .filter(|r| r.cable_type == ty.0)
            {
                ensure!(
                    region
                        .path
                        .iter()
                        .all(|(_, coef)| coef.len() == region.axes.len()),
                    "invalid placed mode coordinates"
                );
                let shape = FamilyN::new(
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
                if folds::chain_matches_geom(&shape, &cells[depth..]) {
                    ensure!(
                        found.replace(region.mode.clone()).is_none(),
                        "overlapping cable modes for {path}"
                    );
                }
            }
        }
        let fixed = stored
            .graph
            .term_fact(i64::from(ty.0), OPERATING_MODE)
            .map(serde_json::from_str::<String>)
            .transpose()?;
        let mode = found
            .or(fixed)
            .or_else(|| types.single_mode(ty).map(|(mode, _)| mode))
            .with_context(|| format!("missing selected cable mode for {path}"))?;
        ensure!(
            mode == expected.mode && types.rate_for_mode(ty, &mode)? == expected.rate_bps,
            "persisted cable mode differs from the selected physical configuration of {path}"
        );
    }
    Ok(())
}

pub(crate) fn configured_cables(stored: &StoredModel) -> Result<Vec<ConfiguredClass>> {
    use crate::term_graph;
    let model = &stored.model;
    let mut modes = LinkModes::new_stored(stored)?;
    let placements = term_graph::cable_placement_counts(model);
    let mut counted = BTreeMap::new();
    let mut free = BTreeMap::new();
    for term in model.terms.keys() {
        if let Some(text) = stored.graph.term_fact(i64::from(term.0), OPERATING_MODE) {
            modes.narrow_type_mode(*term, serde_json::from_str(text)?)?;
        }
    }
    for term in model.terms.keys() {
        let Some(text) = stored.graph.term_fact(i64::from(term.0), FACT) else {
            continue;
        };
        let choices: Choices = serde_json::from_str(text)?;
        if let Some(mode) = choices.unconnected {
            let rate = modes.rate_for_mode(*term, &mode)?;
            free.insert(term.0, (mode, rate));
        }
        for region in choices.regions {
            ensure!(
                !region.path.is_empty()
                    && region
                        .path
                        .iter()
                        .all(|(_, coef)| coef.len() == region.axes.len()),
                "invalid cable placement coordinates"
            );
            let count = region
                .axes
                .iter()
                .try_fold(placements.get(term).copied().unwrap_or(0), |n, &axis| {
                    n.checked_mul(u128::from(axis))
                })
                .context("cable placement count overflow")?;
            let rate = modes.rate_for_mode(TermKey(region.cable_type), &region.mode)?;
            let sum = counted
                .entry((region.cable_type, region.mode, rate))
                .or_insert(0u128);
            *sum = sum
                .checked_add(count)
                .context("cable choice count overflow")?;
        }
    }
    term_graph::finish_configured_classes(model, &placements, counted, |ty| {
        free.remove(&ty)
            .or_else(|| modes.single_mode(TermKey(ty)))
            .with_context(|| {
                format!(
                    "cable {} needs a placement-specific operating mode",
                    model.terms[&TermKey(ty)].label
                )
            })
    })
}

pub(crate) fn verify_saved_constraints(stored: &StoredModel) -> Result<()> {
    use crate::build::{placement_runs, routes::ModelSource, LocalCell};
    use fabric_model::affine::{AffN, FamilyN};

    let types = LinkModes::new_stored(stored)?;
    let mut by_owner = BTreeMap::<TermKey, Choices>::new();

    let objectives: Vec<String> = stored
        .producer
        .get("resolution")
        .map(serde_json::to_string)
        .transpose()?
        .map(|s| resolution_ranks::read(&s).map(|r| r.evidence().objectives.clone()))
        .transpose()?
        .unwrap_or_default();

    let mut contexts_cache = BTreeMap::<TermKey, Vec<Vec<placement_runs::Hop>>>::new();
    let mut mode_at = |scope: TermKey,
                       chain: &[LocalCell],
                       c_term: TermKey|
     -> Result<(String, Option<u64>)> {
        let base_ty = stored.model.terms[&c_term].variant_of.unwrap_or(c_term);
        if let Some(text) = stored
            .graph
            .term_fact(i64::from(c_term.0), OPERATING_MODE)
            .or_else(|| stored.graph.term_fact(i64::from(base_ty.0), OPERATING_MODE))
        {
            let mode: String = serde_json::from_str(text)?;
            let rate = types.rate_for_mode(c_term, &mode)?;
            return Ok((mode, rate));
        }
        if let Some(single) = types.single_mode(c_term) {
            return Ok(single);
        }
        let model = &stored.model;
        let Some((_, prefix)) = chain.split_last() else {
            bail!("empty cable cell chain for type {}", c_term.0);
        };
        let match_at_owner = |by_owner: &mut BTreeMap<TermKey, Choices>,
                              owner: TermKey,
                              subchain: &[LocalCell]|
         -> Result<Option<(String, Option<u64>)>> {
            if let std::collections::btree_map::Entry::Vacant(entry) = by_owner.entry(owner) {
                let value = stored
                    .graph
                    .term_fact(i64::from(owner.0), FACT)
                    .map(serde_json::from_str)
                    .transpose()?
                    .unwrap_or_default();
                entry.insert(value);
            }
            let mut hit: Option<String> = None;
            for region in by_owner[&owner]
                .regions
                .iter()
                .filter(|r| r.cable_type == c_term.0 || r.cable_type == base_ty.0)
            {
                let shape = FamilyN::new(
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
                if folds::chain_matches_geom(&shape, subchain) {
                    ensure!(
                        hit.replace(region.mode.clone()).is_none(),
                        "overlapping cable modes at owner {}",
                        owner.0
                    );
                }
            }
            match hit {
                Some(mode) => {
                    let rate = types.rate_for_mode(c_term, &mode)?;
                    Ok(Some((mode, rate)))
                }
                None => Ok(None),
            }
        };

        let match_box_at_owner = |by_owner: &mut BTreeMap<TermKey, Choices>,
                                  owner: TermKey,
                                  ctx_tail: &[placement_runs::Hop]|
         -> Result<Option<(String, Option<u64>)>> {
            if let std::collections::btree_map::Entry::Vacant(entry) = by_owner.entry(owner) {
                let value = stored
                    .graph
                    .term_fact(i64::from(owner.0), FACT)
                    .map(serde_json::from_str)
                    .transpose()?
                    .unwrap_or_default();
                entry.insert(value);
            }
            let box_dim: Vec<u64> = ctx_tail.iter().map(|h| u64::from(h.run.len())).collect();
            let expected: u128 = box_dim
                .iter()
                .try_fold(1u128, |acc, &len| acc.checked_mul(u128::from(len)))
                .context("placement run count overflow")?;
            let mut box_cols = Vec::with_capacity(ctx_tail.len() + chain.len());
            for (axis, h) in ctx_tail.iter().enumerate() {
                let mut coef = vec![0i64; box_dim.len()];
                coef[axis] = 1;
                box_cols.push(AffN {
                    base: i64::from(h.run.start),
                    coef,
                });
            }
            for &cell in chain {
                box_cols.push(AffN {
                    base: i64::from(cell.0),
                    coef: vec![0i64; box_dim.len()],
                });
            }
            let box_fam = FamilyN::new(box_dim, box_cols);

            let mut hit_mode: Option<String> = None;
            let mut covered_pieces: Vec<FamilyN> = Vec::new();
            let mut covered_count: u128 = 0;
            for region in by_owner[&owner]
                .regions
                .iter()
                .filter(|r| r.cable_type == c_term.0 || r.cable_type == base_ty.0)
            {
                if region.path.len() != box_fam.cols.len() {
                    continue;
                }
                ensure!(
                    region
                        .path
                        .iter()
                        .all(|(_, coef)| coef.len() == region.axes.len()),
                    "invalid placed mode coordinates at owner {}",
                    owner.0
                );
                let shape = FamilyN::new(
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
                let joined =
                    fabric_model::affine::join_runs_n(std::slice::from_ref(&box_fam), &[shape])?;
                for piece in joined {
                    let piece_tuples = piece
                        .m
                        .tuples()
                        .context("cable mode coverage count overflow")?;
                    if piece_tuples == 0 {
                        continue;
                    }
                    if let Some(prev) = &hit_mode {
                        ensure!(
                            prev == &region.mode,
                            "overlapping cable modes at owner {}",
                            owner.0
                        );
                    } else {
                        hit_mode = Some(region.mode.clone());
                    }
                    let mut pcols = Vec::with_capacity(box_fam.cols.len());
                    for (x, h) in ctx_tail.iter().enumerate() {
                        let start = i64::try_from(piece.m.start[x])
                            .context("cable mode start offset overflow")?;
                        pcols.push(AffN {
                            base: i64::from(h.run.start) + start,
                            coef: piece.m.coef[x].clone(),
                        });
                    }
                    for &cell in chain {
                        pcols.push(AffN {
                            base: i64::from(cell.0),
                            coef: vec![0i64; piece.m.count.len()],
                        });
                    }
                    let covered_fam = FamilyN::new(piece.m.count, pcols);
                    let self_tuples: u128 = fabric_model::affine::join_runs_n(
                        std::slice::from_ref(&covered_fam),
                        std::slice::from_ref(&covered_fam),
                    )?
                    .iter()
                    .try_fold(0u128, |acc, j| acc.checked_add(j.m.tuples()?))
                    .context("cable mode self-join overflow")?;
                    ensure!(
                        self_tuples == piece_tuples,
                        "overlapping cable mode region at owner {}",
                        owner.0
                    );
                    for prev_fam in &covered_pieces {
                        ensure!(
                            fabric_model::affine::join_runs_n(
                                std::slice::from_ref(prev_fam),
                                std::slice::from_ref(&covered_fam),
                            )?
                            .is_empty(),
                            "overlapping cable modes at owner {}",
                            owner.0
                        );
                    }
                    covered_pieces.push(covered_fam);
                    covered_count = covered_count
                        .checked_add(piece_tuples)
                        .context("cable mode coverage count overflow")?;
                }
            }
            let Some(mode) = hit_mode else {
                return Ok(None);
            };
            ensure!(
                    covered_count == expected,
                    "incomplete cable_mode_choices coverage at owner {} for scope {} ({covered_count} of {expected} placements)",
                    owner.0,
                    scope.0
                );
            let rate = types.rate_for_mode(c_term, &mode)?;
            Ok(Some((mode, rate)))
        };

        let mut owners = Vec::with_capacity(prefix.len() + 1);
        let mut cur = scope;
        owners.push(cur);
        for &cell in prefix {
            cur = model.cells_of(cur)[cell.index()].child;
            owners.push(cur);
        }
        for (idx, owner) in owners.into_iter().enumerate() {
            if let Some(res) = match_at_owner(&mut by_owner, owner, &chain[idx..])? {
                return Ok(res);
            }
        }
        if scope != model.root {
            let source = ModelSource::new(model, model);
            let ctxs = contexts_cache
                .entry(scope)
                .or_insert_with(|| placement_runs::contexts_of(&source, scope))
                .clone();
            let mut ctx_results: Vec<(String, Option<u64>)> = Vec::new();
            for ctx in &ctxs {
                let mut found_for_ctx = None;
                for anc_idx in (0..ctx.len()).rev() {
                    let anc_term = ctx[anc_idx].parent;
                    let ctx_tail = &ctx[anc_idx..];
                    if let Some(res) = match_box_at_owner(&mut by_owner, anc_term, ctx_tail)? {
                        found_for_ctx = Some(res);
                        break;
                    }
                }
                if let Some(res) = found_for_ctx {
                    ctx_results.push(res);
                }
            }
            if let Some(first) = ctx_results.first() {
                ensure!(
                    ctx_results.len() == ctxs.len(),
                    "missing cable_mode_choices for some placement contexts of scope {}",
                    scope.0
                );
                ensure!(
                    ctx_results.iter().all(|r| r == first),
                    "conflicting cable_mode_choices across contexts for scope {}",
                    scope.0
                );
                return Ok(first.clone());
            }
        }
        if let std::collections::btree_map::Entry::Vacant(entry) = by_owner.entry(c_term) {
            let value = stored
                .graph
                .term_fact(i64::from(c_term.0), FACT)
                .map(serde_json::from_str)
                .transpose()?
                .unwrap_or_default();
            entry.insert(value);
        }
        if let Some(mode) = by_owner[&c_term].unconnected.clone() {
            let rate = types.rate_for_mode(c_term, &mode)?;
            return Ok((mode, rate));
        }
        bail!(
            "missing cable_mode_choices for scope {} chain {:?} -> {}",
            scope.0,
            chain.iter().map(|c| c.0).collect::<Vec<_>>(),
            c_term.0
        )
    };

    let mut verified_cables = BTreeSet::new();
    let (resolved_bandwidth, _) = crate::build::bandwidth::verify_stored(
        stored,
        &objectives,
        &mut verified_cables,
        &mut mode_at,
    )?;
    let has_constraint_artifact = stored.sources.iter().any(|s| s.kind == "constraint");
    crate::build::constraint_validation::verify_stored(
        stored,
        has_constraint_artifact,
        false,
        &resolved_bandwidth,
        &mut verified_cables,
        &mut mode_at,
    )?;
    Ok(())
}

#[cfg(all(test, feature = "verilog"))]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    #[test]
    fn verify_saved_constraints_requires_full_cell_run_and_all_contexts() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(
            root.join("devices.json"),
            json!({
                "format": "computwin.specifications.v1",
                "components": [
                    {
                        "id": "fx.srv.v1", "revision": "1", "kind": "computer",
                        "source": {"title": "srv", "reference": "fx", "revision": "1"},
                        "interfaces": {"u": {"direction": "inout", "granularity": "link",
                            "binding": {"kind": "fixed", "terminals": ["nic0"]}, "required": true}},
                        "terminals": [{"id": "nic0", "logical_index": 0, "modes": ["eth100", "eth200"], "connector": "LcDuplex"}],
                        "modes": [
                            {"id": "eth100", "protocol": "ethernet", "rate_bps": {"literal": 100_000_000_000u64}, "lanes": {"literal": 1}},
                            {"id": "eth200", "protocol": "ethernet", "rate_bps": {"literal": 200_000_000_000u64}, "lanes": {"literal": 1}}
                        ],
                        "facts": {}
                    },
                    {
                        "id": "fx.sw.v1", "revision": "1", "kind": "switch", "switch_tier": "leaf",
                        "source": {"title": "sw", "reference": "fx", "revision": "1"},
                        "interfaces": {"p": {"direction": "inout", "granularity": "link",
                            "binding": {"kind": "fixed", "terminals": ["p0", "p1"]}, "required": true}},
                        "terminals": [
                            {"id": "p0", "logical_index": 0, "modes": ["eth100", "eth200"], "connector": "LcDuplex"},
                            {"id": "p1", "logical_index": 1, "modes": ["eth100", "eth200"], "connector": "LcDuplex"}
                        ],
                        "modes": [
                            {"id": "eth100", "protocol": "ethernet", "rate_bps": {"literal": 100_000_000_000u64}, "lanes": {"literal": 1}},
                            {"id": "eth200", "protocol": "ethernet", "rate_bps": {"literal": 200_000_000_000u64}, "lanes": {"literal": 1}}
                        ],
                        "facts": {}
                    },
                    {
                        "id": "fx.cab.v1", "revision": "1", "kind": "cable",
                        "source": {"title": "cab", "reference": "fx", "revision": "1"},
                        "interfaces": {
                            "a": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["a"]}, "required": true},
                            "b": {"direction": "inout", "granularity": "link", "binding": {"kind": "fixed", "terminals": ["b"]}, "required": true}
                        },
                        "terminals": [
                            {"id": "a", "modes": ["eth100", "eth200"], "connector": "LcDuplex"},
                            {"id": "b", "modes": ["eth100", "eth200"], "connector": "LcDuplex"}
                        ],
                        "modes": [
                            {"id": "eth100", "protocol": "ethernet", "rate_bps": {"literal": 100_000_000_000u64}, "lanes": {"literal": 1}},
                            {"id": "eth200", "protocol": "ethernet", "rate_bps": {"literal": 200_000_000_000u64}, "lanes": {"literal": 1}}
                        ],
                        "cable": {"medium": "fiber", "positions": {"literal": 2}, "fiber_strands": {"literal": 2}},
                        "facts": {"length": {"value": {"literal": 1000}, "unit": "millimeters"}}
                    }
                ]
            })
            .to_string(),
        )
        .unwrap();
        fs::write(
            root.join("design.v"),
            r#"
(* blackbox, rt_spec = "fx.srv.v1" *) module srv(inout wire u); endmodule
(* blackbox, rt_spec = "fx.sw.v1" *) module sw(inout wire [1:0] p); endmodule
(* blackbox, rt_spec = "fx.cab.v1" *) module cab(inout wire a, b); endmodule
module pod;
    wire w_a, w_b;
    wire [1:0] sw_p;
    srv left(.u(w_a));
    srv right(.u(w_b));
    sw leaf(.p(sw_p));
    cab link_a(.a(w_a), .b(sw_p[0]));
    cab link_b(.a(w_b), .b(sw_p[1]));
endmodule
module wrap;
    pod p();
endmodule
module design;
    genvar i;
    generate for (i = 0; i < 2; i = i + 1) begin : pods
        pod p();
    end endgenerate
    wrap extra();
endmodule
"#,
        )
        .unwrap();
        fs::write(
            root.join("constraints.tcl"),
            r#"
current_block pod {
    set d [create_network_domain local]
    set_property RT_REACHABILITY_TERMINALS [concat [get_pins left/u] [get_pins right/u]] $d
    set_property RT_BANDWIDTH_DOWNLINKS [get_pins {leaf/p[0]}] [get_cells leaf]
    set_property RT_BANDWIDTH_UPLINKS [get_pins {leaf/p[1]}] [get_cells leaf]
    set_property RT_MAX_OVERSUBSCRIPTION {1 1} [get_cells leaf]
}
set_property RT_PREFERRED_MODE eth100 [get_nets {pods[0]/p/w_a}]
"#,
        )
        .unwrap();
        fs::write(
            root.join("design.json"),
            json!({
                "format": "computwin.design.v1",
                "top": "design",
                "sources": ["design.v"],
                "specifications": ["devices.json"],
                "constraints": ["constraints.tcl"],
                "objectives": ["RT_PREFERRED_MODE"]
            })
            .to_string(),
        )
        .unwrap();
        let archive = tempfile::tempdir().unwrap();
        let built = build_archive(
            &root.join("design.v"),
            archive.path(),
            fabric_model::optical::ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let sqlite = archive.path().join(MODEL_FILE);
        let db = open_sealed(&sqlite, &built.seal).unwrap();
        let genuine = load_primary(&db).unwrap();
        verify_saved_constraints(&genuine).unwrap();

        let root_term = i64::from(genuine.model.root.0);
        let raw_choices: String = db
            .query_row(
                "SELECT result FROM definition_assessment WHERE term=?1 AND name=?2",
                params![root_term, FACT],
                |r| r.get(0),
            )
            .unwrap();
        let orig: Choices = serde_json::from_str(&raw_choices).unwrap();
        let cells = genuine.model.cells_of(genuine.model.root);
        let pods1_cell = i64::try_from(
            cells
                .iter()
                .position(|c| c.name == "pods[1]/p")
                .expect("pods[1]/p cell"),
        )
        .unwrap();
        let extra_cell = i64::try_from(
            cells
                .iter()
                .position(|c| c.name == "extra")
                .expect("extra cell"),
        )
        .unwrap();
        assert!(
            orig.regions.len() >= 4,
            "expected regions for pods and extra"
        );

        // Tamper 1: drop (or shrink) coverage of pods[1]/p while leaving pods[0]/p intact.
        let shrunk_path = archive.path().join("shrunk.sqlite");
        fs::copy(&sqlite, &shrunk_path).unwrap();
        {
            let mut shrunk: Choices = serde_json::from_str(&raw_choices).unwrap();
            let before = shrunk.regions.len();
            shrunk.regions.retain(|r| {
                !r.path
                    .first()
                    .is_some_and(|(b, coef)| *b == pods1_cell && coef.iter().all(|&c| c == 0))
            });
            for r in &mut shrunk.regions {
                if let Some((b, coef)) = r.path.first() {
                    if let Some(axis) = coef.iter().position(|&c| c != 0) {
                        if *b <= pods1_cell
                            && *b + i64::try_from(r.axes[axis]).unwrap() > pods1_cell
                        {
                            r.axes[axis] = u64::try_from(pods1_cell - *b).unwrap();
                        }
                    }
                }
            }
            assert!(
                shrunk.regions.len() < before || orig.regions.iter().any(|r| r.axes.contains(&2))
            );
            let conn = Connection::open(&shrunk_path).unwrap();
            conn.execute(
                "UPDATE definition_assessment SET result=?1 WHERE term=?2 AND name=?3",
                params![serde_json::to_string(&shrunk).unwrap(), root_term, FACT],
            )
            .unwrap();
        }
        let shrunk_seal = seal(&shrunk_path).unwrap();
        let shrunk_db = open_sealed(&shrunk_path, &shrunk_seal).unwrap();
        let shrunk_stored = load_primary(&shrunk_db).unwrap();
        assert!(
            verify_saved_constraints(&shrunk_stored).is_err(),
            "partial coverage of multi-cell CellRun must fail verification"
        );

        // Tamper 2: drop all regions covering `extra` so one placement context has found_for_ctx == None.
        let missing_ctx_path = archive.path().join("missing_ctx.sqlite");
        fs::copy(&sqlite, &missing_ctx_path).unwrap();
        {
            let mut missing: Choices = serde_json::from_str(&raw_choices).unwrap();
            let before = missing.regions.len();
            missing
                .regions
                .retain(|r| !r.path.first().is_some_and(|(b, _)| *b == extra_cell));
            assert!(
                missing.regions.len() < before && !missing.regions.is_empty(),
                "expected to drop extra context region(s): before={before}, after={}",
                missing.regions.len()
            );
            let conn = Connection::open(&missing_ctx_path).unwrap();
            conn.execute(
                "UPDATE definition_assessment SET result=?1 WHERE term=?2 AND name=?3",
                params![serde_json::to_string(&missing).unwrap(), root_term, FACT],
            )
            .unwrap();
        }
        let missing_seal = seal(&missing_ctx_path).unwrap();
        let missing_db = open_sealed(&missing_ctx_path, &missing_seal).unwrap();
        let missing_stored = load_primary(&missing_db).unwrap();
        assert!(
            verify_saved_constraints(&missing_stored).is_err(),
            "missing cable_mode_choices for a placement context must fail verification"
        );
    }
}
