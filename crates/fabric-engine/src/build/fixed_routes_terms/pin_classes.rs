//! Exact pin selectors in every placement of their declaring term. Cable routing and connector
//! geometry use their own context classes. A position clause's fixed terminal binding is local
//! to the selected part and does not depend on the cable that reaches it.
use crate::build::constraints::resolve_from;
use crate::build::domains::named_capture::pin_binding;
use crate::build::{BuildCx, Chain};
use crate::verilog_hops::TerminalBindingEvidence;
use anyhow::{ensure, Context, Result};
use fabric_model::normalized::{Model, TermKey};
use fabric_verilog::constraints::ConstraintProperty;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub(crate) const FACT: &str = "fixed_route_pin_classes";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PinClass {
    term: u32,
    selector: String,
    binding: TerminalBindingEvidence,
}

pub(crate) fn capture(cx: &BuildCx<'_>, model: &Model) -> Result<Option<Value>> {
    let Some(constraints) = cx.scoped() else {
        return Ok(None);
    };
    let property = ConstraintProperty::ConnectorPositionMm;
    let scoped = constraints
        .scoped
        .iter()
        .enumerate()
        .filter(|(_, clause)| clause.obligation.property == property);
    if !scoped.clone().any(|(_, clause)| {
        model
            .placement_counts
            .get(&TermKey(clause.term))
            .is_some_and(|count| *count > 1)
    }) {
        return Ok(None);
    }

    let mut selectors = BTreeMap::<String, BTreeMap<Chain, String>>::new();
    let mut add = |term, selector: String| -> Result<()> {
        let target = resolve_from(cx, term, &selector)?.context("missing fixed route pin owner")?;
        ensure!(!target.tail.is_empty(), "missing fixed route pin name");
        selectors
            .entry(target.tail)
            .or_default()
            .insert(target.chain, selector);
        Ok(())
    };
    for clause in &constraints.root.obligations {
        if clause.property == property {
            add(model.root, clause.target.clone())?;
        }
    }
    for (index, clause) in scoped {
        let selector = super::relative_target(cx, index, clause)?;
        add(TermKey(clause.term), selector)?;
    }

    let mut classes = Vec::new();
    for by_chain in selectors.values() {
        for (chain, selector) in by_chain {
            // The possible owners of a selector end in this exact chain of (parent term, cell)
            // pairs. Two chains can name the same placed pin only when one is a suffix of the
            // other. The shorter suffix then covers every placement of the longer one.
            if (1..chain.len()).any(|offset| by_chain.contains_key(&chain[offset..])) {
                continue;
            }
            let term = chain[0].0;
            classes.push(PinClass {
                term: term.0,
                selector: selector.clone(),
                binding: pin_binding(cx, term, selector)?,
            });
        }
    }
    classes.sort_unstable_by(|a, b| (a.term, &a.selector).cmp(&(b.term, &b.selector)));
    Ok(Some(serde_json::to_value(classes)?))
}

pub(crate) fn disclosure(model: &Model) -> Result<Option<Value>> {
    let Some(value) = model.root_facts.get(FACT) else {
        return Ok(None);
    };
    let mut total = 0u128;
    let mut classes = Vec::new();
    let mut first = BTreeMap::new();
    for class in serde_json::from_value::<Vec<PinClass>>(value.clone())? {
        let term = TermKey(class.term);
        if let std::collections::btree_map::Entry::Vacant(entry) = first.entry(term) {
            let instances = model
                .placement_counts
                .get(&term)
                .copied()
                .filter(|count| *count > 0)
                .context("a fixed route pin class has no placements")?;
            let path = if term == model.root {
                String::new()
            } else {
                model
                    .family_path_at(term, 0)?
                    .context("a fixed route pin class has no first placement")?
            };
            entry.insert((path, instances));
        }
        let (path, instances) = &first[&term];
        total = total
            .checked_add(*instances)
            .context("fixed route pin count overflow")?;
        classes.push(json!({
            "term": class.term,
            "first_placement": path,
            "selector": class.selector,
            "binding": class.binding,
            "instances": instances.to_string(),
        }));
    }
    Ok(Some(json!({
        "coverage": "term_placements",
        "pin_count": total.to_string(),
        "classes": classes,
    })))
}
