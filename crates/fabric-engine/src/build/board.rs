//! The board connectivity check as a fold over terms (RT-ARCH-1019, T6): where a terminal of a
//! packaged part is attached to nothing, found without listing the placements of a repeated term.
//!
//! A terminal's net is looked at in the block that holds the part: any other end on it
//! (`resolve_net_in`, which walks down through stubs) attaches it in every placement of the block.
//! Otherwise the net continues in the placing block only where a parent has a net above it
//! (`PinsOf::net_above`), so the question is asked of each parent edge (parent term, cell), the
//! edges being at most the cells of the terms. The answer is the first placement, in depth-first
//! term order (cells in cell order), where the terminal is attached to nothing; the flat check
//! names the same placements, and a test holds the two equal on minimal copies.
use super::internal::{LocalNet, LocalPin};
use super::wiring::{resolve_net_in, Structure, WireSource};
use super::LocalCell;
use anyhow::Result;
use fabric_model::normalized::TermKey;
use std::{
    collections::{HashMap, HashSet},
    sync::OnceLock,
};

/// Concrete edges remain in encounter order. Paths only need the first cell of each
/// enclosing term because that enclosing term supplies the same ancestry for all its cells.
#[derive(Default)]
struct ParentEdges {
    all: Vec<(TermKey, LocalCell)>,
    first: Vec<usize>,
}

impl ParentEdges {
    fn push(&mut self, parent: TermKey, cell: LocalCell) {
        // Each parent is visited once and its cells are added in increasing ordinal order.
        if self.all.last().is_none_or(|&(prior, _)| prior != parent) {
            self.first.push(self.all.len());
        }
        self.all.push((parent, cell));
    }

    fn first_edges(&self) -> impl Iterator<Item = (TermKey, LocalCell)> + '_ {
        self.first.iter().map(|&index| self.all[index])
    }
}

type FirstPaths = HashMap<TermKey, Vec<LocalCell>>;

/// The parent edges of every term reachable from the root: (parent term, cell of the parent),
/// each once, in depth-first term order.
pub struct Parents {
    edges: HashMap<TermKey, ParentEdges>,
    order: Vec<TermKey>,
    root: TermKey,
    first: OnceLock<FirstPaths>,
}

impl Parents {
    pub fn of<S: Structure + ?Sized>(src: &S) -> Self {
        let root = src.root();
        let mut edges = HashMap::<TermKey, ParentEdges>::new();
        let mut order = Vec::new();
        let mut seen = HashSet::new();
        let mut stack = vec![root];
        seen.insert(root);
        while let Some(term) = stack.pop() {
            order.push(term);
            let mut children = Vec::new();
            let cells = src.cell_count(term);
            super::root_checks::count(|trips| trips.parent_index_cells += cells as u64);
            for index in 0..cells {
                let cell = LocalCell(index as u32);
                let child = src.child(term, cell);
                edges.entry(child).or_default().push(term, cell);
                if seen.insert(child) {
                    children.push(child);
                }
            }
            stack.extend(children.into_iter().rev());
        }
        Self {
            edges,
            order,
            root,
            first: OnceLock::new(),
        }
    }

    /// The parent edges of `term`: (parent term, cell of the parent), in depth-first term order.
    pub fn edges_of(&self, term: TermKey) -> impl Iterator<Item = (TermKey, LocalCell)> + '_ {
        self.edges
            .get(&term)
            .into_iter()
            .flat_map(|edges| edges.all.iter().copied())
    }

    /// The terms reachable from the root, each once.
    pub fn terms(&self) -> &[TermKey] {
        &self.order
    }

    /// The first placement of `term` in depth-first term order, as the cells from the root.
    pub fn first_path(&self, root: TermKey, term: TermKey) -> Vec<LocalCell> {
        if term == root {
            return Vec::new();
        }
        if root != self.root {
            return self.compose_first(root, term, &mut FirstPaths::new());
        }
        self.first
            .get_or_init(|| {
                let mut first = FirstPaths::with_capacity(self.order.len());
                for &known in &self.order {
                    self.compose_first(root, known, &mut first);
                }
                first
            })
            .get(&term)
            .cloned()
            .unwrap_or_default()
    }

    fn compose_first(
        &self,
        root: TermKey,
        term: TermKey,
        first: &mut FirstPaths,
    ) -> Vec<LocalCell> {
        if term == root {
            return Vec::new();
        }
        if let Some(chain) = first.get(&term) {
            return chain.clone();
        }
        let chain = self
            .edges
            .get(&term)
            .into_iter()
            .flat_map(ParentEdges::first_edges)
            .map(|(parent, cell)| {
                super::root_checks::count(|trips| trips.parent_first_steps += 1);
                let mut chain = self.compose_first(root, parent, first);
                chain.push(cell);
                chain
            })
            .min()
            .unwrap_or_default();
        first.insert(term, chain.clone());
        chain
    }
}

/// The first placement of `term` (as cells from the root) where the net `(net, offset)` has no end
/// besides `own` (a chain below `term` and a terminal) and no net above it; `None` when it is
/// attached in every placement.
pub fn first_floating<S: WireSource + ?Sized>(
    src: &S,
    parents: &Parents,
    term: TermKey,
    net: LocalNet,
    offset: u64,
    own: (&[LocalCell], LocalPin),
) -> Result<Option<Vec<LocalCell>>> {
    let others = resolve_net_in(src, term, net, offset)?
        .into_iter()
        .any(|(chain, pin)| (chain.as_slice(), pin) != own);
    if others {
        return Ok(None);
    }
    let root = src.root();
    if term == root {
        return Ok(Some(Vec::new()));
    }
    let mut best: Option<Vec<LocalCell>> = None;
    for (parent, cell) in parents.edges_of(term) {
        let above = src.pins(parent)?.net_above(cell, net, offset);
        let found = match above {
            None => Some(parents.first_path(root, parent)),
            Some((n, o)) => {
                let mut chain = vec![cell];
                chain.extend_from_slice(own.0);
                first_floating(src, parents, parent, n, o, (&chain, own.1))?
            }
        };
        if let Some(mut path) = found {
            // `path` is a placement of `parent`; the placement of `term` is one cell deeper.
            path.push(cell);
            if best.as_ref().map_or(true, |known| path < *known) {
                best = Some(path);
            }
        }
    }
    Ok(best)
}

/// One terminal attached to nothing: the first placement of the part (cells from the root) and the
/// terminal's index.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Unattached {
    pub part: Vec<LocalCell>,
    pub pin: LocalPin,
}

/// Every terminal of a part whose term `selected` accepts that is attached to nothing in some
/// placement, with the first such placement, sorted by placement then terminal. `terminals` is the
/// terminal count of a part term.
pub fn unattached_terminals<S: WireSource + ?Sized>(
    src: &S,
    parents: &Parents,
    selected: impl Fn(TermKey) -> bool,
    terminals: impl Fn(TermKey) -> Result<usize>,
) -> Result<Vec<Unattached>> {
    let root = src.root();
    let mut out = Vec::new();
    for &term in parents.terms() {
        let pins = src.pins(term)?;
        for index in 0..src.cell_count(term) {
            let cell = LocalCell(index as u32);
            let child = src.child(term, cell);
            if !selected(child) {
                continue;
            }
            for pin in 0..terminals(child)? {
                let pin = LocalPin(pin as u32);
                let found = match pins.net_of_pin(cell, pin) {
                    // On no net at all: unattached wherever the block is placed.
                    None => Some(parents.first_path(root, term)),
                    Some((net, offset)) => {
                        first_floating(src, parents, term, net, offset, (&[cell], pin))?
                    }
                };
                if let Some(mut part) = found {
                    part.push(cell);
                    out.push(Unattached { part, pin });
                }
            }
        }
    }
    out.sort();
    Ok(out)
}

/// Whether the design declares a no-connect pin anywhere (`RT_NO_CONNECT`): then every part's
/// terminals are held to their declarations, not only those of packaged parts.
pub fn declares_no_connect(cx: &super::BuildCx<'_>) -> bool {
    use fabric_verilog::constraints::ConstraintProperty as P;
    cx.scoped().is_some_and(|scoped| {
        scoped
            .root
            .obligations
            .iter()
            .any(|o| o.property == P::NoConnect)
            || scoped
                .scoped
                .iter()
                .any(|o| o.obligation.property == P::NoConnect)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Shape([&'static [u32]; 4]);
    impl Structure for Shape {
        fn root(&self) -> TermKey {
            TermKey(0)
        }
        fn child(&self, term: TermKey, cell: LocalCell) -> TermKey {
            TermKey(self.0[term.0 as usize][cell.index()])
        }
        fn render_cell(&self, _: TermKey, cell: LocalCell) -> String {
            cell.0.to_string()
        }
        fn cell_count(&self, term: TermKey) -> usize {
            self.0[term.0 as usize].len()
        }
    }

    fn first_by_enumeration(
        model: &Shape,
        term: TermKey,
        path: &mut Vec<LocalCell>,
        first: &mut FirstPaths,
    ) {
        first.entry(term).or_insert_with(|| path.clone());
        for index in 0..model.cell_count(term) {
            let cell = LocalCell(index as u32);
            path.push(cell);
            first_by_enumeration(model, model.child(term, cell), path, first);
            path.pop();
        }
    }

    #[test]
    fn first_parent_chain_is_the_first_concrete_ordinal_chain() {
        let shape = Shape([&[1, 2, 1], &[2, 3, 2], &[3, 3], &[]]);
        let parents = Parents::of(&shape);
        let mut expected = FirstPaths::new();
        first_by_enumeration(&shape, shape.root(), &mut Vec::new(), &mut expected);
        for (term, chain) in expected {
            assert_eq!(
                parents.first_path(shape.root(), term),
                chain,
                "term {term:?}"
            );
        }
        assert_eq!(
            parents.edges_of(TermKey(2)).collect::<Vec<_>>(),
            [
                (TermKey(0), LocalCell(1)),
                (TermKey(1), LocalCell(0)),
                (TermKey(1), LocalCell(2))
            ]
        );
    }
}
