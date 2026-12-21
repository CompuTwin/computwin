//! Source roles for the members of stored reachability domains.
use crate::{
    model_store::StoredModel,
    term_graph::{
        connectivity::{Counts, Domain, KIND_ENDPOINT, KIND_SOURCE},
        local_graph::{DomainRow, TermRows},
    },
};
use fabric_model::normalized::Table;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub struct Suppliers {
    pooled: BTreeMap<Domain, u64>,
}

impl Suppliers {
    pub fn has_explicit_sources(&self) -> bool {
        !self.pooled.is_empty()
    }

    pub fn group(&self, domain: Domain) -> u64 {
        self.pooled
            .get(&domain)
            .copied()
            .unwrap_or(u64::from(domain))
    }

    pub(super) fn supplies(&self, domain: Domain, peers: &BTreeMap<super::Terminal, bool>) -> bool {
        if self.pooled.contains_key(&domain) {
            peers.values().any(|source| *source)
        } else {
            !peers.is_empty()
        }
    }

    pub fn count(&self, component: &Counts, domain: Domain) -> u128 {
        if self.pooled.contains_key(&domain) {
            component.get(&(KIND_SOURCE, domain)).copied().unwrap_or(0)
        } else {
            component
                .get(&(KIND_ENDPOINT, domain))
                .copied()
                .unwrap_or(0)
                .saturating_sub(1)
        }
    }
}

/// Identify output pins from the same sealed binding tables as the flat simulator, once per
/// part type. Source weights supplement the endpoint weights, keeping all required pair counts.
pub fn annotate(stored: &StoredModel, rows: &mut [TermRows]) -> Suppliers {
    let mut pins = BTreeMap::<i64, BTreeMap<u32, String>>::new();
    for (key, value) in &stored.model.rows {
        if key.table != Table::Faces {
            continue;
        }
        let Some(specification) = stored.term_specification(key.term) else {
            continue;
        };
        let terminal = fabric_model::identifier_escape::escape(&key.key);
        let Some(protocol) = terminal_source_protocol(specification, &terminal) else {
            continue;
        };
        if let Some(pin) = value["pin"]
            .as_u64()
            .and_then(|pin| u32::try_from(pin).ok())
        {
            pins.entry(i64::from(key.term.0))
                .or_default()
                .insert(pin, protocol);
        }
    }
    for (term, layout) in &stored.model.terms {
        if let Some(base) = layout.variant_of {
            if let Some(source) = pins.get(&i64::from(base.0)).cloned() {
                pins.entry(i64::from(term.0)).or_insert(source);
            }
        }
    }

    // A domain row is already a cell box. Intersect it with the child-type runs, memoized
    // per suffix. Repeat placements share the same relative source boxes.
    let listed = rows
        .iter()
        .map(|term| (term.id, term.cells.as_slice()))
        .collect::<BTreeMap<_, _>>();
    let mut supplies = BTreeMap::<Domain, BTreeSet<String>>::new();
    let mut additions = Vec::with_capacity(rows.len());
    let mut next_group = 0;
    for term in rows.iter() {
        let explicit: BTreeSet<_> = term
            .domains
            .iter()
            .filter(|domain| domain.kind == KIND_SOURCE)
            .map(|domain| domain.domain)
            .collect();
        let mut sources = Vec::new();
        for domain in &term.domains {
            next_group = next_group.max(u64::from(domain.domain) + 1);
            if domain.kind == KIND_SOURCE {
                supplies
                    .entry(domain.domain)
                    .or_default()
                    .insert(domain.protocol.clone());
            } else if domain.kind == KIND_ENDPOINT
                && !pins.is_empty()
                && !explicit.contains(&domain.domain)
            {
                sources.extend(source_boxes(
                    domain,
                    term.id,
                    0,
                    &listed,
                    &pins,
                    &mut BTreeMap::new(),
                ));
            }
        }
        for source in &sources {
            supplies
                .entry(source.domain)
                .or_default()
                .insert(source.protocol.clone());
        }
        additions.push(sources);
    }
    for (term, mut sources) in rows.iter_mut().zip(additions) {
        term.domains.append(&mut sources);
    }
    let mut groups = BTreeMap::new();
    let pooled = supplies
        .into_iter()
        .map(|(domain, protocols)| {
            let group = *groups.entry(protocols).or_insert_with(|| {
                let group = next_group;
                next_group += 1;
                group
            });
            (domain, group)
        })
        .collect();
    Suppliers { pooled }
}

fn source_boxes(
    domain: &DomainRow,
    term: i64,
    depth: usize,
    children: &BTreeMap<i64, &[i64]>,
    pins: &BTreeMap<i64, BTreeMap<u32, String>>,
    memo: &mut BTreeMap<(i64, usize), Vec<DomainRow>>,
) -> Vec<DomainRow> {
    if let Some(known) = memo.get(&(term, depth)) {
        return known.clone();
    }
    let mut found = Vec::new();
    if let Some(&first) = domain.first.get(depth) {
        let last = domain.last[depth];
        let cells = &children[&term][first as usize..=last as usize];
        let mut start = first;
        for run in cells.chunk_by(|a, b| a == b) {
            let end = start + run.len() as u32;
            for mut source in source_boxes(domain, run[0], depth + 1, children, pins, memo) {
                source.first[depth] = start;
                source.last[depth] = end - 1;
                found.push(source);
            }
            start = end;
        }
    } else if let Some(terminals) = pins.get(&term) {
        for (&pin, protocol) in terminals.range(domain.pin..=domain.pin_last) {
            found.push(DomainRow {
                kind: KIND_SOURCE,
                protocol: protocol.clone(),
                pin,
                pin_last: pin,
                ..domain.clone()
            });
        }
    }
    memo.insert((term, depth), found.clone());
    found
}

/// The declared source protocol key of one physical terminal, shared by both readers.
pub fn terminal_source_protocol(
    specification: &serde_json::Value,
    terminal: &str,
) -> Option<String> {
    let interfaces = specification["interfaces"].as_object()?;
    if !interfaces.values().any(|interface| {
        interface["direction"] == "output"
            && interface["binding"]["terminals"]
                .as_array()
                .is_some_and(|ids| ids.iter().any(|id| id == terminal))
    }) {
        return None;
    }
    let modes = specification["terminals"]
        .as_array()
        .and_then(|terminals| terminals.iter().find(|row| row["id"] == terminal))
        .and_then(|terminal| terminal["modes"].as_array());
    let mut protocols = specification["modes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|mode| modes.is_some_and(|selected| selected.contains(&mode["id"])))
        .filter_map(|mode| mode["protocol"].as_str())
        .collect::<Vec<_>>();
    protocols.sort_unstable();
    protocols.dedup();
    Some(protocols.join("+"))
}
