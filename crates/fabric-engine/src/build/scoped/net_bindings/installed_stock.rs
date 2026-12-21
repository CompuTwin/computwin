//! Assess scoped stock on the same closed wire groups used for inspection.
//! Only the first failing authored target of a clause needs a placed name.

use crate::build::{
    constraints::{cell_index, resolve_through, term_in},
    internal::LocalNet,
    set_nodes::{NetExports, RelSet, SetArena},
    wiring::{climb_and_resolve_named_net, render_chain, terms_along, WireSource},
    LocalCell,
};
use anyhow::{Context, Result};
use fabric_model::{
    normalized::{join, Model, TermKey},
    path_order::compare_paths,
};
use fabric_verilog::{
    constraints::{ConstraintObligation, ConstraintSet, ConstraintValue},
    specification::ComponentKind,
};
use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

type Stock = BTreeMap<String, String>;
type Wire = (LocalNet, u64);

pub(crate) mod ranked;
pub(crate) mod request;

#[derive(Clone)]
struct Witness {
    target: String,
    stock: Stock,
}

fn keep_first<T>(first: &mut Option<T>, candidate: T, target: impl Fn(&T) -> &str) {
    if first
        .as_ref()
        .is_none_or(|held| compare_paths(target(&candidate), target(held)).is_lt())
    {
        *first = Some(candidate);
    }
}

struct Projection<'a, S, N, B> {
    source: &'a S,
    model: &'a Model,
    net: &'a mut N,
    specification: &'a mut B,
    indices: HashMap<TermKey, Arc<HashMap<String, LocalCell>>>,
    wires: HashMap<(TermKey, String), Stock>,
}

impl<'a, S, N, B> Projection<'a, S, N, B>
where
    S: WireSource,
    N: FnMut(TermKey, &str) -> Result<Option<Wire>>,
    B: FnMut(TermKey) -> Result<String>,
{
    fn new(source: &'a S, model: &'a Model, net: &'a mut N, specification: &'a mut B) -> Self {
        Self {
            source,
            model,
            net,
            specification,
            indices: HashMap::new(),
            wires: HashMap::new(),
        }
    }

    fn locate(
        &mut self,
        arena: &mut SetArena,
        exports: &mut NetExports,
        owner: TermKey,
        target: &str,
    ) -> Result<Option<RelSet>> {
        let (term, chain, name) = self.address(owner, target)?;
        let Some(set) = arena.model_term_net(self.model, owner, term, &chain, &name) else {
            return Ok(None);
        };
        exports.relocate(arena, self.source, &set, self.net)
    }

    fn address(
        &mut self,
        scope: TermKey,
        name: &str,
    ) -> Result<(TermKey, Vec<(TermKey, LocalCell)>, String)> {
        let at = resolve_through(self.model, scope, name, &mut |term| {
            Ok(Arc::clone(
                self.indices
                    .entry(term)
                    .or_insert_with(|| Arc::new(cell_index(self.model, term))),
            ))
        })?;
        Ok(at.map_or_else(
            || (scope, Vec::new(), name.to_owned()),
            |at| (term_in(self.model, &at.chain), at.chain, at.tail),
        ))
    }

    fn stock_at(&mut self, scope: TermKey, target: &str) -> Result<Stock> {
        let key = (scope, target.to_owned());
        if let Some(stock) = self.wires.get(&key) {
            return Ok(stock.clone());
        }
        let (term, chain, name) = self.address(scope, target)?;
        let (net, offset) = (self.net)(term, &name)?
            .with_context(|| format!("installed-stock target {target} has no proved wire"))?;
        let chain: Vec<_> = chain.into_iter().map(|(_, cell)| cell).collect();
        let ends = climb_and_resolve_named_net(self.source, scope, &chain, net, offset)?;
        let mut stock = Stock::new();
        for end in ends
            .into_iter()
            .filter(|end| end.kind == ComponentKind::Cable)
        {
            let cable = *terms_along(self.source, scope, &end.leaf.chain)
                .last()
                .context("installed stock lacks a cable definition")?;
            let name = render_chain(self.source, scope, &end.leaf.chain);
            stock.insert(name, (self.specification)(cable)?);
        }
        self.wires.insert(key, stock.clone());
        Ok(stock)
    }

    fn first_bad(
        &mut self,
        arena: &SetArena,
        digest: &str,
        allowed: &[String],
        memo: &mut HashMap<String, Option<Witness>>,
        members: &mut HashMap<String, String>,
    ) -> Result<Option<Witness>> {
        if let Some(witness) = memo.get(digest) {
            return Ok(witness.clone());
        }
        let node = arena.node(digest);
        let mut failure = None;
        let violates =
            |stocks: &Stock| stocks.is_empty() || stocks.values().any(|id| !allowed.contains(id));
        for target in &node.tails {
            let stock = self.stock_at(node.term, target)?;
            if violates(&stock) {
                keep_first(
                    &mut failure,
                    Witness {
                        target: target.clone(),
                        stock,
                    },
                    |row| &row.target,
                );
            }
        }
        for group in arena.wire_groups(digest) {
            let stock = self.stock_at(node.term, &group.first)?;
            if violates(&stock) {
                let target = first_member(self.source, arena, &group.members, members)
                    .context("closed stock wire has no authored members")?;
                keep_first(&mut failure, Witness { target, stock }, |row| &row.target);
            }
        }
        for &(cell, ref child) in &node.edges {
            if let Some(witness) = self.first_bad(arena, child, allowed, memo, members)? {
                let prefix = self.source.render_cell(node.term, cell);
                let witness = Witness {
                    target: join(&prefix, &witness.target),
                    stock: witness
                        .stock
                        .into_iter()
                        .map(|(name, stock)| (join(&prefix, &name), stock))
                        .collect(),
                };
                keep_first(&mut failure, witness, |row| &row.target);
            }
        }
        memo.insert(digest.to_owned(), failure.clone());
        Ok(failure)
    }
}

fn first_member(
    source: &impl WireSource,
    arena: &SetArena,
    digest: &str,
    memo: &mut HashMap<String, String>,
) -> Option<String> {
    if let Some(path) = memo.get(digest) {
        return Some(path.clone());
    }
    let node = arena.node(digest);
    let mut first = None;
    for tail in &node.tails {
        keep_first(&mut first, tail.clone(), String::as_str);
    }
    for &(cell, ref child) in &node.edges {
        if let Some(tail) = first_member(source, arena, child, memo) {
            let prefix = source.render_cell(node.term, cell);
            keep_first(&mut first, join(&prefix, &tail), String::as_str);
        }
    }
    if let Some(path) = &first {
        memo.insert(digest.to_owned(), path.clone());
    }
    first
}

/// Fold the complete scoped membership and rank only the first witness of
/// each cumulative clause alongside explicit root clauses. The caller
/// supplies original source clause order and authenticated stock identities.
pub(crate) fn check(
    source: &impl WireSource,
    model: &Model,
    root: &ConstraintSet,
    rules: &[(TermKey, ConstraintObligation)],
    net: &mut impl FnMut(TermKey, &str) -> Result<Option<Wire>>,
    specification: &mut impl FnMut(TermKey) -> Result<String>,
) -> Result<bool> {
    let mut projection = Projection::new(source, model, net, specification);
    let mut arena = SetArena::new();
    let mut exports = NetExports::default();
    let mut members = HashMap::new();
    let mut witnesses = HashMap::new();
    let mut effective = root.clone();
    for (owner, clause) in rules {
        let ConstraintValue::Alternatives(allowed) = &clause.value else {
            return Ok(false);
        };
        if allowed.is_empty() || allowed.iter().any(String::is_empty) {
            return Ok(false);
        }
        let Some(located) = projection.locate(&mut arena, &mut exports, *owner, &clause.target)?
        else {
            return Ok(false);
        };
        let Some(witness) = projection.first_bad(
            &arena,
            &located.digest,
            allowed,
            &mut HashMap::new(),
            &mut members,
        )?
        else {
            continue;
        };
        let prefix = witness
            .target
            .strip_suffix(&clause.target)
            .context("placed stock witness differs from its authored net")?
            .trim_end_matches('/');
        let mut placed = clause.clone();
        placed.scope = Some(prefix.to_owned());
        placed.target = witness.target;
        witnesses.insert(placed.target.clone(), witness.stock);
        effective.obligations.push(placed);
    }
    crate::verilog_constraints::check_installed_stock(&effective, |target| {
        if let Some(stocks) = witnesses.get(target) {
            return Ok(Some(stocks.clone()));
        }
        projection.stock_at(model.root, target).map(Some)
    })
}
