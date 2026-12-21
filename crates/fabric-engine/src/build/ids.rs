//! Term ids and the per-term path table.
use anyhow::{Context, Result};
use fabric_model::normalized::TermKey;
use fabric_verilog::{
    block_tree::{BlockCell, BlockTree, BlockType},
    identity::{append_canonical, PathSegment},
};
use std::collections::{HashMap, HashSet};

/// A cell of a term's body, by position in the block type's cell list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LocalCell(pub u32);

impl LocalCell {
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// A path through cells: each element is a cell and the term whose body holds it, outermost
/// first. A chain below a placement names a cell by ids, with no path string.
pub type Chain = Vec<(TermKey, LocalCell)>;

/// Dense term keys for the block types of a tree, in type-name order (the order the grouping
/// producer of step 4a uses, so the two tracks agree on keys), and the types by height.
pub struct TermIds<'a> {
    tree: &'a BlockTree,
    names: Vec<&'a str>,
    types: Vec<&'a BlockType>,
    children: Vec<Vec<TermKey>>,
    distinct_children: Vec<Vec<TermKey>>,
    first_child_cells: Vec<Vec<LocalCell>>,
    /// Boundaries between consecutive direct cells of different types.
    child_run_starts: Vec<Vec<LocalCell>>,
    levels: Vec<Vec<TermKey>>,
    root: TermKey,
}

fn at(term: TermKey) -> usize {
    term.0 as usize
}

impl<'a> TermIds<'a> {
    pub fn new(tree: &'a BlockTree, top: &str) -> Result<Self> {
        let names: Vec<&str> = tree.types.keys().map(String::as_str).collect();
        let types: Vec<&BlockType> = tree.types.values().collect();
        let index: HashMap<&str, u32> = names
            .iter()
            .enumerate()
            .map(|(i, name)| (*name, i as u32))
            .collect();
        let mut children = Vec::with_capacity(types.len());
        let mut distinct_children = Vec::with_capacity(types.len());
        let mut first_child_cells = Vec::with_capacity(types.len());
        let mut child_run_starts = Vec::with_capacity(types.len());
        for ty in &types {
            let mut runs = Vec::new();
            let mut all = Vec::with_capacity(ty.cells.len());
            let mut seen = HashSet::new();
            let mut distinct = Vec::new();
            let mut first = Vec::new();
            for (ordinal, cell) in ty.cells.iter().enumerate() {
                let key = TermKey(*index.get(cell.module_type.as_str()).with_context(|| {
                    format!("cell type {} is not in the tree", cell.module_type)
                })?);
                if all.last() != Some(&key) {
                    runs.push(LocalCell(u32::try_from(ordinal)?));
                }
                all.push(key);
                if seen.insert(key) {
                    distinct.push(key);
                    first.push(LocalCell(u32::try_from(ordinal)?));
                }
            }
            child_run_starts.push(runs);
            children.push(all);
            distinct_children.push(distinct);
            first_child_cells.push(first);
        }
        let root = TermKey(*index.get(top).context("the top is not in the tree")?);
        let mut levels: Vec<Vec<TermKey>> = Vec::new();
        for (i, ty) in types.iter().enumerate() {
            if levels.len() <= ty.height {
                levels.resize(ty.height + 1, Vec::new());
            }
            levels[ty.height].push(TermKey(i as u32));
        }
        Ok(Self {
            tree,
            names,
            types,
            children,
            distinct_children,
            first_child_cells,
            child_run_starts,
            levels,
            root,
        })
    }

    pub fn len(&self) -> usize {
        self.names.len()
    }

    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    pub fn root(&self) -> TermKey {
        self.root
    }

    pub fn tree(&self) -> &'a BlockTree {
        self.tree
    }

    pub fn keys(&self) -> impl Iterator<Item = TermKey> {
        (0..self.names.len() as u32).map(TermKey)
    }

    /// The type name, the term's label.
    pub fn name(&self, term: TermKey) -> &'a str {
        self.names[at(term)]
    }

    pub fn block(&self, term: TermKey) -> &'a BlockType {
        self.types[at(term)]
    }

    /// The term of cell `cell` of `term`.
    pub fn child(&self, term: TermKey, cell: LocalCell) -> TermKey {
        self.children[at(term)][cell.index()]
    }

    /// Child types in order of their first cells, for facts that ignore multiplicity.
    pub fn distinct_children(&self, term: TermKey) -> &[TermKey] {
        &self.distinct_children[at(term)]
    }

    pub(super) fn child_run_starts(&self, term: TermKey) -> &[LocalCell] {
        &self.child_run_starts[at(term)]
    }

    /// The first cell of each distinct child type in authored traversal order.
    pub(super) fn first_child_cells(&self, term: TermKey) -> &[LocalCell] {
        &self.first_child_cells[at(term)]
    }

    /// Terms by block height, leaves first.
    pub fn levels(&self) -> &[Vec<TermKey>] {
        &self.levels
    }

    pub fn paths(&self, term: TermKey) -> PathTable<'a> {
        PathTable {
            cells: &self.types[at(term)].cells,
        }
    }
}

/// Local cell id to typed path segments, and the relative path string on demand.
#[derive(Clone, Copy)]
pub struct PathTable<'a> {
    cells: &'a [BlockCell],
}

impl PathTable<'_> {
    pub fn cell(&self, cell: LocalCell) -> &BlockCell {
        &self.cells[cell.index()]
    }

    pub fn segments(&self, cell: LocalCell) -> &[PathSegment] {
        &self.cells[cell.index()].segments
    }

    /// The canonical spelling of the cell below its parent.
    pub fn render(&self, cell: LocalCell) -> String {
        let mut name = String::new();
        append_canonical(&mut name, self.segments(cell));
        name
    }

    pub fn len(&self) -> usize {
        self.cells.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }
}
