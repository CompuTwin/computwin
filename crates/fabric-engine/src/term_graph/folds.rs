//! The graph tables the folds of the build decide (RT-ARCH-1008), stored beside the tables
//! `derive` computes from the rows: they need the build context (the path interner and the
//! specifications), so a reader cannot recompute them and `validate --sources` holds them to a
//! rebuild.
//!
//! - `tg_link`, `tg_closed`: the closed-link classes of the design (`paths::Paths`: the paths that
//!   close in each term, per placement of the term), with the strands of each class. The strands
//!   of the closed links are the cable edges of the flat graph.
//! - `tg_site`: the numbering of the devices (sites) of each term: the first site of each cell.
//! - `tg_group`: the hub quotient of each term (`hop_runs::HopRuns`), relative to
//!   the term's sites. A term the skeleton does not model has none and says why in the term fact
//!   `hop_runs_unsupported`.
//!
//! Nothing here lists a placement: every table has one row set per term.
mod cable_mode_ranges;

use super::{TermGraphs, Val};
use crate::build::constraints::Whole;
use crate::build::hop_runs::Sites;
use crate::build::paths::{flat_of, PathSigs, Paths};
use crate::build::skeleton::strands_of;
use crate::build::BuildCx;
use anyhow::{Context, Result};
use fabric_model::normalized::TermKey;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

/// The flag of a terminal-end vertex: a terminal that is no port of a device or a panel, which a
/// cable ends on (a PDU outlet, a feed, a power inlet; RT-ARCH-959).
pub const TERMINAL_END: i64 = 8;

/// Terminal vertices belong to the effective term of a placement, so a variant can omit
/// a terminal present on the base. A chain still addresses each end by its cell path and pin.
fn add_terminal_ends(
    cx: &BuildCx<'_>,
    model: &fabric_model::normalized::Model,
    graph: &mut TermGraphs,
) -> Result<()> {
    let Some(ends) = crate::build::terminal_ends::terminal_end_contexts(cx)? else {
        return Ok(());
    };
    let mut next = super::internal::vertex_cursors(graph);
    for (&term, definition) in &model.terms {
        let base = definition.variant_of.unwrap_or(term);
        let Some(contexts) = ends.contexts(base) else {
            continue;
        };
        if definition.variant_of.is_some()
            && !crate::build::terminal_ends::has_end_contexts(model, base)
        {
            continue;
        }
        let ordinal = crate::build::terminal_ends::context_of_model_term(cx, model, term, base)?;
        let set = &contexts[ordinal].ends;
        let faces = cx.get::<crate::build::routes::Faces>(base)?;
        for (path, id) in set {
            if !path.is_empty() {
                continue;
            }
            let pin = faces
                .iter()
                .find(|(face, _)| face == id)
                .map(|(_, row)| row.pin)
                .with_context(|| format!("terminal end {id} is no terminal of its part"))?;
            push_terminal_end(graph, &mut next, i64::from(term.0), id, pin);
        }
    }
    Ok(())
}

pub(super) fn push_terminal_end(
    graph: &mut TermGraphs,
    next: &mut BTreeMap<i64, i64>,
    term: i64,
    id: &str,
    pin: u32,
) {
    let idx = next.entry(term).or_default();
    graph.push(
        "tg_vertex",
        vec![
            Val::Int(term),
            Val::Int(*idx),
            Val::text("terminal"),
            Val::Int(0),
            Val::Int(i64::from(pin)),
            Val::text(""),
            Val::Int(super::derive::TERMINAL | TERMINAL_END),
        ],
    );
    *idx += 1;
    graph.push(
        "tg_name",
        super::runs::name_row(term, id, "pin", i64::from(pin)),
    );
}

/// Build the physical local graphs used by the term ladder with the same rows as saved readers.
pub fn physical_graph(
    cx: &BuildCx<'_>,
    model: &fabric_model::normalized::Model,
) -> Result<super::local_graph::LocalGraphs> {
    let graph = folded_graph(cx, model)?;
    super::local_graph::LocalGraphs::from_physical_model(model, &graph)
}

pub(crate) fn physical_rows(
    cx: &BuildCx<'_>,
    model: &fabric_model::normalized::Model,
) -> Result<Vec<super::local_graph::TermRows>> {
    let graph = folded_graph(cx, model)?;
    super::local_graph::rows_from_model(model, &graph)
}

/// Decode both views from one fold. Authored logical incidence contributes to GraphIR
/// adjacency for partition checks, while route and failure consumers need the physical rows.
pub(crate) fn physical_rows_and_partition_rows(
    cx: &BuildCx<'_>,
    model: &fabric_model::normalized::Model,
) -> Result<(
    Vec<super::local_graph::TermRows>,
    Option<Vec<super::local_graph::TermRows>>,
)> {
    use fabric_model::normalized::Table;

    let graph = folded_graph(cx, model)?;
    let physical = super::local_graph::rows_from_model(model, &graph)?;
    let partition = model
        .present
        .contains(&Table::TopoLogicalLinks)
        .then(|| super::local_graph::rows_with_logical_incidence(model, &graph))
        .transpose()?;
    Ok((physical, partition))
}

/// Include the individually named logical incidences that GraphIR uses for cuts.
pub(crate) fn physical_rows_with_logical_cuts(
    cx: &BuildCx<'_>,
    model: &fabric_model::normalized::Model,
) -> Result<Vec<super::local_graph::TermRows>> {
    let graph = folded_graph(cx, model)?;
    super::local_graph::rows_with_logical_cut_names(model, &graph)
}

/// Decode the physical routes with the same GraphIR identities as a saved cut proof.
pub(crate) fn physical_rows_with_route_units(
    cx: &BuildCx<'_>,
    model: &fabric_model::normalized::Model,
) -> Result<Option<Vec<super::local_graph::TermRows>>> {
    let stored = folded_model(cx, model)?;
    let mut rows = super::local_graph::rows_from_model(model, &stored.graph)?;
    Ok(super::physical_cuts::restore_route_units(&stored, &mut rows)?.then_some(rows))
}

fn folded_graph(cx: &BuildCx<'_>, model: &fabric_model::normalized::Model) -> Result<TermGraphs> {
    Ok(folded_model(cx, model)?.graph)
}

/// One producer graph for consumers that read both direct incidence and route identities.
pub(crate) fn folded_model(
    cx: &BuildCx<'_>,
    model: &fabric_model::normalized::Model,
) -> Result<crate::model_store::StoredModel> {
    let mut stored = crate::model_store::StoredModel::new(model.clone())?;
    stored.bindings = crate::build::term_build::term_bindings(cx)?;
    let mut graph = super::derive(&stored)?;
    add_fold_tables(cx, model, &mut graph)?;
    stored.graph = graph;
    Ok(stored)
}

/// Add the fold tables of the design `cx` builds to `graph`.
pub fn add_fold_tables(
    cx: &BuildCx<'_>,
    model: &fabric_model::normalized::Model,
    graph: &mut TermGraphs,
) -> Result<()> {
    let clock = std::time::Instant::now();
    let lap = |what: &str| super::stage_mark(&format!("folds {what}"), clock);
    lap("start");
    let table = cx.get::<PathSigs>(Whole)?;
    let mut links: BTreeSet<u32> = BTreeSet::new();
    let mut closed: Vec<(i64, u32, i64)> = Vec::new();
    for term in cx.ids().keys() {
        let t = Val::Int(i64::from(term.0));
        let paths = cx.get::<Paths>(term)?;
        for (link, n) in &paths.closed {
            links.insert(*link);
            closed.push((i64::from(term.0), *link, i64::try_from(*n)?));
        }

        let sites = cx.get::<Sites>(term)?;
        for (first, cell) in &sites.order {
            let n = cx.get::<Sites>(cx.ids().child(term, crate::build::LocalCell(*cell)))?;
            graph.push(
                "tg_site",
                vec![
                    t.clone(),
                    Val::Int(i64::from(*cell)),
                    Val::Int(i64::from(*cell)),
                    Val::Int(*first as i64),
                    Val::Int(n.count as i64),
                ],
            );
        }
        // The hub quotient (`tg_class`, `tg_group`) is not stored: `HopRuns` holds one class per
        // hub-to-hub link (8.8M on the 2GW), an instance-shaped count, until C2path's classes are
        // structural runs.
    }
    lap("closed links and sites");
    add_terminal_ends(cx, model, graph)?;
    super::classes::add_vertex_classes(cx, model, graph)?;
    super::internal::add_internal_vertices(cx, model, graph)?;
    super::internal::add_internal_links(cx, model, graph)?;
    lap("terminal ends");
    // The service bindings of each internal class (`service_bindings` of the flat model,
    // RT-ARCH-1046), stored on the class's first term, relative to it: one fact per class.
    for term in cx.ids().keys() {
        let class = cx.internal_class(term);
        if cx.class_terms(class)[0] != term {
            continue;
        }
        if let Some(bindings) = crate::build::services::class_bindings(cx, class)? {
            let first = cx.class_terms(class)[0];
            graph.set_term_fact(
                i64::from(first.0),
                "service_bindings",
                crate::model_store::json_text(&serde_json::to_value(&bindings)?)?,
            );
        }
    }
    lap("service bindings");
    // The classes of closed links, ranked by their structure (the shape of the signature first,
    // then its numbers: the pins), never by the interned ids, which depend on thread scheduling.
    // Classes whose pins advance by constant steps are consecutive ranks and so are one run.
    type Key = (u32, Vec<(bool, u32)>, u32, Vec<i64>);
    let mut classes: BTreeMap<Key, (i64, Vec<u32>)> = BTreeMap::new();
    for link in links {
        let flat = flat_of(&table, &table.link_sig(link)).canonical();
        let strands = i64::from(strands_of(cx, &flat)?);
        let shape: Vec<(bool, u32)> = flat.steps.iter().map(|s| (s.cable, s.ty.0)).collect();
        let mut nums = vec![i64::from(flat.a.1)];
        for step in &flat.steps {
            nums.push(i64::from(step.pin_in));
            nums.push(i64::from(step.pin_out));
        }
        nums.push(i64::from(flat.b.1));
        classes
            .entry((flat.a.0 .0, shape, flat.b.0 .0, nums))
            .or_insert_with(|| (strands, Vec::new()))
            .1
            .push(link);
    }
    // Within one shape the classes are ordered by their numbers with the columns that take the
    // fewest distinct values first (the kind of a class before its position), so classes of one
    // family are consecutive and one family is one run. Deterministic: the order depends on the
    // classes only.
    type Group = Vec<(Vec<i64>, i64, Vec<u32>)>;
    let mut groups: BTreeMap<(u32, Vec<(bool, u32)>, u32), Group> = BTreeMap::new();
    for ((a_term, shape, b_term, nums), (strands, ids)) in classes {
        groups
            .entry((a_term, shape, b_term))
            .or_default()
            .push((nums, strands, ids));
    }
    let mut rank: BTreeMap<u32, i64> = BTreeMap::new();
    let mut items: Vec<(String, Vec<i64>)> = Vec::new();
    let mut strands_of_rank: Vec<i64> = Vec::new();
    for ((a_term, shape, b_term), mut group) in groups {
        let width = group[0].0.len();
        let mut columns: Vec<usize> = (0..width).collect();
        columns.sort_by_key(|c| {
            let distinct: BTreeSet<i64> = group.iter().map(|g| g.0[*c]).collect();
            (distinct.len(), *c)
        });
        group.sort_by_key(|g| columns.iter().map(|c| g.0[*c]).collect::<Vec<i64>>());
        for (nums, strands, ids) in group {
            let i = items.len() as i64;
            for id in ids {
                rank.insert(id, i);
            }
            items.push((
                serde_json::to_string(&json!([a_term, b_term, shape, strands]))?,
                nums,
            ));
            strands_of_rank.push(strands);
        }
    }
    for run in super::runs::pack_levels(&items) {
        let first = &items[run.first];
        let shape: serde_json::Value = serde_json::from_str(&first.0)?;
        graph.push(
            "tg_link",
            vec![
                Val::Int(run.first as i64),
                Val::Text(serde_json::to_string(&run.dims)?),
                Val::Text(serde_json::to_string(&shape.as_array().map(|a| &a[..3]))?),
                Val::Text(serde_json::to_string(&first.1)?),
                Val::Int(strands_of_rank[run.first]),
            ],
        );
    }
    // Per term the closed counts by class rank; two interned ids with one signature are one class,
    // their counts add.
    let mut per_term: BTreeMap<i64, BTreeMap<i64, i64>> = BTreeMap::new();
    for (term, id, n) in closed {
        let r = *rank.get(&id).context("a link of a fold table")?;
        *per_term.entry(term).or_default().entry(r).or_default() += n;
    }
    for (term, by_rank) in per_term {
        let pairs: Vec<(i64, i64)> = by_rank.into_iter().collect();
        for row in super::runs::pack_closed(term, &pairs) {
            graph.push("tg_closed", row);
        }
    }
    lap("link classes");
    Ok(())
}

/// The mode of every run of distinct cable cells of every term (`tg_cable_mode`), and of the
/// cables no closed path crosses (`tg_cable_free`) (RT-ARCH-1046). The closed families of the
/// stored model give the cable hops (`derive::closed_families_of`); the cells they cross are
/// disjoint runs (`cable_runs::cable_cell_runs`). Split a run where its cells take different
/// modes (`cable_modes::hop_modes`), and require the legs of the same cell to agree. The work
/// follows the pieces, never the number of links.
pub fn add_cable_modes(
    cx: &BuildCx<'_>,
    stored: &mut crate::model_store::StoredModel,
) -> Result<()> {
    let families = super::derive::compact_closed_families_of(stored)?;
    let paths = super::chains::CablePaths::new(families)?;
    add_cable_modes_of(cx, stored, &paths, None, None)
}

/// The declaration-local mode proof used both to retain only useful route
/// incidence and to emit mode rows. Its errors still belong to the mode fold.
pub(crate) struct LocalCableModePlan {
    groups: Vec<LocalCableModeGroup>,
    pub(super) types: BTreeSet<fabric_model::normalized::TermKey>,
}

struct LocalCableModeGroup {
    owner: fabric_model::normalized::TermKey,
    ty: fabric_model::normalized::TermKey,
    mode: String,
    rate: Option<u64>,
    slots: Vec<i64>,
}

impl LocalCableModePlan {
    pub(crate) fn prove(
        model: &fabric_model::normalized::Model,
        modes: &crate::build::bandwidth::LinkModes,
    ) -> Result<Self> {
        use fabric_model::normalized::{Table, TermKey};
        let mut by_owner: BTreeMap<(TermKey, TermKey), Vec<i64>> = BTreeMap::new();
        for (key, row) in &model.rows {
            if key.table != Table::Cables {
                continue;
            }
            let slot = row["cell"].as_u64().context("a cable row cell")?;
            let cell = model
                .cells_of(key.term)
                .get(usize::try_from(slot)?)
                .context("a cable row names an unknown cell")?;
            by_owner
                .entry((key.term, cell.child))
                .or_default()
                .push(i64::try_from(slot)?);
        }
        let mut plan = Self {
            groups: Vec::new(),
            types: BTreeSet::new(),
        };
        for ((owner, ty), mut slots) in by_owner {
            let Some((mode, rate)) = modes.single_mode(ty) else {
                continue;
            };
            plan.types.insert(ty);
            slots.sort_unstable();
            anyhow::ensure!(
                slots.windows(2).all(|p| p[0] != p[1]),
                "two cable rows name one cell of term {}",
                owner.0
            );
            plan.groups.push(LocalCableModeGroup {
                owner,
                ty,
                mode,
                rate,
                slots,
            });
        }
        Ok(plan)
    }

    fn write(
        &self,
        graph: &mut TermGraphs,
        paths: &super::chains::CablePaths,
    ) -> Result<BTreeMap<fabric_model::normalized::TermKey, usize>> {
        let mut next_run = BTreeMap::new();
        for LocalCableModeGroup {
            owner,
            ty,
            mode,
            rate,
            slots,
        } in &self.groups
        {
            // Route-dependent rows keep their existing run numbers in the same table.
            let next = next_run.entry(*owner).or_insert_with(|| {
                paths.compact.get(owner).map_or_else(
                    || paths.runs.get(owner).map_or(0, Vec::len),
                    |compact| compact.count,
                )
            });
            for run in fabric_model::affine::compress_table(slots) {
                graph.push(
                    "tg_cable_mode",
                    vec![
                        Val::Int(i64::from(owner.0)),
                        Val::Int(i64::try_from(*next)?),
                        Val::Int(i64::from(ty.0)),
                        Val::Text(mode.clone()),
                        rate.map_or(Val::Null, |r| Val::Int(r as i64)),
                        Val::Int(i64::try_from(run.n)?),
                        Val::Text(json!([[run.base, [run.step]]]).to_string()),
                    ],
                );
                *next += 1;
            }
        }
        Ok(next_run)
    }
}

#[derive(Clone)]
pub(crate) struct OverrideEntry {
    #[allow(dead_code)]
    pub(crate) orig_owner: fabric_model::normalized::TermKey,
    pub(crate) orig_is_root: bool,
    pub(crate) orig_owner_pl: u128,
    pub(crate) volume: u128,
    pub(crate) geom: fabric_model::affine::FamilyN,
    pub(crate) mode: String,
}

pub(crate) struct OverridePlan {
    pub(crate) by_owner: BTreeMap<fabric_model::normalized::TermKey, Vec<OverrideEntry>>,
    pub(crate) touched_by:
        BTreeMap<fabric_model::normalized::TermKey, BTreeSet<fabric_model::normalized::TermKey>>,
}

#[derive(Clone)]
pub(crate) struct AuthoredClauseEntry {
    pub(crate) author: fabric_model::normalized::TermKey,
    pub(crate) abs_target_least: String,
    pub(crate) rel_net_from_author: String,
    pub(crate) property: crate::build::passive_requirements::path_modes::PassiveClauseProperty,
    pub(crate) value: crate::build::passive_requirements::path_modes::PassiveClauseValue,
    pub(crate) geom: fabric_model::affine::FamilyN,
}

#[derive(Default)]
pub(crate) struct AuthoredClausePlan {
    pub(crate) by_owner: BTreeMap<fabric_model::normalized::TermKey, Vec<AuthoredClauseEntry>>,
    pub(crate) touched_by:
        BTreeMap<fabric_model::normalized::TermKey, BTreeSet<fabric_model::normalized::TermKey>>,
    pub(crate) objectives: Vec<String>,
    pub(crate) cable_types:
        BTreeMap<fabric_model::normalized::TermKey, crate::build::routes::CableTypeRow>,
}

pub(crate) fn authored_clause_plan_of(
    stored: &crate::model_store::StoredModel,
    objectives: &[String],
) -> Result<AuthoredClausePlan> {
    let capture = crate::build::scoped::evaluation_capture::Capture::read(stored)?;
    authored_clause_plan(stored, objectives, capture.as_ref())
}

pub(crate) fn authored_clause_plan(
    stored: &crate::model_store::StoredModel,
    objectives: &[String],
    capture: Option<&crate::build::scoped::evaluation_capture::Capture>,
) -> Result<AuthoredClausePlan> {
    use crate::build::constraint_validation::{
        model_least_path_by, model_parents, named_net_rel_set, resolve_model_chain,
    };
    use crate::build::passive_requirements::path_modes::{
        PassiveClauseProperty, PassiveClauseValue,
    };
    use crate::build::passive_requirements::selected_wire_ends;
    use crate::build::placement_runs::{first_placement, hop_of, CellRun as RunRange, Hop};
    use crate::build::routes::{CableTypeRow, ModelSource};
    use crate::build::scoped::evaluation_capture::Capture;
    use crate::build::scoped::net_bindings::{self, NamedNetAncestry};
    use crate::build::set_nodes::{NetExports, SetArena};
    use crate::build::wiring::{render_chain, terms_along, WireSource};
    use crate::build::LocalCell;
    use fabric_model::affine::{AffN, FamilyN};
    use fabric_model::normalized::{Table, TermKey};
    use fabric_verilog::constraints::{ConstraintProperty as P, ObjectKind};
    use fabric_verilog::specification::ComponentKind;
    use std::collections::HashSet;

    let mut plan = AuthoredClausePlan {
        objectives: objectives.to_vec(),
        ..Default::default()
    };
    let model = &stored.model;
    for (k, v) in &model.rows {
        if k.table == Table::CableTypes {
            plan.cable_types
                .insert(k.term, serde_json::from_value::<CableTypeRow>(v.clone())?);
        }
    }
    let Some(capture) = capture else {
        return Ok(plan);
    };
    let has_net_bindings = stored.graph.rows("term_fact").iter().any(|row| {
        matches!(
            row.as_slice(),
            [Val::Int(_), Val::Text(n), _] if n == net_bindings::FACT
        )
    });
    if !has_net_bindings {
        return Ok(plan);
    }

    let is_req = |p: P| {
        matches!(
            p,
            P::RequireRateBps | P::MinRateBps | P::RequireMode | P::MaxLengthMm | P::PreferredMode
        )
    };
    let mut clauses = Vec::new();
    for o in &capture.root_constraints().obligations {
        if o.kind == ObjectKind::Net && is_req(o.property) {
            clauses.push((vec![model.root], None, o.clone()));
        }
    }
    let mut scoped_entries = Vec::new();
    for (id, def, placements, obligations) in capture.block_scopes() {
        let relevant: Vec<_> = obligations
            .iter()
            .filter(|c| c.obligation.kind == ObjectKind::Net && is_req(c.obligation.property))
            .collect();
        if relevant.is_empty() {
            continue;
        }
        let authors = Capture::effective_authors(model, TermKey(id), def, placements)?;
        for entry in relevant {
            if !entry.value_sets.is_empty() {
                continue;
            }
            scoped_entries.push((entry.ordinal, authors.clone(), entry));
        }
    }
    scoped_entries.sort_by_key(|(ord, _, _)| *ord);
    for (_, authors, entry) in scoped_entries {
        clauses.push((authors, entry.target_set.clone(), entry.obligation.clone()));
    }
    if clauses.is_empty() {
        return Ok(plan);
    }

    let raw_source = ModelSource::new(model, model);
    let ancestry = NamedNetAncestry::from_rows(
        model,
        &raw_source,
        stored
            .graph
            .rows("term_fact")
            .iter()
            .filter_map(|row| match row.as_slice() {
                [Val::Int(t), Val::Text(n), Val::Text(v)] if n == NamedNetAncestry::FACT => {
                    Some((*t, v.as_str()))
                }
                _ => None,
            }),
    )?;
    let source = raw_source.with_named_net_ancestry(&ancestry);
    let wire_inventory = net_bindings::saved_wire_inventory(
        model,
        stored
            .graph
            .rows("term_fact")
            .iter()
            .filter_map(|row| match row.as_slice() {
                [Val::Int(t), Val::Text(n), Val::Text(v)] if n == net_bindings::FACT => {
                    Some((*t, v.as_str()))
                }
                _ => None,
            }),
    )?;
    let parents = model_parents(model);
    let mut arena = SetArena::new();
    let mut exports = NetExports::default();
    let mut wire_at = |term: TermKey, name: &str| Ok(wire_inventory.net_of(term, name));
    let join_str = |a: &str, b: &str| -> String {
        if a.is_empty() {
            b.to_owned()
        } else if b.is_empty() {
            a.to_owned()
        } else {
            format!("{a}/{b}")
        }
    };

    for (authors, target_set, obligation) in &clauses {
        let prop = PassiveClauseProperty::from_constraint(obligation.property);
        let val = PassiveClauseValue::from_constraint(obligation.property, &obligation.value);
        for &author in authors {
            let count = model.placement_counts.get(&author).copied().unwrap_or(0);
            if count == 0 {
                continue;
            }
            let author_least_pfx = if author == model.root {
                String::new()
            } else {
                model_least_path_by(model, author, str::cmp).unwrap_or_default()
            };
            let set = if let Some(set_ref) = target_set {
                let mut rebased = set_ref.clone();
                rebased.scope = author.0;
                let Some(rel) =
                    arena.add_ref(&wire_inventory.blocks, &rebased, 0, &wire_inventory.cells)?
                else {
                    continue;
                };
                rel
            } else {
                let Some((term, chain, tail)) =
                    resolve_model_chain(model, author, &obligation.target)
                else {
                    continue;
                };
                named_net_rel_set(&mut arena, term, &chain, &tail)
            };
            let located = match exports.relocate(&mut arena, &source, &set, &mut wire_at)? {
                Some(rel) => {
                    if obligation.property == P::PreferredMode {
                        set.clone()
                    } else {
                        rel
                    }
                }
                None => set.clone(),
            };
            let mut stack: Vec<(String, Vec<Hop>)> = vec![(located.digest.clone(), Vec::new())];
            let mut visited: HashSet<(String, Vec<Hop>)> = HashSet::new();
            while let Some((digest, hops)) = stack.pop() {
                if !visited.insert((digest.clone(), hops.clone())) {
                    continue;
                }
                let view = arena.view(&digest);
                let hops_pfx = if hops.is_empty() {
                    String::new()
                } else {
                    render_chain(
                        &source,
                        author,
                        &hops
                            .iter()
                            .map(|h| LocalCell(h.run.start))
                            .collect::<Vec<_>>(),
                    )
                };
                let mut record_entry =
                    |entry_owner: TermKey,
                     entry_hops: &[Hop],
                     leaf_chain: &[LocalCell],
                     rel_net_from_author: &str,
                     abs_target_least: &str| {
                        let point = FamilyN::new(
                            vec![],
                            leaf_chain
                                .iter()
                                .map(|c| AffN {
                                    base: i64::from(c.0),
                                    coef: vec![],
                                })
                                .collect(),
                        );
                        let geom = lift_geometry_with_ctx(&point, entry_hops);
                        plan.by_owner
                            .entry(entry_owner)
                            .or_default()
                            .push(AuthoredClauseEntry {
                                author,
                                abs_target_least: abs_target_least.to_owned(),
                                rel_net_from_author: rel_net_from_author.to_owned(),
                                property: prop,
                                value: val.clone(),
                                geom,
                            });
                        let owner_pl = model
                            .placement_counts
                            .get(&entry_owner)
                            .copied()
                            .unwrap_or(0);
                        if owner_pl > 0 {
                            let (eff_owner, eff_hops) =
                                if owner_pl == 1 && entry_owner != model.root {
                                    if let Some(base) = first_placement(&source, entry_owner) {
                                        let mut full_hops: Vec<Hop> =
                                            base.into_iter().map(|(p, c)| hop_of(p, c)).collect();
                                        full_hops.extend_from_slice(entry_hops);
                                        let full_geom = lift_geometry_with_ctx(&point, &full_hops);
                                        plan.by_owner.entry(model.root).or_default().push(
                                            AuthoredClauseEntry {
                                                author,
                                                abs_target_least: abs_target_least.to_owned(),
                                                rel_net_from_author: rel_net_from_author.to_owned(),
                                                property: prop,
                                                value: val.clone(),
                                                geom: full_geom,
                                            },
                                        );
                                        (model.root, full_hops)
                                    } else {
                                        (entry_owner, entry_hops.to_vec())
                                    }
                                } else {
                                    (entry_owner, entry_hops.to_vec())
                                };
                            let rep_chain: Vec<LocalCell> = eff_hops
                                .iter()
                                .map(|h| LocalCell(h.run.start))
                                .chain(leaf_chain.iter().copied())
                                .collect();
                            let eff_terms = terms_along(&source, eff_owner, &rep_chain);
                            let eff_owner_pl =
                                model.placement_counts.get(&eff_owner).copied().unwrap_or(0);
                            for k in 1..rep_chain.len() {
                                let sub_owner = eff_terms[k];
                                let sub_pl =
                                    model.placement_counts.get(&sub_owner).copied().unwrap_or(0);
                                if sub_pl != eff_owner_pl {
                                    plan.touched_by
                                        .entry(sub_owner)
                                        .or_default()
                                        .insert(eff_owner);
                                }
                            }
                        }
                    };

                let mut net_names: Vec<String> = view.tails.clone();
                for group in arena.wire_groups(&digest) {
                    net_names.push(group.first.clone());
                }
                for rel_net in net_names {
                    let Some((net_term, chain, tail)) =
                        resolve_model_chain(model, view.term, &rel_net)
                    else {
                        continue;
                    };
                    let coords: Vec<(crate::build::internal::LocalNet, u64)> = if let Some(coord) =
                        wire_at(net_term, &tail)?
                    {
                        vec![coord]
                    } else if !tail.contains('[') {
                        let bracket_pfx = format!("{tail}[");
                        let mut found = Vec::new();
                        if let Some(inv_term) = wire_inventory.blocks.terms.get(net_term.0 as usize)
                        {
                            for bus in &inv_term.nets {
                                if bus.path.starts_with(&bracket_pfx)
                                    && bus.path.ends_with(']')
                                    && bus.path[bracket_pfx.len()..bus.path.len() - 1]
                                        .parse::<i64>()
                                        .is_ok()
                                {
                                    if let Some(coord) = wire_at(net_term, &bus.path)? {
                                        found.push(coord);
                                    }
                                }
                            }
                        }
                        found
                    } else {
                        Vec::new()
                    };
                    if coords.is_empty() {
                        continue;
                    }
                    let raw_chain: Vec<LocalCell> = chain.iter().map(|&(_, c)| c).collect();
                    let rel_net_from_author = join_str(&hops_pfx, &rel_net);
                    let abs_target_least = join_str(&author_least_pfx, &rel_net_from_author);

                    for (net, offset) in coords {
                        let ends = selected_wire_ends(&source, view.term, &raw_chain, net, offset)?;
                        let mut bit_cables = false;
                        for end in ends.into_iter().filter(|e| e.kind == ComponentKind::Cable) {
                            bit_cables = true;
                            record_entry(
                                author,
                                &hops,
                                &end.leaf.chain,
                                &rel_net_from_author,
                                &abs_target_least,
                            );
                        }
                        if !bit_cables && net_term != model.root {
                            let mut open =
                                vec![(net_term, net, offset, hops.len(), raw_chain.len())];
                            let mut seen = HashSet::from([(net_term, net, offset)]);
                            while let Some((t, n, off, hops_depth, raw_depth)) = open.pop() {
                                let (pinned_step, next_hops_depth, next_raw_depth) = if raw_depth
                                    > 0
                                {
                                    // `chain[raw_depth - 1]` sits inside `view.term..net_term`.
                                    let (p, c) = chain[raw_depth - 1];
                                    (Some((p, c.0, c.0 + 1)), hops_depth, raw_depth - 1)
                                } else if hops_depth > 0 {
                                    let h = hops[hops_depth - 1];
                                    (Some((h.parent, h.run.start, h.run.end)), hops_depth - 1, 0)
                                } else {
                                    (None, 0, 0)
                                };
                                for (parent, cells) in
                                    parents.get(t.0 as usize).into_iter().flatten()
                                {
                                    for &cell in cells {
                                        if let Some((pin_p, lo, hi)) = pinned_step {
                                            if *parent != pin_p || cell.0 < lo || cell.0 >= hi {
                                                continue;
                                            }
                                        }
                                        if let Some((above, bit)) =
                                            source.named_net_above(*parent, cell, n, off)?
                                        {
                                            if !seen.insert((*parent, above, bit)) {
                                                continue;
                                            }
                                            let p_ends = selected_wire_ends(
                                                &source,
                                                *parent,
                                                &[],
                                                above,
                                                bit,
                                            )?;
                                            let (entry_owner, entry_hops): (TermKey, &[Hop]) =
                                                if next_raw_depth == 0 && next_hops_depth == 0 {
                                                    (*parent, &[])
                                                } else if next_raw_depth == 0 {
                                                    (author, &hops[..next_hops_depth])
                                                } else {
                                                    (author, &hops)
                                                };
                                            for end in p_ends
                                                .into_iter()
                                                .filter(|e| e.kind == ComponentKind::Cable)
                                            {
                                                record_entry(
                                                    entry_owner,
                                                    entry_hops,
                                                    &end.leaf.chain,
                                                    &rel_net_from_author,
                                                    &abs_target_least,
                                                );
                                            }
                                            if *parent != model.root {
                                                open.push((
                                                    *parent,
                                                    above,
                                                    bit,
                                                    next_hops_depth,
                                                    next_raw_depth,
                                                ));
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                for (run, below) in &view.runs {
                    let mut next_hops = hops.clone();
                    next_hops.push(Hop {
                        parent: view.term,
                        run: RunRange {
                            start: run.start,
                            end: run.end,
                        },
                    });
                    stack.push((below.clone(), next_hops));
                }
            }
        }
    }
    Ok(plan)
}

pub(crate) fn override_plan_of(
    model: &fabric_model::normalized::Model,
    resolved: Option<&crate::build::path_classes::ResolvedLinkModes>,
) -> OverridePlan {
    use crate::build::routes::ModelSource;
    use crate::build::wiring::terms_along;
    use fabric_model::affine::{AffN, FamilyN};
    let mut plan = OverridePlan {
        by_owner: BTreeMap::new(),
        touched_by: BTreeMap::new(),
    };
    let Some(resolved) = resolved else {
        return plan;
    };
    let source = ModelSource::new(model, model);
    let point_geom = |chain: &[crate::build::LocalCell]| -> FamilyN {
        FamilyN::new(
            vec![],
            chain
                .iter()
                .map(|c| AffN {
                    base: i64::from(c.0),
                    coef: vec![],
                })
                .collect(),
        )
    };
    let mut entries: Vec<(
        &(
            fabric_model::normalized::TermKey,
            Vec<crate::build::LocalCell>,
        ),
        &String,
    )> = resolved.cable_overrides.iter().collect();
    entries.sort_by_key(|((ov_owner, ov_chain), _)| {
        let owner_pl = model.placement_counts.get(ov_owner).copied().unwrap_or(0);
        (
            *ov_owner == model.root,
            std::cmp::Reverse(owner_pl),
            ov_chain.len(),
        )
    });

    for ((ov_owner, ov_chain), ov_mode) in entries {
        let terms = terms_along(&source, *ov_owner, ov_chain);
        let owner_placements = model.placement_counts.get(ov_owner).copied().unwrap_or(0);
        let orig_is_root = *ov_owner == model.root;
        for k in 0..ov_chain.len() {
            let sub_owner = terms[k];
            let sub_placements = model.placement_counts.get(&sub_owner).copied().unwrap_or(0);
            if k == 0 || (owner_placements > 0 && sub_placements == owner_placements) {
                plan.by_owner
                    .entry(sub_owner)
                    .or_default()
                    .push(OverrideEntry {
                        orig_owner: *ov_owner,
                        orig_is_root,
                        orig_owner_pl: owner_placements,
                        volume: 1,
                        geom: point_geom(&ov_chain[k..]),
                        mode: ov_mode.clone(),
                    });
            }
        }
        if owner_placements > 0 {
            let (eff_owner, eff_chain) = if owner_placements == 1 && *ov_owner != model.root {
                let Some(base) = crate::build::placement_runs::first_placement(&source, *ov_owner)
                else {
                    continue;
                };
                let mut full: Vec<crate::build::LocalCell> =
                    base.into_iter().map(|(_, c)| c).collect();
                full.extend_from_slice(ov_chain);
                plan.by_owner
                    .entry(model.root)
                    .or_default()
                    .push(OverrideEntry {
                        orig_owner: *ov_owner,
                        orig_is_root: true,
                        orig_owner_pl: 1,
                        volume: 1,
                        geom: point_geom(&full),
                        mode: ov_mode.clone(),
                    });
                (model.root, full)
            } else {
                (*ov_owner, ov_chain.clone())
            };
            let eff_terms = terms_along(&source, eff_owner, &eff_chain);
            let eff_owner_pl = model.placement_counts.get(&eff_owner).copied().unwrap_or(0);
            for k in 1..eff_chain.len() {
                let sub_owner = eff_terms[k];
                let sub_pl = model.placement_counts.get(&sub_owner).copied().unwrap_or(0);
                if sub_pl != eff_owner_pl {
                    plan.touched_by
                        .entry(sub_owner)
                        .or_default()
                        .insert(eff_owner);
                }
            }
        }
    }

    for (ov_owner, hop_list) in &resolved.hop_cable_overrides {
        let owner_placements = model.placement_counts.get(ov_owner).copied().unwrap_or(0);
        let orig_is_root = *ov_owner == model.root;
        for (ov_hops, ov_suffix, ov_mode) in hop_list {
            let base_pt = point_geom(ov_suffix);
            let geom = lift_geometry_with_ctx(&base_pt, ov_hops);
            let vol: u128 = geom.dim.iter().map(|d| u128::from(*d)).product();
            plan.by_owner
                .entry(*ov_owner)
                .or_default()
                .push(OverrideEntry {
                    orig_owner: *ov_owner,
                    orig_is_root,
                    orig_owner_pl: owner_placements,
                    volume: vol,
                    geom,
                    mode: ov_mode.clone(),
                });
            if owner_placements > 0 {
                let (eff_owner, eff_hops) = if owner_placements == 1 && *ov_owner != model.root {
                    let Some(base) =
                        crate::build::placement_runs::first_placement(&source, *ov_owner)
                    else {
                        continue;
                    };
                    let mut full_hops: Vec<crate::build::placement_runs::Hop> = base
                        .into_iter()
                        .map(|(p, c)| crate::build::placement_runs::hop_of(p, c))
                        .collect();
                    full_hops.extend_from_slice(ov_hops);
                    let full_geom = lift_geometry_with_ctx(&base_pt, &full_hops);
                    plan.by_owner
                        .entry(model.root)
                        .or_default()
                        .push(OverrideEntry {
                            orig_owner: *ov_owner,
                            orig_is_root: true,
                            orig_owner_pl: 1,
                            volume: vol,
                            geom: full_geom,
                            mode: ov_mode.clone(),
                        });
                    (model.root, full_hops)
                } else {
                    (*ov_owner, ov_hops.clone())
                };
                let rep_chain: Vec<crate::build::LocalCell> = eff_hops
                    .iter()
                    .map(|h| crate::build::LocalCell(h.run.start))
                    .chain(ov_suffix.iter().copied())
                    .collect();
                let eff_terms = terms_along(&source, eff_owner, &rep_chain);
                let eff_owner_pl = model.placement_counts.get(&eff_owner).copied().unwrap_or(0);
                for k in 1..rep_chain.len() {
                    let sub_owner = eff_terms[k];
                    let sub_pl = model.placement_counts.get(&sub_owner).copied().unwrap_or(0);
                    if sub_pl != eff_owner_pl {
                        plan.touched_by
                            .entry(sub_owner)
                            .or_default()
                            .insert(eff_owner);
                    }
                }
            }
        }
    }
    plan
}

pub(crate) fn lift_geometry_with_ctx(
    geom: &fabric_model::affine::FamilyN,
    ctx: &[crate::build::placement_runs::Hop],
) -> fabric_model::affine::FamilyN {
    use fabric_model::affine::{AffN, FamilyN};
    let mut ctx_dim = Vec::new();
    let mut hop_axis = Vec::with_capacity(ctx.len());
    for hop in ctx {
        if hop.run.len() > 1 {
            hop_axis.push(Some(ctx_dim.len()));
            ctx_dim.push(u64::try_from(hop.run.len()).unwrap_or(0));
        } else {
            hop_axis.push(None);
        }
    }
    let ctx_axes = ctx_dim.len();
    let mut dim = ctx_dim;
    dim.extend_from_slice(&geom.dim);
    let total_axes = dim.len();
    let mut cols = Vec::with_capacity(ctx.len() + geom.cols.len());
    for (hi, hop) in ctx.iter().enumerate() {
        let mut coef = vec![0i64; total_axes];
        if let Some(a) = hop_axis[hi] {
            coef[a] = 1;
        }
        cols.push(AffN {
            base: i64::from(hop.run.start),
            coef,
        });
    }
    for c in &geom.cols {
        let mut coef = vec![0i64; ctx_axes];
        coef.extend_from_slice(&c.coef);
        cols.push(AffN { base: c.base, coef });
    }
    FamilyN::new(dim, cols)
}

fn override_entries_for<'a>(
    plan: &OverridePlan,
    _model: &fabric_model::normalized::Model,
    source: &crate::build::routes::ModelSource<'_>,
    owner: fabric_model::normalized::TermKey,
    cols_len: usize,
    cache: &'a mut std::collections::HashMap<
        (fabric_model::normalized::TermKey, usize),
        Vec<(fabric_model::affine::FamilyN, String)>,
    >,
) -> &'a [(fabric_model::affine::FamilyN, String)] {
    use crate::build::placement_runs::contexts_from;
    cache.entry((owner, cols_len)).or_insert_with(|| {
        let mut collected: Vec<(bool, u128, u128, fabric_model::affine::FamilyN, String)> =
            Vec::new();
        if let Some(entries) = plan.by_owner.get(&owner) {
            for e in entries {
                if e.geom.cols.len() == cols_len {
                    collected.push((
                        !e.orig_is_root,
                        e.orig_owner_pl,
                        e.volume,
                        e.geom.clone(),
                        e.mode.clone(),
                    ));
                }
            }
        }
        for (&desc_owner, entries) in &plan.by_owner {
            if desc_owner == owner {
                continue;
            }
            if !entries.iter().any(|e| e.geom.cols.len() < cols_len) {
                continue;
            }
            for ctx in contexts_from(source, owner, desc_owner) {
                for e in entries {
                    if ctx.len() + e.geom.cols.len() == cols_len {
                        let lifted = lift_geometry_with_ctx(&e.geom, &ctx);
                        collected.push((
                            !e.orig_is_root,
                            e.orig_owner_pl,
                            e.volume,
                            lifted,
                            e.mode.clone(),
                        ));
                    }
                }
            }
        }
        collected.sort_by(|a, b| (a.0, a.1, a.2, &a.4).cmp(&(b.0, b.1, b.2, &b.4)));
        collected
            .into_iter()
            .map(|(_, _, _, g, m)| (g, m))
            .collect()
    })
}

fn authored_entries_for<'a>(
    plan: &AuthoredClausePlan,
    source: &crate::build::routes::ModelSource<'_>,
    owner: fabric_model::normalized::TermKey,
    cols_len: usize,
    cache: &'a mut std::collections::HashMap<
        (fabric_model::normalized::TermKey, usize),
        Vec<AuthoredClauseEntry>,
    >,
) -> &'a [AuthoredClauseEntry] {
    use crate::build::placement_runs::contexts_from;
    cache.entry((owner, cols_len)).or_insert_with(|| {
        let mut collected = Vec::new();
        if let Some(entries) = plan.by_owner.get(&owner) {
            for e in entries {
                if e.geom.cols.len() == cols_len {
                    collected.push(e.clone());
                }
            }
        }
        for (&desc_owner, entries) in &plan.by_owner {
            if desc_owner == owner {
                continue;
            }
            if !entries.iter().any(|e| e.geom.cols.len() < cols_len) {
                continue;
            }
            for ctx in contexts_from(source, owner, desc_owner) {
                for e in entries {
                    if ctx.len() + e.geom.cols.len() == cols_len {
                        let mut lifted = e.clone();
                        lifted.geom = lift_geometry_with_ctx(&e.geom, &ctx);
                        collected.push(lifted);
                    }
                }
            }
        }
        collected
    })
}

pub(crate) fn chain_matches_geom(
    geom: &fabric_model::affine::FamilyN,
    chain: &[crate::build::LocalCell],
) -> bool {
    use fabric_model::affine::{join_runs_n, AffN, FamilyN};
    if geom.cols.len() != chain.len() || geom.dim.contains(&0) {
        return false;
    }
    let pt = FamilyN::new(
        vec![],
        chain
            .iter()
            .map(|c| AffN {
                base: i64::from(c.0),
                coef: vec![],
            })
            .collect(),
    );
    join_runs_n(&[pt], std::slice::from_ref(geom)).is_ok_and(|hits| !hits.is_empty())
}

pub(crate) fn link_clauses_for_cables(
    plan: &AuthoredClausePlan,
    model: &fabric_model::normalized::Model,
    source: &crate::build::routes::ModelSource<'_>,
    link_cables: &[(
        fabric_model::normalized::TermKey,
        Vec<crate::build::LocalCell>,
    )],
    cache: &mut std::collections::HashMap<
        (fabric_model::normalized::TermKey, usize),
        Vec<AuthoredClauseEntry>,
    >,
) -> Vec<crate::build::passive_requirements::path_modes::PassiveNetClause> {
    use crate::build::passive_requirements::path_modes::PassiveNetClause;
    use crate::build::wiring::{render_chain, terms_along};
    if plan.by_owner.is_empty() || link_cables.is_empty() {
        return Vec::new();
    }
    let join_str = |a: &str, b: &str| -> String {
        if a.is_empty() {
            b.to_owned()
        } else if b.is_empty() {
            a.to_owned()
        } else {
            format!("{a}/{b}")
        }
    };
    // Collect `(abs_target, property, value, cable_index)` across all cables in the link.
    let mut raw: Vec<(
        String,
        crate::build::passive_requirements::path_modes::PassiveClauseProperty,
        crate::build::passive_requirements::path_modes::PassiveClauseValue,
        usize,
    )> = Vec::new();
    for (ci, (scope, chain)) in link_cables.iter().enumerate() {
        let entries = authored_entries_for(plan, source, *scope, chain.len(), cache);
        for e in entries {
            if chain_matches_geom(&e.geom, chain) {
                let abs_target = if *scope == model.root && e.author != model.root {
                    let terms = terms_along(source, *scope, chain);
                    if let Some(pos) = terms.iter().position(|&t| t == e.author) {
                        let pfx = render_chain(source, *scope, &chain[..pos]);
                        join_str(&pfx, &e.rel_net_from_author)
                    } else {
                        e.abs_target_least.clone()
                    }
                } else {
                    e.abs_target_least.clone()
                };
                raw.push((abs_target, e.property, e.value.clone(), ci));
            }
        }
    }
    if raw.is_empty() {
        return Vec::new();
    }
    let ranked_targets: BTreeSet<String> = raw.iter().map(|(t, _, _, _)| t.clone()).collect();
    let rank_map: std::collections::HashMap<String, usize> = ranked_targets
        .into_iter()
        .enumerate()
        .map(|(i, s)| (s, i))
        .collect();
    let mut grouped: BTreeMap<
        (
            usize,
            crate::build::passive_requirements::path_modes::PassiveClauseProperty,
            crate::build::passive_requirements::path_modes::PassiveClauseValue,
        ),
        Vec<usize>,
    > = BTreeMap::new();
    for (abs_target, prop, val, ci) in raw {
        grouped
            .entry((rank_map[&abs_target], prop, val))
            .or_default()
            .push(ci);
    }
    grouped
        .into_iter()
        .map(|((target_rank, property, value), mut cable_indices)| {
            cable_indices.sort_unstable();
            cable_indices.dedup();
            PassiveNetClause {
                target_rank,
                property,
                value,
                cable_indices,
            }
        })
        .collect()
}

fn strided_box_from_match(
    m: &fabric_model::affine::MatchD,
    d: usize,
) -> Option<fabric_model::affine::StridedBox> {
    use fabric_model::affine::StridedBox;
    if m.count.iter().all(|&c| c == 1) {
        return Some(StridedBox {
            origin: m.start[..d].to_vec(),
            stride: vec![1; d],
            count: vec![1; d],
        });
    }
    let mut used_y = vec![false; m.count.len()];
    let mut origin = m.start[..d].to_vec();
    let mut stride = vec![1u64; d];
    let mut count = vec![1u64; d];
    for ax in 0..d {
        let mut found = None;
        for (y, &cnt) in m.count.iter().enumerate() {
            if cnt <= 1 {
                continue;
            }
            let c = m.coef[ax][y];
            if c != 0 {
                if found.is_some() || used_y[y] {
                    return None;
                }
                found = Some((y, c, cnt));
                used_y[y] = true;
            }
        }
        if let Some((_, st, cnt)) = found {
            if st > 0 {
                stride[ax] = st as u64;
                count[ax] = cnt;
            } else {
                let min_coord = (m.start[ax] as i128) + (st as i128) * (cnt as i128 - 1);
                origin[ax] = u64::try_from(min_coord).ok()?;
                stride[ax] = u64::try_from(-(st as i128)).ok()?;
                count[ax] = cnt;
            }
        }
    }
    Some(StridedBox {
        origin,
        stride,
        count,
    })
}

fn intersect_strided_box(
    sbox: &fabric_model::affine::StridedBox,
    hit: &fabric_model::affine::StridedBox,
    d: usize,
) -> Option<fabric_model::affine::StridedBox> {
    use fabric_model::affine::StridedBox;
    fn egcd(a: i128, b: i128) -> (i128, i128, i128) {
        if b == 0 {
            (a, 1, 0)
        } else {
            let (g, x, y) = egcd(b, a % b);
            (g, y, x - (a / b) * y)
        }
    }
    let intersect_axis =
        |o1: u64, st1: u64, c1: u64, o2: u64, st2: u64, c2: u64| -> Option<(u64, u64, u64)> {
            if c1 == 0 || c2 == 0 {
                return None;
            }
            if c1 == 1 {
                if o1 >= o2 && (o1 - o2) % st2 == 0 && (o1 - o2) / st2 < c2 {
                    return Some((0, 1, 1));
                }
                return None;
            }
            if c2 == 1 {
                if o2 >= o1 && (o2 - o1) % st1 == 0 && (o2 - o1) / st1 < c1 {
                    return Some(((o2 - o1) / st1, 1, 1));
                }
                return None;
            }
            let (o1i, st1i, c1i) = (o1 as i128, st1 as i128, c1 as i128);
            let (o2i, st2i, c2i) = (o2 as i128, st2 as i128, c2 as i128);
            let (g, x, _) = egcd(st1i, st2i);
            let diff = o2i - o1i;
            if diff % g != 0 {
                return None;
            }
            let m1 = st2i / g;
            let k0 = ((diff / g) * x).rem_euclid(m1);
            let first_val = o1i + st1i * k0;
            let step_val = st1i * m1;
            let min_val = o1i.max(o2i);
            let max_val = (o1i + st1i * (c1i - 1)).min(o2i + st2i * (c2i - 1));
            if min_val > max_val {
                return None;
            }
            let shift = if first_val < min_val {
                (min_val - first_val + step_val - 1) / step_val
            } else {
                0
            };
            let start_val = first_val + shift * step_val;
            if start_val > max_val {
                return None;
            }
            let local_o = u64::try_from((start_val - o1i) / st1i).ok()?;
            let local_st = u64::try_from(m1).ok()?;
            let local_c = u64::try_from((max_val - start_val) / step_val + 1).ok()?;
            Some((local_o, local_st, local_c))
        };
    let mut local_o = Vec::with_capacity(d);
    let mut local_st = Vec::with_capacity(d);
    let mut local_c = Vec::with_capacity(d);
    for a in 0..d {
        let (o, st, c) = intersect_axis(
            sbox.origin[a],
            sbox.stride[a],
            sbox.count[a],
            hit.origin[a],
            hit.stride[a],
            hit.count[a],
        )?;
        local_o.push(o);
        local_st.push(st);
        local_c.push(c);
    }
    Some(StridedBox {
        origin: local_o,
        stride: local_st,
        count: local_c,
    })
}

fn over_collapsed_col(
    col: &fabric_model::affine::AffN,
    s: &fabric_model::affine::StridedBox,
) -> Result<fabric_model::affine::AffN> {
    use fabric_model::affine::AffN;
    let base = col.at(&s.origin).map_err(|e| anyhow::anyhow!("{e}"))?;
    let mut coef = Vec::with_capacity(s.count.len());
    for a in 0..s.count.len() {
        coef.push(if s.count[a] == 1 {
            0
        } else {
            col.coef[a]
                .checked_mul(i64::try_from(s.stride[a])?)
                .context("override stride overflow")?
        });
    }
    Ok(AffN { base, coef })
}

#[allow(clippy::too_many_arguments)]
fn apply_authored_clauses_at(
    model: &fabric_model::normalized::Model,
    source: &crate::build::routes::ModelSource<'_>,
    classifier: &crate::build::path_classes::Classifier<'_, '_>,
    owner: fabric_model::normalized::TermKey,
    ty: fabric_model::normalized::TermKey,
    geometry: fabric_model::affine::FamilyN,
    base_mode: String,
    base_rate: Option<u64>,
    plan: &AuthoredClausePlan,
    cache: &mut std::collections::HashMap<
        (fabric_model::normalized::TermKey, usize),
        Vec<AuthoredClauseEntry>,
    >,
) -> Result<Vec<(fabric_model::affine::FamilyN, (String, Option<u64>))>> {
    use fabric_model::affine::{join_runs_n, subtract_strided, AffN, FamilyN, JoinedN, StridedBox};
    if plan.by_owner.is_empty() || geometry.dim.contains(&0) {
        return Ok(vec![(geometry, (base_mode, base_rate))]);
    }
    let mut entries =
        authored_entries_for(plan, source, owner, geometry.cols.len(), cache).to_vec();
    if geometry.dim.iter().any(|&d| d > 1) && !plan.by_owner.is_empty() {
        let chain0: Vec<crate::build::LocalCell> = geometry
            .cols
            .iter()
            .map(|c| crate::build::LocalCell(u32::try_from(c.base).unwrap_or(0)))
            .collect();
        if let Some((_, link_cables, _)) = crate::build::path_classes::closed_link_crossing_cable(
            source,
            &plan.cable_types,
            owner,
            &chain0,
            ty,
        )? {
            if link_cables.len() >= 2 {
                let geom_suffix_const = |common: usize| -> bool {
                    geometry.cols[common..]
                        .iter()
                        .all(|c| c.coef.iter().all(|&v| v == 0))
                };
                let project_sibling = |oe: &AuthoredClauseEntry,
                                       prefix_cols: &[AffN],
                                       oe_dim: &[u64],
                                       common: usize,
                                       suffix_cols: &[AffN],
                                       other_chain: &[crate::build::LocalCell]|
                 -> Option<AuthoredClauseEntry> {
                    let suffix_const = suffix_cols
                        .iter()
                        .zip(&other_chain[common..])
                        .all(|(c, lc)| c.coef.iter().all(|&v| v == 0) && c.base == i64::from(lc.0));
                    if !suffix_const {
                        return None;
                    }
                    let (dim, cols) = if geom_suffix_const(common) {
                        let mut cols = prefix_cols.to_vec();
                        for c in &geometry.cols[common..] {
                            cols.push(AffN {
                                base: c.base,
                                coef: vec![0; oe_dim.len()],
                            });
                        }
                        (oe_dim.to_vec(), cols)
                    } else {
                        let mut dim = oe_dim.to_vec();
                        dim.extend_from_slice(&geometry.dim);
                        let mut cols = Vec::with_capacity(geometry.cols.len());
                        for c in prefix_cols {
                            let mut coef = c.coef.clone();
                            coef.extend(std::iter::repeat_n(0, geometry.dim.len()));
                            cols.push(AffN { base: c.base, coef });
                        }
                        for c in &geometry.cols[common..] {
                            let mut coef = vec![0; oe_dim.len()];
                            coef.extend_from_slice(&c.coef);
                            cols.push(AffN { base: c.base, coef });
                        }
                        (dim, cols)
                    };
                    let mut proj = oe.clone();
                    proj.geom = FamilyN::new(dim, cols);
                    Some(proj)
                };
                for &(other_owner, ref other_chain) in &link_cables {
                    if *other_chain == chain0 {
                        continue;
                    }
                    let common = chain0
                        .iter()
                        .zip(other_chain.iter())
                        .take_while(|(a, b)| a == b)
                        .count();
                    if common == 0 {
                        continue;
                    }
                    let other_entries =
                        authored_entries_for(plan, source, other_owner, other_chain.len(), cache)
                            .to_vec();
                    for oe in &other_entries {
                        if let Some(proj) = project_sibling(
                            oe,
                            &oe.geom.cols[..common],
                            &oe.geom.dim,
                            common,
                            &oe.geom.cols[common..],
                            other_chain,
                        ) {
                            entries.push(proj);
                        }
                    }
                    if other_owner != model.root
                        && model.placement_counts.get(&other_owner) == Some(&1)
                    {
                        if let Some(base) =
                            crate::build::placement_runs::first_placement(source, other_owner)
                        {
                            let b = base.len();
                            let root_entries = authored_entries_for(
                                plan,
                                source,
                                model.root,
                                b + other_chain.len(),
                                cache,
                            )
                            .to_vec();
                            for oe in &root_entries {
                                let base_matches =
                                    oe.geom.cols[..b].iter().zip(&base).all(|(c, (_, lc))| {
                                        c.coef.iter().all(|&v| v == 0) && c.base == i64::from(lc.0)
                                    });
                                if !base_matches {
                                    continue;
                                }
                                if let Some(proj) = project_sibling(
                                    oe,
                                    &oe.geom.cols[b..b + common],
                                    &oe.geom.dim,
                                    common,
                                    &oe.geom.cols[b + common..],
                                    other_chain,
                                ) {
                                    entries.push(proj);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let mut pieces: Vec<(FamilyN, bool)> = vec![(geometry, false)];
    for entry in &entries {
        let mut next_pieces: Vec<(FamilyN, bool)> = Vec::with_capacity(pieces.len());
        for (p_geom, p_hit) in pieces {
            if p_geom.dim.contains(&0) {
                continue;
            }
            let hits = join_runs_n(
                std::slice::from_ref(&p_geom),
                std::slice::from_ref(&entry.geom),
            )
            .map_err(|e| anyhow::anyhow!("{e}"))?;
            if hits.is_empty() {
                next_pieces.push((p_geom, p_hit));
                continue;
            }
            let d = p_geom.dim.len();
            if d == 0 {
                next_pieces.push((p_geom, true));
                continue;
            }
            let mut rest = vec![StridedBox {
                origin: vec![0; d],
                stride: vec![1; d],
                count: p_geom.dim.clone(),
            }];
            let mut apply_box = |hit_box: &StridedBox| -> Result<()> {
                let mut next_rest = Vec::new();
                for sbox in rest.drain(..) {
                    let Some(local_hit) = intersect_strided_box(&sbox, hit_box, d) else {
                        next_rest.push(sbox);
                        continue;
                    };
                    let emit_box = StridedBox {
                        origin: (0..d)
                            .map(|a| sbox.origin[a] + sbox.stride[a] * local_hit.origin[a])
                            .collect(),
                        stride: (0..d)
                            .map(|a| sbox.stride[a] * local_hit.stride[a])
                            .collect(),
                        count: local_hit.count.clone(),
                    };
                    let cols = p_geom
                        .cols
                        .iter()
                        .map(|c| over_collapsed_col(c, &emit_box))
                        .collect::<Result<Vec<_>>>()?;
                    next_pieces.push((FamilyN::new(emit_box.count, cols), true));
                    for sub in subtract_strided(&sbox.count, &local_hit)
                        .map_err(|e| anyhow::anyhow!("{e}"))?
                    {
                        next_rest.push(StridedBox {
                            origin: (0..d)
                                .map(|a| sbox.origin[a] + sbox.stride[a] * sub.origin[a])
                                .collect(),
                            stride: (0..d).map(|a| sbox.stride[a] * sub.stride[a]).collect(),
                            count: sub.count,
                        });
                    }
                }
                rest = next_rest;
                Ok(())
            };
            for JoinedN { m, .. } in hits {
                if let Some(hit_box) = strided_box_from_match(&m, d) {
                    apply_box(&hit_box)?;
                } else {
                    let tuples = m.tuples().context("degenerate authored match overflow")?;
                    for flat in 0..tuples {
                        let mut t = vec![0u64; m.count.len()];
                        let mut rem = flat;
                        for (ax, &c) in m.count.iter().enumerate().rev() {
                            t[ax] = u64::try_from(rem % u128::from(c))?;
                            rem /= u128::from(c);
                        }
                        let coords: Vec<u64> = m.slots(&t)[..d]
                            .iter()
                            .map(|&v| u64::try_from(v))
                            .collect::<std::result::Result<_, _>>()?;
                        apply_box(&StridedBox {
                            origin: coords,
                            stride: vec![1; d],
                            count: vec![1; d],
                        })?;
                    }
                }
            }
            for sbox in rest {
                let cols = p_geom
                    .cols
                    .iter()
                    .map(|c| over_collapsed_col(c, &sbox))
                    .collect::<Result<Vec<_>>>()?;
                next_pieces.push((FamilyN::new(sbox.count, cols), p_hit));
            }
        }
        pieces = next_pieces;
    }

    let mut out = Vec::with_capacity(pieces.len());
    for (sub_geom, any_hit) in pieces {
        let chain0: Vec<crate::build::LocalCell> = sub_geom
            .cols
            .iter()
            .map(|c| crate::build::LocalCell(u32::try_from(c.base).unwrap_or(0)))
            .collect();
        if let Some((link, link_cables, cable_step_idx)) =
            crate::build::path_classes::closed_link_crossing_cable(
                source,
                &plan.cable_types,
                owner,
                &chain0,
                ty,
            )?
        {
            if !any_hit && link_cables.len() < 2 {
                out.push((sub_geom, (base_mode.clone(), base_rate)));
                continue;
            }
            let mut link_clauses =
                link_clauses_for_cables(plan, model, source, &link_cables, cache);
            if owner != model.root
                && model.placement_counts.get(&owner) == Some(&1)
                && link_cables.len() >= 2
            {
                if let Some(base) = crate::build::placement_runs::first_placement(source, owner) {
                    let lifted: Vec<_> = link_cables
                        .iter()
                        .map(|(sc, ch)| {
                            if *sc == owner {
                                let mut full: Vec<_> = base.iter().map(|&(_, c)| c).collect();
                                full.extend_from_slice(ch);
                                (model.root, full)
                            } else {
                                (*sc, ch.clone())
                            }
                        })
                        .collect();
                    let lifted_clauses =
                        link_clauses_for_cables(plan, model, source, &lifted, cache);
                    if link_clauses.is_empty() || lifted_clauses.len() > link_clauses.len() {
                        link_clauses = lifted_clauses;
                    }
                }
            }
            if link_clauses.is_empty() {
                out.push((sub_geom, (base_mode.clone(), base_rate)));
            } else {
                let solved = classifier.passive_path_modes_with_clauses(
                    &link,
                    true,
                    &link_clauses,
                    &plan.objectives,
                )?;
                out.push((sub_geom, solved[cable_step_idx].clone()));
            }
        } else {
            out.push((sub_geom, (base_mode.clone(), base_rate)));
        }
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn resolve_cable_mode_parts(
    model: &fabric_model::normalized::Model,
    source: &crate::build::routes::ModelSource<'_>,
    classifier: &crate::build::path_classes::Classifier<'_, '_>,
    term: fabric_model::normalized::TermKey,
    ty: fabric_model::normalized::TermKey,
    geometry: fabric_model::affine::FamilyN,
    base_mode: String,
    base_rate: Option<u64>,
    authored_plan: Option<&AuthoredClausePlan>,
    authored_cache: &mut std::collections::HashMap<
        (fabric_model::normalized::TermKey, usize),
        Vec<AuthoredClauseEntry>,
    >,
    override_plan: &OverridePlan,
    override_cache: &mut std::collections::HashMap<
        (fabric_model::normalized::TermKey, usize),
        Vec<(fabric_model::affine::FamilyN, String)>,
    >,
    mode_rate: &impl Fn(fabric_model::normalized::TermKey, &str) -> Option<u64>,
) -> Result<
    Vec<(
        fabric_model::normalized::TermKey,
        fabric_model::affine::FamilyN,
        (String, Option<u64>),
    )>,
> {
    use crate::build::placement_runs::{contexts_from, count};
    let authored_local = if let Some(ap) = authored_plan {
        apply_authored_clauses_at(
            model,
            source,
            classifier,
            term,
            ty,
            geometry,
            base_mode,
            base_rate,
            ap,
            authored_cache,
        )?
    } else {
        vec![(geometry, (base_mode, base_rate))]
    };
    let mut local_parts: Vec<(fabric_model::affine::FamilyN, (String, Option<u64>), bool)> =
        Vec::with_capacity(authored_local.len());
    for (g, (m, r)) in authored_local {
        let ovs = override_entries_for(
            override_plan,
            model,
            source,
            term,
            g.cols.len(),
            override_cache,
        );
        if ovs.is_empty() {
            local_parts.push((g, (m, r), false));
        } else {
            let split = split_geometry_by_boxes_marked(&g, &m, r, ty, ovs, mode_rate, false)?;
            local_parts.extend(split);
        }
    }

    let mut touchers: BTreeSet<fabric_model::normalized::TermKey> = BTreeSet::new();
    if let Some(set) = override_plan.touched_by.get(&term) {
        touchers.extend(set.iter().copied());
    }
    if let Some(ap) = authored_plan {
        if let Some(set) = ap.touched_by.get(&term) {
            touchers.extend(set.iter().copied());
        }
    }
    if touchers.is_empty() || term == model.root {
        return Ok(local_parts
            .into_iter()
            .map(|(g, mr, _)| (term, g, mr))
            .collect());
    }

    let pl = |t: fabric_model::normalized::TermKey| -> u128 {
        model.placement_counts.get(&t).copied().unwrap_or(0)
    };
    let target_owner = if touchers.contains(&model.root) {
        model.root
    } else {
        let mut cands: Vec<fabric_model::normalized::TermKey> = touchers.iter().copied().collect();
        cands.sort_by_key(|&t| (pl(t), t));
        let mut chosen = None;
        for cand in cands {
            let cand_pl = pl(cand);
            if cand_pl == 0 {
                continue;
            }
            let term_cov: u128 = cand_pl.saturating_mul(
                contexts_from(source, cand, term)
                    .iter()
                    .map(|c| count(c))
                    .sum::<u128>(),
            );
            if term_cov != pl(term) {
                continue;
            }
            let dominates_all = touchers.iter().filter(|&&o| o != cand).all(|&other| {
                let other_cov: u128 = cand_pl.saturating_mul(
                    contexts_from(source, cand, other)
                        .iter()
                        .map(|c| count(c))
                        .sum::<u128>(),
                );
                other_cov == pl(other)
            });
            if dominates_all {
                chosen = Some(cand);
                break;
            }
        }
        chosen.unwrap_or(model.root)
    };
    let ctxs = contexts_from(source, target_owner, term);
    if ctxs.is_empty() {
        return Ok(local_parts
            .into_iter()
            .map(|(g, mr, _)| (term, g, mr))
            .collect());
    }
    let mut any_ancestor_hit = false;
    let mut lifted_parts = Vec::new();
    for ctx in &ctxs {
        let mut parts = local_parts.clone();
        for hop in ctx.iter().rev() {
            let mut next_parts = Vec::with_capacity(parts.len());
            for (g, (m, r), bw) in parts {
                let lifted = lift_geometry_with_ctx(&g, std::slice::from_ref(hop));
                let after_authored = if !bw {
                    if let Some(ap) = authored_plan {
                        let a_split = apply_authored_clauses_at(
                            model,
                            source,
                            classifier,
                            hop.parent,
                            ty,
                            lifted,
                            m.clone(),
                            r,
                            ap,
                            authored_cache,
                        )?;
                        if a_split.len() > 1 || a_split.iter().any(|(_, (sm, _))| sm != &m) {
                            any_ancestor_hit = true;
                        }
                        a_split
                            .into_iter()
                            .map(|(ag, amr)| (ag, amr, false))
                            .collect::<Vec<_>>()
                    } else {
                        vec![(lifted, (m, r), false)]
                    }
                } else {
                    vec![(lifted, (m, r), true)]
                };
                for (ag, (am, ar), abw) in after_authored {
                    let ovs = override_entries_for(
                        override_plan,
                        model,
                        source,
                        hop.parent,
                        ag.cols.len(),
                        override_cache,
                    );
                    if ovs.is_empty() {
                        next_parts.push((ag, (am, ar), abw));
                    } else {
                        let split =
                            split_geometry_by_boxes_marked(&ag, &am, ar, ty, ovs, mode_rate, abw)?;
                        if split.len() > 1 || split.iter().any(|(_, (sm, _), _)| sm != &am) {
                            any_ancestor_hit = true;
                        }
                        next_parts.extend(split);
                    }
                }
            }
            parts = next_parts;
        }
        for (g, mr, _) in parts {
            lifted_parts.push((target_owner, g, mr));
        }
    }
    if any_ancestor_hit {
        Ok(lifted_parts)
    } else {
        Ok(local_parts
            .into_iter()
            .map(|(g, mr, _)| (term, g, mr))
            .collect())
    }
}

fn split_geometry_by_boxes_marked(
    geometry: &fabric_model::affine::FamilyN,
    base_mode: &str,
    base_rate: Option<u64>,
    ty: fabric_model::normalized::TermKey,
    boxes: &[(fabric_model::affine::FamilyN, String)],
    mode_rate: &impl Fn(fabric_model::normalized::TermKey, &str) -> Option<u64>,
    base_marked: bool,
) -> Result<Vec<(fabric_model::affine::FamilyN, (String, Option<u64>), bool)>> {
    use fabric_model::affine::{join_runs_n, subtract_strided, FamilyN, JoinedN, StridedBox};

    let relevant: Vec<(&FamilyN, &str)> = boxes
        .iter()
        .filter(|(g, _)| g.cols.len() == geometry.cols.len())
        .map(|(g, m)| (g, m.as_str()))
        .collect();
    let has_diff = relevant.iter().any(|(_, m)| *m != base_mode);
    if !has_diff || geometry.dim.contains(&0) {
        return Ok(vec![(
            geometry.clone(),
            (base_mode.to_owned(), base_rate),
            base_marked,
        )]);
    }

    let ov_geoms: Vec<FamilyN> = relevant.iter().map(|(g, _)| (*g).clone()).collect();
    let mut hits = join_runs_n(std::slice::from_ref(geometry), &ov_geoms)
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    if hits.is_empty() {
        return Ok(vec![(
            geometry.clone(),
            (base_mode.to_owned(), base_rate),
            base_marked,
        )]);
    }
    hits.sort_by_key(|h| h.b);

    let d = geometry.dim.len();
    if d == 0 {
        let (_, ov_mode) = relevant[hits[0].b];
        return Ok(vec![(
            geometry.clone(),
            (ov_mode.to_owned(), mode_rate(ty, ov_mode)),
            true,
        )]);
    }

    let mut rest: Vec<StridedBox> = vec![StridedBox {
        origin: vec![0; d],
        stride: vec![1; d],
        count: geometry.dim.clone(),
    }];
    let mut out: Vec<(FamilyN, (String, Option<u64>), bool)> = Vec::new();

    let mut apply_hit_box =
        |hit_box: &StridedBox, ov_mode: &str, ov_rate: Option<u64>| -> Result<()> {
            let mut next_rest = Vec::new();
            for sbox in rest.drain(..) {
                let Some(local_hit) = intersect_strided_box(&sbox, hit_box, d) else {
                    next_rest.push(sbox);
                    continue;
                };
                let emit_box = StridedBox {
                    origin: (0..d)
                        .map(|a| sbox.origin[a] + sbox.stride[a] * local_hit.origin[a])
                        .collect(),
                    stride: (0..d)
                        .map(|a| sbox.stride[a] * local_hit.stride[a])
                        .collect(),
                    count: local_hit.count.clone(),
                };
                let cols = geometry
                    .cols
                    .iter()
                    .map(|c| over_collapsed_col(c, &emit_box))
                    .collect::<Result<Vec<_>>>()?;
                out.push((
                    FamilyN::new(emit_box.count, cols),
                    (ov_mode.to_owned(), ov_rate),
                    true,
                ));
                for sub in
                    subtract_strided(&sbox.count, &local_hit).map_err(|e| anyhow::anyhow!("{e}"))?
                {
                    next_rest.push(StridedBox {
                        origin: (0..d)
                            .map(|a| sbox.origin[a] + sbox.stride[a] * sub.origin[a])
                            .collect(),
                        stride: (0..d).map(|a| sbox.stride[a] * sub.stride[a]).collect(),
                        count: sub.count,
                    });
                }
            }
            rest = next_rest;
            Ok(())
        };

    for JoinedN { b: ov_idx, m, .. } in hits {
        let (_, ov_mode) = relevant[ov_idx];
        let ov_rate = mode_rate(ty, ov_mode);
        if let Some(hit_box) = strided_box_from_match(&m, d) {
            apply_hit_box(&hit_box, ov_mode, ov_rate)?;
        } else {
            let tuples = m.tuples().context("degenerate match tuples overflow")?;
            for flat in 0..tuples {
                let mut t = vec![0u64; m.count.len()];
                let mut rem = flat;
                for (ax, &c) in m.count.iter().enumerate().rev() {
                    t[ax] = u64::try_from(rem % u128::from(c))?;
                    rem /= u128::from(c);
                }
                let coords: Vec<u64> = m.slots(&t)[..d]
                    .iter()
                    .map(|&v| u64::try_from(v))
                    .collect::<std::result::Result<_, _>>()?;
                apply_hit_box(
                    &StridedBox {
                        origin: coords,
                        stride: vec![1; d],
                        count: vec![1; d],
                    },
                    ov_mode,
                    ov_rate,
                )?;
            }
        }
    }

    for sbox in rest {
        let cols = geometry
            .cols
            .iter()
            .map(|c| over_collapsed_col(c, &sbox))
            .collect::<Result<Vec<_>>>()?;
        out.push((
            FamilyN::new(sbox.count, cols),
            (base_mode.to_owned(), base_rate),
            base_marked,
        ));
    }

    Ok(out)
}

pub(crate) fn add_cable_modes_of(
    cx: &BuildCx<'_>,
    stored: &mut crate::model_store::StoredModel,
    paths: &super::chains::CablePaths,
    pre_resolved: Option<&crate::build::path_classes::ResolvedLinkModes>,
    objectives: Option<&[String]>,
) -> Result<()> {
    let modes = crate::build::bandwidth::LinkModes::new(cx)?;
    let fallback;
    let (fixed, next_runs) = if stored
        .producer
        .get(crate::model_store::LOCAL_CABLE_MODES_FACT)
        == Some(&json!(true))
    {
        let plan = if let Some(plan) = &paths.local_modes {
            plan
        } else {
            fallback = LocalCableModePlan::prove(&stored.model, &modes)?;
            &fallback
        };
        let next = plan.write(&mut stored.graph, paths)?;
        (Some(&plan.types), next)
    } else {
        (None, BTreeMap::new())
    };
    let chosen = placed_cable_modes(
        cx,
        stored,
        paths,
        &modes,
        pre_resolved,
        objectives,
        fixed,
        next_runs,
    )?;
    for row in chosen.runs {
        stored.graph.push(
            "tg_cable_mode",
            vec![
                Val::Int(i64::from(row.owner.0)),
                Val::Int(i64::try_from(row.number)?),
                Val::Int(i64::from(row.ty.0)),
                Val::Text(row.mode),
                row.rate.map_or(Val::Null, |r| Val::Int(r as i64)),
                Val::Int(i64::try_from(
                    row.shape
                        .dim
                        .iter()
                        .map(|&n| u128::from(n))
                        .product::<u128>(),
                )?),
                Val::Text(serde_json::to_string(
                    &row.shape
                        .cols
                        .iter()
                        .map(|c| (c.base, &c.coef))
                        .collect::<Vec<_>>(),
                )?),
            ],
        );
    }
    for (ty, (mode, rate)) in chosen.free {
        stored.graph.push(
            "tg_cable_free",
            vec![
                Val::Int(i64::from(ty.0)),
                Val::Text(mode),
                rate.map_or(Val::Null, |r| Val::Int(r as i64)),
            ],
        );
    }
    Ok(())
}

pub(crate) struct ChosenModeRun {
    pub owner: TermKey,
    number: usize,
    pub ty: TermKey,
    pub shape: fabric_model::affine::FamilyN,
    pub mode: String,
    rate: Option<u64>,
}

#[derive(Default)]
pub(crate) struct PlacedModes {
    pub runs: Vec<ChosenModeRun>,
    pub free: BTreeMap<TermKey, (String, Option<u64>)>,
}

/// Select each distinct physical cable once, even when several logical lanes use it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn placed_cable_modes(
    cx: &BuildCx<'_>,
    stored: &crate::model_store::StoredModel,
    paths: &super::chains::CablePaths,
    modes: &crate::build::bandwidth::LinkModes,
    pre_resolved: Option<&crate::build::path_classes::ResolvedLinkModes>,
    objectives: Option<&[String]>,
    fixed: Option<&BTreeSet<TermKey>>,
    mut next_runs: BTreeMap<TermKey, usize>,
) -> Result<PlacedModes> {
    use crate::build::passive_requirements::path_modes::{
        select_cable_from_clauses, PassiveModeCandidate,
    };
    use crate::build::path_classes::Classifier;
    use fabric_model::affine::FamilyN;
    let classifier = Classifier::new(cx)?;
    let owned_resolved;
    let resolved_modes = if let Some(resolved) = pre_resolved {
        Some(resolved)
    } else if crate::build::bandwidth::has_clauses(cx) {
        owned_resolved =
            crate::build::bandwidth::resolved_link_modes_with_objectives(cx, objectives)?;
        Some(&owned_resolved)
    } else {
        None
    };
    let eff_objectives: Vec<String> = match objectives {
        Some(objs) => objs.to_vec(),
        None => stored
            .producer
            .get("resolution")
            .and_then(|v| serde_json::to_string(v).ok())
            .and_then(|s| crate::model_store::resolution_ranks::read(&s).ok())
            .map(|s| s.evidence().objectives.clone())
            .unwrap_or_default(),
    };
    let authored_plan = authored_clause_plan_of(stored, &eff_objectives)?;
    let override_plan = override_plan_of(&stored.model, resolved_modes);
    let source = crate::build::routes::ModelSource::new(&stored.model, &stored.model);
    let mut authored_cache = std::collections::HashMap::new();
    let mut override_cache = std::collections::HashMap::new();
    let mut splits = 0usize;
    let mut connected: BTreeMap<u32, u128> = BTreeMap::new();
    let mut chosen = PlacedModes::default();
    let copies = super::cable_placement_counts(&stored.model);
    for (term, owners) in &paths.compact {
        let placements = copies.get(term).copied().unwrap_or(0);
        for (ty, count) in &owners.connected {
            if fixed.is_some_and(|types| types.contains(ty)) {
                continue;
            }
            *connected.entry(ty.0).or_default() += count * placements;
        }
    }
    let mode_rate = |ty: fabric_model::normalized::TermKey, mode_name: &str| -> Option<u64> {
        let bound = classifier.bound(ty)?;
        bound.modes.get(mode_name).and_then(|m| m.rate_bps)
    };
    for (term, list) in &paths.runs {
        let families = &paths.families[term];
        let placements = copies.get(term).copied().unwrap_or(0);
        for (index, entry) in list.iter().enumerate() {
            let run = entry.view(|index| families.get(index));
            let ty = run.ty();
            if fixed.is_some_and(|types| types.contains(&ty)) {
                continue;
            }
            let cells: u128 = run.dim().iter().map(|d| u128::from(*d)).product();
            *connected.entry(ty.0).or_default() += cells * placements;
            let ranges = cable_mode_ranges::of(
                &run,
                families,
                &modes,
                &classifier,
                (*term, index),
                &mut splits,
            )?;
            let use_authored = modes.single_mode(ty).is_none()
                && !stored
                    .model
                    .terms
                    .get(&ty)
                    .is_some_and(|t| is_mode_specialized_label(&t.label));
            let mut split_items: Vec<(
                fabric_model::normalized::TermKey,
                FamilyN,
                (String, Option<u64>),
            )> = Vec::new();
            for (geometry, (base_mode, base_rate)) in ranges {
                split_items.extend(resolve_cable_mode_parts(
                    &stored.model,
                    &source,
                    &classifier,
                    *term,
                    ty,
                    geometry,
                    base_mode,
                    base_rate,
                    use_authored.then_some(&authored_plan),
                    &mut authored_cache,
                    &override_plan,
                    &mut override_cache,
                    &mode_rate,
                )?);
            }
            for (part, (row_term, geometry, (mode, rate))) in split_items.into_iter().enumerate() {
                let number = if row_term == *term && part == 0 {
                    index
                } else {
                    let base_runs = paths.runs.get(&row_term).map_or(0, Vec::len);
                    let next = next_runs.entry(row_term).or_insert(base_runs);
                    let number = *next;
                    *next += 1;
                    number
                };
                chosen.runs.push(ChosenModeRun {
                    owner: row_term,
                    number,
                    ty,
                    shape: geometry,
                    mode,
                    rate,
                });
            }
        }
    }
    // The cables no closed path crosses take the mode chosen by `select_cable_from_clauses`
    // (their single mode when unique, else the smallest feasible mode of their specification).
    for (ty, total) in super::cable_totals_with(&stored.model, &copies)? {
        // The local plan already emitted one row per declared cable cell.
        // A cable's legs can close in different terms and appear in each
        // term's route census without adding another physical cable.
        if fixed.is_some_and(|types| types.contains(&fabric_model::normalized::TermKey(ty))) {
            continue;
        }
        let used = connected.get(&ty).copied().unwrap_or(0);
        anyhow::ensure!(
            used <= total,
            "cable type {ty}: {used} cables on closed paths, {total} in the model"
        );
        if used == total {
            continue;
        }
        let ty_key = fabric_model::normalized::TermKey(ty);
        let (mode, rate) = match modes.single_mode(ty_key) {
            Some(pair) => pair,
            None => {
                let bound = classifier
                    .bound(ty_key)
                    .with_context(|| format!("free cable type {ty} has no bound specification"))?;
                let cands: Vec<PassiveModeCandidate> = bound
                    .modes
                    .iter()
                    .map(|(id, m)| PassiveModeCandidate {
                        mode: id.clone(),
                        mode_key: crate::verilog_internal::mode_key(m),
                        rate_bps: m.rate_bps,
                        length_nm: None,
                    })
                    .collect();
                let chosen =
                    select_cable_from_clauses(0, &cands, None, &[], &[], &[]).map_err(|e| {
                        anyhow::anyhow!("free cable type {ty} mode choice failed: {e:?}")
                    })?;
                (chosen.mode, chosen.rate_bps)
            }
        };
        chosen.free.insert(ty_key, (mode, rate));
    }
    Ok(chosen)
}

/// A cable has one selected mode, including when different links cross it.
pub(super) fn merge_run_mode(
    selected: &mut Option<(String, Option<u64>)>,
    mode: (String, Option<u64>),
    term: fabric_model::normalized::TermKey,
    index: usize,
) -> Result<()> {
    match selected {
        None => *selected = Some(mode),
        Some(have) if *have == mode => {}
        Some(have) => anyhow::bail!(
            "the cables of term {} run {index} are given the modes {have:?} and {mode:?} by their legs",
            term.0
        ),
    }
    Ok(())
}

pub(crate) fn is_mode_specialized_label(label: &str) -> bool {
    label.split("@#").skip(1).any(|tag| {
        tag.strip_prefix("mode=").is_some_and(|hash| {
            hash.len() == 12
                && hash
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
        })
    })
}

#[cfg(test)]
std::thread_local! {
    pub(crate) static CABLE_PATH_REPLAYS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(crate) fn cable_paths_of(
    stored: &crate::model_store::StoredModel,
) -> Result<super::chains::CablePaths> {
    #[cfg(test)]
    CABLE_PATH_REPLAYS.set(CABLE_PATH_REPLAYS.get() + 1);
    let families = super::derive::compact_closed_families_of(stored)?;
    super::chains::CablePaths::new(families)
}

#[cfg(test)]
pub(crate) type ExpectedModeGeometries =
    BTreeMap<(u32, u32), Vec<(u64, String, Option<String>, Option<u64>)>>;

#[cfg(test)]
pub(crate) fn expected_cable_mode_geometries(
    stored: &crate::model_store::StoredModel,
    classifier: &crate::build::path_classes::Classifier<'_, '_>,
    modes: &crate::build::bandwidth::LinkModes,
    resolved_modes: Option<&crate::build::path_classes::ResolvedLinkModes>,
    has_local_plan: bool,
    objectives: &[String],
) -> Result<ExpectedModeGeometries> {
    use fabric_model::affine::FamilyN;
    use fabric_model::normalized::{Table, TermKey};

    let mut out: ExpectedModeGeometries = BTreeMap::new();
    let mut fixed_types: BTreeSet<TermKey> = BTreeSet::new();
    if has_local_plan {
        let mut by_owner: BTreeMap<(TermKey, TermKey), Vec<i64>> = BTreeMap::new();
        for (key, row) in &stored.model.rows {
            if key.table != Table::Cables {
                continue;
            }
            let slot = row["cell"].as_u64().context("a cable row cell")?;
            let cell = stored
                .model
                .cells_of(key.term)
                .get(usize::try_from(slot)?)
                .context("a cable row names an unknown cell")?;
            by_owner
                .entry((key.term, cell.child))
                .or_default()
                .push(i64::try_from(slot)?);
        }
        let mut all_local = true;
        for ((owner, ty), mut slots) in by_owner {
            let single = modes.single_mode(ty);
            let specialized = stored
                .model
                .terms
                .get(&ty)
                .is_some_and(|t| is_mode_specialized_label(&t.label));
            if single.is_none() && !specialized {
                all_local = false;
                continue;
            }
            fixed_types.insert(ty);
            slots.sort_unstable();
            let entry = out.entry((owner.0, ty.0)).or_default();
            for run in fabric_model::affine::compress_table(&slots) {
                entry.push((
                    u64::try_from(run.n)?,
                    json!([[run.base, [run.step]]]).to_string(),
                    single.as_ref().map(|(m, _)| m.clone()),
                    single.as_ref().and_then(|(_, r)| *r),
                ));
            }
        }
        // Every physical cable hop comes from a Cables row. When each has
        // declaration-local geometry, the route loop below skips every run.
        if all_local {
            return Ok(out);
        }
    }

    let paths = cable_paths_of(stored)?;
    let authored_plan = authored_clause_plan_of(stored, objectives)?;
    let override_plan = override_plan_of(&stored.model, resolved_modes);
    let source = crate::build::routes::ModelSource::new(&stored.model, &stored.model);
    let mut authored_cache = std::collections::HashMap::new();
    let mut override_cache = std::collections::HashMap::new();
    let mode_rate = |ty: TermKey, mode_name: &str| -> Option<u64> {
        let bound = classifier.bound(ty)?;
        bound.modes.get(mode_name).and_then(|m| m.rate_bps)
    };
    let mut splits = 0usize;
    for (term, list) in &paths.runs {
        let families = &paths.families[term];
        for (index, entry) in list.iter().enumerate() {
            let run = entry.view(|i| families.get(i));
            let ty = run.ty();
            if fixed_types.contains(&ty) {
                continue;
            }
            let specialized = stored
                .model
                .terms
                .get(&ty)
                .is_some_and(|t| is_mode_specialized_label(&t.label));
            if specialized {
                let geom = FamilyN::new(run.dim().to_vec(), run.path().into_owned());
                let parts = resolve_cable_mode_parts(
                    &stored.model,
                    &source,
                    classifier,
                    *term,
                    ty,
                    geom,
                    String::new(),
                    None,
                    None,
                    &mut authored_cache,
                    &override_plan,
                    &mut override_cache,
                    &mode_rate,
                )?;
                for (row_term, g, (m, r)) in parts {
                    let cells: u128 = g.dim.iter().map(|n| u128::from(*n)).product();
                    let path_json = serde_json::to_string(
                        &g.cols.iter().map(|c| (c.base, &c.coef)).collect::<Vec<_>>(),
                    )?;
                    out.entry((row_term.0, ty.0)).or_default().push((
                        u64::try_from(cells)?,
                        path_json,
                        (!m.is_empty()).then_some(m),
                        r,
                    ));
                }
            } else {
                let ranges = cable_mode_ranges::of(
                    &run,
                    families,
                    modes,
                    classifier,
                    (*term, index),
                    &mut splits,
                )?;
                let use_authored = modes.single_mode(ty).is_none();
                for (geom, (base_mode, base_rate)) in ranges {
                    let parts = resolve_cable_mode_parts(
                        &stored.model,
                        &source,
                        classifier,
                        *term,
                        ty,
                        geom,
                        base_mode,
                        base_rate,
                        use_authored.then_some(&authored_plan),
                        &mut authored_cache,
                        &override_plan,
                        &mut override_cache,
                        &mode_rate,
                    )?;
                    for (row_term, g, (m, r)) in parts {
                        let cells: u128 = g.dim.iter().map(|n| u128::from(*n)).product();
                        let path_json = serde_json::to_string(
                            &g.cols.iter().map(|c| (c.base, &c.coef)).collect::<Vec<_>>(),
                        )?;
                        out.entry((row_term.0, ty.0)).or_default().push((
                            u64::try_from(cells)?,
                            path_json,
                            Some(m),
                            r,
                        ));
                    }
                }
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::LocalCableModePlan;
    use crate::build::{bandwidth::LinkModes, term_lower, BuildCx};
    use fabric_model::normalized::Table;
    use fabric_verilog::{elaborate::Elaborator, project::Project};
    use std::collections::BTreeMap;
    use std::path::Path;

    #[test]
    fn local_mode_plan_requires_a_unique_mode_and_distinct_declaring_cells() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/verilog/cable-harness/design.json");
        let project = Project::load(&path).unwrap();
        let (registry, _) = crate::verilog::read_specifications(&project).unwrap();
        let mut elaborator = Elaborator::default();
        elaborator.omit_index_copies = true;
        let blocks = elaborator
            .elaborate_blocks(&project, &BTreeMap::new())
            .unwrap();
        let cx = BuildCx::new(&blocks, &registry).unwrap();
        let mut model = term_lower(&cx).unwrap();
        let modes = LinkModes::new(&cx).unwrap();
        let plan = LocalCableModePlan::prove(&model, &modes).unwrap();
        assert_eq!(plan.groups.len(), 1);
        assert_eq!(plan.groups[0].slots.len(), 1);
        assert_eq!(plan.groups[0].mode, "eth100");

        let (key, row) = model
            .rows
            .iter()
            .find(|(key, _)| key.table == Table::Cables)
            .unwrap();
        let mut duplicate = key.clone();
        duplicate.key.push_str("/duplicate");
        model.rows.insert(duplicate, row.clone());
        let error = LocalCableModePlan::prove(&model, &modes)
            .err()
            .expect("duplicating one cable cell must fail the declaration-only proof");
        assert!(
            format!("{error:#}").contains("two cable rows name one cell"),
            "{error:#}"
        );

        let mut selectable = registry;
        let cable = selectable
            .components
            .get_mut("fixture.mpo8_lc4.v1")
            .unwrap();
        let mut alternate = cable.modes[0].clone();
        alternate.id = "second100".into();
        cable.modes.push(alternate);
        for terminal in &mut cable.terminals {
            terminal.modes.push("second100".into());
        }
        let cx = BuildCx::new(&blocks, &selectable).unwrap();
        let model = term_lower(&cx).unwrap();
        let modes = LinkModes::new(&cx).unwrap();
        let plan = LocalCableModePlan::prove(&model, &modes).unwrap();
        assert!(plan.groups.is_empty() && plan.types.is_empty());
    }

    #[test]
    fn local_mode_plan_and_expected_geometries_agree_on_specialized_cable() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/verilog/cable-harness/design.json");
        let project = Project::load(&path).unwrap();
        let (mut selectable, _) = crate::verilog::read_specifications(&project).unwrap();
        let cable = selectable
            .components
            .get_mut("fixture.mpo8_lc4.v1")
            .unwrap();
        let mut alternate = cable.modes[0].clone();
        alternate.id = "second100".into();
        cable.modes.push(alternate);
        for terminal in &mut cable.terminals {
            terminal.modes.push("second100".into());
        }

        let mut elaborator = Elaborator::default();
        elaborator.omit_index_copies = true;
        let orig_blocks = elaborator
            .elaborate_blocks(&project, &BTreeMap::new())
            .unwrap();
        let mut spec_blocks = orig_blocks.clone();
        let specialized_name = "mpo8_lc4@#mode=0123456789abcdef"[..27].to_owned();
        if let Some(ty) = spec_blocks.tree.types.remove("mpo8_lc4") {
            spec_blocks.tree.types.insert(specialized_name.clone(), ty);
        }
        for ty in spec_blocks.tree.types.values_mut() {
            for cell in &mut ty.cells {
                if cell.module_type == "mpo8_lc4" {
                    cell.module_type = specialized_name.clone();
                }
            }
        }
        if let Some(m) = spec_blocks.modules.remove("mpo8_lc4") {
            spec_blocks.modules.insert(specialized_name.clone(), m);
        }
        for m in spec_blocks.modules.values_mut() {
            for cell in m.cells.values_mut() {
                if cell.module_type == "mpo8_lc4" {
                    cell.module_type = specialized_name.clone();
                }
            }
        }
        if let Some(n) = spec_blocks.nets.types.remove("mpo8_lc4") {
            spec_blocks.nets.types.insert(specialized_name.clone(), n);
        }
        spec_blocks.derive_terms_from(
            &orig_blocks,
            &BTreeMap::from([(specialized_name.clone(), "mpo8_lc4".to_owned())]),
        );

        // Without selected_cable_modes, LocalCableModePlan::prove skips the multi-mode cable
        // even though its label carries `@#mode=`.
        let cx_empty = BuildCx::new(&spec_blocks, &selectable).unwrap();
        let model_empty = term_lower(&cx_empty).unwrap();
        let modes_empty = LinkModes::new(&cx_empty).unwrap();
        let plan_empty = LocalCableModePlan::prove(&model_empty, &modes_empty).unwrap();
        assert!(plan_empty.types.is_empty());

        // With selected_cable_modes preserved, LocalCableModePlan and expected_cable_mode_geometries agree on 1D slots.
        let selected_modes = BTreeMap::from([(specialized_name, "second100".to_owned())]);
        let cx = BuildCx::new(&spec_blocks, &selectable)
            .unwrap()
            .with_cable_modes(&selected_modes);
        let model = term_lower(&cx).unwrap();
        let modes = LinkModes::new(&cx).unwrap();
        let plan = LocalCableModePlan::prove(&model, &modes).unwrap();
        assert_eq!(plan.groups.len(), 1);
        assert_eq!(plan.groups[0].mode, "second100");
        assert!(plan.types.contains(&plan.groups[0].ty));

        let mut stored = crate::model_store::StoredModel::new(model.clone()).unwrap();
        stored.bindings = crate::build::term_build::term_bindings(&cx).unwrap();
        let classifier = crate::build::path_classes::Classifier::new_stored(&stored).unwrap();
        let stored_modes = LinkModes::new_stored(&stored).unwrap();
        let expected = super::expected_cable_mode_geometries(
            &stored,
            &classifier,
            &stored_modes,
            None,
            true,
            &[],
        )
        .unwrap();

        let group = &plan.groups[0];
        let plan_geoms: Vec<String> = fabric_model::affine::compress_table(&group.slots)
            .into_iter()
            .map(|run| serde_json::json!([[run.base, [run.step]]]).to_string())
            .collect();
        let expected_geoms: Vec<String> = expected[&(group.owner.0, group.ty.0)]
            .iter()
            .map(|(_, path_json, _, _)| path_json.clone())
            .collect();
        assert_eq!(plan_geoms, expected_geoms);
    }
}
