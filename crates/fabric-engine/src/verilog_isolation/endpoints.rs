//! Judged endpoint owners of explicit cell selectors, independent of which planes serve them.

use crate::build::{
    flat_order::{DeviceInfo, Seq},
    wiring::{render_chain, terms_along, WireSource},
    LocalCell,
};
use anyhow::Result;
use fabric_model::normalized::TermKey;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
struct Scope {
    owns_endpoint: bool,
    contains_endpoints: Vec<(LocalCell, TermKey)>,
}

impl Scope {
    fn is_empty(&self) -> bool {
        !self.owns_endpoint && self.contains_endpoints.is_empty()
    }
}

/// Resolve exact cell selectors and project only their endpoint-bearing subtrees. A term's
/// endpoint inventory is computed once, including for scopes shared by several selectors.
/// Only the selected occurrences are named, in the same vocabulary as the flat port owners.
pub(super) fn owners<'a>(
    source: &impl WireSource,
    selectors: &[String],
    locate: impl Fn(&str) -> Result<Option<Vec<LocalCell>>>,
    device: impl Fn(TermKey) -> Option<&'a DeviceInfo>,
) -> Result<BTreeSet<String>> {
    let mut scopes = BTreeMap::new();
    let mut owners = BTreeSet::new();
    let root = source.root();
    for selector in selectors {
        // The contract judge owns malformed or empty-selector diagnostics, in author order.
        let Some(path) = selector.strip_prefix("cell:") else {
            continue;
        };
        let Some(mut chain) = locate(path)? else {
            continue;
        };
        if render_chain(source, root, &chain) != path {
            continue;
        }
        let term = *terms_along(source, root, &chain).last().expect("a term");
        if register(source, term, &device, &mut scopes) {
            collect(source, &scopes, term, &mut chain, &mut owners);
        }
    }
    Ok(owners)
}

fn register<'a>(
    source: &impl WireSource,
    term: TermKey,
    device: &impl Fn(TermKey) -> Option<&'a DeviceInfo>,
    scopes: &mut BTreeMap<TermKey, Scope>,
) -> bool {
    if let Some(known) = scopes.get(&term) {
        return !known.is_empty();
    }
    // Flat plane resilience enumerates computers with packet ports, including unused ports.
    let mut scope = Scope {
        owns_endpoint: device(term).is_some_and(|d| d.seq == Seq::Compute && d.ports != 0),
        ..Scope::default()
    };
    for ordinal in 0..source.cell_count(term) {
        let cell = LocalCell(ordinal as u32);
        let child = source.child(term, cell);
        if register(source, child, device, scopes) {
            scope.contains_endpoints.push((cell, child));
        }
    }
    let has_endpoints = !scope.is_empty();
    scopes.insert(term, scope);
    has_endpoints
}

fn collect(
    source: &impl WireSource,
    scopes: &BTreeMap<TermKey, Scope>,
    term: TermKey,
    chain: &mut Vec<LocalCell>,
    owners: &mut BTreeSet<String>,
) {
    let scope = &scopes[&term];
    if scope.owns_endpoint {
        owners.insert(render_chain(source, source.root(), chain));
    }
    for &(cell, child) in &scope.contains_endpoints {
        chain.push(cell);
        collect(source, scopes, child, chain, owners);
        chain.pop();
    }
}
