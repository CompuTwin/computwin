//! Sets of cells, pins, nets and ports in the term track (RT-ARCH-1009): the engine's form of a
//! `fabric_verilog::constraints::SetRef`.
//!
//! A set is a DAG over the block tree, never a list of placements. A node is a term, whether the
//! member that is the node's own cell (the empty chain) is in the set, the edges to the own cells
//! that lead to more members, and, for a pin, net or port set, the matching own member names. The
//! child of an edge is a node of the cell's term, relative to the cell. Equal nodes are one node,
//! named by the digest of their canonical text, so a set is as large as its terms and states and
//! does not grow with the placements of a repeated term.
//!
//! The engine passes a set down the block tree the way it passes a fact: [`SetArena::cut_deepest`]
//! and [`SetArena::cut_along`] split a node into the members the term consumes and, per own cell,
//! the node below that cell. The members a term consumes are listed by [`SetArena::members`]: they
//! are the term's own content, never multiplied by the placements of the term.
use anyhow::{ensure, Result};
use fabric_model::normalized::{Model, TermKey};
use fabric_model::variants::CellRun;
use fabric_verilog::constraints::{BlockInventory, BlockTermObjects, ObjectKind, SetRef};
use fabric_verilog::constraints_paths::{Kind, NodeId, PathSets};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::Arc;

use super::{Chain, LocalCell};

mod net_exports;
pub(crate) use net_exports::NetExports;

#[cfg(test)]
mod tests;

/// A cell query needs the names and child types of each module in the Tcl inventory's
/// lexical order. The parallel slot map translates the result back to native cell order.
pub(crate) fn saved_cell_inventory(model: &Model) -> Result<(BlockInventory, Vec<Vec<LocalCell>>)> {
    let mut inventory = BlockInventory {
        top: model.root.0,
        ..Default::default()
    };
    let mut slots = Vec::with_capacity(model.terms.len());
    for (&term, definition) in &model.terms {
        ensure!(
            term.0 as usize == inventory.terms.len(),
            "missing term in saved selector hierarchy"
        );
        let mut cells: Vec<_> = model.cells_of(term).iter().enumerate().collect();
        cells.sort_by_key(|(_, cell)| &cell.name);
        let paths = cells
            .iter()
            .map(|(_, cell)| (cell.name.clone(), Some(cell.child.0)))
            .collect();
        slots.push(
            cells
                .into_iter()
                .map(|(index, _)| Ok(LocalCell(u32::try_from(index)?)))
                .collect::<Result<Vec<_>>>()?,
        );
        inventory.terms.push(BlockTermObjects {
            label: definition.label.clone(),
            module: definition.label.clone(),
            cells: paths,
            ports: Vec::new(),
            nets: Vec::new(),
            pins: Vec::new(),
        });
    }
    Ok((inventory, slots))
}

/// A set named by structure: its kind and the digest of its root node. This is what a fact carries.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct RelSet {
    pub kind: ObjectKind,
    pub digest: String,
}

/// One node of a set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SNode {
    pub term: TermKey,
    /// The empty chain (the node's own cell) is a member.
    pub own: bool,
    /// Own cells that lead to members, in cell order, each with the digest of the node below it.
    pub edges: Vec<(LocalCell, String)>,
    /// Own pin, net or port members (names with bits), sorted, for the node's term.
    pub tails: Vec<String>,
}

impl SNode {
    fn is_empty(&self) -> bool {
        !self.own && self.edges.is_empty() && self.tails.is_empty()
    }
    fn digest(&self) -> String {
        let mut h = Sha256::new();
        h.update(format!("n:{}:{}\n", self.term.0, u8::from(self.own)));
        for (cell, below) in &self.edges {
            h.update(format!("e:{}:{below}\n", cell.0));
        }
        for tail in &self.tails {
            h.update(format!("t:{}:{tail}\n", tail.len()));
            h.update(tail.as_bytes());
            h.update(b"\n");
        }
        h.finalize().iter().map(|b| format!("{b:02x}")).collect()
    }
}

/// The nodes of every set of a build, shared by digest.
#[derive(Debug, Default)]
pub struct SetArena {
    nodes: HashMap<String, Arc<SNode>>,
    wire_groups: HashMap<String, Vec<WireGroup>>,
}

/// A selected net family whose members all close on one wire of this term.
#[derive(Debug, Clone)]
pub(crate) struct WireGroup {
    pub(crate) members: String,
    pub(crate) first: String,
}

/// A set at one term, for a consumer (`ScopedSets::view`): whether the term's own cell (the empty
/// chain) is a member, the own cells that lead to members as runs of consecutive cells whose
/// members are the same node (a run is `cells` and the digest of the node below each of its cells,
/// relative to the cell), and the own pin, net or port member names. A hall of 1200 equal racks
/// is one run; the node count never depends on the placements of a repeated term.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeView {
    pub term: TermKey,
    pub own: bool,
    pub runs: Vec<(CellRun, String)>,
    pub tails: Vec<String>,
}

/// What a cut of a set at one term leaves: the members the term consumes and, per own cell, the
/// node below the cell that goes down.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Cut {
    pub owned: Option<String>,
    pub below: Vec<(LocalCell, String)>,
}

impl SetArena {
    pub fn new() -> Self {
        Self::default()
    }

    /// How many distinct nodes the arena holds.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn node(&self, digest: &str) -> &Arc<SNode> {
        &self.nodes[digest]
    }

    /// A named net framed at the first term of its native cell chain.
    pub(super) fn named_net(
        &mut self,
        owner: TermKey,
        chain: &[(TermKey, LocalCell)],
        tail: &str,
    ) -> RelSet {
        let mut digest = self
            .intern(SNode {
                term: owner,
                own: false,
                edges: Vec::new(),
                tails: vec![tail.to_owned()],
            })
            .expect("a net member");
        for &(term, cell) in chain.iter().rev() {
            digest = self
                .intern(SNode {
                    term,
                    own: false,
                    edges: vec![(cell, digest)],
                    tails: Vec::new(),
                })
                .expect("a path to a net member");
        }
        RelSet {
            kind: ObjectKind::Net,
            digest,
        }
    }

    /// A local net in every placement of its declaring term, rooted at the design.
    pub(super) fn term_net(
        &mut self,
        ids: &super::TermIds<'_>,
        owner: TermKey,
        tail: &str,
    ) -> Option<RelSet> {
        let member = self.named_net(owner, &[], tail);
        self.place_term_net(
            ids.root(),
            owner,
            member,
            ids.levels().iter().flatten().copied(),
            |term| ids.block(term).cells.len(),
            |term, cell| ids.child(term, cell),
        )
    }

    /// A named descendant net in every placement of its authoring term.
    pub(in crate::build) fn model_term_net(
        &mut self,
        model: &fabric_model::normalized::Model,
        owner: TermKey,
        term: TermKey,
        chain: &[(TermKey, LocalCell)],
        tail: &str,
    ) -> Option<RelSet> {
        use crate::term_graph::chains::ChainSource;

        let member = self.named_net(term, chain, tail);
        self.place_term_net(
            model.root,
            owner,
            member,
            model.terms_bottom_up().iter().copied(),
            |term| model.cells_of(term).len(),
            |term, cell| model.cells_of(term)[cell.index()].child,
        )
    }

    fn place_term_net(
        &mut self,
        root: TermKey,
        owner: TermKey,
        member: RelSet,
        terms: impl Iterator<Item = TermKey>,
        cell_count: impl Fn(TermKey) -> usize,
        child: impl Fn(TermKey, LocalCell) -> TermKey,
    ) -> Option<RelSet> {
        let mut selected = HashMap::from([(owner, member.digest)]);
        for term in terms {
            if term == owner {
                continue;
            }
            let edges = (0..cell_count(term))
                .filter_map(|index| {
                    let cell = LocalCell(index as u32);
                    selected
                        .get(&child(term, cell))
                        .map(|child| (cell, child.clone()))
                })
                .collect();
            if let Some(digest) = self.intern(SNode {
                term,
                own: false,
                edges,
                tails: Vec::new(),
            }) {
                selected.insert(term, digest);
            }
        }
        Some(RelSet {
            kind: ObjectKind::Net,
            digest: selected.remove(&root)?,
        })
    }

    fn intern(&mut self, node: SNode) -> Option<String> {
        if node.is_empty() {
            return None;
        }
        let digest = node.digest();
        self.nodes
            .entry(digest.clone())
            .or_insert_with(|| Arc::new(node));
        Some(digest)
    }

    pub(super) fn prepend_cell(
        &mut self,
        parent: TermKey,
        cell: LocalCell,
        child_digest: &str,
    ) -> String {
        self.intern(SNode {
            term: parent,
            own: false,
            edges: vec![(cell, child_digest.to_owned())],
            tails: Vec::new(),
        })
        .expect("non-empty edge node")
    }

    pub(crate) fn wire_groups(&self, digest: &str) -> &[WireGroup] {
        self.wire_groups.get(digest).map_or(&[], Vec::as_slice)
    }

    fn intern_wire_closures(&mut self, node: SNode, mut groups: Vec<WireGroup>) -> Option<String> {
        if groups.is_empty() {
            return self.intern(node);
        }
        groups.sort_by(|a, b| (&a.first, &a.members).cmp(&(&b.first, &b.members)));
        let mut h = Sha256::new();
        h.update(b"wire-closures");
        h.update(node.digest());
        for group in &groups {
            h.update(group.members.as_bytes());
            h.update((group.first.len() as u64).to_le_bytes());
            h.update(group.first.as_bytes());
        }
        let digest: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
        self.nodes
            .entry(digest.clone())
            .or_insert_with(|| Arc::new(node));
        self.wire_groups.entry(digest.clone()).or_insert(groups);
        Some(digest)
    }

    /// Take the set `sets` selects: its root node, or `None` for the empty set.
    pub fn add(
        &mut self,
        blocks: &BlockInventory,
        sets: &PathSets<'_>,
        kind: Kind,
    ) -> Option<RelSet> {
        self.add_with_slots(blocks, sets, kind, &|_, cell| LocalCell(cell))
    }

    fn add_with_slots(
        &mut self,
        blocks: &BlockInventory,
        sets: &PathSets<'_>,
        kind: Kind,
        slot: &dyn Fn(u32, u32) -> LocalCell,
    ) -> Option<RelSet> {
        let root = sets.root()?;
        let kind = match kind {
            Kind::Cell => ObjectKind::Cell,
            Kind::Pin => ObjectKind::Pin,
            Kind::Net => ObjectKind::Net,
            Kind::Port => ObjectKind::Port,
        };
        let mut memo = HashMap::new();
        let digest = self.convert(blocks, sets, root, false, slot, &mut memo)?;
        Some(RelSet { kind, digest })
    }

    /// Rebuild the set a `SetRef` names over `blocks` and take it.
    pub fn add_ref(
        &mut self,
        blocks: &BlockInventory,
        set: &SetRef,
        bits: u64,
        local_cells: &[Vec<LocalCell>],
    ) -> anyhow::Result<Option<RelSet>> {
        let kind = set
            .path_kind()
            .ok_or_else(|| anyhow::anyhow!("a set of {:?} is not a set of paths", set.kind))?;
        let mut sets = PathSets::of_kind_at(blocks, set.scope, set.compile()?, kind, bits)?;
        anyhow::ensure!(
            set.digest.is_empty() || sets.digest() == set.digest,
            "the set {} does not rebuild from its pattern {:?} read from term {}",
            set.marker(),
            set.pattern,
            set.scope
        );
        Ok(self.add_with_slots(blocks, &sets, kind, &|term, cell| {
            local_cells[term as usize][cell as usize]
        }))
    }

    fn convert(
        &mut self,
        blocks: &BlockInventory,
        sets: &PathSets<'_>,
        id: NodeId,
        own: bool,
        slot: &dyn Fn(u32, u32) -> LocalCell,
        memo: &mut HashMap<(NodeId, bool), Option<String>>,
    ) -> Option<String> {
        if let Some(found) = memo.get(&(id, own)) {
            return found.clone();
        }
        let node = sets.get(id);
        let mut edges = Vec::new();
        for edge in &node.edges {
            let below = match edge.below {
                Some(below) => self.convert(blocks, sets, below, edge.hit, slot, memo),
                None if edge.hit => self.intern(SNode {
                    term: TermKey(
                        blocks.terms[node.term as usize].cells[edge.cell as usize]
                            .1
                            .expect("every cell has a term"),
                    ),
                    own: true,
                    edges: Vec::new(),
                    tails: Vec::new(),
                }),
                None => None,
            };
            if let Some(below) = below {
                edges.push((slot(node.term, edge.cell), below));
            }
        }
        edges.sort_unstable_by_key(|(cell, _)| *cell);
        let out = self.intern(SNode {
            term: TermKey(node.term),
            own,
            edges,
            tails: node.tails.clone(),
        });
        memo.insert((id, own), out.clone());
        out
    }

    /// Cut a node at its term by the deepest ancestor cell `q` accepts (the term of the cell): a
    /// member whose chain has such an ancestor (not counting the member's own last cell) goes below
    /// that cell's first such ancestor's cell edge, down to where the deeper ones are decided; the
    /// others stay with the node's term. Returns the members that stay (`owned`) and, per own cell,
    /// the node of the members that go below it, relative to the cell.
    pub fn cut_deepest(&mut self, digest: &str, q: &dyn Fn(TermKey) -> bool) -> Cut {
        self.cut_deepest_of(digest, ObjectKind::Cell, q)
    }

    pub(super) fn cut_deepest_of(
        &mut self,
        digest: &str,
        kind: ObjectKind,
        q: &dyn Fn(TermKey) -> bool,
    ) -> Cut {
        let mut memo = HashMap::new();
        let (deep, none) = self.split_deepest(digest, q, kind == ObjectKind::Pin, &mut memo);
        let mut cut = Cut {
            owned: none,
            below: Vec::new(),
        };
        if let Some(deep) = deep {
            for (cell, below) in self.nodes[&deep].edges.clone() {
                cut.below.push((cell, below));
            }
        }
        cut
    }

    #[allow(clippy::type_complexity)]
    fn split_deepest(
        &mut self,
        digest: &str,
        q: &dyn Fn(TermKey) -> bool,
        pins: bool,
        memo: &mut HashMap<String, (Option<String>, Option<String>)>,
    ) -> (Option<String>, Option<String>) {
        if let Some(found) = memo.get(digest) {
            return found.clone();
        }
        let node = self.nodes[digest].clone();
        let mut deep_edges = Vec::new();
        let mut none_edges = Vec::new();
        for (cell, below) in &node.edges {
            let b = self.nodes[below].clone();
            if q(b.term) {
                // Pin tails in the inventory name pins of this term's children, so this
                // term is their ancestor. Its own cell and other local targets are excluded.
                let (deeper_tails, own_tails) = if pins {
                    (b.tails.clone(), Vec::new())
                } else {
                    (Vec::new(), b.tails.clone())
                };
                let deeper = self.intern(SNode {
                    term: b.term,
                    own: false,
                    edges: b.edges.clone(),
                    tails: deeper_tails,
                });
                let itself = self.intern(SNode {
                    term: b.term,
                    own: b.own,
                    edges: Vec::new(),
                    tails: own_tails,
                });
                if let Some(d) = deeper {
                    deep_edges.push((*cell, d));
                }
                if let Some(i) = itself {
                    none_edges.push((*cell, i));
                }
            } else {
                let (d, n) = self.split_deepest(below, q, pins, memo);
                if let Some(d) = d {
                    deep_edges.push((*cell, d));
                }
                if let Some(n) = n {
                    none_edges.push((*cell, n));
                }
            }
        }
        let deep = self.intern(SNode {
            term: node.term,
            own: false,
            edges: deep_edges,
            tails: Vec::new(),
        });
        let none = self.intern(SNode {
            term: node.term,
            own: node.own,
            edges: none_edges,
            tails: node.tails.clone(),
        });
        memo.insert(digest.to_owned(), (deep.clone(), none.clone()));
        (deep, none)
    }

    /// Cut a node along one own cell `along` (the first cell of a scope chain): the members below
    /// that cell (the cell itself included) go below it, unless `leaf` says its term has no cells
    /// of its own; every other member stays. `along: None` keeps everything.
    pub fn cut_along(
        &mut self,
        digest: &str,
        along: Option<LocalCell>,
        leaf: &dyn Fn(TermKey) -> bool,
    ) -> Cut {
        let node = self.nodes[digest].clone();
        let mut kept = Vec::new();
        let mut cut = Cut::default();
        for (cell, below) in &node.edges {
            let b = self.nodes[below].clone();
            if Some(*cell) == along && !leaf(b.term) {
                cut.below.push((*cell, below.clone()));
            } else {
                kept.push((*cell, below.clone()));
            }
        }
        cut.owned = self.intern(SNode {
            term: node.term,
            own: node.own,
            edges: kept,
            tails: node.tails.clone(),
        });
        cut
    }

    /// Cut a node so that every member under a cell whose term has cells of its own goes below
    /// that cell (the cell itself included): what stays is the members of the node's own cells that
    /// are leaves, the node's own cell and its own pins. This is the cut of a member whose owner is
    /// its own placement (`placement_prefix` of its chain), as for a board fact with no physical
    /// ancestor.
    pub fn cut_into_cells(&mut self, digest: &str, leaf: &dyn Fn(TermKey) -> bool) -> Cut {
        let node = self.nodes[digest].clone();
        let mut kept = Vec::new();
        let mut cut = Cut::default();
        for (cell, below) in &node.edges {
            let b = self.nodes[below].clone();
            if leaf(b.term) {
                kept.push((*cell, below.clone()));
            } else {
                cut.below.push((*cell, below.clone()));
            }
        }
        cut.owned = self.intern(SNode {
            term: node.term,
            own: node.own,
            edges: kept,
            tails: node.tails.clone(),
        });
        cut
    }

    /// The members of a node as chains below its term, with the pin name for a pin, net or port
    /// member (`None` for a cell). Chains name `(term, cell)` pairs from the node's term down. The
    /// members of a term's own content: call it for the part a term consumes.
    pub fn members(&self, digest: &str, out: &mut Vec<(Chain, Option<String>)>) {
        self.visit_members(digest, |chain, tail| {
            out.push((chain.to_vec(), tail.map(str::to_owned)));
        });
    }

    pub(crate) fn visit_members(
        &self,
        digest: &str,
        mut visit: impl FnMut(&[(TermKey, LocalCell)], Option<&str>),
    ) {
        fn walk(
            arena: &SetArena,
            digest: &str,
            chain: &mut Chain,
            visit: &mut impl FnMut(&[(TermKey, LocalCell)], Option<&str>),
        ) {
            let node = &arena.nodes[digest];
            if node.own && node.tails.is_empty() {
                visit(chain, None);
            }
            for tail in &node.tails {
                visit(chain, Some(tail));
            }
            for (cell, below) in &node.edges {
                chain.push((node.term, *cell));
                walk(arena, below, chain, visit);
                chain.pop();
            }
        }
        walk(self, digest, &mut Vec::new(), &mut visit);
    }

    /// How many members a node holds, by counting over the DAG.
    pub fn count(&self, digest: &str) -> u128 {
        fn go(arena: &SetArena, digest: &str, memo: &mut HashMap<String, u128>) -> u128 {
            if let Some(n) = memo.get(digest) {
                return *n;
            }
            let node = &arena.nodes[digest];
            let mut n = node.tails.len() as u128;
            if node.own && node.tails.is_empty() {
                n += 1;
            }
            for (_, below) in &node.edges {
                n += go(arena, below, memo);
            }
            for group in arena.wire_groups(digest) {
                n += go(arena, &group.members, memo);
            }
            memo.insert(digest.to_owned(), n);
            n
        }
        go(self, digest, &mut HashMap::new())
    }

    /// The uniform accessor of a set for a consumer of a property (tier, routes, bandwidth
    /// members, isolation, planes, power members, allowed rack units): what the set holds at its
    /// root term, as cell runs. See [`NodeView`]. A consumer walks down a run's node the way it
    /// walks the block tree, one term at a time, and never lists the members below a repeated term.
    pub fn view(&self, digest: &str) -> NodeView {
        let node = &self.nodes[digest];
        let mut runs: Vec<(CellRun, String)> = Vec::new();
        for (cell, below) in &node.edges {
            match runs.last_mut() {
                Some((run, last)) if run.end == cell.0 && last == below => run.end += 1,
                _ => runs.push((
                    CellRun {
                        start: cell.0,
                        end: cell.0 + 1,
                    },
                    below.clone(),
                )),
            }
        }
        NodeView {
            term: node.term,
            own: node.own,
            runs,
            tails: node.tails.clone(),
        }
    }

    /// The node below `cell` when every member of the set lies below that one cell (the value of
    /// a fact passed below it), else `None`.
    pub fn only_below(&self, digest: &str, cell: LocalCell) -> Option<&str> {
        let node = &self.nodes[digest];
        match node.edges.as_slice() {
            [(c, below)] if *c == cell && !node.own && node.tails.is_empty() => Some(below),
            _ => None,
        }
    }

    /// The node below own cell `cell` of a node, if the set has members there.
    pub fn below(&self, digest: &str, cell: LocalCell) -> Option<&str> {
        self.nodes[digest]
            .edges
            .iter()
            .find(|(c, _)| *c == cell)
            .map(|(_, d)| d.as_str())
    }
}
