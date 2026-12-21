use super::{bridge_summary, cable_reach_row, direct_inferred, placement_row, DesignRows};
use crate::build::{
    constraints::render_chain,
    flat_order::{FlatVertexKey, Seq},
    paths::shared_closed_flat,
    placement_runs::{chain_at, count, CellRun, Context, Hop},
    routes::{placed_cable_routes, ModelSource},
    wiring::WireSource,
    BuildCx, LocalCell,
};
use anyhow::Result;
use fabric_analysis::check_summary as cs;
use fabric_model::normalized::{Model, Table};
use fabric_verilog::specification::ComponentKind;
use std::collections::BTreeSet;

/// The inferred fabric over closed copies of the same direct NIC pair.
/// With no wire out of a copy, it contributes one separate two-vertex component.
pub(super) fn rows(cx: &BuildCx<'_>, model: &Model) -> Result<Option<DesignRows>> {
    let ids = cx.ids();
    let mut owner = ids.root();
    let mut context = Context::new();
    while let &[child] = ids.distinct_children(owner) {
        let block = ids.block(owner);
        if !block.ports.is_empty()
            || !matches!(cx.kind(owner)?, None | Some(ComponentKind::Datacenter))
        {
            return Ok(None);
        }
        context.push(Hop {
            parent: owner,
            run: CellRun {
                start: 0,
                end: u32::try_from(block.cells.len())?,
            },
        });
        owner = child;
    }
    let copies = count(&context);
    let block = ids.block(owner);
    if !(2..=super::MAX_COMPONENTS).contains(&copies)
        || block.cells.len() != 3
        || !block.ports.is_empty()
        || cx.kind(owner)?.is_some()
        || !model.variant_contexts.is_empty()
        || !model.context_overrides.is_empty()
        || !model.placement_overrides.is_empty()
        || model.rows.keys().any(|row| {
            !matches!(
                row.table,
                Table::CableTypes
                    | Table::Faces
                    | Table::Nets
                    | Table::ComponentStandIns
                    | Table::ComponentOmissions
                    | Table::GraphHierarchy
                    | Table::Cables
                    | Table::Computes
                    | Table::DeviceHardwareFacts
            )
        })
    {
        return Ok(None);
    }

    let order = cx.get::<FlatVertexKey>(super::Whole)?;
    let mut nics = Vec::new();
    let mut cable = None;
    for index in 0..block.cells.len() {
        let cell = LocalCell(index as u32);
        let child = ids.child(owner, cell);
        if !ids.block(child).cells.is_empty() {
            return Ok(None);
        }
        match cx.kind(child)? {
            Some(ComponentKind::Computer) => {
                let Some(info) = order.device(child) else {
                    return Ok(None);
                };
                if info.seq != Seq::Compute
                    || info.ports != 1
                    || info.nvlink_ports != 0
                    || info.owns_forwarding
                    || info.composite
                {
                    return Ok(None);
                }
                let Some((port, _)) = info.slots.iter().find(|(_, slot)| **slot == 0) else {
                    return Ok(None);
                };
                nics.push(format!("{}/{port}", ids.paths(owner).render(cell)));
            }
            Some(ComponentKind::Cable) if cable.is_none() => cable = Some(cell),
            _ => return Ok(None),
        }
    }
    let ([left, right], Some(cable)) = (nics.as_slice(), cable) else {
        return Ok(None);
    };
    let types = super::cable_types(model)?;
    if !types
        .get(&ids.child(owner, cable))
        .is_some_and(|ty| ty.harness.is_none())
    {
        return Ok(None);
    }
    let names = |instance| render_chain(ids, &chain_at(&context, instance));
    let prefix = names(0);
    let cable_name = ids.paths(owner).render(cable);
    let cable_path = format!("{prefix}/{cable_name}");
    let placement = chain_at(&context, 0);
    let mut cable_cells = placement.iter().map(|(_, cell)| *cell).collect::<Vec<_>>();
    cable_cells.push(cable);
    let source = ModelSource::new(model, cx);
    let routes = placed_cable_routes(&source, &cable_cells, &cable_path, &BTreeSet::new())?;
    let [route] = routes.connections.as_slice() else {
        return Ok(None);
    };
    let first = [format!("{prefix}/{left}"), format!("{prefix}/{right}")];
    let direct_ends = BTreeSet::from([route.src_path.as_str(), route.dst_path.as_str()]);
    let link_counts = shared_closed_flat(cx)?;
    if direct_ends != first.iter().map(String::as_str).collect()
        || route.positions == 0
        || !routes.terminal_ends.is_empty()
        || route.segment_cable_ids.as_slice() != [cable_path]
        || link_counts.len() != 1
        || link_counts.values().next().copied() != Some(copies)
    {
        return Ok(None);
    }

    // The copies have identical NIC tiers and the same two slots. The flat
    // graph emits their NICs in block cell order, then in each copy's cell order.
    let mut paths = Vec::new();
    let limit = copies.min((cs::CUT_COMPONENTS.max(cs::REACHABILITY_SAMPLE_WITNESSES) + 1) as u128);
    for instance in 0..limit {
        let prefix = names(instance);
        paths.push(format!("{prefix}/{left}"));
        paths.push(format!("{prefix}/{right}"));
    }
    let partners = (0..paths.len()).map(|i| Some(i ^ 1)).collect::<Vec<_>>();
    let copies = usize::try_from(copies)?;
    let reach = direct_inferred::summarize(&paths, &partners, copies, copies * 2)?;

    // Each cable separates its two non-forwarding NICs. All ties have the
    // same pair loss, so retain the first fixed-size sample in text order.
    let mut labels = BTreeSet::new();
    for instance in 0..copies {
        labels.insert(format!("{}/{cable_name}", names(instance as u128)));
        if labels.len() > cs::BRIDGE_SAMPLE {
            labels.pop_last();
        }
    }
    let bridges = bridge_summary(
        Vec::new(),
        Vec::new(),
        copies,
        labels.into_iter().collect(),
        0,
        &[],
    )?;
    Ok(Some(DesignRows {
        has_physical_partitions: false,
        bridge_uses_physical_cuts: false,
        full_mesh: Ok(reach.full_mesh),
        fabric_only: Ok(reach.fabric_only),
        partitions: Ok(reach.partitions),
        bridges,
        degree: Ok(cs::DegreeSummary::Tiers {
            non_uniform: Vec::new(),
        }),
        cable_reach: cable_reach_row(cx, model)?,
        placement: placement_row(cx, model)?,
    }))
}
