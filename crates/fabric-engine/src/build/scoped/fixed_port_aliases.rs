//! Explain a fixed pin assertion using its authored HDL address and sealed part binding.
use super::evaluation_capture::{Capture, FACT as EVALUATION};
use crate::build::BuildCx;
use crate::model_store::StoredModel;
use crate::term_graph::TermGraphs;
use crate::verilog_hops::TerminalBindingEvidence;
use anyhow::{ensure, Context, Result};
use fabric_model::normalized::{Model, TermKey};
use fabric_verilog::{
    constraints::{ConstraintObligation, ConstraintValue},
    identity::{cell_segments, escape, unescape, HierarchyPath},
    specification::TerminalBinding,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{btree_map::Entry, BTreeMap, BTreeSet};

pub(crate) const FACT: &str = "fixed_port_alias_ranges";
pub(crate) const DISCLOSURE: &str = "fixed_port_aliases";
pub(crate) const WIRING_LAYOUT: &str = "wiring_pin_ranges";

/// The declaration geometry the physical term model otherwise only keeps as slot offsets.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Range {
    pub offset: i64,
    pub width: usize,
    pub ascending: bool,
}

impl Range {
    pub(crate) fn position(self, index: i64, width: usize) -> Result<usize> {
        ensure!(
            self.width == width,
            "saved HDL range width differs from the fixed interface"
        );
        let offset = index
            .checked_sub(self.offset)
            .and_then(|value| usize::try_from(value).ok())
            .filter(|&ordinal| ordinal < self.width)
            .context("fixed pin index is outside its saved HDL range")?;
        Ok(if self.ascending {
            self.width - 1 - offset
        } else {
            offset
        })
    }
}

pub(crate) type Ranges = BTreeMap<String, Range>;

#[derive(Serialize)]
struct Alias {
    clause: ConstraintObligation,
    binding: TerminalBindingEvidence,
}

pub(crate) fn has_assertions(stored: &StoredModel) -> bool {
    let Some(evaluation) = stored.producer.get(EVALUATION) else {
        return false;
    };
    let is_pin = |clause: &Value| clause["property"] == "PhysicalPort" && clause["kind"] == "pin";
    evaluation["root"]["obligations"]
        .as_array()
        .is_some_and(|clauses| clauses.iter().any(is_pin))
        || evaluation["blocks"].as_object().is_some_and(|blocks| {
            blocks.values().any(|scope| {
                scope["obligations"]
                    .as_array()
                    .is_some_and(|clauses| clauses.iter().any(|entry| is_pin(&entry["obligation"])))
            })
        })
}

/// Reuse the per-definition range fact for the interfaces selected by wiring rules.
pub(crate) fn write_wiring(
    cx: &BuildCx<'_>,
    model: &Model,
    graph: &mut TermGraphs,
    wiring: &crate::verilog_wiring::WiringHopCapture,
) -> Result<()> {
    let mut evidence = BTreeMap::<TermKey, Ranges>::new();
    for binding in wiring.pins.values() {
        let path = binding.owner.canonical();
        let Some(chain) = model.chain_of_path(&path) else {
            return Ok(());
        };
        let term = chain.into_iter().fold(model.root, |term, cell| {
            model.cells_of(term)[cell as usize].child
        });
        if let Entry::Vacant(term_ranges) = evidence.entry(term) {
            term_ranges.insert(ranges_of(graph, term)?);
        }
        if let Entry::Vacant(interface) = evidence
            .get_mut(&term)
            .unwrap()
            .entry(binding.interface.clone())
        {
            let Ok(range) = authored_range(cx, model, term, &binding.interface) else {
                return Ok(());
            };
            interface.insert(range);
        }
    }
    let root = i64::from(model.root.0);
    write_ranges(graph, evidence)?;
    graph.set_term_fact(root, WIRING_LAYOUT, "true".into());
    Ok(())
}

fn authored_range(
    cx: &BuildCx<'_>,
    model: &Model,
    term: TermKey,
    interface: &str,
) -> Result<Range> {
    let port = cx
        .design()
        .modules
        .get(&model.terms[&term].label)
        .and_then(|module| module.ports.get(interface))
        .context("missing authored HDL port")?;
    Ok(Range {
        offset: port.offset,
        width: port.bits.len(),
        ascending: port.upto != 0,
    })
}

fn write_ranges(graph: &mut TermGraphs, evidence: BTreeMap<TermKey, Ranges>) -> Result<()> {
    for (term, ranges) in evidence {
        graph.set_term_fact(
            i64::from(term.0),
            FACT,
            crate::model_store::json_text(&serde_json::to_value(ranges)?)?,
        );
    }
    Ok(())
}

pub(crate) fn ranges_of(graph: &TermGraphs, term: TermKey) -> Result<Ranges> {
    let ranges = graph
        .term_fact(i64::from(term.0), FACT)
        .map(serde_json::from_str)
        .transpose()?;
    Ok(ranges.unwrap_or_default())
}

pub(crate) fn disclosure(stored: &StoredModel) -> Result<Option<Value>> {
    let Some(capture) = Capture::read(stored)? else {
        return Ok(None);
    };
    let mut cached = BTreeMap::<TermKey, Ranges>::new();
    let classes = aliases(stored, &capture, |term, interface| {
        if let Entry::Vacant(entry) = cached.entry(term) {
            entry.insert(ranges_of(&stored.graph, term)?);
        }
        Ok(cached[&term].get(interface).copied())
    })?;
    Ok((!classes.is_empty()).then_some(Value::Array(classes)))
}

/// The declaration coordinates needed to explain the exact indexed pins of this design.
pub(crate) fn indexed_ports(
    model: &Model,
    capture: &Capture,
) -> Result<BTreeSet<(TermKey, String)>> {
    let mut ports = BTreeSet::new();
    // A selector or a specialized scope can lack an exact fixed-pin disclosure.
    // The disclosure reports that reason when requested.
    let Ok(clauses) = capture.fixed_port_clauses(model) else {
        return Ok(ports);
    };
    for (scope, _, clause) in clauses {
        let (term, _, pin) = pin_owner(model, scope, &clause.target)?;
        let (interface, index) = indexed_interface(pin)?;
        if index.is_some() {
            ports.insert((term, unescape(interface)?));
        }
    }
    Ok(ports)
}

fn pin_owner<'a>(
    model: &Model,
    scope: TermKey,
    target: &'a str,
) -> Result<(TermKey, HierarchyPath, &'a str)> {
    let (owner, pin) = target
        .rsplit_once('/')
        .context("saved fixed pin has no owning cell")?;
    let chain = model
        .chain_of_path_from(scope, owner)
        .with_context(|| format!("saved fixed pin has no owning cell at {owner}"))?;
    let mut term = scope;
    let mut path = HierarchyPath::default();
    for slot in chain {
        let cell = &model.cells_of(term)[slot as usize];
        path.0.extend(cell_segments(&cell.name)?);
        term = cell.child;
    }
    ensure!(
        !path.0.is_empty() && path.canonical() == owner,
        "saved fixed pin has a different canonical owner identity"
    );
    Ok((term, path, pin))
}

fn aliases(
    stored: &StoredModel,
    capture: &Capture,
    mut range: impl FnMut(TermKey, &str) -> Result<Option<Range>>,
) -> Result<Vec<Value>> {
    let model = &stored.model;
    let mut classes = BTreeMap::<TermKey, (u128, Vec<Alias>)>::new();
    let mut specs = BTreeMap::new();
    for (scope, instances, clause) in capture.fixed_port_clauses(model)? {
        let (term, path, pin) = pin_owner(model, scope, &clause.target)?;
        if let Entry::Vacant(entry) = specs.entry(term) {
            let binding_id = stored
                .bindings
                .terms
                .get(&term)
                .context("saved fixed pin owner has no part binding")?;
            let bound = crate::verilog_persistence::bound_from_tables(
                &stored.bindings.specifications,
                &stored.bindings.bindings,
                binding_id,
            )?;
            entry.insert(bound.specification);
        }
        let (name, index) = indexed_interface(pin)?;
        let (interface, spec) = specs[&term]
            .interfaces
            .iter()
            .find(|(interface, _)| escape(interface) == name)
            .with_context(|| format!("saved pin has no fixed interface: {}", clause.target))?;
        let TerminalBinding::Fixed { terminals } = &spec.binding else {
            continue;
        };
        let position = match index {
            Some(index) => range(term, interface)?
                .with_context(|| {
                    format!(
                        "saved HDL declaration range unavailable for {}",
                        clause.target
                    )
                })?
                .position(index, terminals.len())?,
            None => {
                ensure!(
                    terminals.len() == 1,
                    "saved fixed pin requires an indexed HDL interface"
                );
                0
            }
        };
        let terminal = &terminals[position];
        let ConstraintValue::Text(requested) = &clause.value else {
            anyhow::bail!("saved fixed pin requires a terminal ID")
        };
        crate::verilog_constraints::require_fixed_port(&clause.target, terminal, requested)?;
        let binding = TerminalBindingEvidence {
            owner: path,
            interface: interface.clone(),
            position,
            hdl_index: index,
            terminal: terminal.clone(),
        };
        classes
            .entry(scope)
            .or_insert_with(|| (instances, Vec::new()))
            .1
            .push(Alias { clause, binding });
    }
    Ok(classes.into_iter().map(|(term, (n, bindings))| json!({"term": term.0, "instances": n.to_string(), "bindings": bindings})).collect())
}

pub(crate) fn indexed_interface(pin: &str) -> Result<(&str, Option<i64>)> {
    let Some((name, digits)) = pin.strip_suffix(']').and_then(|pin| pin.rsplit_once('[')) else {
        return Ok((pin, None));
    };
    let index = digits
        .parse::<i64>()
        .context("invalid saved HDL pin index")?;
    ensure!(index.to_string() == digits, "invalid saved HDL pin index");
    Ok((name, Some(index)))
}
