//! Validate authored physical containment independently of output projections.
use anyhow::{Context, Result};
use fabric_verilog::{
    elaborate::ElaboratedDesign, identity::HierarchyPath, specification::BoundSpecification,
};
use std::collections::HashMap;
use std::sync::Arc;

/// Each (parent specification, child specification) pair is checked once, at its first instance
/// in elaboration order (`spec_memo`); `validate_child` reads the two specifications only.
pub fn validate(
    design: &ElaboratedDesign,
    components: &crate::verilog::BoundComponents,
) -> Result<()> {
    // Elaboration lists parents before children. Carry the nearest bound ancestor
    // through ordinary HDL scopes; never infer hierarchy from a display string. The nearest bound
    // ancestor of a scope is an index into `bound` (the bound instances met so far, in order), so
    // an instance costs one hash of its parent's typed path, never a clone of a path or a name.
    let mut passed = crate::spec_memo::PairMemo::default();
    let mut bound: Vec<(String, &Arc<BoundSpecification>)> = Vec::new();
    let root = HierarchyPath::default();
    let mut physical_parent: HashMap<&HierarchyPath, Option<usize>> =
        HashMap::with_capacity(design.instances.len() + 1);
    physical_parent.insert(&root, None);
    for instance in &design.instances {
        let parent = *physical_parent
            .get(&instance.parent)
            .context("physical containment requires an elaborated parent before its child")?;
        let path = instance.path.canonical();
        let nearest = if let Some(child) = components.get(&path) {
            if let Some(parent) = parent {
                let (parent_path, parent_bound) = &bound[parent];
                passed
                    .once(parent_bound, child, || {
                        parent_bound
                            .specification
                            .validate_child(&child.specification)
                    })
                    .with_context(|| {
                        format!("physical containment of {path} under {parent_path}")
                    })?;
            }
            bound.push((path, child));
            Some(bound.len() - 1)
        } else {
            parent
        };
        physical_parent.insert(&instance.path, nearest);
    }
    Ok(())
}
