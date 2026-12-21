//! One immutable connected-component projection shared by exact consumers.

use std::ops::Range;

use fabric_graph::{FabricGraph, NodeType};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ComponentOrdinal(u32);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComponentSummary {
    pub first_vertex: u32,
    pub vertex_count: u64,
    pub compute_range: Range<u32>,
    node_type_mask: u16,
}

impl ComponentSummary {
    pub fn contains_node_type(&self, node_type: NodeType) -> bool {
        self.node_type_mask & node_type_bit(node_type) != 0
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ComponentIndexError {
    #[error("GraphIR vertex count {0} exceeds the u32 component-index contract")]
    TooManyVertices(u64),
    #[error("GraphIR adjacency references out-of-range vertex {neighbor} from {source_vertex}")]
    InvalidNeighbor { source_vertex: u32, neighbor: u32 },
    #[error(
        "GraphIR declares {declared} directed adjacencies but the component scan observed {observed}"
    )]
    DirectedAdjacencyCountMismatch { declared: u64, observed: u64 },
    #[error("component index arithmetic overflow")]
    ArithmeticOverflow,
}

/// Deterministic component IDs, tier summaries, and compute membership.
///
/// Component ordinals are assigned by ascending first vertex.  They are
/// private runtime facts and are never persisted as graph identity.
pub struct StaticComponentIndex<'g> {
    graph: &'g FabricGraph,
    component_of: Vec<ComponentOrdinal>,
    components: Vec<ComponentSummary>,
    compute_vertices: Vec<u32>,
    adjacency_visits: u64,
}

impl std::fmt::Debug for StaticComponentIndex<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("StaticComponentIndex")
            .field("vertices", &self.component_of.len())
            .field("components", &self.components.len())
            .field("compute_vertices", &self.compute_vertices.len())
            .field("adjacency_visits", &self.adjacency_visits)
            .finish()
    }
}

impl<'g> StaticComponentIndex<'g> {
    /// Build one immutable component projection bound to its source graph.
    pub fn build(graph: &'g FabricGraph) -> Result<Self, ComponentIndexError> {
        let count = u32::try_from(graph.num_vertices())
            .map_err(|_| ComponentIndexError::TooManyVertices(graph.num_vertices()))?;
        let count_usize = usize::try_from(count)
            .map_err(|_| ComponentIndexError::TooManyVertices(graph.num_vertices()))?;
        let unassigned = ComponentOrdinal(u32::MAX);
        let mut component_of = vec![unassigned; count_usize];
        let mut components = Vec::new();
        let mut compute_vertices = Vec::new();
        let mut stack = Vec::new();
        let mut adjacency_visits = 0u64;

        for start in 0..count {
            if component_of[start as usize] != unassigned {
                continue;
            }
            let ordinal = ComponentOrdinal(
                u32::try_from(components.len())
                    .map_err(|_| ComponentIndexError::ArithmeticOverflow)?,
            );
            let compute_start = u32::try_from(compute_vertices.len())
                .map_err(|_| ComponentIndexError::ArithmeticOverflow)?;
            let mut vertex_count = 0u64;
            let mut node_type_mask = 0u16;
            component_of[start as usize] = ordinal;
            stack.push(start);

            while let Some(vertex) = stack.pop() {
                vertex_count = vertex_count
                    .checked_add(1)
                    .ok_or(ComponentIndexError::ArithmeticOverflow)?;
                let vertex_ref =
                    graph
                        .vertex(vertex)
                        .ok_or(ComponentIndexError::InvalidNeighbor {
                            source_vertex: vertex,
                            neighbor: vertex,
                        })?;
                let node_type = vertex_ref.node_type();
                node_type_mask |= node_type_bit(node_type);
                if node_type == NodeType::ComputeNic {
                    compute_vertices.push(vertex);
                }

                let neighbors = graph.neighbors(vertex);
                adjacency_visits = adjacency_visits
                    .checked_add(neighbors.len() as u64)
                    .ok_or(ComponentIndexError::ArithmeticOverflow)?;
                for &neighbor in neighbors.iter().rev() {
                    if neighbor >= count {
                        return Err(ComponentIndexError::InvalidNeighbor {
                            source_vertex: vertex,
                            neighbor,
                        });
                    }
                    if component_of[neighbor as usize] == unassigned {
                        component_of[neighbor as usize] = ordinal;
                        stack.push(neighbor);
                    }
                }
            }

            let compute_end = u32::try_from(compute_vertices.len())
                .map_err(|_| ComponentIndexError::ArithmeticOverflow)?;
            compute_vertices[compute_start as usize..compute_end as usize].sort_unstable();
            components.push(ComponentSummary {
                first_vertex: start,
                vertex_count,
                compute_range: compute_start..compute_end,
                node_type_mask,
            });
        }

        let declared_adjacencies = graph.metadata().num_directed_edges;
        if adjacency_visits != declared_adjacencies {
            return Err(ComponentIndexError::DirectedAdjacencyCountMismatch {
                declared: declared_adjacencies,
                observed: adjacency_visits,
            });
        }

        Ok(Self {
            graph,
            component_of,
            components,
            compute_vertices,
            adjacency_visits,
        })
    }

    pub fn graph(&self) -> &'g FabricGraph {
        self.graph
    }

    pub fn vertex_count(&self) -> usize {
        self.component_of.len()
    }

    pub fn component_count(&self) -> usize {
        self.components.len()
    }

    pub fn compute_vertex_count(&self) -> usize {
        self.compute_vertices.len()
    }

    pub fn component_of(&self, vertex: u32) -> Option<ComponentOrdinal> {
        self.component_of.get(vertex as usize).copied()
    }

    pub fn summary(&self, ordinal: ComponentOrdinal) -> Option<&ComponentSummary> {
        self.components.get(ordinal.0 as usize)
    }

    pub fn same_component(&self, left: u32, right: u32) -> bool {
        matches!((self.component_of(left), self.component_of(right)), (Some(left), Some(right)) if left == right)
    }

    pub fn components(
        &self,
    ) -> impl ExactSizeIterator<Item = (ComponentOrdinal, &ComponentSummary)> + '_ {
        self.components
            .iter()
            .enumerate()
            .map(|(ordinal, summary)| (ComponentOrdinal(ordinal as u32), summary))
    }

    /// Compute NIC members in ascending GraphIR vertex ordinal.
    pub fn compute_vertices(&self, ordinal: ComponentOrdinal) -> impl Iterator<Item = u32> + '_ {
        let range = self.components[ordinal.0 as usize].compute_range.clone();
        self.compute_vertices[range.start as usize..range.end as usize]
            .iter()
            .copied()
    }

    pub fn adjacency_visits(&self) -> u64 {
        self.adjacency_visits
    }
}

fn node_type_bit(node_type: NodeType) -> u16 {
    1u16 << node_type as u8
}

#[cfg(test)]
mod tests {
    use fabric_graph::{
        EdgeAttrs, EdgeId, EdgeSink, GraphBuilder, HierarchyKind, HierarchyNodeId,
        HierarchyNodeSpec, ReachabilityScopeContract, SwitchTierAssignment, SwitchTierRole,
        TopologyMetadata, VertexAttrs, VertexId,
    };
    use tempfile::TempDir;

    use super::*;

    fn graph() -> (FabricGraph, TempDir) {
        let directory = TempDir::new().unwrap();
        let mut builder = GraphBuilder::new(
            directory.path(),
            TopologyMetadata {
                name: "component-index".into(),
                num_vertices: 5,
                estimated_edges: 3,
            },
        )
        .unwrap();
        // Vertex order: c0=0, c1=1, l0=2, l1=3, s0=4.
        let names = ["c0", "c1", "l0", "l1", "s0"];
        let kinds = [
            NodeType::ComputeNic,
            NodeType::ComputeNic,
            NodeType::LeafPort,
            NodeType::LeafPort,
            NodeType::SpinePort,
        ];
        let hierarchy = names
            .iter()
            .enumerate()
            .map(|(index, name)| {
                HierarchyNodeSpec::new(
                    HierarchyNodeId::from_stable_name(name),
                    None,
                    if kinds[index] == NodeType::ComputeNic {
                        HierarchyKind::Compute
                    } else {
                        HierarchyKind::Switch
                    },
                    index as u32,
                    index as u32,
                    *name,
                )
                // Role-typed ports need a tiered owner of that role (RT-ARCH-763).
                .with_switch_tier(match kinds[index] {
                    NodeType::LeafPort => Some(SwitchTierAssignment {
                        ordinal: 0,
                        role: SwitchTierRole::Leaf,
                        name: "leaf".into(),
                    }),
                    NodeType::SpinePort => Some(SwitchTierAssignment {
                        ordinal: 1,
                        role: SwitchTierRole::Spine,
                        name: "spine".into(),
                    }),
                    _ => None,
                })
            })
            .collect();
        builder
            .set_typed_identity(hierarchy, ReachabilityScopeContract::Global)
            .unwrap();
        for (name, kind) in names.iter().zip(kinds) {
            builder
                .add_vertex(
                    VertexId::from_path(name),
                    VertexAttrs::new(kind, *name)
                        .with_parent_id(HierarchyNodeId::from_stable_name(name)),
                )
                .unwrap();
        }
        builder.vertices_complete().unwrap();
        for (index, (left, right)) in [("c0", "l0"), ("l0", "s0"), ("c1", "l1")]
            .into_iter()
            .enumerate()
        {
            let left_id = VertexId::from_path(left);
            let right_id = VertexId::from_path(right);
            builder
                .add_edge(
                    EdgeId::from_vertices(left_id, right_id, index as u16),
                    left_id,
                    right_id,
                    EdgeAttrs::new(&format!("cable-{index}"), index as u16, 100),
                )
                .unwrap();
        }
        builder.finish().unwrap();
        let graph = FabricGraph::open(directory.path()).unwrap();
        (graph, directory)
    }

    #[test]
    fn one_traversal_builds_exact_component_and_tier_facts() {
        let (graph, _directory) = graph();
        let index = StaticComponentIndex::build(&graph).unwrap();
        assert_eq!(index.component_count(), 2);
        assert!(index.same_component(0, 4));
        assert!(!index.same_component(0, 1));
        let first = index.component_of(0).unwrap();
        let summary = index.summary(first).unwrap();
        assert_eq!(summary.vertex_count, 3);
        assert!(summary.contains_node_type(NodeType::ComputeNic));
        assert!(summary.contains_node_type(NodeType::LeafPort));
        assert!(summary.contains_node_type(NodeType::SpinePort));
        assert_eq!(index.compute_vertices(first).collect::<Vec<_>>(), vec![0]);
        assert_eq!(index.adjacency_visits(), graph.num_edges() * 2);
    }
}
