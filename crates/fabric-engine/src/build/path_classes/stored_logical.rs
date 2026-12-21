//! Authored logical links incident to a placed terminal of a saved model.
use crate::build::{
    wiring::{render_chain, terms_along, WireSource},
    LocalCell,
};
use anyhow::{Context, Result};
use fabric_model::{
    internal_topology::LogicalInternalLink,
    normalized::{join, Model, Table, TermKey, REL},
};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Incidence(HashMap<TermKey, HashMap<String, Vec<(String, String)>>>);

impl Incidence {
    pub(super) fn read(model: &Model) -> Result<Self> {
        let mut index = Self::default();
        for (key, row) in &model.rows {
            if key.table == Table::TopoLogicalLinks {
                let link: LogicalInternalLink = serde_json::from_value(row.clone())?;
                index.insert(key.term, link);
            }
        }
        Ok(index)
    }

    fn insert(&mut self, term: TermKey, link: LogicalInternalLink) {
        fn local(name: String) -> String {
            name.strip_prefix(REL)
                .map(|suffix| suffix.trim_start_matches('/').to_owned())
                .unwrap_or(name)
        }
        let from = local(link.from_port);
        let to = local(link.to_port);
        let id = local(link.id);
        let ports = self.0.entry(term).or_default();
        ports
            .entry(from.clone())
            .or_default()
            .push((to.clone(), id.clone()));
        ports.entry(to).or_default().push((from, id));
    }

    pub(super) fn at_port(
        &self,
        source: &impl WireSource,
        root: TermKey,
        chain: &[LocalCell],
        port: &str,
    ) -> Result<Vec<(String, String)>> {
        let mut incident = Vec::new();
        if self.0.is_empty() {
            return Ok(incident);
        }
        for (depth, scope) in terms_along(source, root, chain).into_iter().enumerate() {
            if self.0.contains_key(&scope) {
                let owner = render_chain(source, root, &chain[..depth]);
                self.append(scope, &owner, port, &mut incident)?;
            }
        }
        Ok(incident)
    }

    fn append(
        &self,
        scope: TermKey,
        owner: &str,
        port: &str,
        incident: &mut Vec<(String, String)>,
    ) -> Result<()> {
        let ports = &self.0[&scope];
        let relative = if owner.is_empty() {
            port
        } else {
            port.strip_prefix(owner)
                .and_then(|s| s.strip_prefix('/'))
                .context("logical port lies outside its enclosing term")?
        };
        if let Some(edges) = ports.get(relative) {
            incident.extend(
                edges
                    .iter()
                    .map(|(peer, id)| (join(owner, peer), join(owner, id))),
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_model::internal_topology::InternalPhysicalRealization;

    #[test]
    fn repeated_logical_links_keep_their_placed_peer_and_identity_in_both_directions() {
        let rack = TermKey(1);
        let mut index = Incidence::default();
        index.insert(
            rack,
            LogicalInternalLink {
                id: format!("{REL}/wire"),
                owner_path: REL.to_string(),
                from_port: format!("{REL}/gpu/p"),
                to_port: format!("{REL}/sw/p"),
                mode: Default::default(),
                physical_realization: InternalPhysicalRealization::Unknown,
                physical_intent: None,
            },
        );
        for owner in ["row/rack[2]", "row/rack[10]"] {
            for (from, to) in [("gpu/p", "sw/p"), ("sw/p", "gpu/p")] {
                let mut result = Vec::new();
                index
                    .append(rack, owner, &join(owner, from), &mut result)
                    .unwrap();
                assert_eq!(result, [(join(owner, to), join(owner, "wire"))]);
            }
        }
    }
}
