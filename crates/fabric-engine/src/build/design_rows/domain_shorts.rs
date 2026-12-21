//! A definite domain short can explain a rejected source even when other
//! report rows have incomplete coverage.
use super::{cs, name_of, stored_domain_classes_match, BuildCx, Model, Result, Whole};
use crate::{
    build::domains::Domains,
    term_graph::{
        connectivity::{KIND_ENDPOINT, KIND_VERTEX},
        folds,
        local_graph::LocalGraphs,
    },
};

pub(in crate::build) fn rejected_source_short(
    cx: &BuildCx<'_>,
    model: &Model,
) -> Result<Option<String>> {
    let domains = cx.get::<Domains>(Whole)?;
    if domains.classes.iter().map(|c| c.count).sum::<u128>() < 2
        || !stored_domain_classes_match(model, &domains)?
    {
        return Ok(None);
    }
    let (physical, logical) = folds::physical_rows_and_partition_rows(cx, model)?;
    let graph = LocalGraphs::from_owned_rows(logical.unwrap_or(physical), i64::from(model.root.0))?;
    let mut found = vec![false; domains.classes.len()];
    let mut short = None;
    for (weights, copies) in graph.physical_components().closed_by_counts {
        let mut classes = Vec::new();
        let mut placed = 0u128;
        for (&(kind, class), &members) in &weights {
            if kind != KIND_ENDPOINT {
                continue;
            }
            let index = class as usize;
            let Some(family) = domains.classes.get(index) else {
                return Ok(None);
            };
            // Every terminal of every placement must be in this one component.
            // Equal populations across multiple components do not identify their owners.
            if copies != 1
                || found[index]
                || domains.len(index).checked_mul(family.count) != Some(members)
            {
                return Ok(None);
            }
            found[index] = true;
            placed += family.count;
            classes.push(index);
        }
        if placed < 2 {
            continue;
        }
        if short.is_some() {
            return Ok(None);
        }
        let Some(&vertices) = weights.get(&(KIND_VERTEX, 0)) else {
            return Ok(None);
        };
        let mut names = Vec::new();
        // The public diagnostic shows a bounded sample in domain-name order.
        // A million placements in the component still need only the first few.
        for index in classes {
            for placement in domains.text_sample(cx, index, cs::PARTITION_SAMPLE_DOMAINS) {
                names.push((
                    name_of(&domains.instance_key(cx, index, placement)),
                    domains.member_at(cx, index, placement, 0)?,
                ));
            }
        }
        names.sort_unstable();
        short = Some(fabric_validate::graph::describe_partition_short(
            &names,
            usize::try_from(placed)?,
            u64::try_from(vertices)?,
        ));
    }
    Ok(found.iter().all(|seen| *seen).then_some(short).flatten())
}
