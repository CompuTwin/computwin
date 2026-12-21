//! Prove that inherited topology differences are outside the routed packet graph.

use crate::term_graph::local_graph::{packet_components_avoid_terms, LocalGraphs};
use fabric_model::normalized::{Model, Table, TermKey};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct Scopes {
    pub separate: BTreeSet<TermKey>,
    pub switch_base: BTreeMap<TermKey, TermKey>,
}

/// The route reader reads the base nets and faces. An effective topology
/// must either be isolated from those routes or be a switch whose actual
/// external attachments are checked separately in each effective graph.
pub(super) fn scopes(model: &Model, graph: &LocalGraphs) -> Option<Scopes> {
    let scopes = variant_rows(model)?;
    let local = scopes
        .separate
        .iter()
        .map(|term| graph.ids.get(&i64::from(term.0)).copied())
        .collect::<Option<BTreeSet<_>>>()?;
    (local.is_empty() || packet_components_avoid_terms(graph, &local)).then_some(scopes)
}

/// The only changed rows are the internal topology of switches. The port
/// inventory, face maps and wire rows used by the routed plane judge are shared.
pub(super) fn switch_topologies_only(model: &Model) -> bool {
    variant_rows(model).is_some_and(|scopes| scopes.separate.is_empty())
}

fn variant_rows(model: &Model) -> Option<Scopes> {
    let mut scopes = Scopes::default();
    for (&variant, contexts) in &model.variant_contexts {
        let base = model.terms.get(&variant)?.variant_of?;
        if contexts.is_empty()
            || !crate::build::terminal_ends::has_end_contexts(model, base)
            || model.cells.contains_key(&variant)
        {
            return None;
        }
        let is_switch = model.rows_of(base, Table::Switches).next().is_some();
        for &table in Table::ALL {
            if table == Table::TopoInstances {
                continue;
            }
            let mut alternate = model.rows_of(variant, table).peekable();
            if alternate.peek().is_some()
                && !(is_switch
                    && matches!(table, Table::Switches | Table::DeviceHardwareFacts)
                    && alternate.eq(model.rows_of(base, table)))
            {
                return None;
            }
        }
        if is_switch {
            scopes.switch_base.extend([(base, base), (variant, base)]);
        } else {
            scopes.separate.extend([base, variant]);
        }
    }
    Some(scopes)
}
