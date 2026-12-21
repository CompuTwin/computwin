//! Cable cuts for named pairs placed inside physically closed repeated terms.
use super::{box_members, domain_classes, merge_boxes, render_chain_in, KeyForm};
use crate::{
    build::placement_runs::{chain_at, first_chain},
    term_graph::{
        connectivity::{Engine, KIND_ENDPOINT},
        local_graph::{LocalGraphs, PhysicalKind, PortNode, VClass},
        physical_cuts::{direct_bridge_facts, Cuts},
        physical_hops::{Distances, Terminal},
    },
};
use anyhow::Result;
use fabric_model::normalized::{Model, Table};

/// Prove that the class ordinal used in the physical graph never merges
/// different placed pairs across a cut. A class histogram alone can be
/// satisfied by cross-wiring the endpoints of two different instances.
pub fn direct_pair_cuts(model: &Model, graph: &LocalGraphs, sample: usize) -> Result<Option<Cuts>> {
    if model.terms.values().any(|term| term.variant_of.is_some())
        || !model.variant_contexts.is_empty()
        || !model.context_overrides.is_empty()
        || model.rows.iter().any(|(key, row)| {
            matches!(
                key.table,
                Table::Panels | Table::PowerParts | Table::TopoLogicalLinks
            ) || (key.table == Table::CableTypes && !row["harness"].is_null())
        })
        || !graph.terms[graph.root].ports.is_empty()
    {
        return Ok(None);
    }
    let classes = domain_classes(model, model)?;
    if !classes.iter().any(|(_, _, _, copies, _, _)| *copies > 1) {
        return Ok(None);
    }

    let components = Engine::default().summarize(&graph.terms, graph.root, &[]);
    let observed = components
        .closed_components
        .iter()
        .filter(|(&(kind, _, _), _)| kind == KIND_ENDPOINT)
        .map(|(&(_, class, members), &copies)| (class as usize, members, copies));
    if !observed.eq(classes
        .iter()
        .enumerate()
        .map(|(class, (_, _, _, copies, _, _))| (class, 2, *copies)))
    {
        return Ok(None);
    }

    let mut distances = Distances::new(graph);
    for (_, _, entries, copies, context, key) in classes {
        if !matches!(key, KeyForm::Named { .. }) {
            return Ok(None);
        }
        let boxes = merge_boxes(entries);
        let members = boxes.iter().try_fold(0u128, |total, (_, run)| {
            let count = run.iter().try_fold(1u128, |count, hop| {
                count.checked_mul(u128::from(hop.run.len()))
            })?;
            total.checked_add(count)
        });
        if members != Some(2) {
            return Ok(None);
        }
        let local: Vec<_> = boxes
            .into_iter()
            .flat_map(|(tail, run)| box_members(model, &run, &tail))
            .collect();
        let [left, right] = local.as_slice() else {
            return Ok(None);
        };

        // Check the distinct paths inside one copy of the enclosing term.
        // Changing an outer digit only changes where that closed term sits.
        let first = first_chain(&context);
        let mut placements = 1u128;
        let mut closed = None;
        for (depth, hop) in context.iter().enumerate() {
            let Some(next) = placements.checked_mul(u128::from(hop.run.len())) else {
                return Ok(None);
            };
            placements = next;
            if placements <= 1 {
                continue;
            }
            let scope = graph.resolve_scope(&render_chain_in(model, &first[..=depth]))?;
            if graph.terms[scope.term].ports.is_empty() {
                closed = Some(scope);
                break;
            }
        }
        if (copies > 1 && closed.is_none()) || placements == 0 || copies % placements != 0 {
            return Ok(None);
        }
        for ordinal in 0..copies / placements {
            let placement = render_chain_in(model, &chain_at(&context, ordinal));
            let member = |path| {
                let name = super::join(&placement, path);
                let (path, term, vertex) = graph.resolve_terminal(&name)?;
                let info = &graph.info[term][vertex as usize];
                if !matches!(
                    (info.class, info.physical_kind, info.node),
                    (VClass::Switching, PhysicalKind::Port, PortNode::Plain)
                ) || info.tier.is_none()
                {
                    return None;
                }
                if let Some(scope) = &closed {
                    if !path.starts_with(&scope.path) {
                        return None;
                    }
                }
                Some(Terminal { path, vertex })
            };
            let (Some(left), Some(right)) = (member(left), member(right)) else {
                return Ok(None);
            };
            if left == right || distances.distance(&left, &right).is_none() {
                return Ok(None);
            }
        }
    }
    Ok(direct_bridge_facts(graph, sample))
}
