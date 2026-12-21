//! RT-ARCH-814 slice 1a: expanding the block tree reproduces the recursive flattening it replaced,
//! instance for instance.
//!
//! `walk_oracle` is that flattening, kept verbatim as the oracle (it was `walk` in `elaborate.rs`).
use super::{build_tree, elaborate_yosys, first_choices, root};
use anyhow::{ensure, Context, Result};
use fabric_design::ir::{declared_segments, Instance, Module, ModuleDeclaration};
use fabric_verilog::{
    block_tree::BlockTree,
    elaborate::{ElaboratedDesign, ElaborationBudgetExceeded, Limits},
    identity::HierarchyPath,
    project::Project,
};
use serde_json::Value;
use std::collections::BTreeMap;

pub fn walk_oracle(
    module_name: &str,
    path: &HierarchyPath,
    modules: &BTreeMap<String, Module>,
    declarations: &BTreeMap<String, ModuleDeclaration>,
    out: &mut Vec<Instance>,
    limits: &Limits,
    depth: usize,
) -> Result<()> {
    ensure!(
        depth <= limits.max_depth,
        ElaborationBudgetExceeded("elaboration hierarchy depth budget exceeded".into())
    );
    let module = &modules[module_name];
    let original = module.original_name(module_name);
    let declaration = declarations
        .get(original)
        .with_context(|| format!("missing source declaration for {original}"))?;
    for (name, cell) in &module.cells {
        ensure!(
            out.len() < limits.max_expansion,
            ElaborationBudgetExceeded("oracle instance budget exceeded".into())
        );
        let child = &modules[&cell.module_type];
        let segments = declared_segments(name, cell, declaration)?;
        let child_path = path.joined(&segments);
        out.push(Instance {
            path: child_path.clone(),
            parent: path.clone(),
            local_name: name.clone(),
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
        walk_oracle(
            &cell.module_type,
            &child_path,
            modules,
            declarations,
            out,
            limits,
            depth + 1,
        )?;
    }
    Ok(())
}

/// The identity check as it was before the per-type verdict (`reject_colliding_identities` in
/// `elaborate.rs`), kept verbatim: `Ok` when no two instances share a typed or canonical identity.
pub fn identity_oracle(instances: &[Instance]) -> Result<()> {
    let mut typed: BTreeMap<&HierarchyPath, &Instance> = BTreeMap::new();
    let mut spellings: BTreeMap<String, &Instance> = BTreeMap::new();
    for instance in instances {
        if let Some(first) = typed.insert(&instance.path, instance) {
            anyhow::bail!(
                "duplicate typed instance identity {} at {} and {}",
                instance.path.canonical(),
                first.source,
                instance.source
            );
        }
        if let Some(first) = spellings.insert(instance.path.canonical(), instance) {
            anyhow::bail!(
                "colliding canonical instance identities {} at {} and {}",
                instance.path.canonical(),
                first.source,
                instance.source
            );
        }
    }
    Ok(())
}

fn same(a: &Instance, b: &Instance) -> bool {
    a.path == b.path
        && a.parent == b.parent
        && a.local_name == b.local_name
        && a.module_type == b.module_type
        && a.original_module == b.original_module
        && a.specification == b.specification
        && a.source == b.source
}

/// Designs that cannot elaborate in this plain run (first domain value for every parameter domain,
/// no resolution inputs), with the reason. A listed design must keep failing and an unlisted one
/// must compare, so neither a regression nor a quiet fix goes unnoticed.
pub const EXCLUDED: &[(&str, &str)] = &[];

/// Compare an elaborated design and its block tree with the recursive walk.
pub fn check(
    limits: &Limits,
    elaborated: &ElaboratedDesign,
    tree: &BlockTree,
) -> Result<String, String> {
    let mut oracle = Vec::new();
    walk_oracle(
        &elaborated.top,
        &HierarchyPath::default(),
        &elaborated.modules,
        &elaborated.declarations,
        &mut oracle,
        limits,
        0,
    )
    .map_err(|e| format!("walk oracle: {e:#}"))?;
    if oracle.len() != elaborated.instances.len() {
        return Err(format!(
            "the walk has {} instances, the elaboration {}",
            oracle.len(),
            elaborated.instances.len()
        ));
    }
    for (index, (a, b)) in oracle.iter().zip(&elaborated.instances).enumerate() {
        if !same(a, b) {
            return Err(format!("instance {index} differs: {a:?} against {b:?}"));
        }
    }
    if tree.flat_instances() != oracle.len() as u128 {
        return Err(format!(
            "the block tree counts {} flat instances, the walk {}",
            tree.flat_instances(),
            oracle.len()
        ));
    }
    // RT-ARCH-814 slice 1c.1: a per-type verdict of "distinct" must agree with the flat check, which
    // the elaborator already ran on this very expansion.
    let distinct = tree.identities_are_distinct();
    identity_oracle(&oracle).map_err(|e| format!("identity oracle: {e:#}"))?;
    Ok(format!(
        "types={} instances={} identities_decided_by_type={distinct}",
        tree.types.len(),
        oracle.len()
    ))
}

/// One design on its own: elaborate under the pinned toolchain, build the tree and compare.
pub fn run(design: &str) -> Result<String, String> {
    let input = super::minimal::design_path(design);
    let project = Project::load(&input.design).map_err(|e| format!("load: {e:#}"))?;
    let (elaborated, limits) = elaborate_yosys(&project, &first_choices(&project));
    let elaborated = elaborated.map_err(|e| format!("elaborate: {e:#}"))?;
    let tree = build_tree(&limits, &elaborated)?;
    check(&limits, &elaborated, &tree)
}
