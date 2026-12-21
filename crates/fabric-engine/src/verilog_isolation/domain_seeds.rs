//! Start a derived plane walk at saved member coordinates. The same route
//! closure follows each lane, including the lanes that leave the declaring
//! owner. Region voting still uses the complete placed route evidence.

use super::{ContractSpec, ModelSource, PlaneSpec, RouteSeeds, Seq};
use crate::build::{
    domains,
    placement_runs::{chain_at, count, Hop},
    routes::PanelWires,
    wiring::{render_chain, Pinned},
    LocalCell,
};
use anyhow::Result;
use fabric_model::normalized::{Model, TermKey};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn prepare(
    model: &Model,
    source: &ModelSource<'_>,
    planes: &BTreeMap<&str, PlaneSpec<'_>>,
    contract: &ContractSpec<'_>,
    port: &impl Fn(&str) -> Result<Option<(Seq, String, Pinned)>>,
) -> Result<Option<RouteSeeds>> {
    if !model.variant_contexts.is_empty()
        || !crate::build::power_budget::rack_unit_contexts_preserve_wiring(model)
        || !model.placement_overrides.is_empty()
        || !contract
            .planes
            .iter()
            .any(|plane| planes[plane.as_str()].domain.is_some())
    {
        return Ok(None);
    }
    let reader = PanelWires::new(model);
    let mut domains_by_key = BTreeMap::new();
    let mut compute_ports = BTreeMap::new();
    let mut pins = BTreeSet::new();
    let mut names = BTreeMap::new();
    let mut children = BTreeMap::new();
    for name in &contract.planes {
        let Some(domain) = planes[name.as_str()].domain else {
            continue;
        };
        let key = crate::verilog_hops::named_domain_key(domain);
        if domains_by_key.contains_key(&key) {
            continue;
        }
        let Some((reference, boxes)) = domains::domain_member_boxes(model, model, &key)? else {
            return Ok(None);
        };
        let prefix = if reference.address.is_empty() {
            Vec::new()
        } else {
            let Some(prefix) = reader.chain_of(&[], &reference.address) else {
                return Ok(None);
            };
            prefix
        };
        let mut declaring = model.root;
        for &cell in &prefix {
            if !*names
                .entry(declaring)
                .or_insert_with(|| disjoint_names(model, declaring))
            {
                return Ok(None);
            }
            declaring = model.cells_of(declaring)[cell.0 as usize].child;
        }
        if render_chain(source, model.root, &prefix) != reference.address {
            return Ok(None);
        }
        let mut members = BTreeSet::new();
        for (tail, levels) in boxes {
            let mut term = declaring;
            for hop in &levels {
                if hop.parent != term
                    || !*names
                        .entry(term)
                        .or_insert_with(|| disjoint_names(model, term))
                {
                    return Ok(None);
                }
                let Some(child) = *children
                    .entry(*hop)
                    .or_insert_with(|| uniform_child(model, *hop))
                else {
                    return Ok(None);
                };
                term = child;
            }
            let address = |ordinal| -> Vec<LocalCell> {
                prefix
                    .iter()
                    .copied()
                    .chain(chain_at(&levels, ordinal).into_iter().map(|(_, cell)| cell))
                    .collect()
            };
            let first = address(0);
            let owner = render_chain(source, model.root, &first);
            let path = format!("{owner}/{tail}");
            // Resolve one actual member of the box through the original source
            // or saved terminal reader. All other coordinates have the same
            // term at every level and an unambiguous spelling.
            let Some((Seq::Compute, named_owner, terminal)) = port(&path)? else {
                return Ok(None);
            };
            if named_owner != owner || terminal.chain != first {
                return Ok(None);
            }
            super::DOMAIN_SEED_BOXES.with(|boxes| boxes.set(boxes.get() + 1));
            for ordinal in 0..count(&levels) {
                let chain = address(ordinal);
                let owner = render_chain(source, model.root, &chain);
                let path = format!("{owner}/{tail}");
                if members.insert(path.clone()) {
                    compute_ports.insert(path, owner);
                    pins.insert(Pinned {
                        chain,
                        pin: terminal.pin,
                    });
                }
            }
        }
        if members.is_empty() {
            return Ok(None);
        }
        domains_by_key.insert(key, members.into_iter().collect());
    }
    Ok(Some(RouteSeeds {
        domains: domains_by_key,
        compute_ports,
        pins,
        reciprocal: true,
        ..Default::default()
    }))
}

fn uniform_child(model: &Model, hop: Hop) -> Option<TermKey> {
    let cells = model
        .cells_of(hop.parent)
        .get(hop.run.start as usize..hop.run.end as usize)?;
    let child = cells.first()?.child;
    cells
        .iter()
        .all(|cell| cell.child == child)
        .then_some(child)
}

fn disjoint_names(model: &Model, term: TermKey) -> bool {
    let cells = model.cells_of(term);
    let names: BTreeSet<_> = cells.iter().map(|cell| cell.name.as_str()).collect();
    names.len() == cells.len()
        && !names.iter().any(|name| {
            name.match_indices('/')
                .any(|(end, _)| names.contains(&name[..end]))
        })
}
