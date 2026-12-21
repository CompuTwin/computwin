//! The block tree: the elaborated hierarchy kept as one entry per derived module type (RT-ARCH-814).
//!
//! Yosys already emits one module per distinct (module, parameters). [`BlockTree::build`] keeps that
//! structure: each reachable type holds its cells once, with everything an [`Instance`] needs, and the
//! number of times it is placed is summed over parent cells without expanding anything. [`BlockTree::expand`]
//! produces the flat `Vec<Instance>` every downstream stage consumes, in the order a depth-first walk of
//! the cells gives (a cell, then its subtree, cells in name order).
//!
//! Two budgets apply. `max_unique_work` bounds the tree itself (the sum over types of cells) and is
//! checked while the tree is built. `max_expansion` bounds the flat instance count and is checked by
//! [`BlockTree::expand`].
use crate::{elaborate::ElaborationBudgetExceeded, identity::HierarchyPath};
use anyhow::{ensure, Context, Result};
use fabric_design::identity::PathSegment;
use fabric_design::ir::{declared_segments, Instance, Module, ModuleDeclaration};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// One cell of a module type: a placement of a child type inside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockCell {
    pub local_name: String,
    /// Typed path segments the cell contributes below its parent (declared generate scopes included).
    pub segments: Vec<PathSegment>,
    /// The derived module type of the child (a key of [`BlockTree::types`]).
    pub module_type: String,
    pub original_module: String,
    pub specification: Option<String>,
    pub source: String,
}

/// One port of a module type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockPort {
    pub name: String,
    pub direction: String,
    pub width: usize,
}

/// One derived module type reachable from the top.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockType {
    pub original_module: String,
    pub ports: Vec<BlockPort>,
    /// Cells in the order the walk visits them (cell name order). Empty for a leaf part.
    pub cells: Vec<BlockCell>,
    /// Times this type is placed in the whole design (sum over parent cells, the top counts once).
    pub placements: u128,
    /// Longest chain of cells below this type; zero for a leaf.
    pub height: usize,
}

/// Numbers of a tree, available before any expansion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockTreeSummary {
    pub module_types: usize,
    pub types_with_cells: usize,
    pub unique_work: usize,
    pub flat_instances: u128,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockTree {
    pub top: String,
    pub types: BTreeMap<String, BlockType>,
}

fn budget(message: String) -> anyhow::Error {
    anyhow::Error::new(ElaborationBudgetExceeded(message))
}

impl BlockTree {
    /// Build the tree below `top`. Fails with [`ElaborationBudgetExceeded`] when the hierarchy is deeper
    /// than `max_depth` (a cycle is unbounded depth) or the cells of all types exceed `max_unique_work`.
    pub fn build(
        top: &str,
        modules: &BTreeMap<String, Module>,
        declarations: &BTreeMap<String, ModuleDeclaration>,
        max_unique_work: usize,
        max_depth: usize,
    ) -> Result<Self> {
        let mut tree = Self {
            top: top.to_owned(),
            types: BTreeMap::new(),
        };
        let mut work = 0usize;
        let mut active = BTreeSet::new();
        tree.visit(
            top,
            modules,
            declarations,
            max_unique_work,
            max_depth,
            0,
            &mut work,
            &mut active,
        )?;
        tree.count_placements();
        Ok(tree)
    }

    #[allow(clippy::too_many_arguments)]
    fn visit(
        &mut self,
        name: &str,
        modules: &BTreeMap<String, Module>,
        declarations: &BTreeMap<String, ModuleDeclaration>,
        max_unique_work: usize,
        max_depth: usize,
        depth: usize,
        work: &mut usize,
        active: &mut BTreeSet<String>,
    ) -> Result<usize> {
        let too_deep = || budget("elaboration hierarchy depth budget exceeded".into());
        ensure!(depth <= max_depth, too_deep());
        ensure!(!active.contains(name), too_deep());
        if let Some(done) = self.types.get(name) {
            ensure!(depth + done.height <= max_depth, too_deep());
            return Ok(done.height);
        }
        let module = &modules[name];
        let original = module.original_name(name);
        let declaration = declarations
            .get(original)
            .with_context(|| format!("missing source declaration for {original}"))?;
        *work = work.saturating_add(module.cells.len());
        ensure!(
            *work <= max_unique_work,
            budget(format!(
                "elaboration unique-work budget exceeded (cells over all module types: configured={} cells)",
                max_unique_work
            ))
        );
        active.insert(name.to_owned());
        let mut cells = Vec::with_capacity(module.cells.len());
        let mut height = 0;
        for (cell_name, cell) in &module.cells {
            let child = &modules[&cell.module_type];
            let child_height = self.visit(
                &cell.module_type,
                modules,
                declarations,
                max_unique_work,
                max_depth,
                depth + 1,
                work,
                active,
            )?;
            height = height.max(child_height + 1);
            cells.push(BlockCell {
                local_name: cell_name.clone(),
                segments: declared_segments(cell_name, cell, declaration)?,
                module_type: cell.module_type.clone(),
                original_module: child.original_name(&cell.module_type).to_owned(),
                specification: child.specification_id().map(str::to_owned),
                source: cell
                    .attributes
                    .get("src")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
            });
        }
        active.remove(name);
        let ports = module
            .ports
            .iter()
            .map(|(port, p)| BlockPort {
                name: port.clone(),
                direction: p.direction.clone(),
                width: p.bits.len(),
            })
            .collect();
        self.types.insert(
            name.to_owned(),
            BlockType {
                original_module: original.to_owned(),
                ports,
                cells,
                placements: 0,
                height,
            },
        );
        Ok(height)
    }

    /// Placements per type: the top once, then each parent contributes its own count per cell. Types are
    /// handled parents first (decreasing height), so a count is final before it is passed on.
    pub fn count_placements(&mut self) {
        for ty in self.types.values_mut() {
            ty.placements = 0;
        }
        let mut order: Vec<String> = self.types.keys().cloned().collect();
        order.sort_by_key(|name| std::cmp::Reverse(self.types[name].height));
        if let Some(top) = self.types.get_mut(&self.top) {
            top.placements = 1;
        }
        for name in order {
            let parent = &self.types[&name];
            let count = parent.placements;
            let children: Vec<String> =
                parent.cells.iter().map(|c| c.module_type.clone()).collect();
            for child in children {
                let entry = self.types.get_mut(&child).expect("child type present");
                entry.placements = entry.placements.saturating_add(count);
            }
        }
    }

    /// Total cells over all types.
    pub fn unique_work(&self) -> usize {
        self.types.values().map(|t| t.cells.len()).sum()
    }

    /// The instance count [`BlockTree::expand`] produces: every cell of a type once per placement.
    pub fn flat_instances(&self) -> u128 {
        self.types.values().fold(0u128, |sum, t| {
            sum.saturating_add(t.placements.saturating_mul(t.cells.len() as u128))
        })
    }

    pub fn summary(&self) -> BlockTreeSummary {
        BlockTreeSummary {
            module_types: self.types.len(),
            types_with_cells: self.types.values().filter(|t| !t.cells.is_empty()).count(),
            unique_work: self.unique_work(),
            flat_instances: self.flat_instances(),
        }
    }

    /// One `stage_timing` mark per quantity, computed from the tree alone. Silent unless
    /// `COMPUTWIN_STAGE_TIMING` is set.
    pub fn report(&self) {
        let s = self.summary();
        fabric_model::stage_timing::mark(&format!(
            "block_tree module_types={} types_with_cells={} unique_work={} flat_instances={}",
            s.module_types, s.types_with_cells, s.unique_work, s.flat_instances
        ));
        for (name, t) in &self.types {
            if !t.cells.is_empty() {
                fabric_model::stage_timing::mark(&format!(
                    "block_tree_type {name} cells={} placements={} ports={}",
                    t.cells.len(),
                    t.placements,
                    t.ports.len()
                ));
            }
        }
    }

    /// Whether no two instances of [`BlockTree::expand`] can share a canonical identity, decided from
    /// the types alone (RT-ARCH-814 slice 1c.1).
    ///
    /// `identity::escape` is injective and escapes `/`, `[`, `]` and `%`, so a canonical path is the
    /// `/`-join of its segments' spellings, and a segment's spelling (`name` or `name[index]`) names
    /// its kind only up to an instance against an index-less generate scope. Take two distinct
    /// instances `x` and `y` with equal canonical identity and the deepest placement whose body holds
    /// the cell under which each lies. Below that placement they sit under different cells `a` and
    /// `b` of one body (the same cell would put both in a deeper placement, or make one an ancestor of
    /// the other, which has fewer segments). Their identities are the spelling of `a` (resp. `b`)
    /// followed by a remainder, so the spelling of one cell equals or properly precedes the other's.
    /// Hence a collision needs, in one body, either two cells with one spelling, or a cell that has
    /// descendants whose spelling precedes another cell's. This returns `true` only when no body has
    /// either; `false` means a collision is possible, not certain, and the caller runs the flat check.
    pub fn identities_are_distinct(&self) -> bool {
        for ty in self.types.values() {
            if ty.cells.is_empty() {
                continue;
            }
            let spellings: Vec<String> = ty
                .cells
                .iter()
                .map(|cell| HierarchyPath(cell.segments.clone()).canonical())
                .collect();
            let mut all = std::collections::HashSet::with_capacity(spellings.len());
            if !spellings
                .iter()
                .all(|spelling| all.insert(spelling.as_str()))
            {
                return false;
            }
            let with_descendants: std::collections::HashSet<&str> = ty
                .cells
                .iter()
                .zip(&spellings)
                .filter(|(cell, _)| !self.types[&cell.module_type].cells.is_empty())
                .map(|(_, spelling)| spelling.as_str())
                .collect();
            if with_descendants.is_empty() {
                continue;
            }
            for spelling in &spellings {
                // Every proper prefix that ends at a segment boundary.
                let proper_prefix = spelling
                    .match_indices('/')
                    .any(|(at, _)| with_descendants.contains(&spelling[..at]));
                if proper_prefix {
                    return false;
                }
            }
        }
        true
    }

    /// The flat instance list. Fails with [`ElaborationBudgetExceeded`] when it would hold more than
    /// `max_expansion` instances, before allocating any.
    pub fn expand(&self, max_expansion: usize) -> Result<Vec<Instance>> {
        fabric_model::stage_timing::mark("flat_hdl_expand");
        let flat = self.flat_instances();
        ensure!(
            flat <= max_expansion as u128,
            budget(format!(
                "elaboration instance budget exceeded (instances: configured={max_expansion} instances): the budget bounds the flat build and the flat view of a design; the term build has no such bound"
            ))
        );
        let mut out = Vec::with_capacity(flat as usize);
        self.expand_into(&self.top, &HierarchyPath::default(), &mut out);
        Ok(out)
    }

    fn expand_into(&self, name: &str, path: &HierarchyPath, out: &mut Vec<Instance>) {
        for cell in &self.types[name].cells {
            let child_path = path.joined(&cell.segments);
            out.push(Instance {
                path: child_path.clone(),
                parent: path.clone(),
                local_name: cell.local_name.clone(),
                module_type: cell.module_type.clone(),
                original_module: cell.original_module.clone(),
                specification: cell.specification.clone(),
                source: cell.source.clone(),
            });
            self.expand_into(&cell.module_type, &child_path, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_design::ir::CellDeclaration;

    /// top has cells a, b of `mid` and c of `leaf`; mid has x, y, z of `leaf`; leaf has none.
    fn fixture() -> (
        BTreeMap<String, Module>,
        BTreeMap<String, ModuleDeclaration>,
    ) {
        let cell = |t: &str| serde_json::json!({"type": t, "attributes": {"src": "d.v:1"}});
        let modules: BTreeMap<String, Module> = serde_json::from_value(serde_json::json!({
            "top": {"ports": {"p": {"direction": "input", "bits": [2, 3]}}, "cells": {
                "a": cell("mid"), "b": cell("mid"), "c": cell("leaf")}},
            "mid": {"cells": {"x": cell("leaf"), "y": cell("leaf"), "z": cell("leaf")}},
            "leaf": {},
        }))
        .unwrap();
        let declarations = ["top", "mid", "leaf"]
            .into_iter()
            .map(|name| {
                let cells = ["a", "b", "c", "x", "y", "z"]
                    .into_iter()
                    .map(|c| CellDeclaration {
                        name: c.into(),
                        source: "d.v:1".into(),
                        scopes: vec![],
                    })
                    .collect();
                (
                    name.to_owned(),
                    ModuleDeclaration {
                        name: name.into(),
                        blackbox: false,
                        source: "d.v".into(),
                        parameters: Default::default(),
                        cells,
                    },
                )
            })
            .collect();
        (modules, declarations)
    }

    #[test]
    fn counts_placements_and_work_without_expanding() {
        let (m, d) = fixture();
        let tree = BlockTree::build("top", &m, &d, 100, 8).unwrap();
        assert_eq!(tree.types["top"].placements, 1);
        assert_eq!(tree.types["mid"].placements, 2);
        // c once, plus x, y, z in each of the two mids.
        assert_eq!(tree.types["leaf"].placements, 7);
        assert_eq!(tree.types["top"].ports[0].width, 2);
        assert_eq!(tree.unique_work(), 6);
        // 3 cells in top, 3 in each of two mids.
        assert_eq!(tree.flat_instances(), 9);
        assert_eq!(
            tree.summary(),
            BlockTreeSummary {
                module_types: 3,
                types_with_cells: 2,
                unique_work: 6,
                flat_instances: 9
            }
        );
        let flat = tree.expand(9).unwrap();
        assert_eq!(flat.len(), 9);
        let names: Vec<_> = flat.iter().map(|i| i.path.canonical()).collect();
        assert_eq!(
            names,
            ["a", "a/x", "a/y", "a/z", "b", "b/x", "b/y", "b/z", "c"]
        );
    }

    #[test]
    fn unique_work_budget_stops_the_build_and_names_itself() {
        let (m, d) = fixture();
        assert!(BlockTree::build("top", &m, &d, 6, 8).is_ok());
        let error = BlockTree::build("top", &m, &d, 5, 8).unwrap_err();
        assert!(error.is::<ElaborationBudgetExceeded>(), "{error:#}");
        assert!(format!("{error}").contains("unique-work budget"), "{error}");
    }

    #[test]
    fn expansion_budget_is_exact_and_the_tree_survives_it() {
        let (m, d) = fixture();
        let tree = BlockTree::build("top", &m, &d, 6, 8).unwrap();
        assert!(tree.expand(9).is_ok());
        let error = tree.expand(8).unwrap_err();
        assert!(error.is::<ElaborationBudgetExceeded>(), "{error:#}");
        assert!(
            format!("{error}").contains("instance budget exceeded"),
            "{error}"
        );
        // The summary needs no expansion and is the same after a refused one.
        assert_eq!(tree.flat_instances(), 9);
    }

    #[test]
    fn depth_budget_counts_cell_chains() {
        let (m, d) = fixture();
        assert!(BlockTree::build("top", &m, &d, 100, 2).is_ok());
        let error = BlockTree::build("top", &m, &d, 100, 1).unwrap_err();
        assert!(error.is::<ElaborationBudgetExceeded>(), "{error:#}");
        assert!(format!("{error}").contains("depth budget"), "{error}");
    }

    /// A tree built by hand: (type, height, cells as (segments, child type)); `top` is the root.
    fn handmade(types: &[(&str, usize, Vec<(Vec<PathSegment>, &str)>)]) -> BlockTree {
        let mut tree = BlockTree {
            top: "top".into(),
            types: BTreeMap::new(),
        };
        for (name, height, cells) in types {
            let cells = cells
                .iter()
                .enumerate()
                .map(|(i, (segments, child))| BlockCell {
                    local_name: format!("cell{i}"),
                    segments: segments.clone(),
                    module_type: (*child).into(),
                    original_module: (*child).into(),
                    specification: None,
                    source: format!("d.v:{i}"),
                })
                .collect();
            tree.types.insert(
                (*name).into(),
                BlockType {
                    original_module: (*name).into(),
                    ports: vec![],
                    cells,
                    placements: 0,
                    height: *height,
                },
            );
        }
        tree.count_placements();
        tree
    }

    fn inst(name: &str) -> PathSegment {
        PathSegment::Instance { name: name.into() }
    }

    fn scope(name: &str, index: Option<i64>) -> PathSegment {
        PathSegment::Generate {
            name: name.into(),
            index,
        }
    }

    /// The type-level verdict against the flat check it replaces: `true` must mean the flat check
    /// passes, and the verdict is exact on everything below except the one documented false alarm.
    fn verdicts(tree: &BlockTree) -> (bool, bool) {
        let flat = crate::elaborate::reject_colliding_identities(&tree.expand(1000).unwrap());
        (tree.identities_are_distinct(), flat.is_ok())
    }

    #[test]
    fn identity_verdict_agrees_with_the_flat_check() {
        // Plain hierarchy.
        let (m, d) = fixture();
        let tree = BlockTree::build("top", &m, &d, 100, 8).unwrap();
        assert_eq!(verdicts(&tree), (true, true));
        // A literal bracket in an instance name is escaped, so it never spells a generate index.
        let literal = handmade(&[
            (
                "top",
                1,
                vec![
                    (vec![inst("nodes[1] ")], "leaf"),
                    (vec![scope("nodes", Some(1))], "leaf"),
                ],
            ),
            ("leaf", 0, vec![]),
        ]);
        assert_eq!(verdicts(&literal), (true, true));
        // A leaf cell whose spelling precedes another cell's has no descendants to collide with.
        let leaf_prefix = handmade(&[
            (
                "top",
                1,
                vec![
                    (vec![inst("g")], "leaf"),
                    (vec![scope("g", None), inst("c")], "leaf"),
                ],
            ),
            ("leaf", 0, vec![]),
        ]);
        assert_eq!(verdicts(&leaf_prefix), (true, true));
        // Instance `g` and generate scope `g` spell alike, in one body.
        let same_spelling = handmade(&[
            (
                "top",
                1,
                vec![(vec![inst("g")], "leaf"), (vec![scope("g", None)], "leaf")],
            ),
            ("leaf", 0, vec![]),
        ]);
        assert_eq!(verdicts(&same_spelling), (false, false));
        // `g/c` through the child module and through the generate scope of the parent.
        let across_a_level = handmade(&[
            (
                "top",
                2,
                vec![
                    (vec![inst("g")], "wrap"),
                    (vec![scope("g", None), inst("c")], "leaf"),
                ],
            ),
            ("wrap", 1, vec![(vec![inst("c")], "leaf")]),
            ("leaf", 0, vec![]),
        ]);
        assert_eq!(verdicts(&across_a_level), (false, false));
        // The same two levels down: `a/b/c`.
        let two_levels = handmade(&[
            (
                "top",
                3,
                vec![
                    (vec![inst("a")], "mid"),
                    (vec![scope("a", None), inst("b")], "wrap"),
                ],
            ),
            ("mid", 2, vec![(vec![inst("b")], "wrap")]),
            ("wrap", 1, vec![(vec![inst("c")], "leaf")]),
            ("leaf", 0, vec![]),
        ]);
        assert_eq!(verdicts(&two_levels), (false, false));
        // The one false alarm: a descendant-bearing cell precedes another cell, no collision.
        let alarm = handmade(&[
            (
                "top",
                2,
                vec![
                    (vec![inst("g")], "wrap"),
                    (vec![scope("g", None), inst("d")], "leaf"),
                ],
            ),
            ("wrap", 1, vec![(vec![inst("c")], "leaf")]),
            ("leaf", 0, vec![]),
        ]);
        assert_eq!(verdicts(&alarm), (false, true));
    }
}
