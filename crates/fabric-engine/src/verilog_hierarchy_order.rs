//! Explicit native sibling selections. Identity ordering is a producer choice, never a source fact.
use anyhow::{ensure, Context, Result};
use fabric_model::GraphHierarchyNodeDef;
use fabric_verilog::{
    constraints::{
        ConstraintObligation, ConstraintProperty, ConstraintSet, ConstraintValue, ObjectKind,
    },
    hierarchy::{HierarchyOrderDecision, HierarchyOrderProvenance},
};
use std::collections::{BTreeMap, BTreeSet};
type Decisions = BTreeMap<String, HierarchyOrderDecision>;

fn pins(
    nodes: &[GraphHierarchyNodeDef],
    obligations: &[ConstraintObligation],
) -> Result<Decisions> {
    let parents = nodes
        .iter()
        .map(|n| (&n.path, &n.parent_path))
        .collect::<BTreeMap<_, _>>();
    let mut counts = BTreeMap::<&Option<String>, usize>::new();
    for node in nodes {
        *counts.entry(&node.parent_path).or_default() += 1;
    }
    let mut occupied = BTreeMap::new();
    let mut result = BTreeMap::new();
    for clause in obligations
        .iter()
        .filter(|c| c.property == ConstraintProperty::SiblingOrder)
    {
        let outcome = (|| -> Result<()> {
            ensure!(
                clause.kind == ObjectKind::Cell && !clause.is_default && !clause.origins.is_empty(),
                "RT_SIBLING_ORDER requires an authored cell pin"
            );
            let parent = parents
                .get(&clause.target)
                .context("RT_SIBLING_ORDER target is not a modeled hierarchy node")?;
            let ConstraintValue::Unsigned(slot) = clause.value else {
                anyhow::bail!("RT_SIBLING_ORDER requires a nonnegative integer");
            };
            ensure!(
                slot < counts[parent] as u64,
                "RT_SIBLING_ORDER outside exact sibling population"
            );
            let slot = u32::try_from(slot)?;
            if let Some(previous) =
                occupied.insert(((*parent).clone(), slot), clause.target.clone())
            {
                ensure!(
                    previous == clause.target,
                    "RT_SIBLING_ORDER duplicate pin under the same parent"
                );
            }
            let choice = HierarchyOrderDecision {
                sibling_order: slot,
                provenance: HierarchyOrderProvenance::Authored {
                    obligation_id: clause.id(),
                },
            };
            if let Some(previous) = result.insert(clause.target.clone(), choice.clone()) {
                ensure!(
                    previous == choice,
                    "conflicting RT_SIBLING_ORDER assignments"
                );
            }
            Ok(())
        })();
        outcome.with_context(|| {
            format!(
                "{}: RT_SIBLING_ORDER on {}",
                clause.source_description(),
                clause.target
            )
        })?;
    }
    Ok(result)
}

pub(crate) fn select(
    nodes: &[GraphHierarchyNodeDef],
    scopes: &[crate::verilog_placement::ModeledScope],
    obligations: &[ConstraintObligation],
) -> Result<Decisions> {
    let mut selected = pins(nodes, obligations)?;
    let identities = scopes
        .iter()
        .map(|s| (s.path.canonical(), &s.path))
        .collect::<BTreeMap<_, _>>();
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for node in nodes {
        groups.entry(&node.parent_path).or_default().push(node);
    }
    for siblings in groups.values_mut() {
        // This deterministic tie-break is only a selection algorithm; admission does
        // not repeat it or treat path spelling/declaration order as source semantics.
        siblings.sort_by_key(|node| identities[&node.path]);
        let occupied = siblings
            .iter()
            .filter_map(|n| selected.get(&n.path).map(|d| d.sibling_order))
            .collect::<BTreeSet<_>>();
        let mut free = (0..u32::try_from(siblings.len())?).filter(|slot| !occupied.contains(slot));
        for node in siblings {
            if !selected.contains_key(&node.path) {
                selected.insert(
                    node.path.clone(),
                    HierarchyOrderDecision {
                        sibling_order: free.next().context("missing free sibling slot")?,
                        provenance: HierarchyOrderProvenance::Selected {},
                    },
                );
            }
        }
    }
    Ok(selected)
}

/// Validate selected choices and derive traversal without rerunning the selection policy.
pub(crate) fn project(
    mut nodes: Vec<GraphHierarchyNodeDef>,
    selected: &Decisions,
    constraints: &ConstraintSet,
) -> Result<Vec<GraphHierarchyNodeDef>> {
    let pinned = pins(&nodes, &constraints.obligations)?;
    ensure!(
        selected.len() == nodes.len(),
        "hierarchy order decision inventory mismatch"
    );
    let mut groups = BTreeMap::<Option<String>, BTreeMap<u32, String>>::new();
    let mut indices = BTreeMap::new();
    for (index, node) in nodes.iter_mut().enumerate() {
        ensure!(
            indices.insert(node.path.clone(), index).is_none(),
            "duplicate hierarchy node"
        );
        let decision = selected
            .get(&node.path)
            .context("missing hierarchy order decision")?;
        if let Some(pin) = pinned.get(&node.path) {
            ensure!(
                decision == pin,
                "hierarchy order decision differs from authored pin"
            );
        } else {
            ensure!(
                decision.provenance == HierarchyOrderProvenance::Selected {},
                "unpinned hierarchy order claims authored provenance"
            );
        }
        node.sibling_order = decision.sibling_order;
        ensure!(
            groups
                .entry(node.parent_path.clone())
                .or_default()
                .insert(node.sibling_order, node.path.clone())
                .is_none(),
            "duplicate selected sibling order"
        );
    }
    for siblings in groups.values() {
        ensure!(
            siblings
                .keys()
                .copied()
                .eq(0..u32::try_from(siblings.len())?),
            "selected sibling order is not dense"
        );
    }
    let mut stack = groups
        .get(&None)
        .into_iter()
        .flat_map(|s| s.values().rev().cloned())
        .collect::<Vec<_>>();
    let mut seen = BTreeSet::new();
    let mut order = 0u32;
    while let Some(path) = stack.pop() {
        ensure!(seen.insert(path.clone()), "hierarchy traversal cycle");
        nodes[indices[&path]].traversal_order = order;
        order = order
            .checked_add(1)
            .context("hierarchy traversal overflow")?;
        if let Some(children) = groups.get(&Some(path)) {
            stack.extend(children.values().rev().cloned());
        }
    }
    ensure!(
        seen.len() == nodes.len(),
        "hierarchy order has missing parent or unreachable cycle"
    );
    nodes.sort_by_key(|n| n.traversal_order);
    Ok(nodes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_verilog::{
        constraints::{ConstraintObligation, ConstraintOrigin},
        identity::{HierarchyPath, PathSegment},
    };
    #[test]
    fn selection_is_stable_but_admission_accepts_other_unpinned_choices() {
        let mut nodes = Vec::new();
        let mut scopes = Vec::new();
        for (segments, parent) in [
            (vec!["z"], None),
            (vec!["a"], None),
            (vec!["z", "y"], Some("z")),
            (vec!["z", "x"], Some("z")),
        ] {
            let path = HierarchyPath(
                segments
                    .iter()
                    .map(|name| PathSegment::Instance {
                        name: (*name).into(),
                    })
                    .collect(),
            );
            nodes.push(GraphHierarchyNodeDef {
                path: path.canonical(),
                local_id: segments.last().unwrap().to_string(),
                parent_path: parent.map(str::to_owned),
                kind: fabric_model::schema::NodeKind::Compute,
                logical_plane_ordinal: None,
                sibling_order: 0,
                traversal_order: 0,
            });
            scopes.push(crate::verilog_placement::ModeledScope {
                path,
                local_id: segments.last().unwrap().to_string(),
            });
        }
        let constraints = ConstraintSet {
            profile: "fixture".into(),
            tcl_version: "fixture".into(),
            source_documents: BTreeMap::new(),
            domains: BTreeMap::new(),
            planes: Default::default(),
            contracts: Default::default(),
            wiring_rules: Default::default(),
            obligations: vec![ConstraintObligation {
                target: "z".into(),
                kind: ObjectKind::Cell,
                property: ConstraintProperty::SiblingOrder,
                value: ConstraintValue::Unsigned(0),
                origins: vec![ConstraintOrigin {
                    file: "order.tcl".into(),
                    line: Some(1),
                }],
                is_default: false,
                scope: None,
            }],
        };
        let selected = select(&nodes, &scopes, &constraints.obligations).unwrap();
        assert_eq!(selected["z"].sibling_order, 0);
        assert_eq!(selected["a"].sibling_order, 1);
        assert_eq!(selected["z/x"].sibling_order, 0);
        nodes.reverse();
        scopes.reverse();
        assert_eq!(
            select(&nodes, &scopes, &constraints.obligations).unwrap(),
            selected
        );
        let projected = project(nodes.clone(), &selected, &constraints).unwrap();
        assert_eq!(
            projected
                .iter()
                .map(|n| n.path.as_str())
                .collect::<Vec<_>>(),
            vec!["z", "z/x", "z/y", "a"]
        );
        let mut alternate = selected.clone();
        alternate.get_mut("z/x").unwrap().sibling_order = 1;
        alternate.get_mut("z/y").unwrap().sibling_order = 0;
        let projected = project(nodes.clone(), &alternate, &constraints).unwrap();
        assert_eq!(
            projected
                .iter()
                .map(|n| n.path.as_str())
                .collect::<Vec<_>>(),
            vec!["z", "z/y", "z/x", "a"]
        );
        alternate.get_mut("z").unwrap().sibling_order = 1;
        alternate.get_mut("a").unwrap().sibling_order = 0;
        assert!(project(nodes, &alternate, &constraints).is_err());
    }
}
