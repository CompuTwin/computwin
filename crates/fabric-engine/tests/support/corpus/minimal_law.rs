//! The law of the minimal copy (RT-ARCH-891, V1 slice F1): the copy keeps the structure of the
//! design and places every repeated module at least twice, so composition is exercised.
//!
//! It is checked on the BLOCK TREE of the elaboration (`BlockTree`: the derived module types, the
//! cells each places and how often each type is placed in the whole design), which every design
//! has, whether or not the term track builds it. A module type has a SHAPE that does not depend on
//! how often anything is placed: the source module it derives from and the set (not the multiset) of
//! the shapes of the types its cells place. Two derived types of one shape (the same module with
//! other parameters) are one module as far as the structure goes. The law, for the full design F
//! and its copy M:
//! 1. every shape of F is a shape of M (the copy loses no kind of module);
//! 2. every shape of M is a shape of F (the copy invents none);
//! 3. every shape that F places twice or more, M places twice or more.
use fabric_verilog::block_tree::BlockTree;
use std::collections::{BTreeMap, BTreeSet};

/// Shape ids by module type, and how often each shape is placed in the whole design.
pub struct Shapes {
    pub of_type: BTreeMap<String, usize>,
    pub placed: BTreeMap<usize, u128>,
}

type Key = (String, BTreeSet<usize>);

/// The shapes of `tree`, numbered by `ids` so that the shapes of two trees compare.
fn shapes(tree: &BlockTree, ids: &mut BTreeMap<Key, usize>) -> Shapes {
    fn visit(
        tree: &BlockTree,
        ids: &mut BTreeMap<Key, usize>,
        of_type: &mut BTreeMap<String, usize>,
        name: &str,
    ) -> usize {
        if let Some(id) = of_type.get(name) {
            return *id;
        }
        let module = &tree.types[name];
        let children: BTreeSet<usize> = module
            .cells
            .iter()
            .map(|cell| visit(tree, ids, of_type, &cell.module_type))
            .collect();
        let next = ids.len();
        let id = *ids
            .entry((module.original_module.clone(), children))
            .or_insert(next);
        of_type.insert(name.to_owned(), id);
        id
    }
    let mut of_type = BTreeMap::new();
    for name in tree.types.keys() {
        visit(tree, ids, &mut of_type, name);
    }
    let mut placed: BTreeMap<usize, u128> = BTreeMap::new();
    for (name, module) in &tree.types {
        *placed.entry(of_type[name]).or_default() += module.placements;
    }
    Shapes { of_type, placed }
}

/// `Ok` when the copy `minimal` keeps the structure of `full` and places every repeated module at
/// least twice; the error names the first shape that fails, by its source module.
pub fn assert_repeats_twice(full: &BlockTree, minimal: &BlockTree) -> Result<(), String> {
    let mut ids = BTreeMap::new();
    let f = shapes(full, &mut ids);
    let m = shapes(minimal, &mut ids);
    let name = |tree: &BlockTree, shapes: &Shapes, id: usize| -> String {
        let mut modules: BTreeSet<&str> = BTreeSet::new();
        for (ty, shape) in &shapes.of_type {
            if *shape == id {
                modules.insert(tree.types[ty].original_module.as_str());
            }
        }
        modules.into_iter().collect::<Vec<_>>().join(", ")
    };
    for (id, count) in &f.placed {
        if *count == 0 {
            continue;
        }
        match m.placed.get(id) {
            None | Some(0) => {
                return Err(format!(
                    "the minimal copy has no module of the shape of {} (placed {count} times in the full design)",
                    name(full, &f, *id)
                ))
            }
            Some(copy) if *count >= 2 && *copy < 2 => {
                return Err(format!(
                    "the minimal copy places the module of the shape of {} {copy} time(s) (the full design: {count}); every repeated module must be placed at least twice",
                    name(full, &f, *id)
                ))
            }
            _ => {}
        }
    }
    for (id, count) in &m.placed {
        if *count > 0 && f.placed.get(id).copied().unwrap_or(0) == 0 {
            return Err(format!(
                "the minimal copy has a module of a shape the full design lacks: {}",
                name(minimal, &m, *id)
            ));
        }
    }
    Ok(())
}
