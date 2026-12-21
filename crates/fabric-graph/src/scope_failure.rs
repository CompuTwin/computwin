//! Failing a hierarchy scope (RT-ARCH-814 step 4b.3c-units).
//!
//! A failure unit is a path and everything under it. Failing it fails the vertices of the
//! devices at or below the path, every cable whose instance path is at or below it, and every
//! cable mated to a face of a passive part (a panel, a shuffle part, a breakout cassette) at or
//! below it. A device keeps its meaning (its subtree vertices), a passive part is the scope that
//! owns its face cables, and a cable is the smallest scope. No failure kind is added: the result
//! is an ordinary [`FailureSet`] of vertices and cable edges.
//!
//! The graph carries the hierarchy and the cable names; which cables end on a passive part's
//! faces is read from the model's connectors (`bind_port` is `PANEL/TERMINAL`), so the rule takes
//! both.

use std::collections::BTreeSet;

use fabric_model::FabricDef;
use roaring::RoaringBitmap;

use crate::error::{GraphError, Result};
use crate::graph::{FabricGraph, FailureSet};

/// A scope failed as a unit, with what it contained.
#[derive(Clone, Debug)]
pub struct ScopeFailure {
    /// The vertices and cable edges the unit removes.
    pub failure: FailureSet,
    /// Devices (hierarchy nodes that own vertices) at or below the path.
    pub devices: usize,
    /// Passive parts (panels) at or below the path.
    pub passive_parts: usize,
    /// Cables failed: those instantiated below the path and those on a passive part's faces.
    pub cables: BTreeSet<String>,
}

/// Whether `name` is `path` or lies below it (`path/...`).
pub fn at_or_below(name: &str, path: &str) -> bool {
    name.strip_prefix(path)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

impl FabricGraph {
    /// Fail the hierarchy scope at `path`: see the module documentation.
    ///
    /// `fabric` is the model the graph was lowered from; it names the cables on each passive
    /// part's faces. Without it (`None`) passive parts cannot be resolved, and a path that only
    /// a passive part answers to is an error that says so.
    ///
    /// A `path` that is none of a hierarchy node or prefix of one, a cable or a prefix of one,
    /// or a passive part or a prefix of one is an error listing the nearest names.
    pub fn fail_scope(&self, fabric: Option<&FabricDef>, path: &str) -> Result<ScopeFailure> {
        let path = path.trim_end_matches('/');

        let names = fabric.map(|fabric| {
            fabric
                .panels
                .iter()
                .map(|p| p.id.as_str())
                .collect::<Vec<_>>()
        });
        let mut face_cables = BTreeSet::new();
        if let Some(fabric) = fabric {
            let selected: BTreeSet<_> = names
                .as_deref()
                .unwrap_or_default()
                .iter()
                .copied()
                .filter(|name| at_or_below(name, path))
                .collect();
            if !selected.is_empty() {
                for connector in &fabric.connectors {
                    if let (Some(cable), Some(port)) =
                        (&connector.authored_cable_id, &connector.bind_port)
                    {
                        if port
                            .rsplit_once('/')
                            .is_some_and(|(owner, _)| selected.contains(owner))
                        {
                            face_cables.insert(cable.clone());
                        }
                    }
                }
            }
        }
        self.fail_scope_with_panel_faces(path, names.as_deref(), face_cables)
    }

    /// Resolve archived graph names using the verified model's panel inventory and
    /// the cables mated to faces of panels in the selected scope.
    pub fn fail_scope_with_panel_faces(
        &self,
        path: &str,
        panel_names: Option<&[&str]>,
        face_cables: BTreeSet<String>,
    ) -> Result<ScopeFailure> {
        let path = path.trim_end_matches('/');

        // Devices: every node at or below the path, or whose ancestor is.
        let mut vertices = RoaringBitmap::new();
        let mut devices = 0usize;
        let mut conductors: BTreeSet<String> = BTreeSet::new();
        let mut hierarchy_names: Vec<&str> = Vec::new();
        if let Ok(nodes) = self.hierarchy_nodes() {
            for node in nodes {
                hierarchy_names.push(node.label());
                let mut under = at_or_below(node.label(), path);
                let mut ancestor = node.parent();
                while !under {
                    let Some(parent) = ancestor else { break };
                    under = at_or_below(parent.label(), path);
                    ancestor = parent.parent();
                }
                if under {
                    let before = vertices.len();
                    for vertex in node.owned_vertices() {
                        vertices.insert(vertex.index());
                    }
                    // A conductor inside a device is a connection, counted as a cable as the
                    // public cable between devices is (RT-ARCH-799).
                    if fabric_model::internal_graph::is_conductor_kind_name(node.kind_name()) {
                        conductors.insert(node.label().to_owned());
                    } else {
                        devices += usize::from(vertices.len() > before);
                    }
                }
            }
        }

        // Cables instantiated at or below the path.
        let cable_names: Vec<String> = self.cable_names();
        let mut cables: BTreeSet<String> = cable_names
            .iter()
            .filter(|name| at_or_below(name, path))
            .cloned()
            .collect();
        cables.extend(conductors);

        cables.extend(face_cables);
        let passive_parts = panel_names
            .unwrap_or_default()
            .iter()
            .copied()
            .filter(|name| at_or_below(name, path))
            .collect::<BTreeSet<_>>()
            .len();

        if vertices.is_empty() && cables.is_empty() && passive_parts == 0 {
            let mut known: Vec<&str> = hierarchy_names;
            known.extend(cable_names.iter().map(String::as_str));
            known.extend(panel_names.unwrap_or_default().iter().copied());
            let mut message = format!(
                "No hierarchy scope, cable or passive part is at or below '{path}'. Nearest names: {}",
                nearest_scope_names(&known, path).join(", ")
            );
            if panel_names.is_none() {
                message.push_str(
                    ". The sealed model beside the graph could not be read, so passive parts \
                     are not resolved",
                );
            }
            return Err(GraphError::VertexNotFound(message));
        }

        let mut edges = RoaringBitmap::new();
        // A conductor owns vertices, not edges: only a public cable has edges to fail.
        for cable in cables
            .iter()
            .filter(|name| self.cable_id_by_name(name).is_ok())
        {
            edges |= self.fail_cable_by_name(cable)?.edges;
        }
        Ok(ScopeFailure {
            failure: FailureSet { edges, vertices },
            devices,
            passive_parts,
            cables,
        })
    }
}

/// Up to five names that share the longest leading text with `path`, nearest first.
pub fn nearest_scope_names(known: &[&str], path: &str) -> Vec<String> {
    let common = |name: &str| {
        name.bytes()
            .zip(path.bytes())
            .take_while(|(a, b)| a == b)
            .count()
    };
    let best = known.iter().map(|name| common(name)).max().unwrap_or(0);
    let mut near: BTreeSet<String> = known
        .iter()
        .filter(|name| common(name) == best)
        .map(|name| {
            // Report the scope that was nearly named, not a deep leaf: cut at the path segment
            // after the shared text.
            let end = name[best..]
                .find('/')
                .map_or(name.len(), |slash| best + slash);
            format!("'{}'", &name[..end])
        })
        .collect();
    let mut result: Vec<String> = Vec::new();
    while result.len() < 5 {
        match near.pop_first() {
            Some(name) => result.push(name),
            None => break,
        }
    }
    result
}
