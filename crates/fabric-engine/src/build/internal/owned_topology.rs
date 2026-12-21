//! The checked typed topology of each owner, with positions relative to its term.

use super::{InternalPart, OwnedTopology};
use anyhow::{anyhow, Result};
use fabric_model::{
    internal_topology::{InternalTopologyInstance, SharedTopology, TopologyTemplate},
    normalized::{absolutize, relativize},
};
use std::{collections::HashMap, sync::Arc};

#[derive(Clone)]
struct Body {
    topology: SharedTopology,
    // Unchanged fields were checked to contain no relative markers.
    placement_free: bool,
}

/// The compiler emits checked bodies as shared topology references. Rebase
/// the body once, while the source view keeps all identity keys live.
#[derive(Default)]
pub(super) struct Bodies {
    normalized: HashMap<*const TopologyTemplate, Body>,
}

impl Bodies {
    pub(super) fn instance(
        &mut self,
        source: &InternalTopologyInstance,
        root: &str,
        part: Option<InternalPart>,
        bare: bool,
    ) -> Result<OwnedTopology> {
        let mut header = source.clone();
        let original = std::mem::take(&mut header.topology);
        // Keep the existing relative-value vocabulary for all metadata as
        // well as path fields. The checked body follows its instance header.
        let mut instance: InternalTopologyInstance = serde_json::from_value(
            relativize(serde_json::to_value(header)?, root).map_err(|error| anyhow!(error))?,
        )?;
        let id = &*original as *const TopologyTemplate;
        let body = match self.normalized.entry(id) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                let topology: SharedTopology = serde_json::from_value(
                    relativize(serde_json::to_value(&original)?, root)
                        .map_err(|error| anyhow!(error))?,
                )?;
                let placement_free = topology == original;
                entry.insert(Body {
                    topology: if placement_free { original } else { topology },
                    placement_free,
                })
            }
        };
        instance.topology = body.topology.clone();
        Ok(OwnedTopology {
            part,
            bare,
            template: source.template.clone(),
            instance: Arc::new(instance),
            placement_free: body.placement_free,
        })
    }
}

impl OwnedTopology {
    /// The checked instance in the stored term's relative coordinate system.
    pub fn instance(&self) -> &InternalTopologyInstance {
        &self.instance
    }

    /// The existing normalized JSON payload, projected when emitting rows.
    pub fn payload(&self) -> Result<serde_json::Value> {
        Ok(serde_json::to_value(self.instance())?)
    }

    /// Place the instance header at a named owner. Templates with no
    /// relative names retain their shared body across all placements.
    pub(crate) fn located(&self, root: &str) -> Result<InternalTopologyInstance> {
        let mut header = (*self.instance).clone();
        let topology = std::mem::take(&mut header.topology);
        let mut instance: InternalTopologyInstance =
            serde_json::from_value(absolutize(serde_json::to_value(header)?, root))?;
        instance.topology = if self.placement_free {
            topology
        } else {
            serde_json::from_value(absolutize(serde_json::to_value(topology)?, root))?
        };
        Ok(instance)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_model::internal_topology::ServiceResource;
    use serde_json::to_value;

    #[test]
    fn checked_instance_bodies_preserve_relative_metadata_and_share_plain_templates() {
        let root = "RT_UNIVERSE";
        for (resource, placement_free) in [("capacity", true), ("RT_UNIVERSE/capacity", false)] {
            let source = InternalTopologyInstance {
                owner_path: format!("{root}/child"),
                template: "checked".to_owned(),
                topology: TopologyTemplate {
                    resources: vec![ServiceResource {
                        id: resource.to_owned(),
                        capacity_bytes_per_second: Some(96),
                    }],
                    ..Default::default()
                }
                .into(),
                bindings: vec![],
                fabric_terminals: vec![],
            };
            let expected = relativize(to_value(&source).unwrap(), root).unwrap();
            let mut bodies = Bodies::default();
            let first = bodies.instance(&source, root, None, false).unwrap();
            let second = bodies.instance(&source, root, None, false).unwrap();
            assert_eq!(first.payload().unwrap(), expected);
            assert!(std::ptr::eq(
                &*first.instance().topology,
                &*second.instance().topology
            ));
            let located = second.located("actual").unwrap();
            assert_eq!(to_value(&located).unwrap(), absolutize(expected, "actual"));
            assert_eq!(
                std::ptr::eq(&*located.topology, &*second.instance().topology),
                placement_free
            );
        }
    }
}
