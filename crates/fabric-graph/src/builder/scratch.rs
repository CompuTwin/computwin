//! File-byte admission for the existing GraphBuilder format.
//!
//! This sink performs no filesystem I/O. Feed the same immutable lowering into
//! it before creating GraphBuilder, then call finish. Fixed-width capacities
//! use the writer's packed types and integer widths. Text is counted as emitted
//! UTF-8 plus its newline; repeated cable registrations conservatively count
//! their text again. This avoids retaining a second cable-identity registry.
//!
//! The total includes every final file plus the complete forward spill
//! simultaneously (two directed rows per edge, 12 bytes each; GraphIR keeps no
//! reverse CSR). It therefore bounds spill/CSR overlap even when the actual
//! builder never spills. It is a file-content bound, not filesystem-block
//! usage or peak RSS. The finish-time duplicate-EdgeId sort runs (12 bytes per
//! edge, under `topology/edge-id-runs.tmp`) are written only after the CSR
//! spill directory has been removed, so they fit inside the 24-byte-per-edge
//! spill reservation.
//! GraphBuilder still performs all native identity and topology validation.

use super::{
    EdgeSink, GraphError, GraphMetadata, HierarchyNodeSpec, PackedHierarchyNode,
    PackedReachabilityHeader, ReachabilityScopeContract, Result, TopologyMetadata,
    EDGE_RECORD_BYTES,
};
use crate::{
    kinds::{hierarchy_bits, vertex_bits, KindAxis, KindInterner, KIND_REGISTRY_FILE},
    types::{EdgeAttrs, EdgeBatchRow, EdgeCableEvidence, PackedEdgeAttrs},
    EdgeId, VertexAttrs, VertexId,
};
use std::{
    collections::BTreeMap,
    io::{self, Write},
    mem::size_of,
};

/// The checked graph file capacities overflow or exceed the supplied ceiling.
#[derive(Debug, thiserror::Error)]
#[error("graph scratch file capacities exceed their limit")]
pub struct GraphScratchLimit;

/// A file-free, bounded admission sink for GraphBuilder's current format.
///
/// The producer must replay the same immutable input into GraphBuilder after
/// this sink's successful finish. This is not a replacement for graph validation.
pub struct GraphScratchPlanner {
    metadata: TopologyMetadata,
    exact_cables: u64,
    max_bytes: Option<u64>,
    bytes: u64,
    files: BTreeMap<&'static str, u64>,
    vertices: u64,
    edges: u64,
    hierarchy_nodes: Option<u64>,
    domains: u32,
    /// The writer's first-use kind tables, so `identity/kinds.json` is
    /// charged at its exact serialized size.
    vertex_kinds: KindInterner,
    hierarchy_kinds: KindInterner,
    vertices_complete: bool,
    finished: bool,
    exceeded: bool,
}

impl GraphScratchPlanner {
    /// Admit fixed file capacities before streaming variable text and identity.
    pub fn new(
        metadata: TopologyMetadata,
        exact_cables: u64,
        max_bytes: u64,
    ) -> std::result::Result<Self, GraphScratchLimit> {
        Self::new_with_optional_budget(metadata, exact_cables, Some(max_bytes))
    }

    /// Count checked file capacities with an optional operative byte allowance.
    /// `None` preserves counting and format validity without quota rejection.
    pub fn new_with_optional_budget(
        metadata: TopologyMetadata,
        exact_cables: u64,
        max_bytes: Option<u64>,
    ) -> std::result::Result<Self, GraphScratchLimit> {
        let v = metadata.num_vertices;
        let e = metadata.estimated_edges;
        if [v, e, exact_cables]
            .into_iter()
            .any(|rows| rows > u64::from(u32::MAX) || usize::try_from(rows).is_err())
        {
            return Err(GraphScratchLimit);
        }
        let mut plan = Self {
            metadata,
            exact_cables,
            max_bytes,
            bytes: 0,
            files: BTreeMap::new(),
            vertices: 0,
            edges: 0,
            hierarchy_nodes: None,
            domains: 0,
            vertex_kinds: KindInterner::new(KindAxis::Vertex),
            hierarchy_kinds: KindInterner::new(KindAxis::Hierarchy),
            vertices_complete: false,
            finished: false,
            exceeded: false,
        };
        // Each row here corresponds directly to GraphBuilder/StreamingCsrBuilder
        // writes. Reachability members are at most one per vertex; duplicate
        // membership is rejected by the writer before an additional write.
        for (file, rows, width) in [
            ("vertices/ids.bin", v, 8),
            // One kind byte per vertex.
            ("vertices/kinds.bin", v, 1),
            ("edges/ids.bin", e, 8),
            ("edges/endpoints.bin", e, 16),
            // Always created; charged per physical cable row.
            ("edges/cable_attrs.bin", 0, 0),
            ("edges/cable_ids.bin", exact_cables, 8),
            ("edges/relations.bin", e, 16),
            // Always created; text is charged per logical link identity.
            ("edges/logical_names.txt", 0, 0),
            ("edges/cable_segment_members.bin", 0, 0),
            ("edges/cable_public_flags.bin", exact_cables, 1),
            ("identity/vertex_parents.bin", v, 4),
            ("identity/containment_members.bin", v, 4),
            ("identity/vertex_domains.bin", v, 4),
            ("identity/reachability_members.bin", v, 4),
            ("topology/forward.offsets", v + 1, 8),
            ("topology/forward.neighbors", e, 8),
            ("topology/forward.edge_idx", e, 8),
            (
                "topology/edge-chunks.tmp/*",
                e,
                2 * EDGE_RECORD_BYTES as u64,
            ),
        ] {
            plan.add_rows(file, rows, width)
                .map_err(|_| GraphScratchLimit)?;
        }
        Ok(plan)
    }

    /// Whether an EdgeSink failure was caused by checked capacity admission.
    ///
    /// Other lowering failures retain their native error instead of being
    /// relabeled as a resource limit.
    pub fn limit_exceeded(&self) -> bool {
        self.exceeded
    }

    /// Complete file-byte ceiling, available only after successful finish.
    pub fn required_bytes(&self) -> Option<u64> {
        (self.finished && !self.exceeded).then_some(self.bytes)
    }

    fn limit_error(&mut self) -> GraphError {
        self.exceeded = true;
        GraphError::BuilderError(GraphScratchLimit.to_string())
    }

    fn add_rows(&mut self, file: &'static str, rows: u64, width: u64) -> Result<()> {
        let bytes = rows.checked_mul(width).ok_or_else(|| self.limit_error())?;
        self.add_bytes(file, bytes)
    }

    fn add_bytes(&mut self, file: &'static str, bytes: u64) -> Result<()> {
        let total = self
            .bytes
            .checked_add(bytes)
            .filter(|total| self.max_bytes.is_none_or(|max| *total <= max))
            .ok_or_else(|| self.limit_error())?;
        let file_bytes = self
            .files
            .get(file)
            .copied()
            .unwrap_or(0)
            .checked_add(bytes)
            .ok_or_else(|| self.limit_error())?;
        self.files.insert(file, file_bytes);
        self.bytes = total;
        Ok(())
    }

    fn text(&mut self, file: &'static str, value: &str) -> Result<()> {
        let bytes = u64::try_from(value.len())
            .ok()
            .and_then(|len| len.checked_add(1))
            .ok_or_else(|| self.limit_error())?;
        self.add_bytes(file, bytes)
    }

    fn cable_text<'a>(
        &mut self,
        name: &str,
        segments: impl Iterator<Item = &'a str>,
    ) -> Result<()> {
        self.text("edges/cable_names.txt", name)?;
        for segment in segments {
            if segment != name {
                self.text("edges/cable_names.txt", segment)?;
            }
            // One (domain, segment) ordinal pair, charged again on repetition.
            self.add_bytes("edges/cable_segment_members.bin", 8)?;
        }
        Ok(())
    }

    fn edge(&mut self) -> Result<()> {
        if !self.vertices_complete || self.edges >= self.metadata.estimated_edges {
            return Err(GraphError::BuilderError(
                "scratch planner edge order/cardinality disagrees with lowering plan".into(),
            ));
        }
        self.edges += 1; // bounded by the checked u32 cardinality
        Ok(())
    }

    /// One PhysicalCable edge: its edge row plus one cable attribute row.
    fn cable_edge(&mut self) -> Result<()> {
        self.edge()?;
        self.add_rows(
            "edges/cable_attrs.bin",
            1,
            size_of::<PackedEdgeAttrs>() as u64,
        )
    }
}

impl EdgeSink for GraphScratchPlanner {
    fn set_typed_identity(
        &mut self,
        hierarchy: Vec<HierarchyNodeSpec>,
        scope: ReachabilityScopeContract,
    ) -> Result<()> {
        if self.hierarchy_nodes.is_some() || self.vertices != 0 || hierarchy.is_empty() {
            return Err(GraphError::BuilderError(
                "scratch planner requires one nonempty initial typed hierarchy".into(),
            ));
        }
        for node in &hierarchy {
            crate::identity::validate_logical_plane_ordinal(
                node.kind.kind(),
                node.logical_plane_ordinal,
            )
            .map_err(GraphError::BuilderError)?;
        }
        let switch_tiers =
            crate::identity::switch_tier_table(&hierarchy).map_err(GraphError::BuilderError)?;
        let mut hierarchy_kinds = KindInterner::new(KindAxis::Hierarchy);
        for node in &hierarchy {
            hierarchy_kinds
                .intern(node.kind.name(), hierarchy_bits(node.kind.flags()))
                .map_err(GraphError::BuilderError)?;
        }
        self.hierarchy_kinds = hierarchy_kinds;
        let h = u64::try_from(hierarchy.len()).map_err(|_| self.limit_error())?;
        if h > u64::from(u32::MAX) {
            return Err(self.limit_error());
        }
        let d = match scope {
            ReachabilityScopeContract::Global => 1,
            ReachabilityScopeContract::Domains(domains) => {
                u32::try_from(domains.len()).map_err(|_| self.limit_error())?
            }
        };
        if d == 0 {
            return Err(GraphError::BuilderError(
                "explicit reachability scope declares no domains".into(),
            ));
        }
        self.add_rows(
            "identity/hierarchy.bin",
            h,
            size_of::<PackedHierarchyNode>() as u64,
        )?;
        self.add_rows("identity/logical_plane_ordinals.bin", h, 8)?;
        self.add_rows("identity/switch_tier_ordinals.bin", h, 8)?;
        self.add_rows(
            "identity/switch_tier_roles.bin",
            switch_tiers.len() as u64,
            1,
        )?;
        self.add_bytes("identity/switch_tier_names.txt", 0)?;
        for (_, name) in &switch_tiers {
            self.text("identity/switch_tier_names.txt", name)?;
        }
        self.add_rows("identity/containment_offsets.bin", h + 1, 8)?;
        self.add_rows("identity/reachability_offsets.bin", u64::from(d) + 1, 8)?;
        self.add_bytes(
            "identity/reachability_header.bin",
            size_of::<PackedReachabilityHeader>() as u64,
        )?;
        for node in &hierarchy {
            self.text("identity/hierarchy_labels.txt", &node.label)?;
        }
        self.hierarchy_nodes = Some(h);
        self.domains = d;
        Ok(())
    }

    fn add_vertex(&mut self, _id: VertexId, attrs: VertexAttrs) -> Result<()> {
        if self.vertices_complete
            || self.hierarchy_nodes.is_none()
            || self.vertices >= self.metadata.num_vertices
        {
            return Err(GraphError::BuilderError(
                "scratch planner vertex order/cardinality disagrees with lowering plan".into(),
            ));
        }
        self.vertex_kinds
            .intern(attrs.kind.name(), vertex_bits(attrs.kind.flags()))
            .map_err(GraphError::BuilderError)?;
        self.text("vertices/paths.txt", &attrs.path)?;
        self.vertices += 1; // bounded by the checked u32 cardinality
        Ok(())
    }

    fn add_forwarding_edge(
        &mut self,
        _id: EdgeId,
        _a: VertexId,
        _b: VertexId,
        _owner: crate::HierarchyNodeId,
    ) -> Result<()> {
        self.edge()
    }

    fn add_internal_link(
        &mut self,
        _a: VertexId,
        _b: VertexId,
        _owner: crate::HierarchyNodeId,
        identity: &str,
    ) -> Result<()> {
        self.edge()?;
        self.text("edges/logical_names.txt", identity)
    }

    fn add_edge(
        &mut self,
        _id: EdgeId,
        _a: VertexId,
        _b: VertexId,
        attrs: EdgeAttrs,
    ) -> Result<()> {
        self.cable_edge()?;
        let name = attrs
            .cable_name
            .as_deref()
            .ok_or(GraphError::MissingEvidence {
                evidence: "canonical cable identity",
                format_version: crate::identity::CURRENT_GRAPH_FORMAT_VERSION,
            })?;
        self.cable_text(name, attrs.segment_cable_names.iter().map(String::as_str))
    }

    fn add_edge_batch(
        &mut self,
        cable: EdgeCableEvidence<'_>,
        rows: &mut dyn Iterator<Item = EdgeBatchRow>,
    ) -> Result<()> {
        if rows.next().is_none() {
            return Ok(());
        }
        self.cable_edge()?;
        self.cable_text(cable.cable_name, cable.segment_cable_names.iter().copied())?;
        for _ in rows {
            self.cable_edge()?;
        }
        Ok(())
    }

    fn vertices_complete(&mut self) -> Result<()> {
        if self.vertices_complete
            || self.hierarchy_nodes.is_none()
            || self.vertices != self.metadata.num_vertices
        {
            return Err(GraphError::BuilderError(
                "scratch planner incomplete vertex lowering".into(),
            ));
        }
        self.vertices_complete = true;
        Ok(())
    }

    fn finish(&mut self) -> Result<GraphMetadata> {
        if self.finished || !self.vertices_complete || self.edges != self.metadata.estimated_edges {
            return Err(GraphError::BuilderError(
                "scratch planner incomplete edge lowering or repeated finish".into(),
            ));
        }
        let metadata = GraphMetadata {
            version: crate::identity::CURRENT_GRAPH_FORMAT_VERSION,
            id_derivation_version: crate::ids::GRAPH_ID_DERIVATION_VERSION,
            physical_id_derivation_version: crate::physical::PHYSICAL_ID_DERIVATION_VERSION,
            name: self.metadata.name.clone(),
            num_vertices: self.vertices,
            num_edges: self.edges,
            num_directed_edges: self.edges * 2,
            hierarchy_nodes: self
                .hierarchy_nodes
                .expect("checked before vertices_complete"),
            reachability_domains: self.domains,
            num_cables: self.exact_cables,
        };
        let mut writer = CountWriter {
            bytes: 0,
            max: self
                .max_bytes
                .map(|max| {
                    max.checked_sub(self.bytes)
                        .ok_or_else(|| self.limit_error())
                })
                .transpose()?,
        };
        serde_json::to_writer_pretty(&mut writer, &metadata).map_err(|_| self.limit_error())?;
        self.add_bytes("meta.json", writer.bytes)?;
        let kinds = crate::kinds::encode_registry(
            self.vertex_kinds.entries(),
            self.hierarchy_kinds.entries(),
        );
        self.add_bytes(KIND_REGISTRY_FILE, kinds.len() as u64)?;
        self.finished = true;
        Ok(metadata)
    }
}

struct CountWriter {
    bytes: u64,
    max: Option<u64>,
}
impl Write for CountWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.bytes = u64::try_from(bytes.len())
            .ok()
            .and_then(|len| self.bytes.checked_add(len))
            .filter(|total| self.max.is_none_or(|max| *total <= max))
            .ok_or_else(|| io::Error::other(GraphScratchLimit))?;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        builder::{ExactRowPlan, GraphBuilder},
        HierarchyKind, HierarchyNodeId, NodeType, ReachabilityDomain,
    };
    use std::{fs, path::Path};

    fn metadata() -> TopologyMetadata {
        TopologyMetadata {
            name: "quoted \"name\"\nwith unicode λ".into(),
            num_vertices: 2,
            estimated_edges: 3,
        }
    }

    fn vertex_paths() -> [String; 2] {
        ["port-α".repeat(64), "port-β".repeat(64)]
    }

    fn vertices() -> [VertexId; 2] {
        vertex_paths().map(|path| VertexId::from_path(&path))
    }

    fn stream(sink: &mut dyn EdgeSink, scope: ReachabilityScopeContract) -> Result<()> {
        let owner = HierarchyNodeId::from_stable_name("owner");
        sink.set_typed_identity(
            vec![HierarchyNodeSpec::new(
                owner,
                None,
                HierarchyKind::Compute,
                0,
                0,
                "owner-λ".repeat(32),
            )],
            scope,
        )?;
        let [a, b] = vertices();
        for (id, path) in [a, b].into_iter().zip(vertex_paths()) {
            sink.add_vertex(
                id,
                VertexAttrs::new(NodeType::ComputeNic, path).with_parent_id(owner),
            )?;
        }
        sink.vertices_complete()?;
        let cable = "shared-logical-λ".repeat(32);
        let segments = ["physical-a-λ".repeat(32), "physical-b-λ".repeat(32)];
        sink.add_edge(
            EdgeId::from_vertices(a, b, 0),
            a,
            b,
            EdgeAttrs::new(&cable, 0, 100).with_segment_cable_names(segments.clone()),
        )?;
        let segments = [segments[0].as_str(), segments[1].as_str()];
        sink.add_edge_batch(
            EdgeCableEvidence::new(&cable, &segments),
            &mut (1..3).map(|strand| {
                EdgeBatchRow::new(EdgeId::from_vertices(a, b, strand), a, b, strand, 100)
            }),
        )
    }

    fn files(root: &Path, dir: &Path, out: &mut BTreeMap<String, u64>) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_dir() {
                files(root, &entry.path(), out);
            } else {
                out.insert(
                    entry
                        .path()
                        .strip_prefix(root)
                        .unwrap()
                        .to_str()
                        .unwrap()
                        .into(),
                    entry.metadata().unwrap().len(),
                );
            }
        }
    }

    #[test]
    fn scratch_plan_covers_real_writer_files_and_spill_overlap() {
        let [a, b] = vertices();
        for scope in [
            ReachabilityScopeContract::Global,
            ReachabilityScopeContract::Domains(vec![
                ReachabilityDomain::new(vec![a]),
                ReachabilityDomain::new(vec![b]),
            ]),
        ] {
            let scratch = tempfile::tempdir().unwrap();
            let mut plan = GraphScratchPlanner::new(metadata(), 3, u64::MAX).unwrap();
            stream(&mut plan, scope.clone()).unwrap();
            let expected_metadata = plan.finish().unwrap();
            let mut builder = GraphBuilder::new_with_limits(
                scratch.path(),
                metadata(),
                2, // force a sorted spill chunk for each real edge
                ExactRowPlan {
                    vertices: Some(2),
                    edges: Some(3),
                    cables: Some(3),
                },
            )
            .unwrap();
            stream(&mut builder, scope).unwrap();
            let mut before = BTreeMap::new();
            files(scratch.path(), scratch.path(), &mut before);
            let spill_bytes: u64 = before
                .iter()
                .filter(|(path, _)| path.starts_with("topology/edge-chunks.tmp/"))
                .map(|(_, bytes)| bytes)
                .sum();
            assert_eq!(spill_bytes, 3 * 2 * EDGE_RECORD_BYTES as u64);
            assert_eq!(spill_bytes, plan.files["topology/edge-chunks.tmp/*"]);
            let actual_metadata = builder.finish().unwrap();
            assert_eq!(
                serde_json::to_value(actual_metadata).unwrap(),
                serde_json::to_value(expected_metadata).unwrap(),
            );
            let mut final_files = BTreeMap::new();
            files(scratch.path(), scratch.path(), &mut final_files);
            assert_eq!(
                fs::read_to_string(scratch.path().join("edges/cable_names.txt")).unwrap(),
                format!(
                    "{}\n{}\n{}\n",
                    "shared-logical-λ".repeat(32),
                    "physical-a-λ".repeat(32),
                    "physical-b-λ".repeat(32)
                ),
            );
            assert_eq!(
                fs::read(scratch.path().join("edges/cable_public_flags.bin")).unwrap(),
                [0, 1, 1],
            );
            // Repeated owned and batch registrations preserve three real
            // identities; the planner intentionally charges both text writes.
            assert_eq!(
                plan.files["edges/cable_names.txt"],
                2 * final_files["edges/cable_names.txt"]
            );
            for (path, bytes) in &final_files {
                let capacity = plan
                    .files
                    .get(path.as_str())
                    .unwrap_or_else(|| panic!("writer file is absent from scratch plan: {path}"));
                assert!(bytes <= capacity, "{path}: {bytes} exceeds {capacity}");
            }
            assert_eq!(final_files.len() + 1, plan.files.len());
            assert!(
                final_files.values().sum::<u64>() + spill_bytes <= plan.required_bytes().unwrap()
            );
        }
    }

    #[test]
    fn scratch_plan_rejects_exact_byte_boundary_without_creating_files() {
        let scratch = tempfile::tempdir().unwrap();
        let mut plan = GraphScratchPlanner::new(metadata(), 3, u64::MAX).unwrap();
        stream(&mut plan, ReachabilityScopeContract::Global).unwrap();
        plan.finish().unwrap();
        let required = plan.required_bytes().unwrap();
        let mut exact = GraphScratchPlanner::new(metadata(), 3, required).unwrap();
        stream(&mut exact, ReachabilityScopeContract::Global).unwrap();
        exact.finish().unwrap();
        assert_eq!(exact.required_bytes(), Some(required));
        let mut short = GraphScratchPlanner::new(metadata(), 3, required - 1).unwrap();
        stream(&mut short, ReachabilityScopeContract::Global).unwrap();
        assert!(short.finish().is_err());
        assert!(short.limit_exceeded());
        assert_eq!(short.required_bytes(), None);
        assert_eq!(fs::read_dir(scratch.path()).unwrap().count(), 0);
    }

    #[test]
    fn scratch_plan_checked_arithmetic_rejects_overflow_and_dense_count_excess() {
        let mut plan = GraphScratchPlanner::new(metadata(), 1, u64::MAX).unwrap();
        let before = plan.bytes;
        assert!(plan.add_rows("overflow", u64::MAX, 2).is_err());
        assert!(plan.limit_exceeded());
        assert_eq!(plan.bytes, before);
        assert!(GraphScratchPlanner::new(
            TopologyMetadata {
                num_vertices: u64::MAX,
                ..metadata()
            },
            1,
            u64::MAX,
        )
        .is_err());
        let mut writer = CountWriter {
            bytes: u64::MAX,
            max: Some(u64::MAX),
        };
        assert!(writer.write(&[0]).is_err());
        assert_eq!(writer.bytes, u64::MAX);
    }

    #[test]
    fn optional_scratch_budget_keeps_actual_capacity_and_overflow_checks() {
        assert!(GraphScratchPlanner::new_with_optional_budget(metadata(), 3, Some(1)).is_err());
        let mut plan = GraphScratchPlanner::new_with_optional_budget(metadata(), 3, None).unwrap();
        stream(&mut plan, ReachabilityScopeContract::Global).unwrap();
        plan.finish().unwrap();
        let required = plan.required_bytes().unwrap();
        assert!(required > 1);
        let mut enforced = GraphScratchPlanner::new(metadata(), 3, required).unwrap();
        stream(&mut enforced, ReachabilityScopeContract::Global).unwrap();
        enforced.finish().unwrap();
        assert_eq!(enforced.required_bytes(), Some(required));
        assert_eq!(enforced.files, plan.files);
        let mut overflow =
            GraphScratchPlanner::new_with_optional_budget(metadata(), 3, None).unwrap();
        let before = overflow.bytes;
        assert!(overflow.add_rows("overflow", u64::MAX, 2).is_err());
        assert!(overflow.limit_exceeded());
        assert_eq!(overflow.bytes, before);
        let mut writer = CountWriter {
            bytes: u64::MAX,
            max: None,
        };
        assert!(writer.write(&[0]).is_err());
        assert_eq!(writer.bytes, u64::MAX);
    }
}
