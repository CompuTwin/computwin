//! Placements of a term by rank, never by listing (RT-ARCH-1036).
//!
//! A term placed a million times has a million placements in the depth-first order of the cells.
//! A [`PlacementIndex`] answers, from the terms and their cells alone: how many placements of a
//! term lie below one placement of another (a count over the term graph), which rank in that
//! order the placement at a cell chain has, and which cell chain holds the placement of a rank.
//! A report of the placements a comparison leaves out is then the gaps between a few ranks, a
//! run each, and costs the ranks given and the depth of the design.
//!
//! The order of the placements is the natural path order (`fabric_model::path_order`): the cells
//! of each term are visited in the order of their names, so a generate run stays contiguous and
//! every track gives the same sequence.
//!
//! A variant of a term (rows that differ for some placements) has the cells of its base term, so
//! a placement of the family of a term is any placement of a cell whose child is that term; the
//! variant placements are the absolute paths the model lists for the variant.
use fabric_model::normalized::{Model, TermKey};
use fabric_model::path_order::compare_segments;
use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

/// Where a path leads through the cells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    /// The index of each cell on the way, outermost first.
    pub chain: Vec<usize>,
    /// What is left after the last cell (a terminal id for a port path), empty for a placement.
    pub rest: String,
}

pub struct PlacementIndex<'a> {
    model: &'a Model,
    names: HashMap<TermKey, HashMap<&'a str, usize>>,
    max_segments: HashMap<TermKey, usize>,
    /// The cell indexes of each term in natural order of their names.
    order: HashMap<TermKey, Vec<usize>>,
    below: RefCell<HashMap<(TermKey, TermKey), u128>>,
    free_spans: RefCell<HashMap<TermKey, SharedRuns>>,
    /// The placements of each variant term as paths, rendered from the contexts of the model on
    /// first use (RT-ARCH-1009 Stage B). Lists placements: a reader that can count asks the model
    /// ([`Model::variant_ordinal`] and the others) and does not come here.
    variants: std::cell::OnceCell<BTreeMap<TermKey, Vec<String>>>,
}

type Placement = (TermKey, Option<u32>);

/// A named point in the path hierarchy. Generate scopes use a slice of their term's local
/// cell order and do not consume a placement rank of their own.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum PathNode {
    Cell(Placement),
    Scope {
        parent: Placement,
        start: usize,
        end: usize,
        prefix_len: usize,
    },
}

/// The same consecutive paths in two placement indexes, identified by their ranks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SharedPlacements {
    pub here: u128,
    pub peer: u128,
    pub len: u128,
}

struct Family<'a, 'm> {
    index: &'a PlacementIndex<'m>,
    base: TermKey,
    variant: bool,
    contexts: BTreeSet<u32>,
    weights: HashMap<Placement, u128>,
}

impl<'a, 'm> Family<'a, 'm> {
    fn new(index: &'a PlacementIndex<'m>, term: TermKey) -> Self {
        let base = index.base(term);
        let variant = base != term;
        let contexts = index
            .model
            .variant_contexts
            .iter()
            .filter(|(key, _)| {
                if variant {
                    **key == term
                } else {
                    index.base(**key) == base
                }
            })
            .flat_map(|(_, contexts)| contexts.iter().copied())
            .collect();
        Self {
            index,
            base,
            variant,
            contexts,
            weights: HashMap::new(),
        }
    }

    fn root(&self) -> Placement {
        (
            self.index.model.root,
            (!self.contexts.is_empty()).then_some(0),
        )
    }

    fn includes(&self, (term, context): Placement) -> bool {
        term == self.base && context.is_some_and(|c| self.contexts.contains(&c)) == self.variant
    }

    fn child(&self, (parent, context): Placement, cell: usize, term: TermKey) -> Placement {
        (
            term,
            context.and_then(|c| self.index.model.child_context(parent, c, cell as u32, term)),
        )
    }

    fn weight(&mut self, placement @ (term, context): Placement) -> u128 {
        let own = u128::from(self.includes(placement));
        if context.is_none() {
            return if self.variant {
                0
            } else {
                own + self.index.below(term, self.base)
            };
        }
        if let Some(&weight) = self.weights.get(&placement) {
            return weight;
        }
        let mut weight = own;
        for (i, cell) in self.index.ordered(term) {
            weight += self.weight(self.child(placement, i, cell.child));
        }
        self.weights.insert(placement, weight);
        weight
    }

    fn includes_node(&self, node: PathNode) -> bool {
        matches!(node, PathNode::Cell(placement) if self.includes(placement))
    }

    fn node_weight(&mut self, node: PathNode) -> u128 {
        match node {
            PathNode::Cell(placement) => self.weight(placement),
            PathNode::Scope {
                parent, start, end, ..
            } => {
                let cells = self.index.cells(parent.0);
                self.index.cell_order(parent.0)[start..end]
                    .iter()
                    .map(|&i| self.weight(self.child(parent, i, cells[i].child)))
                    .sum()
            }
        }
    }

    fn entries(&self, node: PathNode) -> Option<Vec<(&'m str, PathNode)>> {
        let (parent, mut pos, end, prefix_len) = match node {
            PathNode::Cell(p) => (p, 0, self.index.cell_order(p.0).len(), 0),
            PathNode::Scope {
                parent,
                start,
                end,
                prefix_len,
            } => (parent, start, end, prefix_len),
        };
        let cells = self.index.cells(parent.0);
        let order = self.index.cell_order(parent.0);
        let mut entries = Vec::new();
        while pos < end {
            let first = order[pos];
            let remaining = &cells[first].name[prefix_len..];
            let start = pos;
            pos += 1;
            if let Some((segment, _)) = remaining.split_once('/') {
                let next_prefix = prefix_len + segment.len() + 1;
                while pos < end
                    && cells[order[pos]].name[prefix_len..]
                        .strip_prefix(segment)
                        .is_some_and(|rest| rest.starts_with('/'))
                {
                    pos += 1;
                }
                entries.push((
                    segment,
                    PathNode::Scope {
                        parent,
                        start,
                        end: pos,
                        prefix_len: next_prefix,
                    },
                ));
            } else {
                // A realized instance and a generate scope cannot share a segment in the same
                // module. Preserve the exact walk for externally assembled models that overlap.
                if pos < end
                    && cells[order[pos]].name[prefix_len..]
                        .strip_prefix(remaining)
                        .is_some_and(|rest| rest.starts_with('/'))
                {
                    return None;
                }
                entries.push((
                    remaining,
                    PathNode::Cell(self.child(parent, first, cells[first].child)),
                ));
            }
        }
        Some(entries)
    }

    /// Align the free placements with the whole family along the same ordered
    /// cell tree. A repeated context reuses its rank spans at a new offset.
    fn free_spans(
        &mut self,
        placement: Placement,
        memo: &mut HashMap<Placement, SharedRuns>,
    ) -> SharedRuns {
        if let Some(spans) = memo.get(&placement) {
            return Rc::clone(spans);
        }
        let (term, _) = placement;
        let free = self.weight(placement);
        let whole = self.index.weight(term, self.base);
        let mut spans = Vec::new();
        if free != 0 && free == whole {
            spans.push(SharedPlacements {
                here: 0,
                peer: 0,
                len: free,
            });
        } else if free != 0 {
            let mut here = u128::from(self.includes(placement));
            let mut peer = u128::from(term == self.base);
            if here != 0 {
                spans.push(SharedPlacements {
                    here: 0,
                    peer: 0,
                    len: 1,
                });
            }
            for (ordinal, cell) in self.index.ordered(term) {
                let child = self.child(placement, ordinal, cell.child);
                for span in self.free_spans(child, memo).iter() {
                    append_shared(
                        &mut spans,
                        SharedPlacements {
                            here: here + span.here,
                            peer: peer + span.peer,
                            len: span.len,
                        },
                    );
                }
                here += self.weight(child);
                peer += self.index.weight(cell.child, self.base);
            }
        }
        let spans = Rc::new(spans);
        memo.insert(placement, Rc::clone(&spans));
        spans
    }
}

type SharedRuns = Rc<Vec<SharedPlacements>>;

struct Alignment<'a, 'm, 'b, 'n> {
    here: Family<'a, 'm>,
    peer: Family<'b, 'n>,
    memo: HashMap<(PathNode, PathNode), SharedRuns>,
}

fn append_shared(out: &mut Vec<SharedPlacements>, run: SharedPlacements) {
    if let Some(last) = out.last_mut() {
        if last.here + last.len == run.here && last.peer + last.len == run.peer {
            last.len += run.len;
            return;
        }
    }
    out.push(run);
}

impl Alignment<'_, '_, '_, '_> {
    fn align(&mut self, a: PathNode, b: PathNode) -> Option<SharedRuns> {
        if let Some(runs) = self.memo.get(&(a, b)) {
            return Some(Rc::clone(runs));
        }
        let mut runs = Vec::new();
        if self.here.node_weight(a) != 0 && self.peer.node_weight(b) != 0 {
            let mut here = u128::from(self.here.includes_node(a));
            let mut peer = u128::from(self.peer.includes_node(b));
            if here == 1 && peer == 1 {
                runs.push(SharedPlacements {
                    here: 0,
                    peer: 0,
                    len: 1,
                });
            }
            let mut left = self.here.entries(a)?.into_iter().peekable();
            let mut right = self.peer.entries(b)?.into_iter().peekable();
            while let (Some(&(left_name, l)), Some(&(right_name, r))) = (left.peek(), right.peek())
            {
                match compare_segments(left_name, right_name) {
                    Ordering::Less => {
                        here += self.here.node_weight(l);
                        left.next();
                    }
                    Ordering::Greater => {
                        peer += self.peer.node_weight(r);
                        right.next();
                    }
                    Ordering::Equal => {
                        for span in self.align(l, r)?.iter() {
                            append_shared(
                                &mut runs,
                                SharedPlacements {
                                    here: here + span.here,
                                    peer: peer + span.peer,
                                    len: span.len,
                                },
                            );
                        }
                        here += self.here.node_weight(l);
                        peer += self.peer.node_weight(r);
                        left.next();
                        right.next();
                    }
                }
            }
        }
        let runs = Rc::new(runs);
        self.memo.insert((a, b), Rc::clone(&runs));
        Some(runs)
    }
}

type RankRanges = Rc<Vec<std::ops::Range<u128>>>;

/// Subtract peer namespaces from owner placement ranks. Equal module pairs
/// reuse their relative intervals at every placement. A generated name is
/// a path node on each side, whether the other model realizes it as a cell
/// or as a prefix of a local cell name.
struct MissingSubtrees<'a, 'm, 'b, 'n> {
    owners: Family<'a, 'm>,
    peer: Family<'b, 'n>,
    memo: HashMap<(PathNode, PathNode), RankRanges>,
}

impl MissingSubtrees<'_, '_, '_, '_> {
    fn ranges(&mut self, own: PathNode, peer: PathNode) -> Option<RankRanges> {
        if let Some(ranges) = self.memo.get(&(own, peer)) {
            return Some(Rc::clone(ranges));
        }
        let entries = self.peer.entries(peer)?;
        let peer_children: BTreeMap<_, _> = entries.iter().copied().collect();
        if peer_children.len() != entries.len() {
            return None;
        }
        let mut result: Vec<std::ops::Range<u128>> = Vec::new();
        let mut add = |start, end| {
            if let Some(last) = result.last_mut().filter(|span| span.end == start) {
                last.end = end;
            } else {
                result.push(start..end);
            }
        };
        let mut rank = u128::from(self.owners.includes_node(own));
        for (name, child) in self.owners.entries(own)? {
            let weight = self.owners.node_weight(child);
            if weight == 0 {
                continue;
            }
            let end = rank.checked_add(weight)?;
            if let Some(&other) = peer_children.get(name) {
                for span in self.ranges(child, other)?.iter() {
                    add(rank + span.start, rank + span.end);
                }
            } else {
                add(rank, end);
            }
            rank = end;
        }
        let result = Rc::new(result);
        self.memo.insert((own, peer), Rc::clone(&result));
        Some(result)
    }
}

impl<'a> PlacementIndex<'a> {
    /// The ranks of ordinary placements of a base term alongside their ranks
    /// in the full family. Keep each hole left by a variant as a span boundary.
    pub(crate) fn free_placement_spans(&self, term: TermKey) -> SharedRuns {
        if let Some(spans) = self.free_spans.borrow().get(&term) {
            return Rc::clone(spans);
        }
        let mut family = Family::new(self, term);
        let spans = family.free_spans(family.root(), &mut HashMap::new());
        self.free_spans.borrow_mut().insert(term, Rc::clone(&spans));
        spans
    }

    /// Align shared placement paths by folding matching subtrees. An unmatched branch consumes
    /// only its own side's ranks. A generate scope can match a realized cell at the same path.
    pub(crate) fn shared_placements(
        &self,
        term: TermKey,
        other: &Self,
        other_term: TermKey,
    ) -> Option<Rc<Vec<SharedPlacements>>> {
        let mut alignment = Alignment {
            here: Family::new(self, term),
            peer: Family::new(other, other_term),
            memo: HashMap::new(),
        };
        alignment.align(
            PathNode::Cell(alignment.here.root()),
            PathNode::Cell(alignment.peer.root()),
        )
    }

    pub(crate) fn absent_owner_ranges(
        &self,
        term: TermKey,
        peer: &PlacementIndex<'_>,
    ) -> Option<BTreeMap<u128, u128>> {
        let mut visit = MissingSubtrees {
            owners: Family::new(self, term),
            peer: Family::new(peer, peer.model.root),
            memo: HashMap::new(),
        };
        let ranges = visit.ranges(
            PathNode::Cell(visit.owners.root()),
            PathNode::Cell(visit.peer.root()),
        )?;
        Some(
            ranges
                .iter()
                .map(|span| (span.start, span.end - span.start))
                .collect(),
        )
    }

    /// The contiguous ranks of this term under each top-level name, including
    /// generated scopes and the term's own variant selection.
    pub(crate) fn root_scope_ranges(
        &self,
        term: TermKey,
    ) -> Option<Vec<(&'a str, std::ops::Range<u128>)>> {
        let mut family = Family::new(self, term);
        let root = family.root();
        let mut rank = u128::from(family.includes(root));
        let mut spans = Vec::new();
        for (scope, child) in family.entries(PathNode::Cell(root))? {
            let end = rank.checked_add(family.node_weight(child))?;
            if rank != end {
                spans.push((scope, rank..end));
            }
            rank = end;
        }
        Some(spans)
    }

    pub fn new(model: &'a Model) -> Self {
        let mut names = HashMap::new();
        let mut max_segments = HashMap::new();
        let mut order = HashMap::new();
        for (term, cells) in &model.cells {
            let mut sorted: Vec<usize> = (0..cells.len()).collect();
            sorted.sort_by(|a, b| {
                fabric_model::path_order::compare_paths(&cells[*a].name, &cells[*b].name)
            });
            order.insert(*term, sorted);
            let mut by_name = HashMap::new();
            let mut max = 1;
            for (index, cell) in cells.iter().enumerate() {
                by_name.insert(cell.name.as_str(), index);
                max = max.max(cell.name.split('/').count());
            }
            names.insert(*term, by_name);
            max_segments.insert(*term, max);
        }
        Self {
            model,
            names,
            max_segments,
            order,
            below: RefCell::new(HashMap::new()),
            free_spans: RefCell::new(HashMap::new()),
            variants: std::cell::OnceCell::new(),
        }
    }

    /// The placements of each variant term, as absolute paths (a listing: see the field).
    pub fn variant_paths(&self) -> &BTreeMap<TermKey, Vec<String>> {
        self.variants.get_or_init(|| {
            if !self.model.variant_contexts.is_empty() {
                fabric_model::stage_timing::mark("workspace_variant_paths_listed");
            }
            self.model
                .variant_paths()
                .expect("the placements of a variant render from its contexts")
        })
    }

    /// The term whose cells a term has: itself, or the term it is a variant of.
    pub fn base(&self, term: TermKey) -> TermKey {
        self.model
            .terms
            .get(&term)
            .and_then(|t| t.variant_of)
            .unwrap_or(term)
    }

    fn cells(&self, term: TermKey) -> &'a [fabric_model::normalized::Cell<TermKey>] {
        self.model
            .cells
            .get(&self.base(term))
            .map_or(&[], Vec::as_slice)
    }

    fn cell_order(&self, term: TermKey) -> &[usize] {
        self.order.get(&self.base(term)).map_or(&[], Vec::as_slice)
    }

    /// The cells of `term` in natural order, with their indexes.
    fn ordered(
        &self,
        term: TermKey,
    ) -> impl Iterator<Item = (usize, &'a fabric_model::normalized::Cell<TermKey>)> + '_ {
        let cells = self.cells(term);
        self.cell_order(term)
            .iter()
            .map(move |index| (*index, &cells[*index]))
    }

    /// The term of the cell `chain` ends at, as the cells give it (a variant placement is told
    /// apart by [`Self::variant_paths`]).
    pub fn term_of(&self, chain: &[usize]) -> TermKey {
        let mut term = self.model.root;
        for index in chain {
            term = self.cells(term)[*index].child;
        }
        term
    }

    /// The cell names of `chain`, outermost first.
    pub fn names_of(&self, chain: &[usize]) -> Vec<String> {
        let mut term = self.model.root;
        let mut out = Vec::new();
        for index in chain {
            let cell = &self.cells(term)[*index];
            out.push(cell.name.clone());
            term = cell.child;
        }
        out
    }

    /// Follow `path` (cell spellings joined by `/`) from the root.
    pub fn resolve(&self, path: &str) -> Resolved {
        self.resolve_from(self.model.root, path)
    }

    /// Resolve a row's relative owner against the term that stores the row.
    pub fn resolve_from(&self, start: TermKey, path: &str) -> Resolved {
        let segments: Vec<&str> = if path.is_empty() {
            Vec::new()
        } else {
            path.split('/').collect()
        };
        let mut term = start;
        let mut chain = Vec::new();
        let mut at = 0;
        'walk: while at < segments.len() {
            let base = self.base(term);
            let max = self.max_segments.get(&base).copied().unwrap_or(1);
            let mut name = String::new();
            for k in 1..=max.min(segments.len() - at) {
                if k > 1 {
                    name.push('/');
                }
                name.push_str(segments[at + k - 1]);
                if let Some(index) = self.names.get(&base).and_then(|n| n.get(name.as_str())) {
                    chain.push(*index);
                    term = self.cells(term)[*index].child;
                    at += k;
                    continue 'walk;
                }
            }
            break;
        }
        Resolved {
            chain,
            rest: segments[at..].join("/"),
        }
    }

    /// How many cells whose child is `family` lie strictly below one placement of `term`.
    pub fn below(&self, term: TermKey, family: TermKey) -> u128 {
        let base = self.base(term);
        if let Some(n) = self.below.borrow().get(&(base, family)) {
            return *n;
        }
        let n = self
            .cells(base)
            .iter()
            .map(|cell| self.weight(cell.child, family))
            .sum();
        self.below.borrow_mut().insert((base, family), n);
        n
    }

    /// Placements of `family` in the subtree of one cell whose child is `child`, the cell's own
    /// included.
    fn weight(&self, child: TermKey, family: TermKey) -> u128 {
        u128::from(child == family) + self.below(child, family)
    }

    /// The number of placements of `family` in the whole design, variants included.
    pub fn total(&self, family: TermKey) -> u128 {
        u128::from(family == self.model.root) + self.below(self.model.root, family)
    }

    /// The rank, in depth-first order, of the placement at `chain` among the placements of
    /// `family` (the term of the last cell).
    pub fn rank(&self, chain: &[usize], family: TermKey) -> u128 {
        let mut term = self.model.root;
        let mut rank = 0;
        for index in chain {
            rank += self
                .ordered(term)
                .take_while(|(at, _)| at != index)
                .map(|(_, cell)| self.weight(cell.child, family))
                .sum::<u128>();
            term = self.cells(term)[*index].child;
        }
        rank
    }

    /// The cell chain of the placement of rank `rank` among the placements of `family`.
    pub fn unrank(&self, mut rank: u128, family: TermKey) -> Option<Vec<usize>> {
        if family == self.model.root {
            return (rank == 0).then(Vec::new);
        }
        let mut term = self.model.root;
        let mut chain = Vec::new();
        loop {
            let mut found = None;
            for (index, cell) in self.ordered(term) {
                let weight = self.weight(cell.child, family);
                if rank < weight {
                    found = Some((index, cell.child));
                    break;
                }
                rank -= weight;
            }
            let (index, child) = found?;
            chain.push(index);
            if child == family {
                return (rank == 0).then_some(chain);
            }
            term = child;
        }
    }

    /// The ranks, among the placements of the family of `term`, of the placements the model
    /// lists as variants of it (absolute paths).
    pub fn variant_ranks(&self, term: TermKey, family: TermKey) -> BTreeSet<u128> {
        let mut out = BTreeSet::new();
        for (variant, paths) in self.variant_paths() {
            if self.base(*variant) != term {
                continue;
            }
            for path in paths {
                let resolved = self.resolve(path);
                if resolved.rest.is_empty() && !resolved.chain.is_empty() {
                    out.insert(self.rank(&resolved.chain, family));
                }
            }
        }
        out
    }

    /// The rank of the `n`th (from zero) rank that is not in `excluded`.
    pub fn nth_free(excluded: &BTreeSet<u128>, n: u128) -> u128 {
        let mut rank = n;
        for e in excluded {
            if *e <= rank {
                rank += 1;
            } else {
                break;
            }
        }
        rank
    }

    /// How many ranks below `rank` are not in `excluded`: the ordinal of a free rank.
    pub fn free_before(excluded: &BTreeSet<u128>, rank: u128) -> u128 {
        rank - excluded.range(..rank).count() as u128
    }

    /// The ranks `0..total` that are not in `excluded`, as runs `(first rank, length)` in rank
    /// order.
    pub fn gaps(total: u128, excluded: &BTreeSet<u128>) -> Vec<(u128, u128)> {
        let mut runs = Vec::new();
        let mut next = 0;
        for rank in excluded.range(..total) {
            if *rank > next {
                runs.push((next, rank - next));
            }
            next = rank + 1;
        }
        if next < total {
            runs.push((next, total - next));
        }
        runs
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_model::normalized::{Cell, Term};
    use std::collections::BTreeMap;

    fn cell(name: &str, child: u32) -> Cell<TermKey> {
        Cell {
            name: name.into(),
            child: TermKey(child),
            specification: None,
            original_module: String::new(),
            source: String::new(),
        }
    }

    /// top -> rack[0..3] (term 1) -> node[0..4] (term 2), and one "spare" node (term 2) in top.
    fn model() -> Model {
        let mut m = crate::term_delta::empty_model();
        for (key, label) in [(0, "top"), (1, "rack"), (2, "node")] {
            m.terms.insert(
                TermKey(key),
                Term {
                    label: label.into(),
                    variant_of: None,
                    reason: None,
                },
            );
        }
        let mut top: Vec<_> = (0..3).map(|i| cell(&format!("r{i}"), 1)).collect();
        top.push(cell("spare", 2));
        m.cells.insert(TermKey(0), top);
        m.cells.insert(
            TermKey(1),
            (0..4).map(|i| cell(&format!("n{i}"), 2)).collect(),
        );
        m.placement_counts = BTreeMap::from([(TermKey(0), 1), (TermKey(1), 3), (TermKey(2), 13)]);
        m
    }

    #[test]
    fn ranks_and_chains_are_inverse_in_depth_first_order() {
        let m = model();
        let index = PlacementIndex::new(&m);
        let node = TermKey(2);
        assert_eq!(index.total(node), 13);
        for rank in 0..13 {
            let chain = index.unrank(rank, node).unwrap();
            assert_eq!(index.rank(&chain, node), rank);
            assert_eq!(index.term_of(&chain), node);
        }
        assert_eq!(
            index.names_of(&index.unrank(0, node).unwrap()),
            ["r0", "n0"]
        );
        assert_eq!(
            index.names_of(&index.unrank(5, node).unwrap()),
            ["r1", "n1"]
        );
        assert_eq!(index.names_of(&index.unrank(12, node).unwrap()), ["spare"]);
        assert!(index.unrank(13, node).is_none());
        let resolved = index.resolve("r2/n3/p0");
        assert_eq!(resolved.rest, "p0");
        assert_eq!(index.rank(&resolved.chain, node), 11);
    }

    #[test]
    fn repeated_subtrees_align_as_one_run() {
        let leaf = TermKey(36);
        let mut m = crate::term_delta::empty_model();
        for parent in 0..leaf.0 {
            m.cells.insert(
                TermKey(parent),
                vec![cell("left", parent + 1), cell("right", parent + 1)],
            );
        }
        let index = PlacementIndex::new(&m);
        let runs = index.shared_placements(leaf, &index, leaf).unwrap();
        assert_eq!(
            *runs,
            [SharedPlacements {
                here: 0,
                peer: 0,
                len: 1 << 36
            }]
        );
        let mut peer = m.clone();
        peer.cells.get_mut(&peer.root).unwrap().pop();
        assert_eq!(
            index
                .absent_owner_ranges(leaf, &PlacementIndex::new(&peer))
                .unwrap(),
            BTreeMap::from([(1 << 35, 1 << 35)])
        );
    }

    #[test]
    fn align_paths_with_different_cell_boundaries() {
        let leaf = TermKey(2);
        let mut flat_scope = crate::term_delta::empty_model();
        flat_scope.cells.insert(
            TermKey(0),
            vec![cell("a/n1", 2), cell("a/n2", 2), cell("z", 2)],
        );
        let mut module_scope = crate::term_delta::empty_model();
        module_scope
            .cells
            .insert(TermKey(0), vec![cell("a", 1), cell("z", 2)]);
        module_scope
            .cells
            .insert(TermKey(1), vec![cell("n0", 2), cell("n2", 2)]);
        let index = PlacementIndex::new(&flat_scope);
        let other = PlacementIndex::new(&module_scope);
        assert_eq!(
            *index.shared_placements(leaf, &other, leaf).unwrap(),
            [SharedPlacements {
                here: 1,
                peer: 1,
                len: 2
            },]
        );
        assert_eq!(
            index.absent_owner_ranges(leaf, &other).unwrap(),
            BTreeMap::from([(0, 1)])
        );
        assert_eq!(
            other.absent_owner_ranges(leaf, &index).unwrap(),
            BTreeMap::from([(0, 1)])
        );
    }

    #[test]
    fn gaps_are_the_runs_between_the_excluded_ranks() {
        let excluded = BTreeSet::from([0, 5, 6, 12]);
        assert_eq!(PlacementIndex::gaps(13, &excluded), vec![(1, 4), (7, 5)]);
        assert_eq!(PlacementIndex::gaps(3, &BTreeSet::new()), vec![(0, 3)]);
        assert!(PlacementIndex::gaps(2, &BTreeSet::from([0, 1])).is_empty());
    }
}
