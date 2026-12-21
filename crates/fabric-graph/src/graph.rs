//! Main graph interface for fabric topology queries.

use std::path::{Path, PathBuf};

use roaring::RoaringBitmap;

use crate::artifact_snapshot::GraphArtifactSnapshot;
use crate::builder::GraphMetadata;
use crate::connector_profiles::{
    ConnectorProfileEvidence, CONNECTOR_PROFILE_EVIDENCE_FILES, CONNECTOR_PROFILE_HEADER_FILE,
};
use crate::csr::CsrView;
use crate::error::{GraphError, Result};
use crate::format::{load_metadata_snapshot, EdgeData, IdMap, VertexData};
use crate::identity::{
    HierarchyKind, HierarchyNodeId, PackedHierarchyNode, ReachabilityScopeView, TypedIdentityIndex,
};
use crate::ids::{EdgeId, VertexId};
use crate::kinds::{check_first_use, KindAxis, KindRegistry};
use crate::physical::{CableId, PHYSICAL_ID_DERIVATION_VERSION};
use crate::physical_index::PhysicalIndex;
use crate::types::{EdgeAttrs, EdgeAttrsRef, NodeType, Tier};

/// Memory-mapped fabric graph with efficient traversal.
pub struct FabricGraph {
    columns: GraphColumns,
    edge_id_map: IdMap<EdgeId>,
}

impl std::ops::Deref for FabricGraph {
    type Target = GraphColumns;

    fn deref(&self) -> &Self::Target {
        &self.columns
    }
}

impl AsRef<GraphColumns> for FabricGraph {
    fn as_ref(&self) -> &GraphColumns {
        &self.columns
    }
}

/// Admitted read-only columns from one retained graph artifact.
/// A historical trace borrows vertex and edge rows directly and needs no
/// global query ID indexes.
pub struct GraphColumns {
    /// Root directory containing the exact persisted GraphIR artifacts.
    artifact_dir: PathBuf,
    /// Stable handles for the exact files consumed by this graph instance.
    artifact_snapshot: GraphArtifactSnapshot,
    /// Graph metadata
    metadata: GraphMetadata,
    /// Vertex data
    vertices: VertexData,
    /// Edge data
    edges: EdgeData,
    /// Forward CSR (outgoing edges, but bidirectional so same as neighbors)
    forward: CsrView,
    /// Vertex ID to index mapping
    vertex_id_map: Option<IdMap<VertexId>>,
    /// Physical fiber index (Strand → Connector → Cable → Bundle)
    physical: Option<PhysicalIndex>,
    /// Typed structural identity and reachability evidence.
    identity: Option<TypedIdentityIndex>,
    /// Checked connector active-pair profile evidence, when lowered.
    connector_profiles: Option<ConnectorProfileEvidence>,
    /// Checked `identity/kinds.json`: what each kind byte means (RT-ARCH-779).
    kinds: KindRegistry,
}

fn validate_core_tables(
    metadata: &GraphMetadata,
    vertices: &VertexData,
    edges: &EdgeData,
    vertex_id_map: &IdMap<VertexId>,
    kinds: &KindRegistry,
) -> Result<()> {
    let expected_vertices = usize::try_from(metadata.num_vertices).map_err(|_| {
        crate::error::GraphError::InvalidFormat(
            "metadata vertex cardinality does not fit this platform".into(),
        )
    })?;
    let expected_edges = usize::try_from(metadata.num_edges).map_err(|_| {
        crate::error::GraphError::InvalidFormat(
            "metadata edge cardinality does not fit this platform".into(),
        )
    })?;
    for (table, actual) in [
        ("vertex IDs", vertices.ids.len()),
        ("vertex paths", vertices.paths.len()),
        ("vertex kinds", vertices.kinds.len()),
    ] {
        if actual != expected_vertices {
            return Err(crate::error::GraphError::InvalidFormat(format!(
                "{table} cardinality {actual} does not equal metadata vertex cardinality {expected_vertices}"
            )));
        }
    }
    for (table, actual) in [
        ("edge IDs", edges.ids.len()),
        ("edge endpoints", edges.endpoints.len()),
        ("edge relations", edges.relations_len()),
    ] {
        if actual != expected_edges {
            return Err(crate::error::GraphError::InvalidFormat(format!(
                "{table} cardinality {actual} does not equal metadata edge cardinality {expected_edges}"
            )));
        }
    }
    // Every stable vertex ID is the one its persisted path derives, so a
    // path lookup through the ID map cannot land on another row.
    use rayon::prelude::*;
    if let Some(index) = vertices
        .ids
        .as_slice()
        .par_iter()
        .zip(vertices.paths.par_iter())
        .position_first(|(&id, path)| VertexId::from_path(path).raw() != id)
    {
        let path = &vertices.paths[index];
        return Err(GraphError::PhysicalIdentityMismatch {
            kind: crate::error::PhysicalIdentityKind::Vertex,
            name: path.clone(),
            expected: VertexId::from_path(path).raw(),
            actual: vertices.ids.as_slice()[index],
        });
    }
    check_first_use(
        KindAxis::Vertex,
        vertices.kinds.as_slice().iter().copied(),
        kinds.vertex_len(),
    )?;
    for index in 0..expected_edges {
        let [left, right] = edges.endpoints.as_slice()[index];
        if vertex_id_map.get(VertexId::from_raw(left)).is_none()
            || vertex_id_map.get(VertexId::from_raw(right)).is_none()
        {
            return Err(crate::error::GraphError::InvalidFormat(format!(
                "edge {index} contains an unknown vertex endpoint"
            )));
        }
    }
    Ok(())
}

thread_local! {
    static OPENS: std::cell::RefCell<std::collections::BTreeMap<std::ffi::OsString, usize>> =
        const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
}

/// How many times the calling thread has opened a graph directory named `name` (its last path
/// component). A command opens the graph it lowered once and passes the handle on
/// (RT-ARCH-760); a guard reads this before and after.
pub fn opens_started(name: &str) -> usize {
    OPENS.with(|opens| {
        opens
            .borrow()
            .get(std::ffi::OsStr::new(name))
            .copied()
            .unwrap_or(0)
    })
}

static GRAPH_OPENS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Process-wide count of actual GraphIR opening attempts.
pub fn graph_opens_in_process() -> usize {
    GRAPH_OPENS.load(std::sync::atomic::Ordering::Relaxed)
}

impl FabricGraph {
    /// Open a fabric graph from disk.
    pub fn open(dir: impl AsRef<Path>) -> Result<Self> {
        GRAPH_OPENS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = dir.as_ref();
        if let Some(name) = dir.file_name() {
            OPENS.with(|opens| *opens.borrow_mut().entry(name.to_owned()).or_default() += 1);
        }

        let (columns, edge_id_map) = GraphColumns::admit(dir, true)?;
        Ok(Self {
            columns,
            edge_id_map: edge_id_map.expect("requested edge lookup index"),
        })
    }

    /// Number of vertices.
    pub fn num_vertices(&self) -> u64 {
        self.columns.num_vertices()
    }

    /// Get a vertex by internal index.
    pub fn vertex(&self, idx: u32) -> Option<VertexRef<'_>> {
        self.columns.vertex(idx)
    }

    /// Get neighbors of a vertex in persisted CSR order.
    pub fn neighbors(&self, idx: u32) -> &[u32] {
        self.columns.neighbors(idx)
    }

    /// Exact ordered switch-tier table.
    pub fn switch_tiers(&self) -> Result<Vec<crate::identity::SwitchTierRef<'_>>> {
        self.columns.switch_tiers()
    }

    /// Look up an edge by its stable ID.
    pub fn edge_by_id(&self, id: EdgeId) -> Option<EdgeRef<'_>> {
        self.edge(self.edge_id_map.get(id)?)
    }

    /// Create a failure set from a list of failed edge IDs.
    pub fn fail_edges(&self, ids: impl IntoIterator<Item = EdgeId>) -> FailureSet {
        let edges: RoaringBitmap = ids
            .into_iter()
            .filter_map(|id| self.edge_id_map.get(id))
            .collect();
        FailureSet {
            edges,
            vertices: RoaringBitmap::new(),
        }
    }
}

impl AsRef<GraphColumns> for GraphColumns {
    fn as_ref(&self) -> &GraphColumns {
        self
    }
}

impl GraphColumns {
    /// Admit the original columns for a trace of a historical companion.
    /// Callers must still verify their seal and lowering receipt against
    /// these exact retained files before using the returned evidence.
    pub fn admit_trace_artifact(dir: &Path) -> Result<Self> {
        Self::admit(dir, false).map(|(columns, _)| columns)
    }

    fn admit(dir: &Path, retain_id_maps: bool) -> Result<(Self, Option<IdMap<EdgeId>>)> {
        let artifact_snapshot = GraphArtifactSnapshot::capture(dir)?;
        let metadata = load_metadata_snapshot(&artifact_snapshot)?;
        crate::format::admit_graph_format_version(metadata.version)
            .map_err(crate::error::GraphError::InvalidFormat)?;
        fabric_model::format_id::admit_format(
            "graph ID derivation",
            &metadata.id_derivation_version.to_string(),
            &crate::ids::GRAPH_ID_DERIVATION_VERSION.to_string(),
        )
        .map_err(crate::error::GraphError::InvalidFormat)?;
        let profile_files_present = CONNECTOR_PROFILE_EVIDENCE_FILES
            .iter()
            .filter(|relative| artifact_snapshot.contains_file(relative))
            .count();
        if profile_files_present != 0
            && profile_files_present != CONNECTOR_PROFILE_EVIDENCE_FILES.len()
        {
            return Err(crate::error::GraphError::InvalidFormat(format!(
                "connector profile evidence is incomplete: {profile_files_present} of {} files",
                CONNECTOR_PROFILE_EVIDENCE_FILES.len()
            )));
        }
        fabric_model::format_id::admit_format(
            "physical ID derivation",
            &metadata.physical_id_derivation_version.to_string(),
            &PHYSICAL_ID_DERIVATION_VERSION.to_string(),
        )
        .map_err(crate::error::GraphError::InvalidFormat)?;
        if metadata.hierarchy_nodes == 0 {
            return Err(crate::error::GraphError::MissingEvidence {
                evidence: "typed hierarchy and reachability scope",
                format_version: metadata.version,
            });
        }
        // RT-ARCH-779: no current format binds the retired hierarchy/ index;
        // a present one is unbound evidence, rejected before it is read.
        if artifact_snapshot.contains_directory(Path::new("hierarchy")) {
            return Err(GraphError::UnboundEvidence {
                evidence: "hierarchy index",
                format_version: metadata.version,
            });
        }
        let kinds = KindRegistry::open_snapshot(&artifact_snapshot)?;
        let vertices = VertexData::open_snapshot(&artifact_snapshot, Path::new("vertices"))?;
        let edges =
            EdgeData::open_snapshot(&artifact_snapshot, Path::new("edges"), retain_id_maps)?;
        let forward = CsrView::open_snapshot(&artifact_snapshot, Path::new("topology"), "forward")?;
        // RT-ARCH-779: both ID maps derive from the ids.bin tables; a
        // repeated stable ID is rejected naming both rows.
        let vertex_id_map = IdMap::<VertexId>::from_ids(vertices.ids.as_slice())?;
        let edge_id_map =
            retain_id_maps.then_some(IdMap::<EdgeId>::from_ids(edges.ids.as_slice())?);
        validate_core_tables(&metadata, &vertices, &edges, &vertex_id_map, &kinds)?;
        forward.validate_against_graph(&metadata, &vertices, &edges)?;
        if metadata.num_cables != edges.cable_count() as u64 {
            return Err(crate::error::GraphError::InvalidFormat(format!(
                "metadata cable cardinality {} does not equal cable registry cardinality {}",
                metadata.num_cables,
                edges.cable_count()
            )));
        }

        let physical_dir = Path::new("physical");
        if artifact_snapshot.contains_directory(physical_dir) {
            // Parse first so malformed rows keep their exact layout error.
            PhysicalIndex::open_snapshot(&artifact_snapshot, physical_dir)?;
            // RT-ARCH-368: no current format binds a physical index to its
            // lower witness and no production producer writes one, so a
            // present index is unbound evidence: reject, never read.
            return Err(GraphError::UnboundEvidence {
                evidence: "physical cable index",
                format_version: metadata.version,
            });
        }
        let physical = None;
        let identity = Some(TypedIdentityIndex::open_snapshot(
            &artifact_snapshot,
            Path::new("identity"),
            &vertices,
            &metadata,
            &kinds,
        )?);

        let connector_profiles = if artifact_snapshot.contains_file(CONNECTOR_PROFILE_HEADER_FILE) {
            Some(ConnectorProfileEvidence::open_snapshot(
                &artifact_snapshot,
                &vertex_id_map,
            )?)
        } else {
            None
        };

        artifact_snapshot.verify_files_unchanged()?;

        let mut graph = Self {
            artifact_dir: dir.to_path_buf(),
            artifact_snapshot,
            metadata,
            vertices,
            edges,
            forward,
            vertex_id_map: Some(vertex_id_map),
            physical,
            identity,
            connector_profiles,
            kinds,
        };
        graph.validate_relations()?;
        if !retain_id_maps {
            graph.vertex_id_map = None;
        }
        Ok((graph, edge_id_map))
    }

    fn validate_relations(&self) -> Result<()> {
        for edge in self.edges() {
            let relation = edge.relation_ref();
            if relation == crate::EdgeRelationRef::PhysicalCable {
                let (a, b) = edge.endpoints().expect("validated edge endpoints");
                if a.is_forwarding_hub() || b.is_forwarding_hub() {
                    return Err(crate::GraphError::InvalidFormat(
                        "physical cable edge cannot attach to an internal forwarding hub".into(),
                    ));
                }
            }
            if let crate::EdgeRelationRef::InternalLink { owner, identity } = relation {
                let (a, b) = edge.endpoints().expect("validated endpoints");
                // An internal link joins two distinct terminals inside its owner's
                // subtree, whatever the owner is: a rack, a computer, a board or a
                // package (RT-ARCH-799). Which devices may be joined and by what
                // protocol is a producer rule, checked where the link is authored.
                self.hierarchy_node(owner)?.ok_or_else(|| {
                    GraphError::InvalidFormat("internal link has unknown owner".into())
                })?;
                let within = |vertex: VertexRef<'_>| -> Result<bool> {
                    let mut node = Some(vertex.parent_device()?);
                    while let Some(at) = node {
                        if at.id() == owner {
                            return Ok(true);
                        }
                        node = at.parent();
                    }
                    Ok(false)
                };
                if a.index() == b.index()
                    || !within(a)?
                    || !within(b)?
                    || edge.id() != EdgeId::from_logical_link(identity)
                {
                    return Err(GraphError::InvalidFormat(
                        "internal link must retain exact identity and join two distinct terminals inside its owner"
                            .into(),
                    ));
                }
            }
            if let crate::EdgeRelationRef::InternalForwarding { owner } = relation {
                let (a, b) = edge.endpoints().ok_or_else(|| {
                    crate::GraphError::InvalidFormat("logical edge has missing endpoints".into())
                })?;
                let node = self.hierarchy_node(owner)?.ok_or_else(|| {
                    crate::GraphError::InvalidFormat("logical edge has unknown owner".into())
                })?;
                // Capabilities, not kind names, decide forwarding (RT-ARCH-779).
                let detail = if a.parent_device()?.id() != owner || b.parent_device()?.id() != owner
                {
                    Some("an endpoint is not owned by the forwarding owner".to_string())
                } else if a.is_forwarding_hub() == b.is_forwarding_hub() {
                    Some("exactly one endpoint must be a forwarding_hub vertex".to_string())
                } else if !node.is_forwarding_owner() {
                    Some(format!(
                        "owner kind {} lacks forwarding_owner",
                        node.kind_name()
                    ))
                } else {
                    None
                };
                if let Some(detail) = detail {
                    return Err(crate::GraphError::InvalidFormat(format!(
                        "logical forwarding must connect one hub to a same-owner port: {detail}"
                    )));
                }
            }
        }
        Ok(())
    }

    /// Root directory containing this graph's persisted artifacts.
    ///
    /// The path is retained exactly as supplied to [`FabricGraph::open`].
    /// Consumers that bind certificates to GraphIR should use relative
    /// artifact names so moving an intact graph directory preserves identity.
    pub fn artifact_dir(&self) -> &Path {
        &self.artifact_dir
    }

    /// Exact retained artifacts consumed while opening this graph.
    pub fn artifact_snapshot(&self) -> &GraphArtifactSnapshot {
        &self.artifact_snapshot
    }

    /// Fail if any retained file identity changed after this graph was opened.
    ///
    /// Memory maps observe same-inode writes, so trust-boundary consumers use
    /// this before and after semantic reads; retained handles alone only guard
    /// against path replacement.
    pub fn verify_retained_files_unchanged(&self) -> Result<()> {
        self.artifact_snapshot.verify_files_unchanged()?;
        Ok(())
    }

    /// Connector active-pair profile evidence (RT-ARCH-089).
    ///
    /// `None` means this graph carries no lane evidence: it was not lowered
    /// from a checked resolved expansion. Exact lane-count
    /// and lane-rate consumers must then report the evidence as unavailable.
    pub fn connector_profile_evidence(&self) -> Option<&ConnectorProfileEvidence> {
        self.connector_profiles.as_ref()
    }

    /// Get graph metadata.
    pub fn metadata(&self) -> &GraphMetadata {
        &self.metadata
    }

    /// Number of vertices.
    pub fn num_vertices(&self) -> u64 {
        self.metadata.num_vertices
    }

    /// Number of undirected edges (strands).
    pub fn num_edges(&self) -> u64 {
        self.metadata.num_edges
    }

    /// Name of the topology.
    pub fn name(&self) -> &str {
        &self.metadata.name
    }

    /// Access the physical fiber index (Strand → Connector → Cable → Bundle).
    /// Returns None if the graph was built without physical information.
    pub fn physical(&self) -> Option<&PhysicalIndex> {
        self.physical.as_ref()
    }

    fn typed_identity(&self, evidence: &'static str) -> Result<&TypedIdentityIndex> {
        self.identity
            .as_ref()
            .ok_or(crate::error::GraphError::MissingEvidence {
                evidence,
                format_version: self.metadata.version,
            })
    }

    /// Exact ordered switch-tier table (RT-ARCH-056).
    ///
    /// A graph without tier identity reports `GraphError::MissingEvidence`;
    /// it is never reinterpreted from port node types or labels. An empty
    /// table means the producer supplied no typed tier identity.
    pub fn switch_tiers(&self) -> Result<Vec<crate::identity::SwitchTierRef<'_>>> {
        let missing = crate::error::GraphError::MissingEvidence {
            evidence: "switch tier identity",
            format_version: self.metadata.version,
        };
        self.typed_identity("switch tier identity")?
            .switch_tier_table()
            .ok_or(missing)
    }

    /// Look up one typed hierarchy node by its stable identity.
    pub fn hierarchy_node(&self, id: HierarchyNodeId) -> Result<Option<HierarchyNodeRef<'_>>> {
        let identity = self.typed_identity("typed hierarchy")?;
        Ok(identity
            .node_index(id)
            .map(|idx| HierarchyNodeRef { graph: self, idx }))
    }

    /// Enumerate the complete retained typed hierarchy, in storage row order.
    pub fn hierarchy_nodes(
        &self,
    ) -> Result<impl ExactSizeIterator<Item = HierarchyNodeRef<'_>> + '_> {
        let count = self.typed_identity("typed hierarchy")?.node_count();
        Ok((0..count).map(|idx| HierarchyNodeRef {
            graph: self,
            idx: idx as u32,
        }))
    }

    /// The typed hierarchy node whose display path is `path`: a device, a board, a part. The
    /// path is the one every vertex path under it begins with. Graphs with no typed hierarchy
    /// have none.
    pub fn hierarchy_node_by_path(&self, path: &str) -> Result<Option<HierarchyNodeRef<'_>>> {
        Ok(self.hierarchy_nodes()?.find(|node| node.label() == path))
    }

    /// Borrow the exact persisted reachability obligation.
    pub fn reachability_scope(&self) -> Result<ReachabilityScopeView<'_>> {
        Ok(self
            .typed_identity("reachability scope")?
            .reachability_scope())
    }

    /// Get all edge IDs as a slice (for impact analysis).
    pub fn edge_ids(&self) -> &[EdgeId] {
        // Convert the raw u64 array to EdgeId slice
        unsafe {
            std::slice::from_raw_parts(
                self.edges.ids.as_slice().as_ptr() as *const EdgeId,
                self.edges.ids.len(),
            )
        }
    }

    // === Vertex lookup ===

    fn vertex_index(&self, id: VertexId) -> Option<u32> {
        match &self.vertex_id_map {
            Some(index) => index.get(id),
            None => self
                .vertices
                .ids
                .as_slice()
                .iter()
                .position(|&stored| stored == id.raw())
                .map(|row| row as u32),
        }
    }

    /// Look up a vertex by its stable ID.
    pub fn vertex_by_id(&self, id: VertexId) -> Option<VertexRef<'_>> {
        let idx = self.vertex_index(id)?;
        Some(VertexRef { graph: self, idx })
    }

    /// Look up a vertex by its path string.
    ///
    /// Open requires the current ID derivation and checks every row's ID
    /// against its path; the stored-path compare refuses a 64-bit collision.
    pub fn vertex_by_path(&self, path: &str) -> Option<VertexRef<'_>> {
        self.vertex_by_id(VertexId::from_path(path))
            .filter(|vertex| self.vertices.paths[vertex.idx as usize] == path)
    }

    /// Get a vertex by internal index.
    pub fn vertex(&self, idx: u32) -> Option<VertexRef<'_>> {
        if (idx as u64) < self.num_vertices() {
            Some(VertexRef { graph: self, idx })
        } else {
            None
        }
    }

    /// Iterate all vertices.
    pub fn vertices(&self) -> impl Iterator<Item = VertexRef<'_>> {
        (0..self.num_vertices().min(u32::MAX as u64) as u32)
            .map(move |idx| VertexRef { graph: self, idx })
    }

    // === Edge lookup ===

    /// Get an edge by internal index.
    pub fn edge(&self, idx: u32) -> Option<EdgeRef<'_>> {
        if (idx as u64) < self.num_edges() {
            Some(EdgeRef { graph: self, idx })
        } else {
            None
        }
    }

    /// Iterate all edges.
    pub fn edges(&self) -> impl Iterator<Item = EdgeRef<'_>> {
        (0..self.num_edges().min(u32::MAX as u64) as u32)
            .map(move |idx| EdgeRef { graph: self, idx })
    }

    // === Traversal ===

    /// Get neighbors of a vertex (both directions, since bidirectional). Every analysis walks
    /// this one adjacency: a device's terminals and the links inside it are edges like cables
    /// (RT-ARCH-799). A path passes through a part only where the part forwards, that is, where
    /// the part owns a forwarding hub its terminals are joined to.
    pub fn neighbors(&self, v: u32) -> &[u32] {
        self.forward.neighbors_of(v)
    }

    /// Get neighbors with edge indices.
    pub fn neighbors_with_edges(&self, v: u32) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.forward.neighbors_with_edges(v)
    }

    /// Get edges of a vertex, yielding (EdgeId, neighbor VertexId).
    /// Returns an empty iterator if the vertex ID is not found.
    pub fn edges_of(&self, id: VertexId) -> impl Iterator<Item = (EdgeId, VertexId)> + '_ {
        let v_idx = self.vertex_index(id);
        let iter = v_idx
            .into_iter()
            .flat_map(move |idx| self.forward.neighbors_with_edges(idx));
        iter.map(move |(neighbor_idx, edge_idx)| {
            let edge_id = self
                .edges
                .id(edge_idx)
                .expect("validated CSR adjacency references an exact edge row");
            let neighbor_id = self
                .vertices
                .id(neighbor_idx)
                .expect("validated CSR adjacency references an exact vertex row");
            (edge_id, neighbor_id)
        })
    }

    /// Degree of a vertex.
    pub fn degree(&self, v: u32) -> usize {
        self.forward.degree(v)
    }

    // === Tier queries ===

    /// Iterate the vertices of one tier, in index order. Membership is
    /// derived per vertex (see [`VertexRef::tier`]), never from index ranges,
    /// so every yielded vertex is a validated row (RT-ARCH-763). O(V).
    pub fn vertices_in_tier(&self, tier: Tier) -> impl Iterator<Item = VertexRef<'_>> {
        self.vertices()
            .filter(move |vertex| vertex.tier() == Some(tier))
    }

    // === Failure modeling ===

    /// Create a failure set from failed cables.
    /// Only the cable's edges are failed — endpoint vertices remain active
    /// (the ports still exist, just the cable between them is cut).
    pub fn fail_cable(&self, cable_id: CableId) -> Result<FailureSet> {
        let mut edges = RoaringBitmap::new();
        // A shared segment fails every route (failure domain) that traverses it.
        let Some(failure_domains) = self.edges.failure_domains(cable_id) else {
            return Err(GraphError::CableNotFound(cable_id.to_string()));
        };

        let ordinals = || {
            failure_domains
                .iter()
                .filter_map(|&domain| self.edges.cable_ordinal_of(CableId::from_raw(domain)))
        };
        if self.edges.has_cable_edge_index() {
            for ordinal in ordinals() {
                edges.extend(self.edges.cable_edge_rows(ordinal).iter().copied());
            }
        } else {
            // Historical scans need only the selected failure domains, not
            // an inverse edge table for every cable in the archive.
            let selected: rustc_hash::FxHashSet<_> = ordinals().collect();
            edges.extend(
                (0..self.edges.len())
                    .map(|edge| edge as u32)
                    .filter(|&edge| {
                        self.edges
                            .cable_ordinal(edge)
                            .is_some_and(|ordinal| selected.contains(&ordinal))
                    }),
            );
        }

        if edges.is_empty() {
            return Err(GraphError::CableNotFound(cable_id.to_string()));
        }

        Ok(FailureSet {
            edges,
            vertices: RoaringBitmap::new(),
        })
    }

    /// Exact cable identities retained by the graph's failure-domain registry.
    pub fn cable_ids(&self) -> Vec<CableId> {
        self.edges.cable_ids()
    }

    /// The canonical public cable names, in registry order.
    pub fn cable_names(&self) -> Vec<String> {
        self.edges.public_cable_names()
    }

    /// Create a failure set from failed cable by name.
    pub fn cable_id_by_name(&self, name: &str) -> Result<CableId> {
        self.edges
            .public_cable_id_by_name(name)
            .ok_or_else(|| GraphError::CableNotFound(name.to_string()))
    }

    /// Create a failure set from a canonical public cable name.
    pub fn fail_cable_by_name(&self, name: &str) -> Result<FailureSet> {
        self.fail_cable(self.cable_id_by_name(name)?)
    }

    /// The hierarchy node at `name` when it is a conductor: a two-port connection module that
    /// sits inside a device (a board trace, a bus bar, a rail, a bond wire). Between devices the
    /// same construct is a public cable; the name of either is a connection (RT-ARCH-799).
    fn conductor_by_name(&self, name: &str) -> Option<HierarchyNodeRef<'_>> {
        self.hierarchy_node_by_path(name)
            .ok()
            .flatten()
            .filter(|node| fabric_model::internal_graph::is_conductor_kind_name(node.kind_name()))
    }

    /// Whether `name` names a connection: a public cable or a conductor inside a device.
    pub fn is_connection_name(&self, name: &str) -> bool {
        self.edges.public_cable_id_by_name(name).is_some() || self.conductor_by_name(name).is_some()
    }

    /// Fail a connection by name. A public cable fails its edges; a conductor inside a device
    /// fails the vertices it owns, which is the same cut: no signal crosses the two-port module.
    pub fn fail_connection_by_name(&self, name: &str) -> Result<FailureSet> {
        if self.edges.public_cable_id_by_name(name).is_some() {
            return self.fail_cable_by_name(name);
        }
        let node = self
            .conductor_by_name(name)
            .ok_or_else(|| GraphError::CableNotFound(name.to_string()))?;
        let vertices: RoaringBitmap = node.owned_vertices().map(|vertex| vertex.index()).collect();
        Ok(FailureSet {
            edges: RoaringBitmap::new(),
            vertices,
        })
    }

    /// Create a failure set from a list of failed vertex IDs.
    pub fn fail_vertices(&self, ids: impl IntoIterator<Item = VertexId>) -> FailureSet {
        let vertices: RoaringBitmap = ids
            .into_iter()
            .filter_map(|id| self.vertex_index(id))
            .collect();
        FailureSet {
            edges: RoaringBitmap::new(),
            vertices,
        }
    }
}

/// Reference to one persisted typed structural hierarchy node.
#[derive(Clone, Copy)]
pub struct HierarchyNodeRef<'a> {
    graph: &'a GraphColumns,
    idx: u32,
}

impl<'a> HierarchyNodeRef<'a> {
    fn entry(self) -> &'a PackedHierarchyNode {
        self.graph
            .identity
            .as_ref()
            .and_then(|identity| identity.node(self.idx))
            .expect("HierarchyNodeRef is created only from a validated typed identity")
    }

    /// Stable hierarchy-node identity.
    pub fn id(self) -> HierarchyNodeId {
        HierarchyNodeId::from_raw(self.entry().id)
    }

    /// Typed structural kind.
    pub fn kind(self) -> HierarchyKind {
        self.graph.kinds.hierarchy(self.entry().kind).kind
    }

    /// Registry name of this node's kind (`identity/kinds.json`).
    pub fn kind_name(self) -> &'a str {
        &self.graph.kinds.hierarchy(self.entry().kind).name
    }

    /// Whether this node is a conductor: a two-port connection module inside a device (a board
    /// trace, a bus), the same construct as a public cable between devices (RT-ARCH-799).
    pub fn is_conductor(self) -> bool {
        fabric_model::internal_graph::is_conductor_kind_name(self.kind_name())
    }

    /// Capability flags of this node's kind (`identity/kinds.json`).
    pub fn kind_flags(self) -> crate::identity::HierarchyKindFlags {
        self.graph.kinds.hierarchy(self.entry().kind).flags
    }

    /// Whether this node's kind may own port and hub vertices.
    pub fn owns_ports(self) -> bool {
        self.kind_flags().owns_ports
    }

    /// Whether this node's kind may own a forwarding hub and its edges.
    pub fn is_forwarding_owner(self) -> bool {
        self.kind_flags().forwarding_owner
    }

    /// Display/debug label. It is not relational evidence.
    pub fn label(self) -> &'a str {
        self.graph
            .identity
            .as_ref()
            .and_then(|identity| identity.label(self.idx))
            .expect("hierarchy labels were validated during open")
    }

    /// Explicit logical Plane ordinal; `None` when the node carries none.
    pub fn logical_plane_ordinal(self) -> Option<u32> {
        self.graph
            .identity
            .as_ref()
            .expect("validated typed hierarchy")
            .logical_plane_ordinal(self.idx)
    }

    /// Exact resolved switch-tier ordinal. `None` for untiered nodes and for
    /// formats before 9 (see [`FabricGraph::switch_tiers`]).
    pub fn switch_tier_ordinal(self) -> Option<u32> {
        self.graph
            .identity
            .as_ref()
            .expect("validated typed hierarchy")
            .switch_tier_ordinal(self.idx)
    }

    /// Canonical order among siblings with the same explicit parent.
    pub fn sibling_order(self) -> u32 {
        self.entry().sibling_order
    }

    /// Canonical pre-order structural traversal ordinal.
    pub fn traversal_order(self) -> u32 {
        self.entry().traversal_order
    }

    /// Explicit typed parent, or `None` when this node is a root.
    pub fn parent(self) -> Option<HierarchyNodeRef<'a>> {
        (self.entry().parent != u32::MAX).then_some(HierarchyNodeRef {
            graph: self.graph,
            idx: self.entry().parent,
        })
    }

    /// Nearest explicit ancestor of `kind`.
    pub fn ancestor_of_kind(self, kind: HierarchyKind) -> Option<HierarchyNodeRef<'a>> {
        let mut current = self.parent();
        while let Some(node) = current {
            if node.kind() == kind {
                return Some(node);
            }
            current = node.parent();
        }
        None
    }

    /// Whether `self` is `node` or one of its ancestors.
    pub fn is_self_or_ancestor_of(self, node: HierarchyNodeRef<'a>) -> bool {
        let mut current = Some(node);
        while let Some(candidate) = current {
            if candidate.idx == self.idx {
                return true;
            }
            current = candidate.parent();
        }
        false
    }

    /// Every vertex this node owns and every vertex its parts own, at any depth: what is lost
    /// when the node fails as a whole.
    pub fn subtree_vertices(self) -> Vec<VertexRef<'a>> {
        let graph = self.graph;
        let count = graph
            .identity
            .as_ref()
            .expect("HierarchyNodeRef requires typed identity")
            .node_count();
        (0..count as u32)
            .map(|idx| HierarchyNodeRef { graph, idx })
            .filter(|node| self.is_self_or_ancestor_of(*node))
            .flat_map(HierarchyNodeRef::owned_vertices)
            .collect()
    }

    /// Exact graph vertices directly contained by this device node.
    pub fn owned_vertices(self) -> impl Iterator<Item = VertexRef<'a>> + 'a {
        let graph = self.graph;
        graph
            .identity
            .as_ref()
            .expect("HierarchyNodeRef requires typed identity")
            .owned_vertices(self.idx)
            .iter()
            .copied()
            .map(move |idx| VertexRef { graph, idx })
    }
}

impl std::fmt::Debug for HierarchyNodeRef<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HierarchyNodeRef")
            .field("id", &self.id())
            .field("kind", &self.kind())
            .field("label", &self.label())
            .finish()
    }
}

/// Reference to a vertex in the graph.
#[derive(Clone, Copy)]
pub struct VertexRef<'a> {
    graph: &'a GraphColumns,
    idx: u32,
}

impl<'a> VertexRef<'a> {
    /// Get the stable vertex ID.
    pub fn id(&self) -> VertexId {
        self.graph
            .vertices
            .id(self.idx)
            .expect("VertexRef is created only for a validated vertex row")
    }

    /// Get the internal index.
    pub fn index(&self) -> u32 {
        self.idx
    }

    /// Get the human-readable path.
    pub fn path(&self) -> &'a str {
        self.graph
            .vertices
            .path(self.idx)
            .expect("VertexRef is created only for a validated vertex path row")
    }

    /// Get the node type.
    pub fn node_type(&self) -> NodeType {
        self.graph.kinds.vertex(self.kind_index()).kind
    }

    /// Registry name of this vertex's kind (`identity/kinds.json`).
    pub fn kind_name(&self) -> &'a str {
        &self.graph.kinds.vertex(self.kind_index()).name
    }

    /// Capability flags of this vertex's kind (`identity/kinds.json`).
    pub fn kind_flags(&self) -> crate::types::VertexKindFlags {
        self.graph.kinds.vertex(self.kind_index()).flags
    }

    /// Whether this vertex is a reachability endpoint (its kind carries
    /// `endpoint`), whatever its kind name.
    pub fn is_endpoint(&self) -> bool {
        self.kind_flags().endpoint
    }

    /// Whether this vertex is an internal forwarding hub (its kind carries
    /// `forwarding_hub`).
    pub fn is_forwarding_hub(&self) -> bool {
        self.kind_flags().forwarding_hub
    }

    fn kind_index(&self) -> u8 {
        *self
            .graph
            .vertices
            .kinds
            .get(self.idx as usize)
            .expect("VertexRef is created only for a validated vertex row")
    }

    /// Tier membership of this vertex, derived from typed facts only
    /// (RT-ARCH-763):
    ///
    /// - `ComputeNic` is [`Tier::Compute`];
    /// - `LeafPort`, `SpinePort` and `CorePort` are their role's tier (open
    ///   guarantees a tiered owner switch of that role);
    /// - a `CrossbarPort` is the role tier of the switch that owns it, and has
    ///   no tier when its owner is a Generic-role or untiered switch, an
    ///   NVSwitch, a GPU or a compute node;
    /// - every other vertex (NVSwitch ports, NVLink and other GenericPorts,
    ///   patch-panel ports, transceivers) has no tier.
    pub fn tier(&self) -> Option<Tier> {
        match self.node_type() {
            NodeType::CrossbarPort => {
                let identity = self.graph.identity.as_ref()?;
                let owner = identity.vertex_parent(self.idx)?;
                let ordinal = identity.switch_tier_ordinal(owner)?;
                identity.switch_tier_role(ordinal)?.tier()
            }
            node_type => node_type.tier(),
        }
    }

    /// Explicit persisted parent device.
    ///
    /// A graph without typed identity returns [`GraphError::MissingEvidence`]
    /// rather than deriving ownership from the display path.
    pub fn parent_device(&self) -> Result<HierarchyNodeRef<'a>> {
        let identity = self.graph.typed_identity("vertex parent device")?;
        let parent = identity.vertex_parent(self.idx).ok_or_else(|| {
            crate::error::GraphError::InvalidFormat(format!(
                "vertex {} has no parent row in validated typed identity",
                self.idx
            ))
        })?;
        Ok(HierarchyNodeRef {
            graph: self.graph,
            idx: parent,
        })
    }

    /// Get neighbors.
    pub fn neighbors(&self) -> impl Iterator<Item = VertexRef<'a>> {
        let graph = self.graph;
        graph
            .neighbors(self.idx)
            .iter()
            .map(move |&n| VertexRef { graph, idx: n })
    }

    /// Get degree.
    pub fn degree(&self) -> usize {
        self.graph.degree(self.idx)
    }
}

impl<'a> std::fmt::Debug for VertexRef<'a> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VertexRef")
            .field("id", &self.id())
            .field("path", &self.path())
            .finish()
    }
}

/// Reference to an edge in the graph.
#[derive(Clone, Copy)]
pub struct EdgeRef<'a> {
    graph: &'a GraphColumns,
    idx: u32,
}

impl<'a> EdgeRef<'a> {
    /// Get the stable edge ID.
    pub fn id(&self) -> EdgeId {
        self.graph
            .edges
            .id(self.idx)
            .expect("EdgeRef is created only for a validated edge row")
    }

    /// Get the internal index.
    pub fn index(&self) -> u32 {
        self.idx
    }

    /// Get the endpoint vertices.
    /// Returns `None` if the endpoint data is missing or the vertex IDs
    /// cannot be resolved (which would indicate graph corruption).
    pub fn endpoints(&self) -> Option<(VertexRef<'a>, VertexRef<'a>)> {
        let (a_id, b_id) = self.graph.edges.endpoints(self.idx)?;
        let a_idx = self.graph.vertex_index(a_id)?;
        let b_idx = self.graph.vertex_index(b_id)?;
        Some((
            VertexRef {
                graph: self.graph,
                idx: a_idx,
            },
            VertexRef {
                graph: self.graph,
                idx: b_idx,
            },
        ))
    }

    /// Persisted relation semantics; never inferred from path spelling.
    pub fn relation(&self) -> crate::EdgeRelation {
        self.graph
            .edges
            .relation(self.idx)
            .expect("validated relation row")
    }

    /// Persisted relation kind, without decoding its payload.
    pub fn relation_kind(&self) -> crate::EdgeRelationKind {
        self.graph
            .edges
            .relation_kind(self.idx)
            .expect("validated relation row")
    }

    /// Persisted relation, borrowing an internal link's identity.
    pub fn relation_ref(&self) -> crate::EdgeRelationRef<'a> {
        self.graph
            .edges
            .relation_ref(self.idx)
            .expect("validated relation row")
    }

    /// Exact identity of an internal link; `None` for other relations.
    pub fn internal_link_identity(&self) -> Option<&'a str> {
        match self.relation_ref() {
            crate::EdgeRelationRef::InternalLink { identity, .. } => Some(identity),
            _ => None,
        }
    }

    /// Physical attributes are absent for logical forwarding.
    pub fn attrs(&self) -> Option<EdgeAttrs> {
        self.graph.edges.attrs(self.idx)
    }

    /// Borrow physical attributes without allocating; logical relations return None.
    pub fn attrs_ref(&self) -> Option<EdgeAttrsRef<'a>> {
        self.graph.edges.attrs_ref(self.idx)
    }

    /// Exact physical cable identity, absent on logical relations.
    pub fn cable_id(&self) -> Option<CableId> {
        self.graph.edges.cable_id(self.idx)
    }

    /// Mechanical length, absent on logical relations.
    pub fn length_nm(&self) -> Option<u64> {
        self.graph.edges.length_nm(self.idx)
    }

    /// Logical forwarding is usable unless its vertices/edge are explicitly failed.
    pub fn is_usable(&self) -> bool {
        self.attrs_ref().is_none_or(|a| a.status.is_usable())
    }
}

impl<'a> std::fmt::Debug for EdgeRef<'a> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.endpoints() {
            Some((a, b)) => f
                .debug_struct("EdgeRef")
                .field("id", &self.id())
                .field("a", &a.path())
                .field("b", &b.path())
                .finish(),
            None => f
                .debug_struct("EdgeRef")
                .field("id", &self.id())
                .field("endpoints", &"<unresolvable>")
                .finish(),
        }
    }
}

/// Set of failed vertices and edges for failure simulation.
#[derive(Clone, Debug, Default)]
pub struct FailureSet {
    /// Failed edge indices
    pub edges: RoaringBitmap,
    /// Failed vertex indices
    pub vertices: RoaringBitmap,
}

impl FailureSet {
    /// Create an empty failure set.
    pub fn new() -> Self {
        Self::default()
    }

    /// Check if a vertex is failed.
    #[inline]
    pub fn is_vertex_failed(&self, idx: u32) -> bool {
        self.vertices.contains(idx)
    }

    /// Check if an edge is failed.
    #[inline]
    pub fn is_edge_failed(&self, idx: u32) -> bool {
        self.edges.contains(idx)
    }

    /// Merge another failure set into this one.
    pub fn merge(&mut self, other: &FailureSet) {
        self.edges |= &other.edges;
        self.vertices |= &other.vertices;
    }

    /// Number of failed vertices.
    pub fn failed_vertex_count(&self) -> u64 {
        self.vertices.len()
    }

    /// Number of failed edges.
    pub fn failed_edge_count(&self) -> u64 {
        self.edges.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builder::{EdgeSink, GraphBuilder, TopologyMetadata};
    use crate::identity::{HierarchyKind, HierarchyNodeId, HierarchyNodeSpec};
    use crate::types::VertexAttrs;
    use crate::ReachabilityScopeContract;
    use tempfile::TempDir;

    fn two_vertex_graph() -> TempDir {
        let dir = TempDir::new().unwrap();
        let owner = HierarchyNodeId::from_stable_name("graph-test-owner");
        let mut builder = GraphBuilder::new(
            dir.path(),
            TopologyMetadata {
                name: "vertex-by-path".into(),
                num_vertices: 2,
                estimated_edges: 0,
            },
        )
        .unwrap();
        builder
            .set_typed_identity(
                vec![HierarchyNodeSpec::new(
                    owner,
                    None,
                    HierarchyKind::Compute,
                    0,
                    0,
                    "graph-test-owner",
                )],
                ReachabilityScopeContract::Global,
            )
            .unwrap();
        for path in ["csr-first", "csr-second"] {
            builder
                .add_vertex(
                    VertexId::from_path(path),
                    VertexAttrs::new(NodeType::ComputeNic, path).with_parent_id(owner),
                )
                .unwrap();
        }
        builder.vertices_complete().unwrap();
        builder.finish().unwrap();
        dir
    }

    /// RT-ARCH-775: a 64-bit vertex ID can collide, so a path lookup returns
    /// a row only when that row stores the requested path.
    #[test]
    fn historical_columns_replay_rows_without_retaining_graph_indexes() {
        let dir = two_vertex_graph();
        let graph = FabricGraph::open(dir.path()).unwrap();
        let columns = GraphColumns::admit_trace_artifact(dir.path()).unwrap();
        assert!(columns.vertex_id_map.is_none());
        assert!(!columns.edges.has_cable_edge_index());
        assert_eq!(columns.num_vertices(), graph.num_vertices());
        for edge in graph.edges() {
            let other = columns.edge(edge.index()).unwrap();
            assert_eq!(other.id(), edge.id());
            let endpoints = |edge: EdgeRef<'_>| {
                let (a, b) = edge.endpoints().unwrap();
                (a.id(), b.id())
            };
            assert_eq!(endpoints(other), endpoints(edge));
        }
    }

    #[test]
    fn vertex_by_path_requires_the_stored_path() {
        let dir = two_vertex_graph();
        let mut graph = FabricGraph::open(dir.path()).unwrap();
        assert_eq!(graph.vertex_by_path("csr-first").map(|v| v.idx), Some(0));
        graph.columns.vertices.paths[0] = "elsewhere".into();
        assert!(graph.vertex_by_path("csr-first").is_none());
        assert_eq!(
            graph
                .vertex_by_id(VertexId::from_path("csr-first"))
                .map(|v| v.idx),
            Some(0)
        );
    }
}
