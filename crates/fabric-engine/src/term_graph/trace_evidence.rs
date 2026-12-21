//! Physical evidence for a logical route over the stored term graph.

use super::{
    connectivity::TermId,
    local_graph::{EdgeAttrs, LocalGraphs, Medium},
};
use crate::build::routes::{LinkLength, PanelWires};
use anyhow::Result;
use fabric_model::normalized::Model;

/// Resolves a route's cable segments using the local edge and its placement.
/// The wire resolver is shared across the hops in the route.
pub struct TraceEvidence<'a> {
    graphs: &'a LocalGraphs,
    model: &'a Model,
    panels: Option<PanelWires<'a>>,
}

impl<'a> TraceEvidence<'a> {
    pub fn new(graphs: &'a LocalGraphs, model: &'a Model) -> Self {
        Self {
            graphs,
            model,
            panels: None,
        }
    }

    pub fn cable(
        &mut self,
        (term, edge): (TermId, u32),
        scope: &str,
        from: &str,
        to: &str,
    ) -> Result<Option<EdgeAttrs>> {
        if !self.graphs.is_cable(term, edge) {
            return Ok(None);
        }
        let mut cable = self.graphs.edge_attrs[term]
            .get(&edge)
            .cloned()
            .unwrap_or_default();
        if !cable.segments.is_empty() {
            return Ok(Some(cable));
        }

        // A closed edge identifies a logical lane. Its physical strands are
        // parallel and GraphIR chooses the first strand in ordinal order.
        let named = self
            .graphs
            .unit_of(term, edge)
            .map_or_else(Vec::new, |unit| self.graphs.unit_named_segments(term, unit));
        let strands = if let [(name, term)] = named.as_slice() {
            let facts = term.and_then(|term| self.graphs.cable_trace[term].as_ref());
            if let Some(facts) = facts {
                cable.medium = facts.medium;
                cable.length_nm = facts.length_nm;
                cable.unknown_reason.clone_from(&facts.length_unknown);
                cable.status = Some("Active".to_owned());
            }
            cable.segments = vec![if scope.is_empty() {
                name.to_owned()
            } else {
                format!("{scope}/{name}")
            }];
            facts.map_or(0, |facts| facts.strands)
        } else {
            let panels = self
                .panels
                .get_or_insert_with(|| PanelWires::new(self.model));
            let Some(facts) = panels.closed_link_between(from, to)? else {
                return Ok(None);
            };
            cable.segments = facts.segments;
            cable.medium = match facts.medium {
                Some(fabric_model::CableMedium::Fiber) => Medium::Fiber,
                Some(fabric_model::CableMedium::Copper) => Medium::Copper,
                None => Medium::Unknown,
            };
            match facts.length {
                LinkLength::Authored(length) => cable.length_nm = Some(length.nm()),
                LinkLength::Unknown(reason) => cable.unknown_reason = Some(reason),
            }
            cable.status = Some("Active".to_owned());
            facts.strands
        };
        if strands > 0 {
            cable.strand.get_or_insert(0);
        }
        Ok(Some(cable))
    }
}
