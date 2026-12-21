//! Resolve installed-stock preferences once per physical closure. The public
//! assessment list is expanded only when an inspection asks for it.

use super::{Projection, Stock, Wire};
use crate::{
    build::{
        constraints::render_chain_in,
        routes::ModelSource,
        scoped::{evaluation_capture::Capture, net_bindings},
        set_nodes::{NetExports, SetArena},
        wiring::WireSource,
    },
    model_store::{
        resolution_ranks::{StockRankBuilder, StockRanks},
        StoredModel,
    },
    verilog_constraints::{assess_network_preference, preference_rank, PreferenceAssessment},
};
use anyhow::{ensure, Context, Result};
use fabric_model::normalized::{join, Model, TermKey};
use fabric_verilog::constraints::ConstraintObligation;
use std::collections::HashMap;

mod merge;

#[derive(Clone)]
struct Bounds {
    first: String,
    last: String,
}

impl Bounds {
    fn one(name: &str) -> Self {
        Self {
            first: name.into(),
            last: name.into(),
        }
    }

    fn under(&self, prefix: &str) -> Self {
        Self {
            first: join(prefix, &self.first),
            last: join(prefix, &self.last),
        }
    }
}

fn member_bounds(
    source: &impl WireSource,
    arena: &SetArena,
    digest: &str,
    memo: &mut HashMap<String, Bounds>,
) -> Option<Bounds> {
    if let Some(bounds) = memo.get(digest) {
        return Some(bounds.clone());
    }
    let node = arena.node(digest);
    let local = node.tails.iter().map(|name| Bounds::one(name));
    let children = node.edges.iter().filter_map(|(cell, child)| {
        member_bounds(source, arena, child, memo)
            .map(|bounds| bounds.under(&source.render_cell(node.term, *cell)))
    });
    let bounds = local.chain(children).reduce(|a, b| Bounds {
        first: a.first.min(b.first),
        last: a.last.max(b.last),
    })?;
    memo.insert(digest.to_owned(), bounds.clone());
    Some(bounds)
}

#[derive(Clone)]
struct Entry {
    bounds: Bounds,
    sequence: usize,
}

struct RankFold<'a> {
    arena: &'a SetArena,
    clause: &'a ConstraintObligation,
    program: StockRankBuilder,
    members: HashMap<String, Bounds>,
    compiled: HashMap<String, Entry>,
    interleaved: bool,
}

impl RankFold<'_> {
    fn tile(&mut self, stock: &Stock, repeats: usize) -> Result<Option<usize>> {
        if stock.is_empty() {
            return Ok(None);
        }
        let ranks = stock
            .values()
            .map(|stock| preference_rank(&self.clause.value, stock))
            .collect::<Result<Vec<_>>>()?;
        Ok(Some(self.program.tile(ranks, repeats)))
    }

    fn node<S, N, B>(
        &mut self,
        projection: &mut Projection<'_, S, N, B>,
        digest: &str,
    ) -> Result<Option<Entry>>
    where
        S: WireSource,
        N: FnMut(TermKey, &str) -> Result<Option<Wire>>,
        B: FnMut(TermKey) -> Result<String>,
    {
        if let Some(entry) = self.compiled.get(digest) {
            return Ok(Some(entry.clone()));
        }
        let node = self.arena.node(digest);
        let mut entries = Vec::new();
        for target in &node.tails {
            let stock = projection.stock_at(node.term, target)?;
            let Some(sequence) = self.tile(&stock, 1)? else {
                return Ok(None);
            };
            entries.push(Entry {
                bounds: Bounds::one(target),
                sequence,
            });
        }
        for group in self.arena.wire_groups(digest) {
            let stock = projection.stock_at(node.term, &group.first)?;
            let repeats = usize::try_from(self.arena.count(&group.members))?;
            let Some(sequence) = self.tile(&stock, repeats)? else {
                return Ok(None);
            };
            let bounds = member_bounds(
                projection.source,
                self.arena,
                &group.members,
                &mut self.members,
            )
            .context("closed stock preference has no authored aliases")?;
            entries.push(Entry { bounds, sequence });
        }
        for &(cell, ref child) in &node.edges {
            let Some(entry) = self.node(projection, child)? else {
                return Ok(None);
            };
            let prefix = projection.source.render_cell(node.term, cell);
            entries.push(Entry {
                bounds: entry.bounds.under(&prefix),
                sequence: entry.sequence,
            });
        }
        let Some(entry) = self.join_ordered(entries)? else {
            self.interleaved = true;
            return Ok(None);
        };
        self.compiled.insert(digest.to_owned(), entry.clone());
        Ok(Some(entry))
    }

    fn join_ordered(&mut self, mut entries: Vec<Entry>) -> Result<Option<Entry>> {
        entries.sort_by(|a, b| a.bounds.first.cmp(&b.bounds.first));
        if entries
            .windows(2)
            .any(|rows| rows[0].bounds.last >= rows[1].bounds.first)
        {
            return Ok(None);
        }
        let bounds = Bounds {
            first: entries
                .first()
                .context("empty scoped stock rank node")?
                .bounds
                .first
                .clone(),
            last: entries
                .last()
                .context("empty scoped stock rank node")?
                .bounds
                .last
                .clone(),
        };
        let sequence = self
            .program
            .join(entries.into_iter().map(|entry| entry.sequence));
        Ok(Some(Entry { bounds, sequence }))
    }
}

pub(crate) fn rank(
    source: &impl WireSource,
    model: &Model,
    (owner, clause): &(TermKey, ConstraintObligation),
    net: &mut impl FnMut(TermKey, &str) -> Result<Option<Wire>>,
    specification: &mut impl FnMut(TermKey) -> Result<String>,
) -> Result<Option<StockRanks>> {
    let mut projection = Projection::new(source, model, net, specification);
    let mut arena = SetArena::new();
    let Some(set) = projection.locate(
        &mut arena,
        &mut NetExports::default(),
        *owner,
        &clause.target,
    )?
    else {
        return Ok(None);
    };
    let new_fold = || RankFold {
        arena: &arena,
        clause,
        program: StockRankBuilder::default(),
        members: HashMap::new(),
        compiled: HashMap::new(),
        interleaved: false,
    };
    let mut fold = new_fold();
    if let Some(root) = fold.node(&mut projection, &set.digest)? {
        return fold.program.finish(root.sequence).map(Some);
    }
    if fold.interleaved {
        // Keep the existing sequence encoding for already ordered groups.
        // Interleaved groups share their merge by exact local membership.
        return new_fold().merge(&mut projection, &set.digest);
    }
    Ok(None)
}

fn assess_at(
    clause: &ConstraintObligation,
    target: String,
    prefix: &str,
    stocks: &Stock,
    rows: &mut Vec<PreferenceAssessment>,
) -> Result<()> {
    let mut placed = clause.clone();
    let author = target
        .strip_suffix(&clause.target)
        .context("stock preference target differs from its scoped alias")?;
    placed.scope = Some(author.trim_end_matches('/').to_owned());
    placed.target = target;
    for (cable, stock) in stocks {
        rows.push(assess_network_preference(
            &placed,
            &join(prefix, cable),
            stock,
        )?);
    }
    Ok(())
}

fn disclose_node<S, N, B>(
    projection: &mut Projection<'_, S, N, B>,
    arena: &SetArena,
    digest: &str,
    prefix: &str,
    clause: &ConstraintObligation,
    rows: &mut Vec<PreferenceAssessment>,
) -> Result<()>
where
    S: WireSource,
    N: FnMut(TermKey, &str) -> Result<Option<Wire>>,
    B: FnMut(TermKey) -> Result<String>,
{
    let node = arena.node(digest);
    for name in &node.tails {
        let stock = projection.stock_at(node.term, name)?;
        assess_at(clause, join(prefix, name), prefix, &stock, rows)?;
    }
    for group in arena.wire_groups(digest) {
        let stock = projection.stock_at(node.term, &group.first)?;
        let mut members = Vec::new();
        arena.members(&group.members, &mut members);
        for (chain, target) in members {
            let target = target.context("scoped stock member has no net alias")?;
            let owner = render_chain_in(projection.source, &chain);
            assess_at(
                clause,
                join(&join(prefix, &owner), &target),
                prefix,
                &stock,
                rows,
            )?;
        }
    }
    for &(cell, ref child) in &node.edges {
        let child_prefix = join(prefix, &projection.source.render_cell(node.term, cell));
        disclose_node(projection, arena, child, &child_prefix, clause, rows)?;
    }
    Ok(())
}

/// A named declaration with a single placing owner and one physical cable.
pub(crate) fn one_request_assessment(
    source: &impl WireSource,
    model: &Model,
    (owner, clause): &(TermKey, ConstraintObligation),
    request: &str,
    net: &mut impl FnMut(TermKey, &str) -> Result<Option<Wire>>,
    specification: &mut impl FnMut(TermKey) -> Result<String>,
) -> Result<Option<PreferenceAssessment>> {
    if model.placement_counts.get(owner) != Some(&1) {
        return Ok(None);
    }
    let mut projection = Projection::new(source, model, net, specification);
    let mut arena = SetArena::new();
    let Some(set) = projection.locate(
        &mut arena,
        &mut NetExports::default(),
        *owner,
        &clause.target,
    )?
    else {
        return Ok(None);
    };
    let mut rows = Vec::new();
    disclose_node(&mut projection, &arena, &set.digest, "", clause, &mut rows)?;
    match rows.pop() {
        Some(row) if rows.is_empty() && row.cable == request => Ok(Some(row)),
        _ => Ok(None),
    }
}

pub(crate) fn has_ranks(stored: &StoredModel) -> bool {
    stored
        .producer
        .get("resolution")
        .is_some_and(crate::model_store::resolution_ranks::has_stock_axis)
}

fn with_saved_wires<T>(
    stored: &StoredModel,
    read: impl FnOnce(
        &ModelSource<'_>,
        &(TermKey, ConstraintObligation),
        &mut dyn FnMut(TermKey, &str) -> Result<Option<Wire>>,
        &mut dyn FnMut(TermKey) -> Result<String>,
    ) -> Result<T>,
) -> Result<T> {
    let model = &stored.model;
    let capture =
        Capture::read(stored)?.context("scoped stock ranks have no authored constraints")?;
    let scopes = capture.installed_cable_stock_preferences(model)?;
    let [rule] = scopes.as_slice() else {
        anyhow::bail!("scoped stock ranks lack their author");
    };
    ensure!(
        net_bindings::uniform_wiring(model),
        "stock preference has placement-specific wiring"
    );
    let source = ModelSource::new(model, model);
    let ancestry = net_bindings::NamedNetAncestry::read(stored, &source)?;
    let source = source.with_named_net_ancestry(&ancestry);
    let inventory = net_bindings::sets::disclosed_inventory(stored)?;
    let mut net = |term, name: &str| Ok(inventory.net_of(term, name));
    let mut specification = |term| {
        stored
            .term_specification(term)
            .context("installed stock has no component specification")?["id"]
            .as_str()
            .map(str::to_owned)
            .context("installed stock binding has no specification")
    };
    read(&source, rule, &mut net, &mut specification)
}

pub(crate) fn saved_ranks(stored: &StoredModel) -> Result<Option<StockRanks>> {
    with_saved_wires(stored, |source, rule, mut net, mut specification| {
        rank(source, &stored.model, rule, &mut net, &mut specification)
    })
}

pub(crate) fn assessments(stored: &StoredModel) -> Result<Vec<PreferenceAssessment>> {
    with_saved_wires(stored, |source, rule, mut net, mut specification| {
        let mut projection = Projection::new(source, &stored.model, &mut net, &mut specification);
        let mut arena = SetArena::new();
        let set = projection
            .locate(
                &mut arena,
                &mut NetExports::default(),
                rule.0,
                &rule.1.target,
            )?
            .context("scoped stock rank disclosure has an unproved wire")?;
        let mut rows = Vec::new();
        disclose_node(&mut projection, &arena, &set.digest, "", &rule.1, &mut rows)?;
        crate::build::passive_requirements::sort_assessments(&mut rows);
        Ok(rows)
    })
}
