//! Declared NIC partitions beside separately cabled NVLink switches.

use super::{
    domain_evidence, placements_of, BuildCx, DomainSet, FlatVertexKey, Model, TermKey, Whole,
    MAX_ISLAND_CUT,
};
use crate::term_graph::{
    connectivity::{Counts, Engine, LocalGraph, KIND_ENDPOINT, KIND_SWITCH},
    local_graph::{LocalGraphs, Path},
};
use anyhow::{Context, Result};
use fabric_analysis::check_summary as cs;
use fabric_model::domain_words::Vocabulary;
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn cut(
    cx: &BuildCx<'_>,
    model: &Model,
    domains: &DomainSet,
    graph: &LocalGraphs,
    terms: &[LocalGraph],
    switch_terms: &[TermKey],
    components: &[(Counts, u128, Option<(usize, u128)>)],
    logical_incidence_complete: bool,
) -> Result<Option<cs::CutSummary>> {
    if model
        .rows
        .keys()
        .any(|key| key.table == super::Table::TopoLogicalLinks)
        && (!logical_incidence_complete
            || !crate::term_graph::local_graph::separated_nvlink(model, graph)?)
    {
        return Ok(None);
    }
    let order = cx.get::<FlatVertexKey>(Whole)?;
    let mut marker_kinds = BTreeMap::new();
    let mut required = BTreeMap::new();
    let mut packet_components = Vec::new();
    let mut has_nvlink_components = false;
    for (counts, copies, endpoint) in components {
        if let Some((domain, count)) = endpoint {
            if *copies != 1 || *count != domains.len(*domain) {
                return Ok(None);
            }
            packet_components.push((*domain, *count));
        } else {
            has_nvlink_components = true;
        }
        for (&(kind, marker), &count) in counts {
            if kind != KIND_SWITCH {
                continue;
            }
            let Some(term) = marker
                .checked_sub(1)
                .and_then(|index| switch_terms.get(index as usize))
            else {
                return Ok(None);
            };
            let base = model.terms[term].variant_of.unwrap_or(*term);
            let Some(info) = order.device(base) else {
                return Ok(None);
            };
            if info.composite || info.nvswitch != endpoint.is_none() {
                return Ok(None);
            }
            if let Some((domain, _)) = endpoint {
                marker_kinds.insert(marker, *term);
                required.insert((*domain, marker), count);
            }
        }
    }
    if !has_nvlink_components || packet_components.len() < 2 {
        return Ok(None);
    }
    let evidence = domain_evidence(cx, model, domains)?;
    let mixed = packet_components
        .iter()
        .any(|&(domain, count)| evidence[domain].nics != count);
    if mixed && !mixed_packet_members_hold(cx, model, &order)? {
        return Ok(None);
    }

    // A term-local port marker can occur in several physical components. Name
    // each occurrence from its actual placed vertex, and hold the returned
    // membership counts to the already composed partition.
    let limit = MAX_ISLAND_CUT as usize + 1;
    let mut placed: BTreeMap<TermKey, Vec<(String, Path)>> = BTreeMap::new();
    for &term in marker_kinds.values() {
        if placed.contains_key(&term) {
            continue;
        }
        let names = placements_of(cx, model, term, limit)?;
        if names.len() >= limit {
            return Ok(None);
        }
        let local = graph.ids[&i64::from(term.0)];
        let mut paths = Vec::with_capacity(names.len());
        for name in names {
            let resolved = graph.resolve_scope(&name)?;
            if resolved.term != local {
                return Ok(None);
            }
            paths.push((name, resolved.path));
        }
        placed.insert(term, paths);
    }
    let mut probes = Vec::new();
    let mut probe_names = Vec::new();
    for (&marker, &term) in &marker_kinds {
        let local = graph.ids[&i64::from(term.0)];
        let vertex = terms[local]
            .weights
            .iter()
            .find(|&&(_, kind, id, n)| kind == KIND_SWITCH && id == marker && n == 1)
            .map(|&(vertex, _, _, _)| vertex)
            .context("switch witness has no marked physical vertex")?;
        for (name, path) in &placed[&term] {
            probes.push((path.as_slice(), vertex));
            probe_names.push((marker, name));
        }
    }
    let memberships =
        Engine::default().probe_component_domains(terms, graph.root, &[], &probes, KIND_ENDPOINT);
    let mut counts = BTreeMap::<_, u128>::new();
    let mut devices = BTreeMap::<_, BTreeSet<_>>::new();
    for ((marker, name), membership) in probe_names.into_iter().zip(memberships) {
        let [domain] = membership.as_slice() else {
            return Ok(None);
        };
        let domain = *domain as usize;
        *counts.entry((domain, marker)).or_default() += 1;
        devices.entry(domain).or_default().insert(name.clone());
    }
    if counts != required {
        return Ok(None);
    }
    let mut listed = Vec::with_capacity(packet_components.len());
    for (domain, count) in packet_components {
        let member_sample = (0..count.min(cs::CUT_MEMBER_DETAILS as u128))
            .map(|position| domains.member_at(cx, domain, 0, position))
            .collect::<Result<Vec<_>>>()?;
        listed.push(cs::CutComponent {
            devices: devices
                .remove(&domain)
                .unwrap_or_default()
                .into_iter()
                .collect(),
            member_count: usize::try_from(count)?,
            member_sample,
        });
    }
    let total = listed.len();
    listed.sort_by(|a, b| {
        b.member_count
            .cmp(&a.member_count)
            .then_with(|| a.devices.cmp(&b.devices))
    });
    if listed.windows(2).any(|pair| {
        pair[0].member_count == pair[1].member_count && pair[0].devices == pair[1].devices
    }) {
        return Ok(None);
    }
    listed.truncate(cs::CUT_COMPONENTS);
    let first = domains
        .classes
        .iter()
        .enumerate()
        .min_by_key(|(_, class)| &class.first_key)
        .context("the named packet partition has no domain")?
        .0;
    let vocabulary = Vocabulary::of(&evidence[first].kinds);
    Ok(Some(cs::CutSummary {
        total,
        listed,
        devices_word: vocabulary.devices,
        members_word: vocabulary.members,
    }))
}

/// Every extra member in the closed packet components is an actual ordinary
/// switch port. A typed protocol is necessary even when its owner forwards.
fn mixed_packet_members_hold(
    cx: &BuildCx<'_>,
    model: &Model,
    order: &super::VertexOrder,
) -> Result<bool> {
    use crate::build::{
        domains::domain_pin_table,
        flat_order::Seq,
        parts::{bound_of, Bound},
        wiring::Structure,
        LocalCell,
    };
    for row in domain_pin_table(model, model)? {
        let at = row.levels.last().map_or(row.term, |hop| {
            model.child(hop.parent, LocalCell(hop.run.start))
        });
        let term = model.terms[&at].variant_of.unwrap_or(at);
        let Some(device) = order.device(term) else {
            return Ok(false);
        };
        let Some(&slot) = device.slots.get(&row.tail) else {
            return Ok(false);
        };
        if device.seq == Seq::Compute && slot < device.ports {
            continue;
        }
        if device.seq != Seq::Switch || device.nvswitch || device.composite {
            return Ok(false);
        }
        let bound = cx.get::<Bound>(term)?;
        let Some(bound) = bound_of(&bound) else {
            return Ok(false);
        };
        let protocols = crate::verilog_hops::terminal_protocol_names(bound, &row.tail)?;
        if protocols.is_empty()
            || protocols
                .iter()
                .any(|name| !matches!(name.as_str(), "ethernet" | "infiniband"))
        {
            return Ok(false);
        }
    }
    Ok(true)
}
