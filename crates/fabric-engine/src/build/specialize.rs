//! The switch tier of one instance on the term track (RT-ARCH-1017, RT-ARCH-954).
//!
//! Every reader of a switch's tier reads it from the bound specification of the switch's part
//! term, so two cells of one part type with two tiers need two terms. A clause `RT_SWITCH_TIER`
//! authored in a block therefore *specializes* the block structure before the term build:
//!
//! - the switch's part type gets a derived type `<part>@#switch_tier=<tier>`, a copy of the part
//!   whose module carries the attribute [`TIER_ATTRIBUTE`] (the bound specification then has the
//!   tier and `tier_overridden`, so its stored key is the one the flat build gives it);
//! - each type on the chain from the authoring block down to the switch gets a derived type
//!   whose cell on the chain is that of the derived child. The authoring block is edited in place:
//!   its clauses hold for every placement of it, so no copy of it is made;
//! - the derived types are exactly the distinct (base type, override set) pairs. The work is
//!   linear in the clauses times the depth of their chains and never in the placements: a clause
//!   on a set of a million switches makes as many derived types as the depth of the chain.
//!
//! The clauses of a block carry over to its derived types (a derived type is the same block with
//! another part below), minus the tier clauses, which are consumed here.
use super::{
    constraints::{render_chain, resolve_from, Whole},
    ids::TermIds,
    parts::{bound_of, Bound},
    scoped::ScopedSets,
    set_nodes::SetArena,
    BuildCx,
};
use anyhow::{bail, ensure, Context, Result};
use fabric_model::normalized::TermKey;
use fabric_verilog::{
    constraints::{
        ConstraintObligation, ConstraintOrigin, ConstraintProperty, ConstraintValue, Evaluated,
    },
    elaborate::BlockDesign,
    specification::{ComponentKind, SpecificationRegistry, SwitchTier},
};
use std::collections::{BTreeMap, BTreeSet};

/// The module attribute of a derived link request: what flat records for a realized request.
pub const REALIZED_ATTRIBUTE: &str = "rt_realized_request";
const REQUEST_SOURCES: &str = "rt_realized_request_sources";

/// One request the term build realized as a cable: the term that places it, the path of its cell
/// below that term, the request's own specification, the stock it became and the origins of the
/// clauses that allowed it (RT-ARCH-122; the per-term form of flat's `link_requests`).
pub type RealizedRequest = (TermKey, String, String, String, Vec<ConstraintOrigin>);

/// The requests a build realized, from its structure alone: a cell whose part type is a derived
/// request. Nothing is listed per placement: a term is placed many times and so are its cells.
pub fn realized_requests(cx: &BuildCx<'_>) -> Result<Vec<RealizedRequest>> {
    let ids = cx.ids();
    let mut out = Vec::new();
    for term in ids.keys() {
        for (index, cell) in ids.block(term).cells.iter().enumerate() {
            let child = ids.child(term, super::LocalCell(index as u32));
            let Some(fact) = cx.design().modules[ids.name(child)]
                .attributes
                .get(REALIZED_ATTRIBUTE)
            else {
                continue;
            };
            let text = |key: &str| -> Result<String> {
                Ok(fact[key]
                    .as_str()
                    .with_context(|| format!("realized request lacks {key}"))?
                    .to_owned())
            };
            let attributes = &cx.design().modules[ids.name(term)].attributes;
            let sources = attributes
                .get(REQUEST_SOURCES)
                .and_then(|requests| requests.get(&cell.local_name))
                .map(|value| serde_json::from_value(value.clone()))
                .transpose()
                .context("realized request sources")?
                .unwrap_or_default();
            out.push((
                term,
                fabric_verilog::identity::HierarchyPath(cell.segments.clone()).canonical(),
                text("request_specification")?,
                text("stock")?,
                sources,
            ));
        }
    }
    Ok(out)
}

pub(crate) fn write_realized_requests(
    cx: &BuildCx<'_>,
    model: &fabric_model::normalized::Model,
    graph: &mut crate::term_graph::TermGraphs,
) -> Result<()> {
    use crate::verilog_link_requests::{LinkRealization, LinkRequests, LINK_REQUEST_ENCODING};

    let mut by_term = BTreeMap::<TermKey, Vec<LinkRealization>>::new();
    for (term, request, specification, stock, sources) in realized_requests(cx)? {
        let placement = resolve_from(cx, term, &request)?.context("realized request cell")?;
        let &[(parent, cell)] = placement.chain.as_slice() else {
            bail!(
                "realized request {request} is not an own cell of term {}",
                term.0
            );
        };
        let child = cx.ids().child(parent, cell);
        let module = &cx.design().modules[cx.ids().name(child)];
        let bound = cx.registry().bind(
            &specification,
            &crate::verilog::port_interfaces(module)?,
            &crate::verilog::parameters(module, None)?,
        )?;
        by_term.entry(term).or_default().push(LinkRealization {
            request,
            request_specification: bound.specification,
            stock,
            sources,
        });
    }
    let mut reports = BTreeMap::new();
    for (base, mut realizations) in by_term {
        realizations.sort_by(|a, b| a.request.cmp(&b.request));
        let report = LinkRequests {
            encoding: LINK_REQUEST_ENCODING.into(),
            realizations,
        };
        reports.insert(
            base,
            crate::model_store::json_text(&serde_json::to_value(report)?)?,
        );
    }
    // Geometry variants borrow the base term's authored cells. Each carries only the
    // placements assigned to that variant, so the base count must not include them.
    for (&term, definition) in &model.terms {
        if model.placement_counts.get(&term).copied().unwrap_or(0) == 0 {
            continue;
        }
        if let Some(report) = reports.get(&definition.variant_of.unwrap_or(term)) {
            graph.set_term_fact(
                term.0.into(),
                crate::model_store::LINK_REQUESTS_FACT,
                report.clone(),
            );
        }
    }
    Ok(())
}

/// The module attribute of a derived switch part: the tier name its bound specification takes.
pub const TIER_ATTRIBUTE: &str = "rt_switch_tier";

/// What an override gives the part it reaches: the tier of a switch, or, for a link request, the
/// cable stocks its `RT_ALLOWED_CABLE_STOCK` clauses allow (their intersection). The request is
/// realized as the first of them in canonical order, the first complete candidate of the flat
/// search (RT-ARCH-122).
#[derive(Debug, Clone, PartialEq, Eq)]
enum Payload {
    Tier(SwitchTier),
    CableMode(String),
    PortPools(super::port_pools::Interfaces),
    Stocks {
        allowed: BTreeSet<String>,
        sources: BTreeSet<ConstraintOrigin>,
    },
}

impl Payload {
    fn key(&self) -> String {
        match self {
            Payload::Tier(tier) => format!(
                "tier:{}",
                crate::verilog::switch_tier_name(*tier).unwrap_or_default()
            ),
            Payload::CableMode(mode) => format!("cable_mode:{mode}"),
            Payload::PortPools(interfaces) => {
                format!(
                    "ports:{}",
                    serde_json::to_string(interfaces).expect("bindings serialize")
                )
            }
            Payload::Stocks { allowed, sources } => {
                let stocks = allowed.iter().cloned().collect::<Vec<_>>().join(",");
                if sources.is_empty() {
                    format!("stock:{stocks}")
                } else {
                    format!("stock:{stocks}:{}", serde_json::to_string(sources).unwrap())
                }
            }
        }
    }

    /// The payload two clauses give one part.
    fn merge(self, other: Payload) -> Result<Payload> {
        match (self, other) {
            (Payload::CableMode(a), Payload::CableMode(b)) => {
                // Both authored clauses remain in the constraint set. For a conflict,
                // the cable selector rejects them together, with the physical name
                // and both origins, before the candidate can become a checked model.
                Ok(Payload::CableMode(a.min(b)))
            }
            (Payload::Tier(a), Payload::Tier(b)) => {
                ensure!(a == b, "conflicting switch tiers on one switch");
                Ok(Payload::Tier(a))
            }
            (
                Payload::Stocks {
                    allowed: a,
                    sources: mut first,
                },
                Payload::Stocks {
                    allowed: b,
                    sources: second,
                },
            ) => {
                let allowed: BTreeSet<String> = a.intersection(&b).cloned().collect();
                ensure!(
                    !allowed.is_empty(),
                    "allowed cable stock on one link_request has an empty intersection"
                );
                first.extend(second);
                Ok(Payload::Stocks {
                    allowed,
                    sources: first,
                })
            }
            _ => bail!("a switch tier and a cable stock name one cell"),
        }
    }
}

/// The overrides below one type, as an interned node: the tier of the type itself (a switch part)
/// and, per own cell that leads to overridden switches, the node below that cell. Equal nodes are
/// one node, so the derived types are as many as the distinct (type, node) pairs and a set of a
/// million switches is as large as the structure it spans.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Node {
    own: Option<Payload>,
    edges: BTreeMap<usize, usize>,
}

#[derive(Default)]
struct Nodes {
    data: Vec<Node>,
    digests: Vec<String>,
    by_key: BTreeMap<String, usize>,
    merged: BTreeMap<(usize, usize), usize>,
}

impl Nodes {
    /// The structural digest of a node: its tier and, per cell, the digest of the node below it,
    /// so it does not depend on the order nodes were made in.
    fn digest_of(&self, node: &Node) -> String {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        let own = node.own.as_ref().map(Payload::key).unwrap_or_default();
        h.update(
            format!(
                "o:{own}
"
            )
            .as_bytes(),
        );
        for (cell, below) in &node.edges {
            h.update(
                format!(
                    "e:{cell}:{}
",
                    self.digests[*below]
                )
                .as_bytes(),
            );
        }
        h.finalize().iter().map(|b| format!("{b:02x}")).collect()
    }

    fn intern(&mut self, node: Node) -> usize {
        let key = self.digest_of(&node);
        if let Some(id) = self.by_key.get(&key) {
            return *id;
        }
        let id = self.data.len();
        self.data.push(node);
        self.digests.push(key.clone());
        self.by_key.insert(key, id);
        id
    }

    /// The node of one chain of cells ending at a switch of `tier`.
    fn chain(&mut self, cells: &[usize], payload: Payload) -> usize {
        let mut below = self.intern(Node {
            own: Some(payload),
            edges: BTreeMap::new(),
        });
        for cell in cells.iter().rev() {
            below = self.intern(Node {
                own: None,
                edges: BTreeMap::from([(*cell, below)]),
            });
        }
        below
    }

    /// The union of two nodes; two tiers for one switch are a conflict.
    fn merge(&mut self, a: usize, b: usize) -> Result<usize> {
        if a == b {
            return Ok(a);
        }
        let key = (a.min(b), a.max(b));
        if let Some(id) = self.merged.get(&key) {
            return Ok(*id);
        }
        let (x, y) = (self.data[a].clone(), self.data[b].clone());
        let own = match (x.own, y.own) {
            (Some(p), Some(q)) => Some(p.merge(q)?),
            (p, q) => p.or(q),
        };
        let mut edges = x.edges;
        for (cell, below) in y.edges {
            let joined = match edges.get(&cell) {
                Some(here) => self.merge(*here, below)?,
                None => below,
            };
            edges.insert(cell, joined);
        }
        let id = self.intern(Node { own, edges });
        self.merged.insert(key, id);
        Ok(id)
    }
}

/// The structure with every `RT_SWITCH_TIER` clause applied, and the clauses without them (those of
/// each block carried to its derived types), or `None` when no clause sets a tier.
pub fn switch_tiers(
    blocks: &BlockDesign,
    evaluated: &Evaluated,
    registry: &SpecificationRegistry,
) -> Result<Option<(BlockDesign, Evaluated)>> {
    specialize(
        blocks,
        evaluated,
        registry,
        StockPolicy::Singleton,
        true,
        None,
        None,
    )
    .map(|(specialized, _)| specialized)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum StockPolicy {
    Singleton,
    NamedStrict,
    NamedWarn,
    Ranked {
        allow_single_slot: bool,
        exact_route_product: bool,
    },
    RankedScoped,
    RequiredRoute {
        ranked: bool,
    },
}

impl StockPolicy {
    fn strict_first_clean(self) -> bool {
        matches!(
            self,
            Self::NamedStrict | Self::RequiredRoute { ranked: false }
        )
    }

    pub(crate) fn ranked(self) -> bool {
        matches!(
            self,
            Self::Ranked { .. } | Self::RankedScoped | Self::RequiredRoute { ranked: true }
        )
    }
}

#[derive(Default)]
pub(crate) struct StockSearch {
    pub(crate) active: bool,
    pub(crate) first_clean: bool,
    pub(crate) preferences: Vec<crate::verilog_constraints::PreferenceAssessment>,
}

/// Establish complete coverage of the placed request leaves without expanding
/// them. The named set plans one stock per exact cell and uses the same domains
/// and candidate order as the authoring resolver.
fn named_stock_plan<'a>(
    cx: &BuildCx<'_>,
    evaluated: &'a Evaluated,
    policy: StockPolicy,
) -> Result<Option<Vec<crate::verilog_link_requests::Slot<'a>>>> {
    use crate::verilog_link_requests::{named_stock_slots, stock_property};

    let scoped = policy == StockPolicy::RankedScoped;
    if !scoped
        && evaluated
            .scoped
            .iter()
            .any(|clause| stock_property(clause.obligation.property))
    {
        return Ok(None);
    }
    let Some(slots) = named_stock_slots(&evaluated.root)? else {
        return Ok(None);
    };
    let has_preferences = scoped || slots.iter().any(|slot| slot.preferences().next().is_some());
    if has_preferences != policy.ranked()
        || (!has_preferences && slots.iter().all(|slot| slot.allowed.len() == 1))
        || (slots.len() < 2
            && !matches!(
                policy,
                StockPolicy::Ranked {
                    allow_single_slot: true,
                    ..
                } | StockPolicy::RankedScoped
                    | StockPolicy::RequiredRoute { .. }
            ))
    {
        return Ok(None);
    }
    if matches!(
        policy,
        StockPolicy::Ranked {
            exact_route_product: true,
            ..
        }
    ) {
        use crate::verilog_route_choice::{exact_named_product, route_choice_property};
        if evaluated
            .scoped
            .iter()
            .any(|clause| route_choice_property(clause.obligation.property))
            || !exact_named_product(&evaluated.root, &slots)
        {
            return Ok(None);
        }
    }
    let ids = cx.ids();
    let mut expected: BTreeMap<TermKey, u128> = BTreeMap::new();
    for slot in &slots {
        let Some(resolved) = resolve_from(cx, ids.root(), &slot.target)? else {
            return Ok(None);
        };
        if !resolved.tail.is_empty() || render_chain(ids, &resolved.chain) != slot.target {
            return Ok(None);
        }
        let Some(&(parent, cell)) = resolved.chain.last() else {
            return Ok(None);
        };
        let leaf = ids.child(parent, cell);
        let bound = cx.get::<Bound>(leaf)?;
        if bound_of(&bound).is_none_or(|b| b.specification.kind != ComponentKind::LinkRequest) {
            return Ok(None);
        }
        *expected.entry(leaf).or_default() += 1;
        for clause in &slot.clauses {
            check_stocks(cx, leaf, clause)?;
        }
    }
    for leaf in ids.keys() {
        let bound = cx.get::<Bound>(leaf)?;
        if bound_of(&bound).is_some_and(|b| b.specification.kind == ComponentKind::LinkRequest)
            && expected.remove(&leaf).unwrap_or(0) != ids.block(leaf).placements
        {
            return Ok(None);
        }
    }
    Ok(Some(slots))
}

/// Root a single module-owned request at its actual placement. Both the source
/// selector and the archive verifier use the canonical named stock search.
pub(crate) fn placed_stock_clause(
    prefix: String,
    mut clause: ConstraintObligation,
) -> ConstraintObligation {
    clause.target = super::least::join(&prefix, &clause.target);
    clause.scope = Some(prefix);
    clause
}

/// Expand scoped cell stock clauses onto concrete placed `LinkRequest` targets
/// alongside root obligations when total requests are within the placed-expansion budget (`<= 64`).
pub(crate) fn placed_stock_constraints(
    cx: &BuildCx<'_>,
    evaluated: &Evaluated,
) -> Result<Option<fabric_verilog::constraints::ConstraintSet>> {
    use crate::verilog_link_requests::stock_property;
    use fabric_verilog::constraints::{ClauseTarget, ObjectKind};

    let has_scoped_cell_stock = evaluated.scoped.iter().any(|entry| {
        stock_property(entry.obligation.property) && entry.obligation.kind == ObjectKind::Cell
    });
    if !has_scoped_cell_stock
        || evaluated.scoped.iter().any(|entry| {
            stock_property(entry.obligation.property) && entry.obligation.kind != ObjectKind::Cell
        })
    {
        return Ok(None);
    }

    let ids = cx.ids();
    let is_request = |term: TermKey| -> Result<bool> {
        let bound = cx.get::<Bound>(term)?;
        Ok(bound_of(&bound).is_some_and(|b| b.specification.kind == ComponentKind::LinkRequest))
    };
    let mut total_requests = 0u128;
    for term in ids.keys() {
        let placements = ids.block(term).placements;
        if placements > 0 && is_request(term)? {
            total_requests = total_requests.saturating_add(placements);
        }
    }
    if total_requests == 0 || total_requests > 64 {
        return Ok(None);
    }

    let sets = cx.get::<ScopedSets>(Whole)?;
    let mut parents = BTreeMap::<TermKey, Vec<(TermKey, super::LocalCell)>>::new();
    for parent in ids.keys().filter(|&term| ids.block(term).placements != 0) {
        for index in 0..ids.block(parent).cells.len() {
            let cell = super::LocalCell(index as u32);
            let child = ids.child(parent, cell);
            parents.entry(child).or_default().push((parent, cell));
        }
    }
    let mut owner_chains = BTreeMap::<TermKey, Vec<super::Chain>>::new();
    let mut placed_clauses = Vec::new();
    for (scoped_index, entry) in evaluated.scoped.iter().enumerate() {
        if !stock_property(entry.obligation.property) || entry.obligation.kind != ObjectKind::Cell {
            continue;
        }
        if !entry.value_sets.is_empty() {
            return Ok(None);
        }
        let author = TermKey(entry.term);
        if !owner_chains.contains_key(&author) {
            let mut chains = Vec::new();
            let mut pending = vec![(author, Vec::new())];
            while let Some((child, path)) = pending.pop() {
                if child == ids.root() {
                    chains.push(path.into_iter().rev().collect::<super::Chain>());
                    continue;
                }
                for &(parent, cell) in parents
                    .get(&child)
                    .context("link_request scope has no parent")?
                {
                    let mut prefix = path.clone();
                    prefix.push((parent, cell));
                    pending.push((parent, prefix));
                }
            }
            chains.sort_unstable();
            owner_chains.insert(author, chains);
        }
        let clause = entry.obligation.as_obligation()?;
        match &entry.obligation.target {
            ClauseTarget::Name(target) => {
                let Some(resolved) = resolve_from(cx, author, target)? else {
                    continue;
                };
                if !resolved.tail.is_empty() || resolved.chain.is_empty() {
                    continue;
                }
                let &(parent, cell) = resolved.chain.last().expect("non-empty chain");
                let leaf = ids.child(parent, cell);
                if !is_request(leaf)? {
                    continue;
                }
                for prefix in &owner_chains[&author] {
                    let mut full = prefix.clone();
                    full.extend_from_slice(&resolved.chain);
                    let mut placed = clause.clone();
                    let prefix_str = render_chain(ids, prefix);
                    placed.target = render_chain(ids, &full);
                    if !prefix_str.is_empty() {
                        placed.scope = Some(prefix_str);
                    }
                    placed_clauses.push(placed);
                }
            }
            ClauseTarget::Set(_) => {
                let Some(rel_set) = &sets.clauses[scoped_index].target else {
                    continue;
                };
                let mut members = Vec::new();
                collect_set_request_leaves(
                    cx,
                    &sets.arena(),
                    &rel_set.digest,
                    &mut Vec::new(),
                    &mut members,
                )?;
                for (rel_chain, leaf) in members {
                    if rel_chain.is_empty() || !is_request(leaf)? {
                        continue;
                    }
                    for prefix in &owner_chains[&author] {
                        let mut full = prefix.clone();
                        full.extend_from_slice(&rel_chain);
                        let mut placed = clause.clone();
                        placed.target = render_chain(ids, &full);
                        placed_clauses.push(placed);
                    }
                }
            }
        }
    }
    let mut root = evaluated.root.clone();
    root.obligations.extend(placed_clauses);
    Ok(Some(root))
}

pub(crate) fn place_warning_stock(
    cx: &BuildCx<'_>,
    evaluated: &Evaluated,
) -> Result<Option<Evaluated>> {
    use fabric_verilog::constraints::ObjectKind;
    let [entry] = evaluated.scoped.as_slice() else {
        return Ok(None);
    };
    let term = TermKey(entry.term);
    if entry.obligation.property != ConstraintProperty::AllowedCableStock
        || entry.obligation.kind != ObjectKind::Cell
        || entry.has_set()
        || !evaluated.scoped_domains.is_empty()
        || evaluated
            .root
            .obligations
            .iter()
            .any(|c| crate::verilog_link_requests::stock_property(c.property))
        || cx.ids().block(term).placements != 1
    {
        return Ok(None);
    }
    let prefix = super::least::natural_prefix(cx, term).context("stock owner has no placement")?;
    let clause = placed_stock_clause(prefix, entry.obligation.as_obligation()?);
    let mut placed = evaluated.clone();
    placed.root.obligations.push(clause);
    placed.scoped.clear();
    Ok(Some(placed))
}

struct LinkRequestPlan {
    active: bool,
    first_clean: bool,
    preferences: Vec<crate::verilog_constraints::PreferenceAssessment>,
    authored_root: Vec<(Vec<usize>, Payload)>,
    authored_scoped: Vec<(TermKey, Vec<usize>, Payload)>,
    consumed_root: BTreeSet<usize>,
    consumed_scoped: BTreeSet<usize>,
}

fn collect_set_request_leaves(
    cx: &BuildCx<'_>,
    arena: &SetArena,
    digest: &str,
    chain: &mut super::Chain,
    out: &mut Vec<(super::Chain, TermKey)>,
) -> Result<()> {
    let view = arena.view(digest);
    ensure!(
        view.tails.is_empty(),
        "cable stock set selector names a pin, net or port"
    );
    if view.own {
        let leaf = match chain.last() {
            Some(&(parent, cell)) => cx.ids().child(parent, cell),
            None => view.term,
        };
        out.push((chain.clone(), leaf));
    }
    for (run, below) in &view.runs {
        for index in run.start..run.end {
            let cell = super::LocalCell(index);
            chain.push((view.term, cell));
            collect_set_request_leaves(cx, arena, below, chain, out)?;
            chain.pop();
        }
    }
    Ok(())
}

fn plan_link_request_stocks(
    cx: &BuildCx<'_>,
    evaluated: &Evaluated,
    policy: StockPolicy,
    retain_request_sources: bool,
) -> Result<Option<LinkRequestPlan>> {
    use crate::verilog_link_requests::{
        candidate_count, candidate_ordinal, ensure_stock_intersections, stock_alternatives,
        stock_picks, stock_preferences, stock_property, Slot,
    };
    use fabric_verilog::constraints::{ClauseTarget, ObjectKind};

    let ids = cx.ids();
    let is_request = |term: TermKey| -> Result<bool> {
        let bound = cx.get::<Bound>(term)?;
        Ok(bound_of(&bound).is_some_and(|b| b.specification.kind == ComponentKind::LinkRequest))
    };
    let mut total_requests = 0u128;
    for term in ids.keys() {
        let placements = ids.block(term).placements;
        if placements > 0 && is_request(term)? {
            total_requests = total_requests.saturating_add(placements);
        }
    }
    if total_requests == 0 {
        return Ok(None);
    }

    let sets = cx.get::<ScopedSets>(Whole)?;
    struct ScopedHit {
        author: TermKey,
        rel_chain: super::Chain,
        clause: ConstraintObligation,
        has_set: bool,
    }
    struct RootHit<'a> {
        chain: super::Chain,
        clause: &'a ConstraintObligation,
    }
    let mut root_hits = Vec::new();
    let mut scoped_hits = Vec::new();
    let mut consumed_root = BTreeSet::new();
    let mut consumed_scoped = BTreeSet::new();

    for (root_index, clause) in evaluated.root.obligations.iter().enumerate() {
        if !stock_property(clause.property) || clause.kind != ObjectKind::Cell {
            continue;
        }
        let Some(resolved) = resolve_from(cx, ids.root(), &clause.target)? else {
            continue;
        };
        if !resolved.tail.is_empty() || resolved.chain.is_empty() {
            continue;
        }
        let &(parent, cell) = resolved.chain.last().expect("non-empty chain");
        let leaf = ids.child(parent, cell);
        if !is_request(leaf)? {
            continue;
        }
        check_stocks(cx, leaf, clause)?;
        consumed_root.insert(root_index);
        root_hits.push(RootHit {
            chain: resolved.chain,
            clause,
        });
    }

    for (scoped_index, entry) in evaluated.scoped.iter().enumerate() {
        if !stock_property(entry.obligation.property) || entry.obligation.kind != ObjectKind::Cell {
            continue;
        }
        let author = TermKey(entry.term);
        let clause = entry.obligation.as_obligation()?;
        match &entry.obligation.target {
            ClauseTarget::Name(target) => {
                let Some(resolved) = resolve_from(cx, author, target)? else {
                    continue;
                };
                if !resolved.tail.is_empty() || resolved.chain.is_empty() {
                    continue;
                }
                let &(parent, cell) = resolved.chain.last().expect("non-empty chain");
                let leaf = ids.child(parent, cell);
                if !is_request(leaf)? {
                    continue;
                }
                check_stocks(cx, leaf, &clause)?;
                consumed_scoped.insert(scoped_index);
                scoped_hits.push(ScopedHit {
                    author,
                    rel_chain: resolved.chain,
                    clause,
                    has_set: false,
                });
            }
            ClauseTarget::Set(_) => {
                let Some(rel_set) = &sets.clauses[scoped_index].target else {
                    consumed_scoped.insert(scoped_index);
                    continue;
                };
                let mut members = Vec::new();
                collect_set_request_leaves(
                    cx,
                    &sets.arena(),
                    &rel_set.digest,
                    &mut Vec::new(),
                    &mut members,
                )?;
                let mut any_request = false;
                for (rel_chain, leaf) in members {
                    if rel_chain.is_empty() || !is_request(leaf)? {
                        continue;
                    }
                    any_request = true;
                    check_stocks(cx, leaf, &clause)?;
                    scoped_hits.push(ScopedHit {
                        author,
                        rel_chain,
                        clause: clause.clone(),
                        has_set: true,
                    });
                }
                if any_request {
                    consumed_scoped.insert(scoped_index);
                }
            }
        }
    }

    if root_hits.is_empty() && scoped_hits.is_empty() {
        return Ok(None);
    }

    let has_scoped = !scoped_hits.is_empty();
    let can_expand_placed =
        total_requests <= 64 && (has_scoped || root_hits.iter().any(|h| !h.chain.is_empty()));

    if can_expand_placed {
        let mut parents = BTreeMap::<TermKey, Vec<(TermKey, super::LocalCell)>>::new();
        if has_scoped {
            for parent in ids.keys().filter(|&term| ids.block(term).placements != 0) {
                for index in 0..ids.block(parent).cells.len() {
                    let cell = super::LocalCell(index as u32);
                    let child = ids.child(parent, cell);
                    parents.entry(child).or_default().push((parent, cell));
                }
            }
        }
        let mut owner_chains = BTreeMap::<TermKey, Vec<super::Chain>>::new();
        for hit in &scoped_hits {
            if owner_chains.contains_key(&hit.author) {
                continue;
            }
            let mut chains = Vec::new();
            let mut pending = vec![(hit.author, Vec::new())];
            while let Some((child, path)) = pending.pop() {
                if child == ids.root() {
                    chains.push(path.into_iter().rev().collect::<super::Chain>());
                    continue;
                }
                for &(parent, cell) in parents
                    .get(&child)
                    .context("link_request scope has no parent")?
                {
                    let mut prefix = path.clone();
                    prefix.push((parent, cell));
                    pending.push((parent, prefix));
                }
            }
            chains.sort_unstable();
            owner_chains.insert(hit.author, chains);
        }

        struct PlacedEntry {
            chain: super::Chain,
            allowed: BTreeSet<String>,
            has_allowed: bool,
            clauses: Vec<ConstraintObligation>,
        }
        let mut placed = BTreeMap::<String, PlacedEntry>::new();
        let mut add_clause = |chain: super::Chain, clause: ConstraintObligation| -> Result<()> {
            let target = render_chain(ids, &chain);
            let entry = placed.entry(target).or_insert_with(|| PlacedEntry {
                chain,
                allowed: BTreeSet::new(),
                has_allowed: false,
                clauses: Vec::new(),
            });
            if clause.property == ConstraintProperty::AllowedCableStock {
                let set: BTreeSet<String> = stock_alternatives(&clause)?.iter().cloned().collect();
                entry.allowed = if !entry.has_allowed {
                    entry.has_allowed = true;
                    set
                } else {
                    entry.allowed.intersection(&set).cloned().collect()
                };
            } else {
                stock_alternatives(&clause)?;
            }
            entry.clauses.push(clause);
            Ok(())
        };

        for hit in &root_hits {
            add_clause(hit.chain.clone(), hit.clause.clone())?;
        }
        for hit in &scoped_hits {
            for prefix in &owner_chains[&hit.author] {
                let mut full = prefix.clone();
                full.extend_from_slice(&hit.rel_chain);
                let mut clause = hit.clause.clone();
                let prefix_str = render_chain(ids, prefix);
                clause.target = render_chain(ids, &full);
                if !hit.has_set && !prefix_str.is_empty() {
                    clause.scope = Some(prefix_str);
                }
                add_clause(full, clause)?;
            }
        }

        if placed.len() as u128 == total_requests && placed.values().all(|entry| entry.has_allowed)
        {
            let slots: Vec<Slot<'_>> = placed
                .iter()
                .map(|(target, entry)| Slot {
                    target: target.clone(),
                    allowed: entry.allowed.clone(),
                    clauses: entry.clauses.iter().collect(),
                })
                .collect();
            let has_multi = slots.iter().any(|slot| slot.allowed.len() > 1);
            let has_pref = slots.iter().any(|slot| slot.preferences().next().is_some());
            if has_pref && !policy.ranked() {
                bail!(
                    "authored preference RT_PREFERRED_CABLE_STOCK requires its manifest objective"
                );
            }
            let has_set = scoped_hits.iter().any(|hit| hit.has_set);
            let has_multiple_clauses = slots
                .iter()
                .any(|slot| slot.clauses.len() > 1 || slot.allowed.is_empty());
            if !has_multi && !has_pref && !has_set && !has_multiple_clauses {
                return Ok(None);
            }
            if let Ok(count) = candidate_count(&slots) {
                let (picks, preferences, active, first_clean) = if has_multi || has_pref {
                    let ordinal = candidate_ordinal(
                        count,
                        Some(slots.iter().map(|slot| slot.target.clone()).collect()),
                    )?;
                    ensure_stock_intersections(&slots, &evaluated.root)?;
                    let picks = stock_picks(&slots, ordinal)?;
                    let preferences = stock_preferences(&slots, &picks)?;
                    (
                        picks.into_iter().map(str::to_owned).collect::<Vec<_>>(),
                        preferences,
                        true,
                        !policy.ranked(),
                    )
                } else {
                    ensure_stock_intersections(&slots, &evaluated.root)?;
                    let picks = slots
                        .iter()
                        .map(|slot| {
                            slot.allowed
                                .iter()
                                .next()
                                .expect("non-empty intersection")
                                .clone()
                        })
                        .collect();
                    (picks, Vec::new(), false, false)
                };
                let mut authored_root = Vec::new();
                for ((_, entry), (slot, stock)) in placed.iter().zip(slots.iter().zip(picks)) {
                    let cells = entry.chain.iter().map(|(_, cell)| cell.index()).collect();
                    let sources = if retain_request_sources {
                        slot.sources().into_iter().collect()
                    } else {
                        BTreeSet::new()
                    };
                    authored_root.push((
                        cells,
                        Payload::Stocks {
                            allowed: [stock].into_iter().collect(),
                            sources,
                        },
                    ));
                }
                return Ok(Some(LinkRequestPlan {
                    active,
                    first_clean,
                    preferences,
                    authored_root,
                    authored_scoped: Vec::new(),
                    consumed_root,
                    consumed_scoped,
                }));
            }
        }
        // Only fall through to legacy path if root_hits alone were incomplete.
        if !has_scoped {
            return Ok(None);
        }
    }

    // Variant-uniform fallback for large repeated scopes (> 64 placements or overflow).
    if root_hits.is_empty() && !scoped_hits.is_empty() {
        struct ScopedSlot {
            author: TermKey,
            rel_chain: super::Chain,
            target: String,
            weight: u128,
            allowed: BTreeSet<String>,
            has_allowed: bool,
            clauses: Vec<ConstraintObligation>,
        }
        let mut by_slot = BTreeMap::<(TermKey, Vec<usize>), ScopedSlot>::new();
        for hit in &scoped_hits {
            let cells: Vec<usize> = hit.rel_chain.iter().map(|(_, c)| c.index()).collect();
            let entry = by_slot
                .entry((hit.author, cells))
                .or_insert_with(|| ScopedSlot {
                    author: hit.author,
                    rel_chain: hit.rel_chain.clone(),
                    target: format!(
                        "{}/{}",
                        ids.name(hit.author),
                        render_chain(ids, &hit.rel_chain)
                    ),
                    weight: ids.block(hit.author).placements,
                    allowed: BTreeSet::new(),
                    has_allowed: false,
                    clauses: Vec::new(),
                });
            if hit.clause.property == ConstraintProperty::AllowedCableStock {
                let set: BTreeSet<String> =
                    stock_alternatives(&hit.clause)?.iter().cloned().collect();
                entry.allowed = if !entry.has_allowed {
                    entry.has_allowed = true;
                    set
                } else {
                    entry.allowed.intersection(&set).cloned().collect()
                };
            } else {
                stock_alternatives(&hit.clause)?;
            }
            entry.clauses.push(hit.clause.clone());
        }
        if by_slot.values().all(|s| s.has_allowed) {
            let slots: Vec<Slot<'_>> = by_slot
                .values()
                .map(|s| Slot {
                    target: s.target.clone(),
                    allowed: s.allowed.clone(),
                    clauses: s.clauses.iter().collect(),
                })
                .collect();
            let has_multi = slots.iter().any(|s| s.allowed.len() > 1);
            let has_pref = slots.iter().any(|s| s.preferences().next().is_some());
            if has_pref && !policy.ranked() {
                bail!(
                    "authored preference RT_PREFERRED_CABLE_STOCK requires its manifest objective"
                );
            }
            let has_set = scoped_hits.iter().any(|hit| hit.has_set);
            let has_multiple_clauses = slots
                .iter()
                .any(|slot| slot.clauses.len() > 1 || slot.allowed.is_empty());
            if !has_multi && !has_pref && !has_set && !has_multiple_clauses {
                return Ok(None);
            }
            let count = candidate_count(&slots)?;
            ensure_stock_intersections(&slots, &evaluated.root)?;
            let (picks, active, first_clean) = if has_multi || has_pref {
                let ordinal = candidate_ordinal(
                    count,
                    Some(slots.iter().map(|slot| slot.target.clone()).collect()),
                )?;
                let picks = stock_picks(&slots, ordinal)?;
                (
                    picks.into_iter().map(str::to_owned).collect::<Vec<_>>(),
                    true,
                    !policy.ranked(),
                )
            } else {
                let picks = slots
                    .iter()
                    .map(|s| s.allowed.iter().next().expect("non-empty").clone())
                    .collect();
                (picks, false, false)
            };
            let mut preferences = Vec::new();
            let mut authored_scoped = Vec::new();
            for ((slot_info, slot), stock) in by_slot.values().zip(&slots).zip(picks) {
                for pref in slot.preferences() {
                    let assessment = crate::verilog_constraints::assess_named_stock(pref, &stock)?;
                    let copies = usize::try_from(slot_info.weight).unwrap_or(1).min(4096);
                    for _ in 0..copies {
                        preferences.push(assessment.clone());
                    }
                }
                let cells = slot_info
                    .rel_chain
                    .iter()
                    .map(|(_, cell)| cell.index())
                    .collect();
                let sources = if retain_request_sources {
                    slot.sources().into_iter().collect()
                } else {
                    BTreeSet::new()
                };
                authored_scoped.push((
                    slot_info.author,
                    cells,
                    Payload::Stocks {
                        allowed: [stock].into_iter().collect(),
                        sources,
                    },
                ));
            }
            return Ok(Some(LinkRequestPlan {
                active,
                first_clean,
                preferences,
                authored_root: Vec::new(),
                authored_scoped,
                consumed_root,
                consumed_scoped,
            }));
        }
    }
    Ok(None)
}

pub(crate) fn specialize(
    blocks: &BlockDesign,
    evaluated: &Evaluated,
    registry: &SpecificationRegistry,
    policy: StockPolicy,
    retain_request_sources: bool,
    selected_modes: Option<&mut BTreeMap<String, String>>,
    scoped_passive_defaults: Option<&super::port_pools::CableChoices>,
) -> Result<(Option<(BlockDesign, Evaluated)>, StockSearch)> {
    let consumes = |p: ConstraintProperty| {
        matches!(
            p,
            ConstraintProperty::SwitchTier
                | ConstraintProperty::AllowedCableStock
                | ConstraintProperty::PreferredCableStock
        ) || (selected_modes.is_some() && super::passive_requirements::hard_requirement(p))
    };
    if !evaluated
        .scoped
        .iter()
        .any(|o| consumes(o.obligation.property))
        && !evaluated
            .root
            .obligations
            .iter()
            .any(|o| consumes(o.property))
    {
        if policy != StockPolicy::Singleton {
            let check_cx = BuildCx::new(blocks, registry)?;
            for term in check_cx.ids().keys() {
                if check_cx.ids().block(term).placements > 0 {
                    let bound = check_cx.get::<Bound>(term)?;
                    if bound_of(&bound)
                        .is_some_and(|b| b.specification.kind == ComponentKind::LinkRequest)
                    {
                        let path = super::power::first_path(&check_cx, term)
                            .unwrap_or_else(|| check_cx.ids().name(term).to_owned());
                        bail!(
                            "link_request {path} requires RT_ALLOWED_CABLE_STOCK on its cell; \
                             RT_PREFERRED_CABLE_STOCK only ranks allowed stock and never supplies one"
                        );
                    }
                }
            }
        }
        return Ok((None, StockSearch::default()));
    }
    let cx = BuildCx::for_compilation(blocks, registry)?.with_scoped(evaluated);
    let ids = cx.ids();
    // The overrides each authoring block states, by the cells of the chains they name.
    let mut authored: BTreeMap<TermKey, usize> = BTreeMap::new();
    let mut nodes = Nodes::default();
    // Path validation reports malformed or infeasible routes in its normal order.
    // A successful solver result is the only source of passive cable overrides.
    if let Some(choices) = scoped_passive_defaults {
        add_mode_choices(&cx, ids.root(), "", choices, &mut nodes, &mut authored)?;
    } else if selected_modes.is_some()
        && evaluated
            .root
            .obligations
            .iter()
            .any(|o| super::passive_requirements::hard_requirement(o.property))
        && !super::model_checks::has_pools(&cx)?
    {
        let mode_eval;
        let mode_ref = if evaluated.root.obligations.iter().any(|o| {
            super::passive_requirements::is_orthogonal_non_mode_clause(o.property)
                && !crate::verilog_link_requests::stock_property(o.property)
        }) || evaluated.scoped.iter().any(|c| {
            super::passive_requirements::is_orthogonal_non_mode_clause(c.obligation.property)
                && !crate::verilog_link_requests::stock_property(c.obligation.property)
        }) {
            let mut filtered = evaluated.clone();
            filtered.root.obligations.retain(|o| {
                !super::passive_requirements::is_orthogonal_non_mode_clause(o.property)
                    || crate::verilog_link_requests::stock_property(o.property)
            });
            filtered.scoped.retain(|c| {
                !super::passive_requirements::is_orthogonal_non_mode_clause(c.obligation.property)
                    || crate::verilog_link_requests::stock_property(c.obligation.property)
            });
            mode_eval = filtered;
            &mode_eval
        } else {
            evaluated
        };
        let has_mode_prefs = mode_ref.root.obligations.iter().any(|o| {
            matches!(
                o.property,
                ConstraintProperty::PreferredMode
                    | ConstraintProperty::PreferredCableStock
                    | ConstraintProperty::AllowedCableStock
            )
        }) || mode_ref.scoped.iter().any(|c| {
            matches!(
                c.obligation.property,
                ConstraintProperty::PreferredMode
                    | ConstraintProperty::PreferredCableStock
                    | ConstraintProperty::AllowedCableStock
            )
        });
        if !has_mode_prefs {
            if let Ok(Some((_, modes))) =
                super::passive_requirements::named_path_modes(&cx, mode_ref, &[])
            {
                for (chain, mode) in modes {
                    let cells = chain.iter().map(|cell| cell.index()).collect::<Vec<_>>();
                    let one = nodes.chain(&cells, Payload::CableMode(mode));
                    let combined = match authored.get(&ids.root()) {
                        Some(&previous) => nodes.merge(previous, one)?,
                        None => one,
                    };
                    authored.insert(ids.root(), combined);
                }
            }
        }
    }
    // The clauses of the blocks (a path or a set of cells each), then those written outside any
    // block (the root's, which name cells by their path from the top).
    let sets = cx.get::<ScopedSets>(Whole)?;
    struct Clause {
        author: TermKey,
        obligation: ConstraintObligation,
        set_index: Option<usize>,
        scoped_index: Option<usize>,
        root_index: Option<usize>,
    }
    let mut clauses: Vec<Clause> = Vec::new();
    for (index, clause) in evaluated
        .scoped
        .iter()
        .enumerate()
        .filter(|(_, c)| consumes(c.obligation.property))
    {
        let c = &clause.obligation;
        clauses.push(Clause {
            author: TermKey(clause.term),
            obligation: ConstraintObligation {
                target: c.target.name().unwrap_or_default().to_owned(),
                kind: c.kind,
                property: c.property,
                value: c.value.clone(),
                origins: c.origins.clone(),
                is_default: c.is_default,
                scope: c.scope.clone(),
            },
            set_index: clause.obligation.target.name().is_none().then_some(index),
            scoped_index: Some(index),
            root_index: None,
        });
    }
    for (index, o) in evaluated
        .root
        .obligations
        .iter()
        .enumerate()
        .filter(|(_, o)| consumes(o.property))
    {
        clauses.push(Clause {
            author: ids.root(),
            obligation: o.clone(),
            set_index: None,
            scoped_index: None,
            root_index: Some(index),
        });
    }
    use crate::verilog_link_requests::{
        candidate_count, candidate_ordinal, ensure_stock_intersections, located, named_stock_axis,
        stock_alternatives, stock_picks, stock_preferences, stock_property,
    };
    let named_product = if matches!(
        policy,
        StockPolicy::NamedStrict | StockPolicy::NamedWarn | StockPolicy::RequiredRoute { .. }
    ) || policy.ranked()
    {
        named_stock_plan(&cx, evaluated, policy)?
    } else {
        None
    };
    let (chosen, preferences) = if let Some(slots) = &named_product {
        let ordinal = candidate_ordinal(
            candidate_count(slots)?,
            Some(slots.iter().map(|slot| slot.target.clone()).collect()),
        )?;
        ensure_stock_intersections(slots, &evaluated.root)?;
        let picks = stock_picks(slots, ordinal)?;
        let preferences = stock_preferences(slots, &picks)?;
        let chosen = slots
            .iter()
            .zip(picks)
            .map(|(slot, stock)| (slot.target.as_str(), (stock, slot.sources())))
            .collect();
        (chosen, preferences)
    } else {
        (BTreeMap::new(), Vec::new())
    };
    let scoped_request_plan = if named_product.is_none() {
        plan_link_request_stocks(&cx, evaluated, policy, retain_request_sources)?
    } else {
        None
    };
    let ranked_clause = if matches!(policy, StockPolicy::Ranked { .. })
        && named_product.is_none()
        && scoped_request_plan.is_none()
        && !evaluated
            .scoped
            .iter()
            .any(|clause| stock_property(clause.obligation.property))
    {
        named_stock_axis(&evaluated.root).map(|(_, preference)| preference)
    } else {
        None
    };
    let mut ranked_alternatives = None;
    let mut made = Made::default();
    let mut memo: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut consumed_scoped: BTreeSet<usize> = BTreeSet::new();
    let mut consumed_root: BTreeSet<usize> = BTreeSet::new();
    if named_product.is_some() {
        consumed_root.extend(evaluated.root.obligations.iter().enumerate().filter_map(
            |(index, clause)| {
                (clause.property == ConstraintProperty::PreferredCableStock).then_some(index)
            },
        ));
    }
    if let Some(plan) = &scoped_request_plan {
        for (cells, payload) in &plan.authored_root {
            let one = nodes.chain(cells, payload.clone());
            let joined = match authored.get(&ids.root()) {
                Some(&prior) => nodes.merge(prior, one)?,
                None => one,
            };
            authored.insert(ids.root(), joined);
        }
        for (author, cells, payload) in &plan.authored_scoped {
            let one = nodes.chain(cells, payload.clone());
            let joined = match authored.get(author) {
                Some(&prior) => nodes.merge(prior, one)?,
                None => one,
            };
            authored.insert(*author, joined);
        }
        consumed_root.extend(&plan.consumed_root);
        consumed_scoped.extend(&plan.consumed_scoped);
    }
    let mut named_stock_target = None;
    for clause in clauses {
        let Clause {
            author,
            obligation,
            set_index,
            scoped_index,
            root_index,
        } = clause;
        if scoped_request_plan.is_some() && stock_property(obligation.property) {
            continue;
        }
        if selected_modes.is_some()
            && matches!(
                obligation.property,
                ConstraintProperty::RequireMode | ConstraintProperty::RequireRateBps
            )
        {
            if set_index.is_none() {
                if let Some(choices) =
                    super::passive_requirements::required_configurations(&cx, author, &obligation)?
                {
                    for (path, mode) in choices {
                        let one = nodes.chain(&path, Payload::CableMode(mode));
                        let joined = match authored.get(&author) {
                            Some(&prior) => nodes.merge(prior, one).with_context(|| {
                                format!("conflicting overrides on {}", obligation.target)
                            })?,
                            None => one,
                        };
                        authored.insert(author, joined);
                    }
                }
            }
            // Keep the authored rule for validation and saved constraint evidence.
            continue;
        }
        let mut payload = match obligation.property {
            ConstraintProperty::SwitchTier => Payload::Tier(
                crate::verilog_constraints::switch_tier_of_clause(&obligation)?,
            ),
            ConstraintProperty::PreferredCableStock => continue,
            _ => {
                let ConstraintValue::Alternatives(values) = &obligation.value else {
                    continue;
                };
                Payload::Stocks {
                    allowed: values.iter().cloned().collect(),
                    sources: retain_request_sources
                        .then(|| obligation.origins.iter().cloned().collect())
                        .unwrap_or_default(),
                }
            }
        };
        if matches!(payload, Payload::Stocks { .. }) {
            made.stock_clauses += 1;
        }
        let one = match set_index {
            Some(index) => {
                // A set of cells: its nodes are walked term by term, a run of equal cells once.
                let Some(root) = &sets.clauses[index].target else {
                    // an empty set holds for nothing
                    consumed_scoped.extend(scoped_index);
                    continue;
                };
                let arena = sets.arena();
                from_set(
                    &cx,
                    &arena,
                    &root.digest,
                    &payload,
                    &mut nodes,
                    &mut memo,
                    &obligation,
                )?
            }
            None => {
                let resolved = resolve_from(&cx, author, &obligation.target)?;
                let Some(resolved) = resolved.filter(|r| r.tail.is_empty() && !r.chain.is_empty())
                else {
                    if matches!(payload, Payload::Tier(_)) {
                        bail!(
                            "RT_SWITCH_TIER requires a fabric switch: {} names none in block {}",
                            obligation.target,
                            ids.name(author)
                        );
                    }
                    continue;
                };
                let (leaf_parent, leaf_cell) = *resolved.chain.last().expect("a chain has a cell");
                let leaf = ids.child(leaf_parent, leaf_cell);
                if !leaf_fits(&cx, leaf, &payload)? {
                    ensure!(
                        !matches!(payload, Payload::Tier(_)),
                        "RT_SWITCH_TIER requires a fabric switch: {} is not one",
                        obligation.target
                    );
                    // A cable stock on a cable is a constraint to validate, not a request.
                    continue;
                }
                check_stocks(&cx, leaf, &obligation)?;
                if let (Some(_), Payload::Stocks { allowed, sources }) = (root_index, &mut payload)
                {
                    if let Some((stock, origins)) = chosen.get(obligation.target.as_str()) {
                        *allowed = [(*stock).to_owned()].into_iter().collect();
                        if retain_request_sources {
                            sources.extend(origins.iter().cloned());
                        }
                    } else if allowed.len() > 1 {
                        named_stock_target = Some(obligation.target.clone());
                    }
                    if let Some((index, preference)) = ranked_clause
                        .filter(|(_, preference)| preference.target == obligation.target)
                    {
                        located(preference, stock_alternatives(preference))?;
                        check_stocks(&cx, leaf, preference)?;
                        if retain_request_sources {
                            sources.extend(preference.origins.iter().cloned());
                        }
                        ranked_alternatives = Some((index, preference, allowed.clone()));
                        named_stock_target = Some(obligation.target.clone());
                    }
                }
                // The chain from the authoring block: each step a cell of the term reached so far.
                let cells: Vec<usize> = resolved
                    .chain
                    .iter()
                    .map(|(_, cell)| cell.index())
                    .collect();
                nodes.chain(&cells, payload)
            }
        };
        consumed_scoped.extend(scoped_index);
        consumed_root.extend(root_index);
        let joined = match authored.get(&author) {
            Some(here) => nodes
                .merge(*here, one)
                .with_context(|| format!("conflicting overrides on {}", obligation.target))?,
            None => one,
        };
        authored.insert(author, joined);
    }
    if authored.is_empty() && consumed_scoped.is_empty() && consumed_root.is_empty() {
        if policy != StockPolicy::Singleton {
            for term in ids.keys() {
                if ids.block(term).placements > 0 {
                    let bound = cx.get::<Bound>(term)?;
                    if bound_of(&bound)
                        .is_some_and(|b| b.specification.kind == ComponentKind::LinkRequest)
                    {
                        let path = super::power::first_path(&cx, term)
                            .unwrap_or_else(|| ids.name(term).to_owned());
                        bail!(
                            "link_request {path} requires RT_ALLOWED_CABLE_STOCK on its cell; \
                             RT_PREFERRED_CABLE_STOCK only ranks allowed stock and never supplies one"
                        );
                    }
                }
            }
        }
        return Ok((None, StockSearch::default()));
    }
    let warn_first_clean = policy == StockPolicy::NamedWarn
        && named_stock_target.as_ref().is_some_and(|target| {
            crate::verilog_link_requests::named_allowed_stock_axis(&evaluated.root)
                .is_some_and(|clause| clause.target == *target)
        });
    let mut stock_alternatives = 0;
    for node in &nodes.data {
        let Some(Payload::Stocks {
            allowed: stocks, ..
        }) = &node.own
        else {
            continue;
        };
        if stocks.len() == 1 {
            continue;
        }
        // One authored clause supplies the stock alternatives. The lowest
        // stock ID at every target gives flat's first canonical candidate.
        // Lower and check the selected stock's own facts before admitting it.
        if (!policy.strict_first_clean() && !warn_first_clean && ranked_alternatives.is_none())
            || made.stock_clauses != 1
        {
            return Err(stock_search_refusal(blocks.tree.flat_instances()));
        }
        stock_alternatives = stocks.len();
    }
    let mut stock_search = if let Some(plan) = scoped_request_plan {
        StockSearch {
            active: plan.active,
            first_clean: plan.first_clean,
            preferences: plan.preferences,
        }
    } else {
        StockSearch {
            active: stock_alternatives > 0 || named_product.is_some(),
            first_clean: warn_first_clean || (!policy.ranked() && named_product.is_some()),
            preferences,
        }
    };
    if let Some(target) = named_stock_target {
        if let Some((index, clause, stocks)) = ranked_alternatives {
            ensure!(
                made.stock_clauses == 1,
                stock_search_refusal(blocks.tree.flat_instances())
            );
            made.stock_ordinal =
                crate::verilog_link_requests::stock_candidate_ordinal(stocks.len(), Some(&target))?;
            let stock = stocks
                .iter()
                .nth(made.stock_ordinal)
                .context("no cable stock at the candidate ordinal")?;
            stock_search
                .preferences
                .push(crate::verilog_constraints::assess_named_stock(
                    clause, stock,
                )?);
            stock_search.active = true;
            consumed_root.insert(index);
        } else {
            made.stock_ordinal = crate::verilog_link_requests::stock_candidate_ordinal(
                stock_alternatives,
                Some(&target),
            )?;
        }
    }
    let design = apply_overrides(blocks, &ids, &authored, &nodes, &mut made)?;
    if policy != StockPolicy::Singleton {
        let post_cx = BuildCx::new(&design, registry)?;
        for term in post_cx.ids().keys() {
            if post_cx.ids().block(term).placements > 0 {
                let bound = post_cx.get::<Bound>(term)?;
                if bound_of(&bound)
                    .is_some_and(|b| b.specification.kind == ComponentKind::LinkRequest)
                {
                    let path = super::power::first_path(&post_cx, term)
                        .unwrap_or_else(|| post_cx.ids().name(term).to_owned());
                    bail!(
                        "link_request {path} requires RT_ALLOWED_CABLE_STOCK on its cell; \
                         RT_PREFERRED_CABLE_STOCK only ranks allowed stock and never supplies one"
                    );
                }
            }
        }
    }
    if let Some(selected) = selected_modes {
        *selected = std::mem::take(&mut made.cable_modes);
    }
    // The clauses by the dense keys of the new structure; a derived type has those of its base.

    let new_ids = TermIds::new(&design.tree, &design.top)?;
    let evaluated = rebind_evaluated_scopes(
        &ids,
        &new_ids,
        &made,
        evaluated,
        &consumed_scoped,
        &consumed_root,
    );
    Ok((Some((design, evaluated)), stock_search))
}

pub(crate) fn stock_search_refusal(instances: u128) -> anyhow::Error {
    super::uncomposed::refusal(
        instances,
        "the realization of link requests (`verilog_link_requests::realize`)",
        "step 6",
    )
}

/// Whether the part a payload reaches is of the kind it is for: a fabric switch for a tier, a link
/// request for cable stocks.
fn leaf_fits(cx: &BuildCx<'_>, term: TermKey, payload: &Payload) -> Result<bool> {
    match payload {
        Payload::Tier(_) => is_fabric_switch(cx, term),
        Payload::PortPools(_) | Payload::CableMode(_) => Ok(false),
        Payload::Stocks { .. } => {
            let bound = cx.get::<Bound>(term)?;
            Ok(
                bound_of(&bound)
                    .is_some_and(|b| b.specification.kind == ComponentKind::LinkRequest),
            )
        }
    }
}

/// Every stock a link request's clause names is a known, compatible cable stock (the flat
/// realization checks each authored id, not only the intersection).
fn check_stocks(cx: &BuildCx<'_>, term: TermKey, clause: &ConstraintObligation) -> Result<()> {
    if !crate::verilog_link_requests::stock_property(clause.property) {
        return Ok(());
    }
    let ConstraintValue::Alternatives(stocks) = &clause.value else {
        return Ok(());
    };
    let bound = cx.get::<Bound>(term)?;
    let Some(bound) = bound_of(&bound) else {
        return Ok(());
    };
    for id in stocks {
        crate::verilog_link_requests::validate_stock_id(
            clause,
            &bound.specification,
            cx.registry(),
            id,
        )?;
    }
    Ok(())
}

/// Whether a term is a fabric switch (an NVLink enclosure is not).
fn is_fabric_switch(cx: &BuildCx<'_>, term: TermKey) -> Result<bool> {
    let bound = cx.get::<Bound>(term)?;
    Ok(bound_of(&bound).is_some_and(|b| {
        b.specification.kind == ComponentKind::Switch
            && b.specification.switch_tier != Some(SwitchTier::Nvlink)
    }))
}

/// The override node of a set of cells: for the set node `digest` at its term, the tier of the
/// term itself when its own cell is a member, and per run of own cells the node below. A run of
/// cells with one node below is walked once per cell of the run, the cells of the term itself, and
/// a node is made once per digest, so the work follows the structure of the set.
fn from_set(
    cx: &BuildCx<'_>,
    arena: &SetArena,
    digest: &str,
    payload: &Payload,
    nodes: &mut Nodes,
    memo: &mut BTreeMap<(String, String), usize>,
    obligation: &ConstraintObligation,
) -> Result<usize> {
    let tier_name = payload.key();
    if let Some(done) = memo.get(&(digest.to_owned(), tier_name.clone())) {
        return Ok(*done);
    }
    let view = arena.view(digest);
    ensure!(
        view.tails.is_empty(),
        "RT_SWITCH_TIER requires a fabric switch: {} names a pin, net or port",
        obligation.source_description()
    );
    if view.own {
        ensure!(
            leaf_fits(cx, view.term, payload)?,
            "{} requires a {}: {} is not one",
            obligation.property.name(),
            match payload {
                Payload::Tier(_) => "fabric switch",
                Payload::PortPools(_) => "physical port pool",
                Payload::CableMode(_) => "cable",
                Payload::Stocks { .. } => "link_request",
            },
            obligation.source_description()
        );
        check_stocks(cx, view.term, obligation)?;
    }
    let mut edges = BTreeMap::new();
    for (run, below) in &view.runs {
        let child = from_set(cx, arena, below, payload, nodes, memo, obligation)?;
        for cell in run.start..run.end {
            edges.insert(cell as usize, child);
        }
    }
    let id = nodes.intern(Node {
        own: view.own.then(|| payload.clone()),
        edges,
    });
    memo.insert((digest.to_owned(), tier_name), id);
    Ok(id)
}

/// Specialize the sparse authored owner paths, sharing one term for each
/// distinct binding vector and reusing every unchanged child.
pub(crate) fn named_port_bindings(
    blocks: &BlockDesign,
    bindings: super::port_pools::PlacedPools,
    scoped: Option<&Evaluated>,
) -> Result<(
    BlockDesign,
    super::port_pools::SelectedPools,
    Option<Evaluated>,
)> {
    let ids = TermIds::new(&blocks.tree, &blocks.top)?;
    let mut nodes = Nodes::default();
    let mut root = None;
    for (cells, interfaces) in bindings {
        let node = nodes.chain(&cells, Payload::PortPools(interfaces));
        root = Some(if let Some(root) = root {
            nodes.merge(root, node)?
        } else {
            node
        });
    }
    let root = root.context("named ports have no placed owners")?;
    let authored = BTreeMap::from([(ids.root(), root)]);
    let mut made = Made::default();
    let design = apply_overrides(blocks, &ids, &authored, &nodes, &mut made)?;
    let terms = TermIds::new(&design.tree, &design.top)?;
    let selected = terms
        .keys()
        .filter_map(|term| {
            made.port_bindings
                .remove(terms.name(term))
                .map(|interfaces| (term, interfaces))
        })
        .collect();
    let empty = BTreeSet::new();
    let rebound = scoped
        .map(|evaluated| rebind_evaluated_scopes(&ids, &terms, &made, evaluated, &empty, &empty));
    Ok((design, selected, rebound))
}

pub(crate) fn fill_hard_cable_modes(
    cx: &BuildCx<'_>,
    scoped: &Evaluated,
    objectives: &[String],
    already_specialized: &BTreeMap<String, String>,
    chosen: &mut super::port_pools::CableChoices,
) -> Result<()> {
    use fabric_verilog::constraints::{
        ClauseTarget, ConstraintObligation, ConstraintProperty as P, ObjectKind,
    };
    let mut mode_eval = scoped.clone();
    mode_eval
        .root
        .obligations
        .retain(|o| !super::passive_requirements::is_orthogonal_non_mode_clause(o.property));
    mode_eval.scoped.retain(|c| {
        !super::passive_requirements::is_orthogonal_non_mode_clause(c.obligation.property)
    });
    // A fixed installation has no mode choice to specialize. Its requirements,
    // including the distinct authored aliases of a failed net, are checked
    // against the realized wiring by fixed_cable_requirements.
    let has_preference = mode_eval
        .root
        .obligations
        .iter()
        .any(|o| o.property == P::PreferredMode)
        || mode_eval
            .scoped
            .iter()
            .any(|c| c.obligation.property == P::PreferredMode);
    if !has_preference && objectives.is_empty() {
        let mut has_mode_choice = false;
        for term in cx.ids().keys() {
            let part = cx.get::<Bound>(term)?;
            if bound_of(&part).is_some_and(|bound| {
                bound.specification.kind == ComponentKind::Cable
                    && crate::verilog::cable_terminal_modes(bound).nth(1).is_some()
            }) {
                has_mode_choice = true;
                break;
            }
        }
        if !has_mode_choice {
            return Ok(());
        }
    }
    let root = cx.ids().root();
    let merge_cable_choices = |choices: super::port_pools::CableChoices,
                               chosen: &mut super::port_pools::CableChoices|
     -> Result<()> {
        for (name, cfg) in choices.modes {
            if already_specialized.contains_key(&name) || chosen.modes.contains_key(&name) {
                continue;
            }
            if let Some(at) = resolve_from(cx, root, &name)? {
                if at.tail.is_empty() && !at.chain.is_empty() {
                    let term = crate::build::constraints::term_of(cx.ids(), &at.chain);
                    let bound = cx.get::<Bound>(term)?;
                    if let Some(bound) = bound_of(&bound) {
                        if cx.required_cable_mode(term).is_none()
                            && crate::verilog::cable_terminal_modes(bound).nth(1).is_some()
                        {
                            chosen.modes.insert(name, cfg);
                        }
                    }
                }
            }
        }
        for default in choices.defaults {
            if let Some(existing) = chosen.defaults.iter_mut().find(|d| d.term == default.term) {
                for (k, v) in default.modes {
                    existing.modes.entry(k).or_insert(v);
                }
            } else {
                chosen.defaults.push(default);
            }
        }
        for assessment in choices.assessments {
            if !chosen.assessments.iter().any(|e| e == &assessment) {
                chosen.assessments.push(assessment);
            }
        }
        super::passive_requirements::sort_assessments(&mut chosen.assessments);
        Ok(())
    };
    if let Some((choices, _)) =
        super::passive_requirements::named_path_modes(cx, &mode_eval, objectives)?
    {
        merge_cable_choices(choices, chosen)?;
        return Ok(());
    }

    let is_mode_or_req = |property: P| {
        super::passive_requirements::hard_requirement(property) || property == P::PreferredMode
    };
    let mut work: Vec<(TermKey, String, ConstraintObligation)> = Vec::new();
    for o in mode_eval
        .root
        .obligations
        .iter()
        .filter(|o| o.kind == ObjectKind::Net && is_mode_or_req(o.property))
    {
        work.push((root, String::new(), o.clone()));
    }
    let mut prefix_cache: BTreeMap<TermKey, Option<String>> = BTreeMap::new();
    let mut get_prefix = |t: TermKey| -> Option<String> {
        prefix_cache
            .entry(t)
            .or_insert_with(|| {
                if t == root {
                    Some(String::new())
                } else {
                    super::whole_model_checks::least_placement_by(
                        cx,
                        t,
                        super::whole_model_checks::compare_cable_prefixes,
                    )
                }
            })
            .clone()
    };
    if !mode_eval.scoped.is_empty() {
        let sets_opt = if mode_eval.scoped.iter().any(|c| c.has_set()) {
            Some(cx.get::<ScopedSets>(Whole)?)
        } else {
            None
        };
        for s in &mode_eval.scoped {
            let o = &s.obligation;
            if o.kind != ObjectKind::Net || !is_mode_or_req(o.property) {
                continue;
            }
            let owner = TermKey(s.term);
            let Some(owner_prefix) = get_prefix(owner) else {
                continue;
            };
            match &o.target {
                ClauseTarget::Name(_) => {
                    work.push((owner, owner_prefix, o.as_obligation()?));
                }
                ClauseTarget::Set(set_ref) => {
                    let sets = sets_opt.as_ref().context("missing ScopedSets")?;
                    let mut arena = sets.arena();
                    let mut found_set = None;
                    for (idx, orig) in scoped.scoped.iter().enumerate() {
                        if orig.term == s.term
                            && orig.obligation.property == o.property
                            && orig.obligation.target == ClauseTarget::Set(set_ref.clone())
                        {
                            found_set = sets.clauses[idx].target.clone();
                            break;
                        }
                    }
                    let Some(rel_set) = found_set else {
                        continue;
                    };
                    let mut exports = super::set_nodes::NetExports::default();
                    let mut net_of = |term, name: &str| {
                        let point = super::constraints::selected_wire(cx, term, name)
                            .and_then(|wire| {
                                cx.design().nets.types[cx.ids().name(term)].class_of_wire(wire)
                            })
                            .map(|(net, offset)| (super::internal::LocalNet(net), offset));
                        Ok(point)
                    };
                    let located_digest =
                        match exports.relocate(&mut arena, cx, &rel_set, &mut net_of)? {
                            Some(rel) => rel.digest,
                            None => rel_set.digest,
                        };
                    let mut visited: BTreeSet<(String, String)> = BTreeSet::new();
                    let mut stack = vec![(located_digest, String::new())];
                    while let Some((digest, pfx)) = stack.pop() {
                        if o.property != P::PreferredMode
                            && !visited.insert((digest.clone(), pfx.clone()))
                        {
                            continue;
                        }
                        let v = arena.view(&digest);
                        for tail in &v.tails {
                            let rel_net = super::least::join(&pfx, tail);
                            let mut cloned = o.clone();
                            cloned.target = ClauseTarget::Name(rel_net);
                            work.push((owner, owner_prefix.clone(), cloned.as_obligation()?));
                        }
                        for group in arena.wire_groups(&digest) {
                            let rel_net = super::least::join(&pfx, &group.first);
                            let mut cloned = o.clone();
                            cloned.target = ClauseTarget::Name(rel_net);
                            work.push((owner, owner_prefix.clone(), cloned.as_obligation()?));
                        }
                        for (run, below) in &v.runs {
                            for idx in run.start..run.end {
                                let cell_name = super::constraints::render_chain(
                                    cx.ids(),
                                    &[(v.term, super::LocalCell(idx))],
                                );
                                stack.push((below.clone(), super::least::join(&pfx, &cell_name)));
                            }
                        }
                    }
                }
            }
        }
    }

    let parents = cx.get::<super::scoped::ScopedParents>(Whole)?;
    let mut placed_constraints = mode_eval.root.clone();
    placed_constraints
        .obligations
        .retain(|o| !(o.kind == ObjectKind::Net && is_mode_or_req(o.property)));
    let mut net_cables: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut hard_net_cables: BTreeSet<String> = BTreeSet::new();
    let mut direct_chains: BTreeMap<String, (TermKey, Vec<super::LocalCell>, String, bool)> =
        BTreeMap::new();
    let mut preferred_obs: Vec<ConstraintObligation> = Vec::new();
    let mut preferred_obs_seen: std::collections::HashSet<(String, Option<String>)> =
        std::collections::HashSet::new();
    let mut root_cable_names: BTreeSet<String> = BTreeSet::new();
    let mut overridden_scopes: BTreeSet<TermKey> = BTreeSet::new();
    let mut raw_block_rules: Vec<(
        TermKey,
        ConstraintObligation,
        BTreeSet<(TermKey, Vec<super::LocalCell>, Vec<super::LocalCell>)>,
    )> = Vec::new();
    let mut placed_ob_index: std::collections::HashMap<(String, Option<String>), usize> =
        std::collections::HashMap::new();
    for (idx, existing) in placed_constraints.obligations.iter().enumerate() {
        placed_ob_index.insert((existing.id(), existing.scope.clone()), idx);
    }
    let mut insert_placed_ob = |placed: ConstraintObligation| {
        let key = (placed.id(), placed.scope.clone());
        if let Some(&idx) = placed_ob_index.get(&key) {
            let existing = &mut placed_constraints.obligations[idx];
            existing.origins.extend(placed.origins);
            existing.origins.sort();
            existing.origins.dedup();
            false
        } else {
            let idx = placed_constraints.obligations.len();
            placed_constraints.obligations.push(placed);
            placed_ob_index.insert(key, idx);
            true
        }
    };
    for (start, start_prefix, mut clause) in work {
        let is_hard = super::passive_requirements::hard_requirement(clause.property);
        let rel_target = clause.target.clone();
        let at = resolve_from(cx, start, &rel_target)?;
        let (chain, net_term, net_name) = match &at {
            Some(at) => (
                at.chain.iter().map(|&(_, cell)| cell).collect::<Vec<_>>(),
                super::constraints::term_of(cx.ids(), &at.chain),
                at.tail.as_str(),
            ),
            None => (Vec::new(), start, rel_target.as_str()),
        };
        let module = cx.ids().name(net_term);
        let resolve_exported_cables =
            |local_net: super::internal::LocalNet,
             offset: u64,
             leaves: &mut BTreeSet<(TermKey, Vec<super::LocalCell>, Vec<super::LocalCell>)>|
             -> Result<()> {
                for end in super::wiring::climb_and_resolve_named_net(
                    cx, start, &chain, local_net, offset,
                )?
                .into_iter()
                .filter(|end| end.kind == ComponentKind::Cable)
                {
                    leaves.insert((start, end.leaf.chain, Vec::new()));
                }
                if start != root {
                    if let Some((exp_net, exp_off)) =
                        super::wiring::named_net_export_in(cx, start, &chain, local_net, offset)?
                    {
                        let mut open =
                            vec![(start, exp_net, exp_off, Vec::<super::LocalCell>::new())];
                        let mut seen = std::collections::HashSet::from([(
                            start,
                            exp_net,
                            exp_off,
                            Vec::<super::LocalCell>::new(),
                        )]);
                        while let Some((t, n, off, author_rel)) = open.pop() {
                            for (parent, cells) in parents.get(t.0 as usize).into_iter().flatten() {
                                for &cell in cells {
                                    if let Some((above, bit)) =
                                        super::wiring::WireSource::named_net_above(
                                            cx, *parent, cell, n, off,
                                        )?
                                    {
                                        let mut next_rel = Vec::with_capacity(1 + author_rel.len());
                                        next_rel.push(cell);
                                        next_rel.extend_from_slice(&author_rel);
                                        if !seen.insert((*parent, above, bit, next_rel.clone())) {
                                            continue;
                                        }
                                        let p_ends = super::wiring::climb_and_resolve_named_net(
                                            cx,
                                            *parent,
                                            &[],
                                            above,
                                            bit,
                                        )?;
                                        for e in p_ends
                                            .into_iter()
                                            .filter(|e| e.kind == ComponentKind::Cable)
                                        {
                                            if !e.leaf.chain.starts_with(&next_rel) {
                                                leaves.insert((
                                                    *parent,
                                                    e.leaf.chain,
                                                    next_rel.clone(),
                                                ));
                                            }
                                        }
                                        if *parent != root
                                            && super::wiring::WireSource::named_net_has_exit(
                                                cx, *parent, above, bit,
                                            )?
                                        {
                                            open.push((*parent, above, bit, next_rel));
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                Ok(())
            };
        let witnesses: BTreeSet<(TermKey, Vec<super::LocalCell>, Vec<super::LocalCell>)> =
            if let Some(wire) = super::constraints::selected_wire(cx, net_term, net_name) {
                let Some((class, offset)) = cx.design().nets.types[module].class_of_wire(wire)
                else {
                    continue;
                };
                let mut leaves = BTreeSet::new();
                resolve_exported_cables(super::internal::LocalNet(class), offset, &mut leaves)?;
                leaves
            } else if let Some(cables) =
                super::passive_requirements::closed_bus_cables(cx, start, &rel_target)?
            {
                cables.into_iter().map(|c| (start, c, Vec::new())).collect()
            } else if !net_name.contains('[') {
                let mut leaves = BTreeSet::new();
                if let Some((_, bus)) =
                    cx.design().modules[module].netnames.iter().find(|(id, n)| {
                        fabric_model::identifier_escape::escape(id) == net_name && n.bits.len() > 1
                    })
                {
                    for bit in bus.bits.iter() {
                        if let fabric_verilog::elaborate::Bit::Wire(wire) = bit {
                            if let Some((class, offset)) =
                                cx.design().nets.types[module].class_of_wire(wire)
                            {
                                resolve_exported_cables(
                                    super::internal::LocalNet(class),
                                    offset,
                                    &mut leaves,
                                )?;
                            }
                        }
                    }
                }
                if leaves.is_empty() {
                    continue;
                }
                leaves
            } else {
                continue;
            };
        if start == root {
            let full_target = super::least::join(&start_prefix, &rel_target);
            clause.target = full_target.clone();
            if clause.property == P::PreferredMode {
                preferred_obs.push(clause.clone());
            }
            insert_placed_ob(clause.clone());
            for (_, c_chain, _) in witnesses {
                let rel_name = super::wiring::render_chain(cx, start, &c_chain);
                net_cables
                    .entry(clause.target.clone())
                    .or_default()
                    .insert(rel_name.clone());
                if is_hard {
                    hard_net_cables.insert(rel_name.clone());
                }
                root_cable_names.insert(rel_name.clone());
                direct_chains
                    .entry(rel_name.clone())
                    .or_insert((start, c_chain, rel_name, false));
            }
        } else {
            for (base_term, c_chain, _) in &witnesses {
                if c_chain.len() >= 2 {
                    let terms = super::wiring::terms_along(cx, *base_term, c_chain);
                    for &intermediate in terms.iter().skip(1).take(terms.len().saturating_sub(2)) {
                        if intermediate != root && intermediate != *base_term {
                            overridden_scopes.insert(intermediate);
                        }
                    }
                }
            }
            raw_block_rules.push((start, clause, witnesses));
        }
    }
    for cable in root_cable_names.iter().chain(already_specialized.keys()) {
        if let Some(at) = resolve_from(cx, root, cable)? {
            for &(owner, _) in &at.chain {
                if owner != root {
                    overridden_scopes.insert(owner);
                }
            }
        }
    }
    let mut shared_preferred_blocks: Vec<(TermKey, String, ConstraintObligation, String)> =
        Vec::new();
    let mut placement_prefixes_cache: BTreeMap<TermKey, Vec<String>> = BTreeMap::new();
    let mut placements_of = |t: TermKey| -> Vec<String> {
        placement_prefixes_cache
            .entry(t)
            .or_insert_with(|| {
                if t == root {
                    return vec![String::new()];
                }
                let mut out = Vec::new();
                for context in super::placement_runs::contexts_of(cx, t) {
                    for rank in 0..super::placement_runs::count(&context) {
                        let chain = super::placement_runs::chain_at(&context, rank);
                        out.push(render_chain(cx.ids(), &chain));
                    }
                }
                out
            })
            .clone()
    };
    let mut closed_domain_cache: BTreeMap<(TermKey, Vec<super::LocalCell>), bool> = BTreeMap::new();
    if !raw_block_rules.is_empty() {
        for (start, clause, witnesses) in raw_block_rules {
            let is_hard = super::passive_requirements::hard_requirement(clause.property);
            if witnesses.is_empty() {
                for prefix in placements_of(start) {
                    let mut placed = clause.clone();
                    placed.target = super::least::join(&prefix, &clause.target);
                    placed.scope = Some(prefix.clone());
                    if placed.property == P::PreferredMode
                        && preferred_obs_seen.insert((placed.id(), placed.scope.clone()))
                    {
                        preferred_obs.push(placed.clone());
                    }
                    insert_placed_ob(placed);
                }
                continue;
            }
            for (base_term, c_chain, author_rel) in witnesses {
                let c_rel_name = super::wiring::render_chain(cx, base_term, &c_chain);
                let author_rel_name = if author_rel.is_empty() {
                    String::new()
                } else {
                    super::wiring::render_chain(cx, base_term, &author_rel)
                };
                let net_rel_from_base = super::least::join(&author_rel_name, &clause.target);
                let placements = cx.ids().block(base_term).placements;
                let any_overridden = super::wiring::terms_along(cx, base_term, &c_chain)
                    .into_iter()
                    .any(|t| overridden_scopes.contains(&t));
                let shared_scope = if base_term != root && placements > 1 && !any_overridden {
                    if let Some(&cached) = closed_domain_cache.get(&(base_term, c_chain.clone())) {
                        cached
                    } else {
                        let closed = super::passive_requirements::closed_hard_cable_domain(
                            cx,
                            base_term,
                            &c_chain,
                            &c_rel_name,
                        )?
                        .is_some();
                        closed_domain_cache.insert((base_term, c_chain.clone()), closed);
                        closed
                    }
                } else {
                    false
                };
                if shared_scope {
                    let Some(rep_prefix) = get_prefix(base_term) else {
                        continue;
                    };
                    let scope_prefix = super::least::join(&rep_prefix, &author_rel_name);
                    let mut placed = clause.clone();
                    placed.target = super::least::join(&rep_prefix, &net_rel_from_base);
                    placed.scope = Some(scope_prefix);
                    if placed.property == P::PreferredMode {
                        shared_preferred_blocks.push((
                            base_term,
                            author_rel_name.clone(),
                            clause.clone(),
                            c_rel_name.clone(),
                        ));
                    }
                    let full_name = super::least::join(&rep_prefix, &c_rel_name);
                    net_cables
                        .entry(placed.target.clone())
                        .or_default()
                        .insert(full_name.clone());
                    if is_hard {
                        hard_net_cables.insert(full_name.clone());
                    }
                    direct_chains
                        .entry(full_name)
                        .or_insert((base_term, c_chain, c_rel_name, true));
                    insert_placed_ob(placed);
                } else {
                    for prefix in placements_of(base_term) {
                        let scope_prefix = super::least::join(&prefix, &author_rel_name);
                        let mut placed = clause.clone();
                        placed.target = super::least::join(&prefix, &net_rel_from_base);
                        placed.scope = Some(scope_prefix);
                        if placed.property == P::PreferredMode
                            && preferred_obs_seen.insert((placed.id(), placed.scope.clone()))
                        {
                            preferred_obs.push(placed.clone());
                        }
                        let full_name = super::least::join(&prefix, &c_rel_name);
                        net_cables
                            .entry(placed.target.clone())
                            .or_default()
                            .insert(full_name.clone());
                        if is_hard {
                            hard_net_cables.insert(full_name.clone());
                        }
                        if !direct_chains.contains_key(&full_name) {
                            direct_chains.insert(
                                full_name,
                                (base_term, c_chain.clone(), c_rel_name.clone(), false),
                            );
                        }
                        insert_placed_ob(placed);
                    }
                }
            }
        }
    }

    if shared_preferred_blocks.is_empty()
        && !direct_chains.values().any(|(_, _, _, shared)| *shared)
    {
        if let Some(choices) = super::passive_requirements::choose_placed_path_modes(
            cx,
            root,
            &placed_constraints,
            objectives,
        )? {
            merge_cable_choices(choices, chosen)?;
            return Ok(());
        }
    }

    let bound_lookup = |term: TermKey| -> Result<
        Option<std::sync::Arc<fabric_verilog::specification::BoundSpecification>>,
    > {
        let bound = cx.get::<Bound>(term)?;
        Ok(bound.as_ref().clone())
    };
    let selector =
        crate::verilog_constraints::CableModeConstraints::new(&placed_constraints, objectives);
    let indexed_selector = selector.index_net_cables(&net_cables);
    let mut selected_modes: BTreeMap<String, crate::verilog_constraints::ConfiguredCable> =
        BTreeMap::new();
    let mut shared_selected_modes: BTreeMap<
        (TermKey, String),
        crate::verilog_constraints::ConfiguredCable,
    > = BTreeMap::new();
    let mut shared_defaults: BTreeMap<TermKey, super::passive_requirements::CableModes> =
        BTreeMap::new();
    for (full_name, (start, chain, rel_name, shared_scope)) in direct_chains {
        if let Some(prev) = chosen.modes.get(&full_name) {
            selected_modes.insert(full_name, prev.clone());
            continue;
        }
        let candidates = if let Some(closed) =
            super::passive_requirements::closed_hard_cable_domain(cx, start, &chain, &rel_name)?
        {
            closed
        } else if let Some(open) = super::constraint_validation::cable_candidates_for_scope(
            cx,
            parents.as_slice(),
            start,
            &chain,
            &rel_name,
            &bound_lookup,
        )? {
            open
        } else {
            continue;
        };
        if candidates.is_empty() && !hard_net_cables.contains(&full_name) {
            continue;
        }
        let term = chain.iter().fold(start, |t, &cell| cx.ids().child(t, cell));
        let bound = cx.get::<Bound>(term)?;
        let Some(bound) = bound_of(&bound) else {
            continue;
        };
        let has_preferred = preferred_obs.iter().any(|ob| {
            net_cables
                .get(&ob.target)
                .is_some_and(|cs| cs.contains(&full_name))
        }) || shared_preferred_blocks
            .iter()
            .any(|(s_term, _, _, c_rn)| *s_term == start && c_rn == &rel_name);
        if crate::verilog::cable_terminal_modes(bound).nth(1).is_none()
            && !has_preferred
            && !hard_net_cables.contains(&full_name)
        {
            continue;
        }
        let (_, unknown) = crate::verilog_cable_rows::cable_length(&full_name, bound)?;
        let configured = indexed_selector.select(&full_name, &candidates, unknown.as_deref())?;
        selected_modes.insert(full_name.clone(), configured.clone());
        if shared_scope {
            shared_selected_modes.insert((start, rel_name.clone()), configured.clone());
        }
        if !already_specialized.contains_key(&full_name)
            && cx.required_cable_mode(term).is_none()
            && crate::verilog::cable_terminal_modes(bound).nth(1).is_some()
        {
            if shared_scope {
                shared_defaults
                    .entry(start)
                    .or_default()
                    .insert(rel_name, configured);
            } else {
                chosen.modes.insert(full_name, configured);
            }
        }
    }
    for (term, modes) in shared_defaults {
        if let Some(existing) = chosen.defaults.iter_mut().find(|d| d.term == term) {
            for (k, v) in modes {
                existing.modes.entry(k).or_insert(v);
            }
        } else {
            chosen
                .defaults
                .push(super::passive_requirements::DefaultModes {
                    term,
                    definition: cx.ids().name(term).to_owned(),
                    modes,
                });
        }
    }
    if !preferred_obs.is_empty() || !shared_preferred_blocks.is_empty() {
        let mut by_key: std::collections::HashMap<(String, String), Vec<usize>> =
            std::collections::HashMap::new();
        for (idx, existing) in chosen.assessments.iter().enumerate() {
            by_key
                .entry((existing.target.clone(), existing.cable.clone()))
                .or_default()
                .push(idx);
        }
        let mut push_assessment = |assessment: crate::verilog_constraints::PreferenceAssessment| {
            let key = (assessment.target.clone(), assessment.cable.clone());
            let indices = by_key.entry(key).or_default();
            if !indices
                .iter()
                .any(|&idx| chosen.assessments[idx] == assessment)
            {
                let idx = chosen.assessments.len();
                chosen.assessments.push(assessment);
                indices.push(idx);
            }
        };
        for ob in &preferred_obs {
            if let Some(cables) = net_cables.get(&ob.target) {
                for cable in cables {
                    if let Some(cfg) = selected_modes.get(cable) {
                        push_assessment(crate::verilog_constraints::assess_network_preference(
                            ob, cable, &cfg.mode,
                        )?);
                    }
                }
            }
        }
        for (base_term, author_rel_name, rule, c_rel_name) in &shared_preferred_blocks {
            for prefix in placements_of(*base_term) {
                let author_prefix = super::least::join(&prefix, author_rel_name);
                let mut placed = rule.clone();
                placed.target = super::least::join(&author_prefix, &rule.target);
                placed.scope = Some(author_prefix);
                let full_cable = super::least::join(&prefix, c_rel_name);
                if let Some(cfg) = selected_modes
                    .get(&full_cable)
                    .or_else(|| shared_selected_modes.get(&(*base_term, c_rel_name.clone())))
                {
                    push_assessment(crate::verilog_constraints::assess_network_preference(
                        &placed,
                        &full_cable,
                        &cfg.mode,
                    )?);
                }
            }
        }
        super::passive_requirements::sort_assessments(&mut chosen.assessments);
    }
    Ok(())
}

/// Reuse the ordinary cable-mode override for each concrete physical choice.
pub(crate) fn pool_cable_modes(
    cx: &BuildCx<'_>,
    choices: &super::port_pools::CableChoices,
    scoped: Option<&Evaluated>,
) -> Result<(
    BlockDesign,
    BTreeMap<String, String>,
    Option<Evaluated>,
    BTreeMap<String, String>,
)> {
    let mut nodes = Nodes::default();
    let mut authored = BTreeMap::new();
    add_mode_choices(cx, cx.ids().root(), "", choices, &mut nodes, &mut authored)?;
    ensure!(!authored.is_empty(), "mode choices have no cable");
    let mut made = Made::default();
    let design = apply_overrides(cx.design(), cx.ids(), &authored, &nodes, &mut made)?;
    let evaluated = scoped
        .map(|scoped| {
            let terms = TermIds::new(&design.tree, &design.top)?;
            let declared: BTreeMap<_, _> = scoped
                .scoped
                .iter()
                .map(|entry| entry.term)
                .chain(scoped.scoped_domains.iter().map(|entry| entry.term))
                .map(|term| (cx.ids().name(TermKey(term)), TermKey(term)))
                .collect();
            let mut placing = BTreeMap::<TermKey, Vec<TermKey>>::new();
            for term in terms.keys() {
                if let Some(&author) = declared.get(made.base_of(terms.name(term))) {
                    placing.entry(author).or_default().push(term);
                }
            }
            for author in declared.into_values() {
                let effective = placing
                    .get(&author)
                    .context("mode choices lost the declaring block")?;
                ensure!(
                    effective
                        .iter()
                        .map(|&term| terms.block(term).placements)
                        .sum::<u128>()
                        == cx.ids().block(author).placements,
                    "mode choices changed the declaring block population"
                );
            }
            rebind_passive_scopes(cx.ids(), &terms, &made, scoped, &placing)
        })
        .transpose()?;
    Ok((design, made.cable_modes, evaluated, made.base))
}

pub(crate) fn block_cable_modes(
    cx: &BuildCx<'_>,
    evaluated: &Evaluated,
    choices: &super::passive_requirements::BlockChoices,
) -> Result<BlockModeSpecialization> {
    use super::passive_requirements::{BlockChoices, BlockSelection, SharedModeScope};
    use crate::verilog_isolation::plane_members::Binding;
    let mut nodes = Nodes::default();
    let mut authored = BTreeMap::new();
    let mut owners = BTreeMap::new();
    let mut repeated_owners = BTreeSet::new();
    match choices {
        BlockChoices::Joint {
            authors,
            owner,
            modes,
            ..
        } => {
            owners.extend(authors.iter().map(|(&term, label)| (label.as_str(), term)));
            repeated_owners.extend(authors.keys().copied());
            add_mode_choices(cx, *owner, "", modes, &mut nodes, &mut authored)?;
        }

        BlockChoices::Shared {
            authors,
            modes,
            scope,
        } => {
            let placed = *scope != SharedModeScope::Unique;
            owners.extend(authors.iter().map(|(&term, label)| (label.as_str(), term)));
            for default in &modes.defaults {
                add_mode_paths(
                    cx,
                    default.term,
                    "",
                    &default.modes,
                    &mut nodes,
                    &mut authored,
                )?;
            }
            // A per-type edit is justified only when the same selected
            // mode covers every concrete occurrence of its cable cell.
            let mut shared = BTreeMap::<(TermKey, super::LocalCell), (Option<&str>, u128)>::new();
            let mut selections = Vec::new();
            for (name, mode) in &modes.modes {
                let at =
                    resolve_from(cx, cx.ids().root(), name)?.context("selected cable is absent")?;
                let &(owner, cell) = at.chain.last().context("selected cable has no parent")?;
                ensure!(
                    at.tail.is_empty(),
                    "shared passive path cable has a different physical owner"
                );
                let (selected, count) =
                    shared.entry((owner, cell)).or_insert((Some(&mode.mode), 0));
                if selected.is_some_and(|selected| selected != mode.mode) {
                    ensure!(placed, "shared passive path cable has different modes");
                    *selected = None;
                }
                *count += 1;
                if placed {
                    selections.push((at.chain, mode.mode.as_str()));
                }
            }
            // A single proved mode still shares the old per-type override.
            // Mixed candidates need sparse overrides at their exact placements.
            let mut sparse = BTreeSet::new();
            for ((owner, cell), (mode, count)) in shared {
                if let Some(mode) = mode.filter(|_| count == cx.ids().block(owner).placements) {
                    add_mode_node(owner, &[cell.index()], mode, &mut nodes, &mut authored)?;
                } else {
                    ensure!(
                        placed,
                        "shared passive path cable has a different physical owner"
                    );
                    sparse.insert((owner, cell));
                }
            }
            for (chain, mode) in selections {
                if chain.last().is_some_and(|cell| sparse.contains(cell)) {
                    let cells: Vec<_> = chain.iter().map(|&(_, cell)| cell.index()).collect();
                    add_mode_node(cx.ids().root(), &cells, mode, &mut nodes, &mut authored)?;
                }
            }
        }
        BlockChoices::Independent(choices) => {
            for choice in choices {
                let scope = choice.author;
                owners.insert(choice.definition.as_str(), scope);
                match &choice.selection {
                    BlockSelection::Uniform(modes) => {
                        add_mode_choices(cx, scope, "", modes, &mut nodes, &mut authored)?
                    }
                    BlockSelection::Repeated(repeated) => {
                        repeated_owners.insert(scope);
                        if let Some((_, default)) = &repeated.default {
                            add_mode_choices(
                                cx,
                                scope,
                                "",
                                &default.choices,
                                &mut nodes,
                                &mut authored,
                            )?;
                        }
                        for (prefix, case) in &repeated.named {
                            add_mode_choices(
                                cx,
                                cx.ids().root(),
                                prefix,
                                &case.choices,
                                &mut nodes,
                                &mut authored,
                            )?;
                        }
                    }
                }
            }
        }
    }
    let mut made = Made::default();
    let design = apply_overrides(cx.design(), cx.ids(), &authored, &nodes, &mut made)?;
    let terms = TermIds::new(&design.tree, &design.top)?;
    let mut by_author = BTreeMap::<TermKey, Vec<TermKey>>::new();
    for term in terms.keys() {
        if let Some(&scope) = owners.get(made.base_of(terms.name(term))) {
            by_author.entry(scope).or_default().push(term);
        }
    }
    let mut bindings = BTreeMap::new();
    let bind_shared = match choices {
        BlockChoices::Shared {
            scope: SharedModeScope::ClosedNest,
            ..
        } => true,
        BlockChoices::Shared {
            scope: SharedModeScope::Placed,
            ..
        } => by_author.values().any(|keys| keys.len() > 1),
        _ => false,
    };
    for author in owners.values() {
        let keys = by_author
            .get(author)
            .context("selected passive modes lost their declaring block")?;
        ensure!(
            keys.iter()
                .map(|&term| terms.block(term).placements)
                .sum::<u128>()
                == cx.ids().block(*author).placements,
            "selected passive modes lost placements of their declaring block"
        );
        if bind_shared || repeated_owners.contains(author) {
            bindings.insert(
                author.0,
                keys.iter()
                    .map(|&term| Binding {
                        term: term.0,
                        definition: terms.name(term).to_owned(),
                    })
                    .collect(),
            );
        }
    }
    let evaluated = rebind_passive_scopes(cx.ids(), &terms, &made, evaluated, &by_author)?;
    Ok(BlockModeSpecialization {
        design,
        evaluated,
        modes: made.cable_modes,
        bindings,
    })
}

fn rebind_evaluated_scopes(
    old_ids: &TermIds<'_>,
    new_ids: &TermIds<'_>,
    made: &Made,
    evaluated: &Evaluated,
    consumed_scoped: &BTreeSet<usize>,
    consumed_root: &BTreeSet<usize>,
) -> Evaluated {
    let mut by_base: BTreeMap<&str, Vec<TermKey>> = BTreeMap::new();
    for term in new_ids.keys() {
        by_base
            .entry(made.base_of(new_ids.name(term)))
            .or_default()
            .push(term);
    }
    let rebind_set =
        |set: &mut fabric_verilog::constraints::SetRef, old_term: u32, new_term: u32| {
            if set.scope == old_term {
                set.scope = new_term;
            } else if let Some(mapped) = by_base
                .get(old_ids.name(TermKey(set.scope)))
                .and_then(|v| v.first())
            {
                set.scope = mapped.0;
            }
        };
    let mut scoped = Vec::new();
    for (position, clause) in evaluated.scoped.iter().enumerate() {
        if consumed_scoped.contains(&position) {
            continue;
        }
        let base = old_ids.name(TermKey(clause.term));
        for &key in by_base.get(base).into_iter().flatten() {
            let mut copy = clause.clone();
            copy.term = key.0;
            if let fabric_verilog::constraints::ClauseTarget::Set(set) = &mut copy.obligation.target
            {
                rebind_set(set, clause.term, key.0);
            }
            for set in &mut copy.value_sets {
                rebind_set(set, clause.term, key.0);
            }
            scoped.push(copy);
        }
    }
    let mut scoped_domains = Vec::new();
    for domain in &evaluated.scoped_domains {
        let base = old_ids.name(TermKey(domain.term));
        for &key in by_base.get(base).into_iter().flatten() {
            let mut copy = domain.clone();
            copy.term = key.0;
            scoped_domains.push(copy);
        }
    }
    let mut out = evaluated.clone();
    out.scoped = scoped;
    let mut position = 0usize;
    out.root.obligations.retain(|_| {
        position += 1;
        !consumed_root.contains(&(position - 1))
    });
    out.scoped_domains = scoped_domains;
    out
}

fn rebind_passive_scopes(
    old_ids: &TermIds<'_>,
    new_ids: &TermIds<'_>,
    made: &Made,
    evaluated: &Evaluated,
    by_author: &BTreeMap<TermKey, Vec<TermKey>>,
) -> Result<Evaluated> {
    let mut by_base: BTreeMap<&str, Vec<TermKey>> = BTreeMap::new();
    for term in new_ids.keys() {
        by_base
            .entry(made.base_of(new_ids.name(term)))
            .or_default()
            .push(term);
    }
    let rebind_set =
        |set: &mut fabric_verilog::constraints::SetRef, old_term: u32, new_term: u32| {
            if set.scope == old_term {
                set.scope = new_term;
            } else if let Some(mapped) = by_base
                .get(old_ids.name(TermKey(set.scope)))
                .and_then(|v| v.first())
            {
                set.scope = mapped.0;
            }
        };
    let mut evaluated = evaluated.clone();
    let mut scoped = Vec::new();
    for clause in &evaluated.scoped {
        let keys = match by_author.get(&TermKey(clause.term)) {
            Some(keys) => keys,
            None if super::passive_requirements::is_orthogonal_non_mode_clause(
                clause.obligation.property,
            ) =>
            {
                by_base
                    .get(old_ids.name(TermKey(clause.term)))
                    .context("passive path choices do not cover the declaring block")?
            }
            None => anyhow::bail!("passive path choices do not cover the declaring block"),
        };
        for key in keys {
            let mut placed = clause.clone();
            placed.term = key.0;
            if let fabric_verilog::constraints::ClauseTarget::Set(set) =
                &mut placed.obligation.target
            {
                rebind_set(set, clause.term, key.0);
            }
            for set in &mut placed.value_sets {
                rebind_set(set, clause.term, key.0);
            }
            scoped.push(placed);
        }
    }
    evaluated.scoped = scoped;
    let mut domains = Vec::new();
    for domain in &evaluated.scoped_domains {
        let keys = by_author
            .get(&TermKey(domain.term))
            .or_else(|| by_base.get(old_ids.name(TermKey(domain.term))))
            .context("passive path choices do not cover the declaring domain block")?;
        for key in keys {
            let mut placed = domain.clone();
            placed.term = key.0;
            domains.push(placed);
        }
    }
    evaluated.scoped_domains = domains;
    Ok(evaluated)
}

pub(crate) struct BlockModeSpecialization {
    pub(crate) design: BlockDesign,
    pub(crate) evaluated: Evaluated,
    pub(crate) modes: BTreeMap<String, String>,
    pub(crate) bindings: BTreeMap<u32, Vec<crate::verilog_isolation::plane_members::Binding>>,
}

fn add_mode_choices(
    cx: &BuildCx<'_>,
    scope: TermKey,
    prefix: &str,
    choices: &super::port_pools::CableChoices,
    nodes: &mut Nodes,
    authored: &mut BTreeMap<TermKey, usize>,
) -> Result<()> {
    for default in &choices.defaults {
        add_mode_paths(cx, default.term, "", &default.modes, nodes, authored)?;
    }
    add_mode_paths(cx, scope, prefix, &choices.modes, nodes, authored)
}

fn add_mode_paths(
    cx: &BuildCx<'_>,
    scope: TermKey,
    prefix: &str,
    modes: &BTreeMap<String, crate::verilog_constraints::ConfiguredCable>,
    nodes: &mut Nodes,
    authored: &mut BTreeMap<TermKey, usize>,
) -> Result<()> {
    #[derive(Default)]
    struct ModeTrie {
        mode: Option<String>,
        edges: BTreeMap<usize, ModeTrie>,
    }

    impl ModeTrie {
        fn insert(&mut self, cells: &[usize], mode: &str) {
            let mut cur = self;
            for &cell in cells {
                cur = cur.edges.entry(cell).or_default();
            }
            cur.mode = Some(match cur.mode.take() {
                Some(prev) => prev.min(mode.to_owned()),
                None => mode.to_owned(),
            });
        }

        fn intern(self, nodes: &mut Nodes) -> usize {
            let own = self.mode.map(Payload::CableMode);
            let mut edges = BTreeMap::new();
            for (cell, child) in self.edges {
                edges.insert(cell, child.intern(nodes));
            }
            nodes.intern(Node { own, edges })
        }
    }

    if modes.is_empty() {
        return Ok(());
    }
    let mut trie = ModeTrie::default();
    for (name, mode) in modes {
        let path = super::least::join(prefix, name);
        let at = resolve_from(cx, scope, &path)?.context("selected cable is absent")?;
        ensure!(
            at.tail.is_empty() && !at.chain.is_empty(),
            "selected cable has no physical path"
        );
        let cells: Vec<_> = at.chain.into_iter().map(|(_, cell)| cell.index()).collect();
        trie.insert(&cells, &mode.mode);
    }
    let batch = trie.intern(nodes);
    let root = match authored.get(&scope) {
        Some(&root) => nodes.merge(root, batch)?,
        None => batch,
    };
    authored.insert(scope, root);
    Ok(())
}

fn add_mode_node(
    scope: TermKey,
    cells: &[usize],
    mode: &str,
    nodes: &mut Nodes,
    authored: &mut BTreeMap<TermKey, usize>,
) -> Result<()> {
    let node = nodes.chain(cells, Payload::CableMode(mode.to_owned()));
    let root = match authored.get(&scope) {
        Some(&root) => nodes.merge(root, node)?,
        None => node,
    };
    authored.insert(scope, root);
    Ok(())
}

fn apply_overrides(
    blocks: &BlockDesign,
    ids: &TermIds<'_>,
    authored: &BTreeMap<TermKey, usize>,
    nodes: &Nodes,
    made: &mut Made,
) -> Result<BlockDesign> {
    let mut tree = blocks.tree.clone();
    let mut modules = blocks.modules.clone();
    let mut nets = blocks.nets.clone();
    // Authoring blocks lowest first, so a block's own edits are in place before another block
    // derives a copy of it.
    let mut order: Vec<TermKey> = authored.keys().copied().collect();
    order.sort_by_key(|term| ids.block(*term).height);
    for author in order {
        let name = ids.name(author).to_owned();
        for (cell, below) in nodes.data[authored[&author]].edges.clone() {
            let child = tree.types[&name].cells[cell].module_type.clone();
            let derived = made.derive(&child, below, nodes, &mut tree, &mut modules, &mut nets)?;
            let local = tree.types[&name].cells[cell].local_name.clone();
            let specification = modules
                .get(&derived)
                .and_then(|m| m.specification_id())
                .map(str::to_owned);
            let slot = &mut tree.types.get_mut(&name).expect("authoring type").cells[cell];
            slot.module_type = derived.clone();
            slot.specification = specification;
            let module = modules.get_mut(&name).expect("authoring module");
            if let Some(module_cell) = module.cells.get_mut(&local) {
                module_cell.module_type = derived;
            }
            record_request_sources(&nodes.data[below], &local, &mut module.attributes)?;
        }
    }
    // Types no cell reaches any more are dropped; placements are counted again.
    tree.count_placements();
    let live: Vec<String> = tree
        .types
        .iter()
        .filter(|(_, t)| t.placements > 0)
        .map(|(n, _)| n.clone())
        .collect();
    tree.types.retain(|n, _| live.contains(n));
    modules.retain(|n, _| live.contains(n));
    nets.types.retain(|n, _| live.contains(n));
    let mut design = blocks.clone();
    design.tree = tree;
    design.modules = modules;
    design.nets = nets;
    // The native front end's term view, with a term for each derived type (one term per type, so
    // the internal classes of the derived types are those of their structure, never per placement).
    design.derive_terms_from(blocks, &made.base);
    Ok(design)
}

/// The derived types made so far: (base type, override node) to the derived name, and each derived
/// name to the type it derives from.
#[derive(Default)]
struct Made {
    by_key: BTreeMap<(String, usize), String>,
    base: BTreeMap<String, String>,
    stock_clauses: usize,
    stock_ordinal: usize,
    port_bindings: BTreeMap<String, super::port_pools::Interfaces>,
    cable_modes: BTreeMap<String, String>,
}

const DERIVED_BLOCK_SUFFIX: &str = "@[";
const DERIVED_BLOCK_DIGEST_LENGTH: usize = 12;

/// A composite label produced by `Made::derive` names its original definition.
pub(crate) fn is_derived_block(base: &str, mut label: &str) -> bool {
    let mut derived = false;
    while label != base {
        let Some((parent, tail)) = label.rsplit_once(DERIVED_BLOCK_SUFFIX) else {
            return false;
        };
        let Some(digest) = tail.strip_suffix(']') else {
            return false;
        };
        if digest.len() != DERIVED_BLOCK_DIGEST_LENGTH
            || !digest
                .bytes()
                .all(|digit| digit.is_ascii_hexdigit() && !digit.is_ascii_uppercase())
        {
            return false;
        }
        label = parent;
        derived = true;
    }
    derived
}

fn salted_digest_12(seed: &str, attempt: usize) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(seed.as_bytes());
    h.update(b":");
    h.update(attempt.to_le_bytes());
    h.finalize()
        .iter()
        .take(6)
        .map(|b| format!("{b:02x}"))
        .collect()
}

impl Made {
    fn base_of<'a>(&'a self, mut name: &'a str) -> &'a str {
        let mut steps = 0usize;
        while let Some(next) = self.base.get(name) {
            if next == name || steps > self.base.len() {
                break;
            }
            name = next.as_str();
            steps += 1;
        }
        name
    }

    /// The type of `base` with the override `node` applied below it, made once per distinct pair.
    /// A node that sets the tier of the type itself makes the switch with that tier.
    fn derive(
        &mut self,
        base: &str,
        node: usize,
        nodes: &Nodes,
        tree: &mut fabric_verilog::block_tree::BlockTree,
        modules: &mut std::collections::BTreeMap<String, fabric_verilog::elaborate::Module>,
        nets: &mut fabric_verilog::net_classes::NetClasses,
    ) -> Result<String> {
        let key = (base.to_owned(), node);
        if let Some(name) = self.by_key.get(&key) {
            return Ok(name.clone());
        }
        let root = self.base_of(base).to_owned();
        let data = &nodes.data[node];
        let name;
        if let Some(payload) = &data.own {
            ensure!(data.edges.is_empty(), "a part has no cell below it");
            let mut module = modules[base].clone();
            module
                .attributes
                .entry("hdlname".to_owned())
                .or_insert_with(|| serde_json::Value::String(base.to_owned()));
            match payload {
                Payload::Tier(tier) => {
                    let tier = crate::verilog::switch_tier_name(*tier)?;
                    let candidate = format!("{base}@#switch_tier={tier}");
                    if tree.types.contains_key(&candidate)
                        && modules.get(&candidate).is_some_and(|m| {
                            m.attributes.get(TIER_ATTRIBUTE).and_then(|v| v.as_str())
                                == Some(tier.as_str())
                        })
                    {
                        self.by_key.insert(key, candidate.clone());
                        return Ok(candidate);
                    }
                    name = candidate;
                    module
                        .attributes
                        .insert(TIER_ATTRIBUTE.to_owned(), serde_json::Value::String(tier));
                }
                Payload::CableMode(mode) => {
                    let mut candidate = format!("{base}@#mode={}", &nodes.digests[node][..12]);
                    let mut attempt = 1usize;
                    while tree.types.contains_key(&candidate) {
                        let alt12 = salted_digest_12(&nodes.digests[node], attempt);
                        candidate = format!("{base}@#mode={alt12}");
                        attempt += 1;
                    }
                    name = candidate;
                    self.cable_modes.insert(name.clone(), mode.clone());
                }
                Payload::PortPools(interfaces) => {
                    let mut candidate = format!("{base}@#ports={}", &nodes.digests[node][..12]);
                    let mut attempt = 1usize;
                    while tree.types.contains_key(&candidate) {
                        let alt12 = salted_digest_12(&nodes.digests[node], attempt);
                        candidate = format!("{base}@#ports={alt12}");
                        attempt += 1;
                    }
                    name = candidate;
                    self.port_bindings.insert(name.clone(), interfaces.clone());
                }
                Payload::Stocks {
                    allowed: stocks, ..
                } => {
                    let stock = stocks
                        .iter()
                        .nth(self.stock_ordinal)
                        .context("no cable stock at the candidate ordinal")?
                        .clone();
                    let candidate = format!("{base}@#cable_stock={stock}");
                    let realized = serde_json::json!({
                        "request_specification": modules[base].attributes.get(REALIZED_ATTRIBUTE)
                            .and_then(|fact| fact["request_specification"].as_str())
                            .or_else(|| modules[base].specification_id()),
                        "stock": stock,
                    });
                    if tree.types.contains_key(&candidate)
                        && modules.get(&candidate).is_some_and(|m| {
                            m.attributes.get("rt_spec").and_then(|v| v.as_str())
                                == Some(stock.as_str())
                                && m.attributes.get(REALIZED_ATTRIBUTE) == Some(&realized)
                        })
                    {
                        self.by_key.insert(key, candidate.clone());
                        return Ok(candidate);
                    }
                    name = candidate;
                    module
                        .attributes
                        .insert(REALIZED_ATTRIBUTE.to_owned(), realized);
                    module
                        .attributes
                        .insert("rt_spec".to_owned(), serde_json::Value::String(stock));
                }
            }
            modules.insert(name.clone(), module);
            let ty = tree.types[base].clone();
            tree.types.insert(name.clone(), ty);
        } else {
            let mut ty = tree.types[base].clone();
            let mut module = modules[base].clone();
            module
                .attributes
                .entry("hdlname".to_owned())
                .or_insert_with(|| serde_json::Value::String(base.to_owned()));
            for (cell, below) in &data.edges {
                let child = ty.cells[*cell].module_type.clone();
                let derived = self.derive(&child, *below, nodes, tree, modules, nets)?;
                let local = ty.cells[*cell].local_name.clone();
                ty.cells[*cell].specification = modules
                    .get(&derived)
                    .and_then(|m| m.specification_id())
                    .map(str::to_owned);
                ty.cells[*cell].module_type = derived.clone();
                if let Some(module_cell) = module.cells.get_mut(&local) {
                    module_cell.module_type = derived;
                }
                record_request_sources(&nodes.data[*below], &local, &mut module.attributes)?;
            }
            // The name is the structure of the override node, hashed, so it stays short however
            // many cells the node names.
            let digest = &nodes.digests[node][..DERIVED_BLOCK_DIGEST_LENGTH];
            let mut candidate = format!("{base}{DERIVED_BLOCK_SUFFIX}{digest}]");
            let mut attempt = 1usize;
            while tree.types.contains_key(&candidate) {
                let alt12 = salted_digest_12(&nodes.digests[node], attempt);
                candidate = format!("{base}{DERIVED_BLOCK_SUFFIX}{alt12}]");
                attempt += 1;
            }
            name = candidate;
            modules.insert(name.clone(), module);
            tree.types.insert(name.clone(), ty);
        }
        if let Some(type_nets) = nets.types.get(base).cloned() {
            nets.types.insert(name.clone(), type_nets);
        }
        self.base.insert(name.clone(), root);
        self.by_key.insert(key, name.clone());
        Ok(name)
    }
}

fn record_request_sources(
    node: &Node,
    cell: &str,
    attributes: &mut BTreeMap<String, serde_json::Value>,
) -> Result<()> {
    let Some(Payload::Stocks { sources, .. }) = &node.own else {
        return Ok(());
    };
    if sources.is_empty() {
        return Ok(());
    }
    let cells = attributes
        .entry(REQUEST_SOURCES.to_owned())
        .or_insert_with(|| serde_json::json!({}))
        .as_object_mut()
        .context("realized request sources of a placing term")?;
    let mut origins = match cells.get(cell) {
        Some(held) => serde_json::from_value::<BTreeSet<ConstraintOrigin>>(held.clone())?,
        None => BTreeSet::new(),
    };
    origins.extend(sources.iter().cloned());
    cells.insert(cell.to_owned(), serde_json::to_value(origins)?);
    Ok(())
}
