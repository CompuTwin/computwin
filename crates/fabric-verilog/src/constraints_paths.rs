//! Path sets (RT-ARCH-1009): the cells of the whole design a pattern selects, as a DAG over the block
//! tree and never as a list of placements.
//!
//! A node is `(term, automaton state after the rendered prefix and its `/`)`. Its edges are the own
//! cells of the term that either match (the chain ends there) or lead to a node with a match below.
//! Nodes are shared by `(term, state)`, so the rows of a hall that read the same prefix share the
//! node below them, and the size is bounded by terms times states, not by placements.
use crate::constraints::BlockInventory;
use crate::constraints_pattern::{Pattern, State};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

/// A node of a [`PathSets`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct NodeId(pub u32);

/// An own cell of a node's term that is in the set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edge {
    /// Index into the term's own cells.
    pub cell: u32,
    /// The chain ends at this cell and its rendered path matches.
    pub hit: bool,
    /// The cells below this cell that match, if any.
    pub below: Option<NodeId>,
}

/// What a set holds: cells, or the pins, nets or ports (bus names and bits) of the terms.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Cell,
    Pin,
    Net,
    Port,
}

/// One node: a term, the edges of its own cells that are in the set (cell order), and for a pin, net
/// or port set the matching own members (bus names and bits), sorted by name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub term: u32,
    pub edges: Vec<Edge>,
    pub tails: Vec<String>,
}

/// The cells a pattern selects below the top term (term 0).
pub struct PathSets<'a> {
    blocks: &'a BlockInventory,
    pattern: Pattern,
    nodes: Vec<Node>,
    memo: HashMap<(u32, State), Option<NodeId>>,
    counts: HashMap<NodeId, u128>,
    root: Option<NodeId>,
    kind: Kind,
    /// Bits one bus may enumerate in one node (`constraint_pattern_bits`).
    bits: u64,
    error: Option<String>,
    scope: u32,
    digests: HashMap<NodeId, String>,
}

impl<'a> PathSets<'a> {
    /// The cells a pattern selects.
    pub fn new(blocks: &'a BlockInventory, pattern: Pattern) -> Self {
        Self::of_kind(blocks, pattern, Kind::Cell, 1_000_000).expect("cells enumerate no bits")
    }

    /// The objects of `kind` a pattern selects. A bus wider than `bits` that the pattern can match
    /// is an error naming the bus, as in a `current_block` body.
    pub fn of_kind(
        blocks: &'a BlockInventory,
        pattern: Pattern,
        kind: Kind,
        bits: u64,
    ) -> anyhow::Result<Self> {
        Self::of_kind_at(blocks, blocks.top, pattern, kind, bits)
    }

    /// [`PathSets::of_kind`] below `scope`, a term of the tree (paths are relative to it, and a
    /// port set is the scope's own ports): the root scope is `blocks.top`.
    pub fn of_kind_at(
        blocks: &'a BlockInventory,
        scope: u32,
        pattern: Pattern,
        kind: Kind,
        bits: u64,
    ) -> anyhow::Result<Self> {
        let mut sets = PathSets {
            blocks,
            pattern,
            nodes: Vec::new(),
            memo: HashMap::new(),
            counts: HashMap::new(),
            root: None,
            kind,
            bits,
            error: None,
            scope,
            digests: HashMap::new(),
        };
        let start = sets.pattern.start();
        sets.root = sets.node(scope, start);
        match sets.error.take() {
            Some(e) => Err(anyhow::anyhow!(e)),
            None => Ok(sets),
        }
    }

    /// The own members of `term` of the set's kind that match, from `state`.
    fn tails(&mut self, term: u32, state: State) -> Vec<String> {
        let blocks = self.blocks;
        let objects = &blocks.terms[term as usize];
        let buses = match self.kind {
            Kind::Cell => return Vec::new(),
            Kind::Pin => &objects.pins,
            Kind::Net => &objects.nets,
            Kind::Port => {
                if term != self.scope {
                    return Vec::new();
                }
                &objects.ports
            }
        };
        let mut out = Vec::new();
        for bus in buses {
            let named = self.pattern.feed(state, &bus.path);
            if self.pattern.accepts(named) {
                out.push(bus.path.clone());
            }
            if bus.width == 0 {
                continue;
            }
            let open = self.pattern.step(named, b'[');
            if self.pattern.dead(open) {
                continue;
            }
            if u64::from(bus.width) > self.bits {
                self.error.get_or_insert(format!(
                    "the pattern would enumerate the {} bits of {}, over the budget of {} bits for one query (resource budget constraint_pattern_bits); select by exact name and index, for example {}[{}]",
                    bus.width, bus.path, self.bits, bus.path, bus.offset
                ));
                return out;
            }
            for i in 0..i64::from(bus.width) {
                let index = bus.offset + i;
                let end = self.pattern.feed(open, &format!("{index}]"));
                if self.pattern.accepts(end) {
                    out.push(format!("{}[{index}]", bus.path));
                }
            }
        }
        out.sort();
        out.dedup();
        out
    }

    /// The node of `term` read from `state` (the state after `prefix/`, or the start state for the top).
    fn node(&mut self, term: u32, state: State) -> Option<NodeId> {
        if let Some(found) = self.memo.get(&(term, state)) {
            return *found;
        }
        // A cycle cannot occur: a term's cells name terms of strictly lower height.
        let blocks = self.blocks;
        let mut edges = Vec::new();
        for (index, (key, child)) in blocks.terms[term as usize].cells.iter().enumerate() {
            let after = self.pattern.feed(state, key);
            let hit = self.pattern.accepts(after);
            let below = match child {
                Some(child) => {
                    let inside = self.pattern.step(after, b'/');
                    if self.pattern.dead(inside) {
                        None
                    } else {
                        self.node(*child, inside)
                    }
                }
                None => None,
            };
            let hit = hit && self.kind == Kind::Cell;
            if hit || below.is_some() {
                edges.push(Edge {
                    cell: index as u32,
                    hit,
                    below,
                });
            }
        }
        let tails = self.tails(term, state);
        let id = if edges.is_empty() && tails.is_empty() {
            None
        } else {
            self.nodes.push(Node { term, edges, tails });
            Some(NodeId(self.nodes.len() as u32 - 1))
        };
        self.memo.insert((term, state), id);
        id
    }

    /// The canonical digest of the whole set: the SHA-256 of its structure (cell keys, whether a
    /// chain ends at a cell, the own members, and the digest below each cell), independent of node
    /// numbering and of the order the pattern found things in. Two patterns that select the same
    /// set below the same structure have one digest; `"empty"` for an empty set.
    pub fn digest(&mut self) -> String {
        match self.root {
            Some(r) => self.node_digest(r),
            None => "empty".to_string(),
        }
    }

    /// The digest of the set below one node (equal nodes of a design have equal digests).
    pub fn node_digest(&mut self, id: NodeId) -> String {
        if let Some(d) = self.digests.get(&id) {
            return d.clone();
        }
        use sha2::{Digest, Sha256};
        let node = self.nodes[id.0 as usize].clone();
        let mut text = String::new();
        for tail in &node.tails {
            text.push_str(&format!("m:{}:{tail}\n", tail.len()));
        }
        for e in &node.edges {
            let key = self.blocks.terms[node.term as usize].cells[e.cell as usize]
                .0
                .clone();
            let below = match e.below {
                Some(b) => self.node_digest(b),
                None => String::new(),
            };
            text.push_str(&format!(
                "c:{}:{key}:{}:{below}\n",
                key.len(),
                u8::from(e.hit)
            ));
        }
        let digest: String = Sha256::digest(text.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        self.digests.insert(id, digest.clone());
        digest
    }

    pub fn root(&self) -> Option<NodeId> {
        self.root
    }

    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    pub fn get(&self, id: NodeId) -> &Node {
        &self.nodes[id.0 as usize]
    }

    /// How many cells (chains) the set holds below `id`, by counting over the DAG.
    pub fn count(&mut self, id: NodeId) -> u128 {
        if let Some(c) = self.counts.get(&id) {
            return *c;
        }
        let edges = self.nodes[id.0 as usize].edges.clone();
        let mut total = self.nodes[id.0 as usize].tails.len() as u128;
        for e in edges {
            total += u128::from(e.hit);
            if let Some(below) = e.below {
                total += self.count(below);
            }
        }
        self.counts.insert(id, total);
        total
    }

    pub fn len(&mut self) -> u128 {
        match self.root {
            Some(r) => self.count(r),
            None => 0,
        }
    }

    /// Every rendered path of the set below `id`, unsorted. For tests and for sets a caller has
    /// already bounded by a count; never called on a build path.
    pub fn render_all(&self, id: NodeId, prefix: &str, out: &mut Vec<String>) {
        let node = &self.nodes[id.0 as usize];
        for tail in &node.tails {
            out.push(format!("{prefix}{tail}"));
        }
        for e in &node.edges {
            let key = &self.blocks.terms[node.term as usize].cells[e.cell as usize].0;
            let path = format!("{prefix}{key}");
            if e.hit {
                out.push(path.clone());
            }
            if let Some(below) = e.below {
                self.render_all(below, &format!("{path}/"), out);
            }
        }
    }
}

/// One edge of a node being enumerated.
struct EdgeIter {
    path: String,
    chain: Vec<u32>,
    hit_pending: bool,
    /// The item is a pin, net or port of the term the chain reaches, not a cell.
    member: bool,
    below: Option<NodeId>,
    sub: Option<Box<NodeIter>>,
}

/// The lazy enumeration of a node's set in flat order (the byte order of the rendered paths).
///
/// Edges are merged by a lower bound on their next path: a hit is exact, an unexpanded edge is
/// bounded by `path/`, an expanded edge by its sub-iterator. Only the edge with the smallest bound
/// is ever refined, so the first path costs the depth and no edge is expanded before its keys can
/// matter. A key that is a prefix of another interleaves correctly because the bound, not the key,
/// decides the order.
pub struct NodeIter {
    edges: Vec<EdgeIter>,
    heap: BinaryHeap<Reverse<(String, bool, usize)>>,
}

impl EdgeIter {
    /// The bound of the next path of the edge and whether it is exact.
    fn bound(&self) -> Option<(String, bool)> {
        if self.hit_pending {
            Some((self.path.clone(), true))
        } else if let Some(sub) = &self.sub {
            sub.top()
        } else if self.below.is_some() {
            Some((format!("{}/", self.path), false))
        } else {
            None
        }
    }
    fn expand(&mut self, sets: &PathSets<'_>) -> bool {
        match (self.sub.as_mut(), self.below) {
            (Some(sub), _) => {
                sub.refine(sets);
                true
            }
            (None, Some(below)) => {
                let prefix = format!("{}/", self.path);
                self.sub = Some(Box::new(NodeIter::new(sets, below, &prefix, &self.chain)));
                true
            }
            _ => false,
        }
    }
}

impl NodeIter {
    /// The enumeration of `id` under the rendered `prefix` (ending in `/`, or empty at the top)
    /// and the chain of cell ordinals that reaches it.
    pub fn new(sets: &PathSets<'_>, id: NodeId, prefix: &str, chain: &[u32]) -> Self {
        let node = sets.get(id);
        let mut edges = Vec::new();
        for e in &node.edges {
            let key = &sets.blocks.terms[node.term as usize].cells[e.cell as usize].0;
            let mut c = chain.to_vec();
            c.push(e.cell);
            edges.push(EdgeIter {
                path: format!("{prefix}{key}"),
                chain: c,
                hit_pending: e.hit,
                member: false,
                below: e.below,
                sub: None,
            });
        }
        for tail in &node.tails {
            edges.push(EdgeIter {
                path: format!("{prefix}{tail}"),
                chain: chain.to_vec(),
                hit_pending: true,
                member: true,
                below: None,
                sub: None,
            });
        }
        let mut it = NodeIter {
            edges,
            heap: BinaryHeap::new(),
        };
        for i in 0..it.edges.len() {
            it.push(i);
        }
        it
    }

    fn push(&mut self, i: usize) {
        if let Some((b, exact)) = self.edges[i].bound() {
            self.heap.push(Reverse((b, !exact, i)));
        }
    }

    /// The smallest bound of what is left and whether it is exact (a path, not a bound).
    fn top(&self) -> Option<(String, bool)> {
        self.heap
            .peek()
            .map(|Reverse((b, inexact, _))| (b.clone(), !*inexact))
    }

    /// The next path in flat order with its chain of cell ordinals, or `None`.
    pub fn next(&mut self, sets: &PathSets<'_>) -> Option<(String, Vec<u32>, bool)> {
        loop {
            let Reverse((_, inexact, i)) = self.heap.pop()?;
            if inexact {
                self.edges[i].expand(sets);
                self.push(i);
                continue;
            }
            let edge = &mut self.edges[i];
            let item = if edge.hit_pending {
                edge.hit_pending = false;
                Some((edge.path.clone(), edge.chain.clone(), edge.member))
            } else {
                edge.sub.as_mut().unwrap().next(sets)
            };
            self.push(i);
            if item.is_some() {
                return item;
            }
        }
    }

    /// Make the top bound tighter by one step without emitting.
    fn refine(&mut self, sets: &PathSets<'_>) {
        let Some(Reverse((_, inexact, i))) = self.heap.pop() else {
            return;
        };
        if inexact {
            self.edges[i].expand(sets);
        }
        self.push(i);
    }
}

impl<'a> PathSets<'a> {
    /// The set in flat order, lazily.
    pub fn iter(&self) -> Option<NodeIter> {
        self.root.map(|r| NodeIter::new(self, r, "", &[]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::constraints::BlockTermObjects;

    fn term(cells: Vec<(String, Option<u32>)>) -> BlockTermObjects {
        BlockTermObjects {
            label: String::new(),
            module: String::new(),
            cells,
            pins: Vec::new(),
            nets: Vec::new(),
            ports: Vec::new(),
        }
    }

    /// top -> DC -> HALL -> rows[0..rows]/row -> racks[0..racks]/rack -> gpu, nic
    fn tree(rows: usize, racks: usize) -> BlockInventory {
        let leaf = term(vec![("gpu".into(), None), ("nic".into(), None)]);
        let rack = term(
            (0..racks)
                .map(|k| (format!("racks[{k}]/rack"), Some(3)))
                .collect(),
        );
        let hall = term(
            (0..rows)
                .map(|r| (format!("rows[{r}]/row"), Some(2)))
                .collect(),
        );
        BlockInventory {
            terms: vec![
                term(vec![("DC".into(), Some(1))]),
                term(vec![("HALL".into(), Some(4))]),
                rack,
                leaf,
                hall,
            ],
            top: 0,
            declared: Vec::new(),
        }
    }

    /// The flat listing (test only): every cell path of the tree.
    fn flat(blocks: &BlockInventory, term: usize, prefix: &str, out: &mut Vec<String>) {
        for (key, child) in &blocks.terms[term].cells {
            let path = format!("{prefix}{key}");
            out.push(path.clone());
            if let Some(c) = child {
                flat(blocks, *c as usize, &format!("{path}/"), out);
            }
        }
    }

    fn check(blocks: &BlockInventory, pattern: impl Fn() -> Pattern) -> (usize, u128) {
        let mut all = Vec::new();
        flat(blocks, 0, "", &mut all);
        let mut oracle = pattern();
        let mut expect: Vec<String> = all.into_iter().filter(|p| oracle.is_match(p)).collect();
        expect.sort();
        let mut sets = PathSets::new(blocks, pattern());
        let mut got = Vec::new();
        if let Some(root) = sets.root() {
            sets.render_all(root, "", &mut got);
        }
        got.sort();
        assert_eq!(got, expect);
        assert_eq!(sets.len(), expect.len() as u128);
        // The lazy enumeration yields the flat (sorted) order.
        let mut lazy = Vec::new();
        if let Some(mut it) = sets.iter() {
            while let Some((path, _chain, _)) = it.next(&sets) {
                lazy.push(path);
            }
        }
        assert_eq!(lazy, expect);
        (sets.node_count(), sets.len())
    }

    #[test]
    fn sets_equal_the_filtered_flat_listing() {
        let blocks = tree(12, 5);
        for p in [
            r"^DC/HALL/rows\[[0-9]+\]/row$",
            r"^DC/HALL/rows\[1[0-9]*\]/row/racks\[[0-3]\]/rack$",
            r"gpu$",
            r"^DC/HALL/rows\[3\]/row/racks\[[0-9]+\]/rack/(gpu|nic)$",
            r"rack/n",
            "^nothing$",
        ] {
            check(&blocks, || Pattern::regexp(p).unwrap());
        }
        check(&blocks, || {
            Pattern::glob("DC/HALL/rows[[]*]/row/racks[[]?]/rack/gpu").unwrap()
        });
    }

    #[test]
    fn nodes_do_not_grow_with_placements() {
        let (small_nodes, small) = check(&tree(2, 2), || Pattern::regexp(r"/rack/gpu$").unwrap());
        let (big_nodes, big) = check(&tree(40, 30), || Pattern::regexp(r"/rack/gpu$").unwrap());
        assert_eq!((small, big), (4, 1200));
        // The set below every row is one node; the node count is the same at both sizes.
        assert_eq!(small_nodes, big_nodes);
    }

    /// Keys that are prefixes of other keys, and `-` and `/` and digits that sort either side.
    #[test]
    fn lazy_order_is_the_sorted_order_with_prefix_keys() {
        let t1 = term(vec![
            ("b".into(), None),
            ("c".into(), Some(2)),
            ("c-d".into(), None),
        ]);
        let t2 = term(vec![("x".into(), None)]);
        let t0 = term(vec![
            ("a".into(), Some(1)),
            ("a-b".into(), Some(1)),
            ("a/d".into(), Some(1)),
            ("a0".into(), Some(1)),
            ("rows[10]/row".into(), Some(2)),
            ("rows[2]/row".into(), Some(2)),
            ("rows[2]".into(), None),
        ]);
        let blocks = BlockInventory {
            terms: vec![t0, t1, t2],
            top: 0,
            declared: Vec::new(),
        };
        for p in ["", "x", "^a", "b$", "rows", "/c"] {
            check(&blocks, || Pattern::regexp(p).unwrap());
        }
    }

    /// Pins, nets and ports: bus names and bits, against the explicit flat listing.
    #[test]
    fn pins_nets_and_ports_equal_the_filtered_flat_listing() {
        use crate::constraints::BlockBus;
        let bus = |path: &str, width: u32, offset: i64| BlockBus {
            path: path.into(),
            width,
            offset,
            upto: false,
        };
        let mut leaf = term(vec![("gpu".into(), None)]);
        leaf.pins = vec![bus("gpu/p", 4, 0), bus("gpu/clk", 0, 0)];
        leaf.nets = vec![bus("n", 3, 1)];
        let mut hall = term(
            (0..3)
                .map(|r| (format!("rows[{r}]/row"), Some(2)))
                .collect(),
        );
        hall.nets = vec![bus("spine", 2, 0)];
        let mut top = term(vec![("DC".into(), Some(1))]);
        top.ports = vec![bus("rst", 0, 0), bus("data", 2, 0)];
        let blocks = BlockInventory {
            terms: vec![top, term(vec![("HALL".into(), Some(3))]), leaf, hall],
            top: 0,
            declared: Vec::new(),
        };
        let flat = |kind: Kind| -> Vec<String> {
            let mut out = Vec::new();
            let members = |t: &BlockTermObjects| -> Vec<String> {
                let buses = match kind {
                    Kind::Pin => &t.pins,
                    Kind::Net => &t.nets,
                    _ => &t.ports,
                };
                let mut m = Vec::new();
                for b in buses {
                    m.push(b.path.clone());
                    for i in 0..i64::from(b.width) {
                        m.push(format!("{}[{}]", b.path, b.offset + i));
                    }
                }
                m
            };
            fn walk(
                blocks: &BlockInventory,
                term: usize,
                prefix: &str,
                top: bool,
                members: &dyn Fn(&BlockTermObjects) -> Vec<String>,
                kind: Kind,
                out: &mut Vec<String>,
            ) {
                if kind != Kind::Port || top {
                    for m in members(&blocks.terms[term]) {
                        out.push(format!("{prefix}{m}"));
                    }
                }
                for (key, child) in &blocks.terms[term].cells {
                    if let Some(c) = child {
                        walk(
                            blocks,
                            *c as usize,
                            &format!("{prefix}{key}/"),
                            false,
                            members,
                            kind,
                            out,
                        );
                    }
                }
            }
            walk(&blocks, 0, "", true, &members, kind, &mut out);
            out.sort();
            out
        };
        for kind in [Kind::Pin, Kind::Net, Kind::Port] {
            for p in [
                r"p\[[12]\]$",
                "clk",
                "^DC/HALL/rows\\[1\\]",
                "n",
                "spine\\[",
                "data",
                ".",
            ] {
                let mut oracle = Pattern::regexp(p).unwrap();
                let expect: Vec<String> = flat(kind)
                    .into_iter()
                    .filter(|s| oracle.is_match(s))
                    .collect();
                let mut sets =
                    PathSets::of_kind(&blocks, Pattern::regexp(p).unwrap(), kind, 100).unwrap();
                assert_eq!(sets.len(), expect.len() as u128, "{kind:?} {p}");
                let mut got = Vec::new();
                if let Some(mut it) = sets.iter() {
                    while let Some((path, _, member)) = it.next(&sets) {
                        assert!(member);
                        got.push(path);
                    }
                }
                assert_eq!(got, expect, "{kind:?} {p}");
            }
        }
        // A bus too wide for the budget that the pattern can match is a named error.
        let error = PathSets::of_kind(&blocks, Pattern::regexp("p").unwrap(), Kind::Pin, 3)
            .err()
            .unwrap()
            .to_string();
        assert!(
            error.contains("gpu/p") && error.contains("constraint_pattern_bits"),
            "{error}"
        );
    }

    /// The digest names the set by its structure: two patterns that select the same cells have one
    /// digest, a different set another, and the numbering of nodes does not matter.
    #[test]
    fn digest_is_structural_and_scope_can_be_below_the_top() {
        let blocks = tree(4, 3);
        let digest = |p: &str| PathSets::new(&blocks, Pattern::regexp(p).unwrap()).digest();
        let a = digest(r"^DC/HALL/rows\[[0-9]\]/row/racks\[[0-9]\]/rack/gpu$");
        let b = digest(r"/gpu$");
        assert_eq!(a, b);
        assert_ne!(a, digest(r"/nic$"));
        assert_ne!(a, digest(r"rows\[[01]\]/row/racks\[[0-9]\]/rack/gpu$"));
        assert_eq!(digest("^nothing$"), "empty");
        // Below the HALL term (term 4) paths start at the rows.
        let mut below = PathSets::of_kind_at(
            &blocks,
            4,
            Pattern::regexp(r"^rows\[2\]/row/racks\[[0-9]\]/rack$").unwrap(),
            Kind::Cell,
            100,
        )
        .unwrap();
        assert_eq!(below.len(), 3);
    }
}
