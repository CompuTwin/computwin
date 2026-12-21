//! Runtime reachability obligations carried alongside a graph validation request.
//!
//! The contract is deliberately data-only. It records which stable compute
//! vertex identities must be mutually reachable without embedding intent,
//! hierarchy, or policy in graph algorithms. RT-ARCH-006 persists this same
//! shape in GraphIR; this module only defines the runtime representation.

use serde::{Deserialize, Serialize};

use crate::VertexId;

/// Required compute-to-compute reachability scope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReachabilityScopeContract {
    /// Every compute vertex must be mutually reachable.
    Global,
    /// Only pairs within the same explicitly declared domain are required.
    Domains(Vec<ReachabilityDomain>),
}

/// One exact compute-vertex reachability domain.
///
/// Membership remains a `Vec` so validation can reject duplicate entries
/// rather than silently normalizing malformed evidence into a set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReachabilityDomain {
    /// Stable identities of every compute vertex in this domain.
    pub compute_vertices: Vec<VertexId>,
}

impl ReachabilityDomain {
    /// Construct a domain without normalizing membership.
    ///
    /// Validation intentionally observes duplicate entries and rejects them.
    pub fn new(compute_vertices: Vec<VertexId>) -> Self {
        Self { compute_vertices }
    }
}

/// Compare explicit source domains with persisted membership, ignoring domain and member order.
/// Only vertex indices of the current source domain and previously matched domain IDs are kept.
pub struct DomainMembershipComparison<'a> {
    graph: &'a crate::FabricGraph,
    scope: crate::ReachabilityScopeView<'a>,
    matched: std::collections::HashSet<u32>,
}

impl<'a> DomainMembershipComparison<'a> {
    pub fn new(graph: &'a crate::FabricGraph) -> crate::Result<Self> {
        Ok(Self {
            graph,
            scope: graph.reachability_scope()?,
            matched: Default::default(),
        })
    }

    /// Every path must name a distinct vertex in one previously unmatched, complete domain.
    pub fn match_domain<S: AsRef<str>>(&mut self, paths: impl IntoIterator<Item = S>) -> bool {
        let mut vertices = std::collections::HashSet::new();
        let mut domain = None;
        for path in paths {
            let path = path.as_ref();
            let Some(vertex) = self.graph.vertex_by_path(path) else {
                return false;
            };
            let Some(id) = self.scope.domain_of(vertex.index()) else {
                return false;
            };
            if vertex.path() != path
                || domain.is_some_and(|held| held != id)
                || !vertices.insert(vertex.index())
            {
                return false;
            }
            domain = Some(id);
        }
        domain.is_some_and(|id| {
            self.scope
                .domain(id)
                .is_some_and(|members| members.len() == vertices.len())
                && self.matched.insert(id)
        })
    }

    pub fn complete(&self) -> bool {
        !self.scope.is_global() && self.matched.len() == self.scope.domain_count()
    }
}
