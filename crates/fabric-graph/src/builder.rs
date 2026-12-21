//! Streaming graph builder for constructing billion-edge graphs.
//!
//! The builder writes directly to disk, never holding the full graph in memory.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{BufReader, BufWriter, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

use memmap2::MmapMut;
use rustc_hash::FxHashMap;

use crate::csr::StreamingCsrBuilder;
use crate::error::{GraphError, PhysicalIdentityKind, Result};
use crate::format::MappedArray;
use crate::identity::{
    validate_canonical_hierarchy_order, HierarchyNodeId, HierarchyNodeSpec, PackedHierarchyNode,
    PackedReachabilityHeader, CURRENT_GRAPH_FORMAT_VERSION,
};
use crate::ids::{EdgeId, VertexId};
use crate::kinds::{hierarchy_bits, vertex_bits, KindAxis, KindInterner, KIND_REGISTRY_FILE};
use crate::physical::{CableId, CableOrdinal, PHYSICAL_ID_DERIVATION_VERSION};
use crate::reachability_scope::ReachabilityScopeContract;
use crate::types::{
    EdgeAttrs, EdgeBatchRow, EdgeCableEvidence, PackedEdgeAttrs, PackedEdgeRelation, VertexAttrs,
};

const DEFAULT_DIRECTED_EDGE_BUFFER_LIMIT: usize = 4 * 1024 * 1024;
const EDGE_RECORD_BYTES: usize = 12;
const NO_INDEX: u32 = u32::MAX;
const DEFAULT_EDGE_ID_RUN_RECORDS: usize = 4 * 1024 * 1024;

mod edge_id_runs;
mod scratch;
pub use scratch::{GraphScratchLimit, GraphScratchPlanner};

fn checked_dense_index_capacity(kind: &str, rows: u64) -> Result<usize> {
    if rows > u64::from(u32::MAX) {
        return Err(GraphError::BuilderError(format!(
            "{kind} capacity hint {rows} exceeds u32 dense-index cardinality"
        )));
    }
    usize::try_from(rows).map_err(|_| {
        GraphError::BuilderError(format!(
            "{kind} capacity hint {rows} exceeds this platform's usize capacity"
        ))
    })
}

struct BuilderTypedIdentity {
    node_id_to_index: FxHashMap<HierarchyNodeId, u32>,
    node_kinds: Vec<crate::identity::HierarchyKindDef>,
    /// First-use hierarchy kind table written to `identity/kinds.json`.
    hierarchy_kinds: KindInterner,
    reachability_scope: ReachabilityScopeContract,
    vertex_parents_writer: BufWriter<File>,
    compute_vertices: Vec<u32>,
    reachability_domain_count: Option<u32>,
}

fn validate_builder_hierarchy_acyclic(parents: &[u32]) -> Result<()> {
    let mut colors = vec![0u8; parents.len()];
    for start in 0..parents.len() {
        let mut current = start;
        let mut chain = Vec::new();
        loop {
            match colors[current] {
                2 => break,
                1 => {
                    return Err(GraphError::BuilderError(format!(
                        "hierarchy parent cycle reaches node {current}"
                    )));
                }
                _ => {
                    colors[current] = 1;
                    chain.push(current);
                    let parent = parents[current];
                    if parent == NO_INDEX {
                        break;
                    }
                    current = parent as usize;
                }
            }
        }
        for node in chain {
            colors[node] = 2;
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct DirectedEdge {
    src: u32,
    dst: u32,
    edge_idx: u32,
}

#[derive(Clone, Copy)]
struct PreparedEdgeCable {
    id: CableId,
    ordinal: CableOrdinal,
}

#[derive(Clone, Copy, Default)]
struct ExactRowPlan {
    vertices: Option<u64>,
    edges: Option<u64>,
    cables: Option<u64>,
}

impl DirectedEdge {
    fn write_to(self, writer: &mut impl Write) -> Result<()> {
        writer.write_all(&self.src.to_le_bytes())?;
        writer.write_all(&self.dst.to_le_bytes())?;
        writer.write_all(&self.edge_idx.to_le_bytes())?;
        Ok(())
    }

    fn read_from(reader: &mut impl Read) -> Result<Option<Self>> {
        let mut buf = [0u8; EDGE_RECORD_BYTES];
        match reader.read_exact(&mut buf) {
            Ok(()) => Ok(Some(Self {
                src: u32::from_le_bytes(buf[0..4].try_into().expect("slice is 4 bytes")),
                dst: u32::from_le_bytes(buf[4..8].try_into().expect("slice is 4 bytes")),
                edge_idx: u32::from_le_bytes(buf[8..12].try_into().expect("slice is 4 bytes")),
            })),
            Err(err) if err.kind() == ErrorKind::UnexpectedEof => Ok(None),
            Err(err) => Err(err.into()),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct MergeItem {
    src: u32,
    dst: u32,
    edge_idx: u32,
    chunk_idx: usize,
}

impl MergeItem {
    fn from_edge(edge: DirectedEdge, chunk_idx: usize) -> Self {
        Self {
            src: edge.src,
            dst: edge.dst,
            edge_idx: edge.edge_idx,
            chunk_idx,
        }
    }
}

struct DirectedEdgeChunkReader {
    reader: BufReader<File>,
}

impl DirectedEdgeChunkReader {
    fn open(path: &Path) -> Result<Self> {
        let len = fs::metadata(path)?.len();
        if len % EDGE_RECORD_BYTES as u64 != 0 {
            return Err(GraphError::InvalidFormat(format!(
                "edge chunk '{}' has invalid length {}",
                path.display(),
                len
            )));
        }

        Ok(Self {
            reader: BufReader::with_capacity(1 << 20, File::open(path)?),
        })
    }

    fn read_next(&mut self) -> Result<Option<DirectedEdge>> {
        DirectedEdge::read_from(&mut self.reader)
    }
}

struct DirectedEdgeBuffer {
    pending: Vec<DirectedEdge>,
    max_in_memory: usize,
    chunk_dir: PathBuf,
    forward_chunks: Vec<PathBuf>,
    next_chunk_id: u64,
}

impl DirectedEdgeBuffer {
    fn new(output_dir: &Path, estimated_edges: u64, max_in_memory: usize) -> Result<Self> {
        let max_in_memory = max_in_memory.max(1);
        let directed_estimate = estimated_edges.checked_mul(2).ok_or_else(|| {
            GraphError::BuilderError(format!(
                "edge capacity hint {estimated_edges} overflows directed-edge cardinality"
            ))
        })?;
        let initial_capacity = usize::try_from(directed_estimate)
            .unwrap_or(usize::MAX)
            .min(max_in_memory);
        let chunk_dir = output_dir.join("topology/edge-chunks.tmp");
        if chunk_dir.exists() {
            fs::remove_dir_all(&chunk_dir)?;
        }

        Ok(Self {
            pending: Vec::with_capacity(initial_capacity),
            max_in_memory,
            chunk_dir,
            forward_chunks: Vec::new(),
            next_chunk_id: 0,
        })
    }

    fn push_bidirectional(&mut self, src: u32, dst: u32, edge_idx: u32) -> Result<()> {
        self.pending.push(DirectedEdge { src, dst, edge_idx });
        self.pending.push(DirectedEdge {
            src: dst,
            dst: src,
            edge_idx,
        });

        if self.pending.len() >= self.max_in_memory {
            self.flush_chunk()?;
        }

        Ok(())
    }

    fn has_spilled(&self) -> bool {
        !self.forward_chunks.is_empty()
    }

    fn flush_chunk(&mut self) -> Result<()> {
        if self.pending.is_empty() {
            return Ok(());
        }

        fs::create_dir_all(&self.chunk_dir)?;

        let chunk_id = self.next_chunk_id;
        self.next_chunk_id += 1;

        let forward_path = self.chunk_dir.join(format!("forward-{chunk_id:020}.bin"));

        self.pending
            .sort_unstable_by_key(|edge| (edge.src, edge.dst, edge.edge_idx));
        write_edge_chunk(&forward_path, &self.pending)?;

        self.pending.clear();
        self.forward_chunks.push(forward_path);

        Ok(())
    }

    fn build_csr(&mut self, num_vertices: u32, topology_dir: &Path) -> Result<()> {
        if !self.has_spilled() {
            self.build_csr_in_memory(num_vertices, topology_dir)?;
            return Ok(());
        }

        self.flush_chunk()?;

        // Every edge is buffered in both directions, so the forward CSR is
        // the whole adjacency; GraphIR keeps no reverse copy (RT-ARCH-779).
        let result =
            write_csr_from_chunks(&self.forward_chunks, num_vertices, topology_dir, "forward");

        let cleanup_result = self.cleanup_chunks();
        result?;
        cleanup_result?;
        Ok(())
    }

    fn build_csr_in_memory(&mut self, num_vertices: u32, topology_dir: &Path) -> Result<()> {
        self.pending
            .sort_unstable_by_key(|edge| (edge.src, edge.dst, edge.edge_idx));
        let mut forward = StreamingCsrBuilder::new(num_vertices, topology_dir, "forward")?;
        for edge in &self.pending {
            forward.add_edge(edge.src, edge.dst, edge.edge_idx)?;
        }
        forward.finish()?;

        self.pending.clear();
        Ok(())
    }

    fn cleanup_chunks(&self) -> Result<()> {
        if self.chunk_dir.exists() {
            fs::remove_dir_all(&self.chunk_dir)?;
        }
        Ok(())
    }
}

fn write_edge_chunk(path: &Path, edges: &[DirectedEdge]) -> Result<()> {
    let mut writer = BufWriter::with_capacity(1 << 20, File::create(path)?);
    for &edge in edges {
        edge.write_to(&mut writer)?;
    }
    writer.flush()?;
    Ok(())
}

fn write_csr_from_chunks(
    paths: &[PathBuf],
    num_vertices: u32,
    topology_dir: &Path,
    prefix: &str,
) -> Result<()> {
    let mut readers = paths
        .iter()
        .map(|path| DirectedEdgeChunkReader::open(path))
        .collect::<Result<Vec<_>>>()?;
    let mut heap = BinaryHeap::new();

    for (chunk_idx, reader) in readers.iter_mut().enumerate() {
        if let Some(edge) = reader.read_next()? {
            heap.push(Reverse(MergeItem::from_edge(edge, chunk_idx)));
        }
    }

    let mut csr = StreamingCsrBuilder::new(num_vertices, topology_dir, prefix)?;
    while let Some(Reverse(item)) = heap.pop() {
        csr.add_edge(item.src, item.dst, item.edge_idx)?;
        if let Some(edge) = readers[item.chunk_idx].read_next()? {
            heap.push(Reverse(MergeItem::from_edge(edge, item.chunk_idx)));
        }
    }
    csr.finish()?;

    Ok(())
}

/// Metadata about the topology being generated.
#[derive(Clone, Debug, Default)]
pub struct TopologyMetadata {
    /// Name of the topology
    pub name: String,
    /// Expected number of vertices (hint for pre-allocation)
    pub num_vertices: u64,
    /// Expected number of edges (hint for pre-allocation)
    pub estimated_edges: u64,
}

/// Trait for topology generators (e.g., DSL evaluator).
pub trait TopologyGenerator {
    /// Get metadata about the topology.
    fn metadata(&self) -> TopologyMetadata;

    /// Generate all vertices and edges, streaming to the sink.
    fn generate(&self, sink: &mut dyn EdgeSink) -> Result<()>;
}

/// Trait for receiving generated vertices and edges.
pub trait EdgeSink {
    /// Configure typed hierarchy and reachability evidence before
    /// adding vertices. Sinks that cannot persist the evidence fail closed.
    fn set_typed_identity(
        &mut self,
        _hierarchy: Vec<HierarchyNodeSpec>,
        _reachability_scope: ReachabilityScopeContract,
    ) -> Result<()> {
        Err(GraphError::BuilderError(
            "graph sink does not support typed identity evidence".into(),
        ))
    }

    /// Add a vertex to the graph.
    fn add_vertex(&mut self, id: VertexId, attrs: VertexAttrs) -> Result<()>;

    /// Add an edge (fiber link) to the graph.
    fn add_edge(&mut self, id: EdgeId, a: VertexId, b: VertexId, attrs: EdgeAttrs) -> Result<()>;

    /// Add same-owner logical forwarding with no physical cable or length facts.
    fn add_forwarding_edge(
        &mut self,
        _id: EdgeId,
        _a: VertexId,
        _b: VertexId,
        _owner: HierarchyNodeId,
    ) -> Result<()> {
        Err(GraphError::BuilderError(
            "graph sink does not support logical forwarding".into(),
        ))
    }

    /// Add authored rack-internal logical incidence without mechanical facts.
    fn add_internal_link(
        &mut self,
        _a: VertexId,
        _b: VertexId,
        _owner: HierarchyNodeId,
        _identity: &str,
    ) -> Result<()> {
        Err(GraphError::BuilderError(
            "graph sink does not support logical internal links".into(),
        ))
    }

    /// Add a contiguous batch of edges that share exact cable evidence.
    ///
    /// The default adapter preserves compatibility for sinks that only accept
    /// owned [`EdgeAttrs`]. Scale-oriented sinks should override this method to
    /// validate and register `cable` once and ingest the scalar rows without
    /// cloning cable or segment names per edge.
    fn add_edge_batch(
        &mut self,
        cable: EdgeCableEvidence<'_>,
        rows: &mut dyn Iterator<Item = EdgeBatchRow>,
    ) -> Result<()> {
        for row in rows {
            let attrs = EdgeAttrs {
                cable_id: CableId::from_name(cable.cable_name),
                cable_name: Some(cable.cable_name.to_string()),
                segment_cable_names: cable
                    .segment_cable_names
                    .iter()
                    .map(|name| (*name).to_string())
                    .collect(),
                strand_index: row.strand_index,
                length_nm: row.length_nm,
                status: row.status,
                wavelength_nm: row.wavelength_nm,
                medium: row.medium,
            };
            self.add_edge(row.id, row.a, row.b, attrs)?;
        }
        Ok(())
    }

    /// Signal that all vertices have been added (before edges).
    fn vertices_complete(&mut self) -> Result<()>;

    /// Signal that generation is complete.
    fn finish(&mut self) -> Result<GraphMetadata>;
}

/// Metadata about the built graph.
///
/// The meta.json is strict: every field is required and unknown keys
/// (including `tiers` and `tier_ranges`) are rejected. Tier
/// membership is derived per vertex, never stored here (RT-ARCH-763).
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GraphMetadata {
    /// Format version
    pub version: u32,
    /// Version of the stable vertex/edge ID byte derivation.
    pub id_derivation_version: u32,
    /// Version of cable/connector/bundle stable-ID derivation.
    pub physical_id_derivation_version: u32,
    /// Name of the topology
    pub name: String,
    /// Total number of vertices
    pub num_vertices: u64,
    /// Total number of undirected edges
    pub num_edges: u64,
    /// Number of directed edges in CSR (2x for bidirectional)
    pub num_directed_edges: u64,
    /// Number of persisted typed hierarchy nodes.
    pub hierarchy_nodes: u64,
    /// Number of persisted reachability domains.
    pub reachability_domains: u32,
    /// Number of stable cable identity rows.
    pub num_cables: u64,
}

thread_local! {
    static GRAPH_BUILDERS_CREATED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Count of on-disk GraphIR builders the calling thread has created. Each one lowers and writes a
/// whole graph, so a caller that only needs an answer from the model can guard that it asked for
/// none; callers read the difference of two readings (RT-ARCH-760).
pub fn graph_builders_created() -> usize {
    GRAPH_BUILDERS_CREATED.with(|count| count.get())
}

/// Streaming graph builder that writes directly to disk.
pub struct GraphBuilder {
    output_dir: PathBuf,
    metadata: TopologyMetadata,

    // Vertex tracking
    vertex_id_to_idx: FxHashMap<VertexId, u32>,
    vertex_count: u32,

    // Edge tracking. No EdgeId-keyed state is resident during lowering:
    // duplicate ids are rejected by an exact bounded pass at finish, and the
    // readers rebuild the edge index from `edges/ids.bin` (RT-ARCH-064, RT-ARCH-779).
    edge_count: u32,

    // File writers
    vertex_ids_writer: BufWriter<File>,
    vertex_paths_writer: BufWriter<File>,
    vertex_kinds_writer: BufWriter<File>,
    /// First-use vertex kind table written to `identity/kinds.json`.
    vertex_kinds: KindInterner,

    edge_ids_writer: BufWriter<File>,
    edge_endpoints_writer: BufWriter<File>,
    /// One row per PhysicalCable edge (RT-ARCH-779).
    cable_attrs_writer: BufWriter<File>,
    cable_attr_rows: u32,
    edge_relations_writer: BufWriter<File>,
    logical_names_writer: BufWriter<File>,
    logical_names: HashSet<String>,
    cable_ids_writer: BufWriter<File>,
    cable_names_writer: BufWriter<File>,

    // Stable identity and dense row are deliberately separate. Canonical
    // names remain resident as collision witnesses until construction ends.
    cable_identities: FxHashMap<CableId, (CableOrdinal, String)>,
    /// Exact sorted public segment set of every edge failure domain. A segment
    /// may belong to several domains (one breakout patch carries many lanes).
    cable_segment_members: FxHashMap<CableOrdinal, Vec<CableOrdinal>>,
    /// Exact public-segment membership parallel to dense cable ordinals.
    cable_public_flags: Vec<u8>,
    cable_count: u32,
    cable_registry_revision: u64,
    exact_vertex_count: Option<u32>,
    exact_edge_count: Option<u32>,
    exact_cable_count: Option<u32>,
    cable_id_deriver: fn(&str) -> CableId,
    poisoned: Option<String>,
    #[cfg(test)]
    cable_registration_attempts: usize,
    /// Maximum `(EdgeId, row)` records held in memory by the duplicate pass.
    edge_id_run_limit: usize,
    #[cfg(test)]
    peak_resident_edge_id_records: usize,
    #[cfg(test)]
    edge_id_merge_failure_after: Option<usize>,

    // Tier tracking

    // Directed edge buffer for CSR construction. Small graphs remain in memory;
    // large graphs spill sorted chunks to disk and merge them during finish().
    edge_buffer: DirectedEdgeBuffer,

    // State tracking
    vertices_finalized: bool,
    typed_identity: Option<BuilderTypedIdentity>,
}

impl GraphBuilder {
    /// Create a new graph builder.
    pub fn new(output_dir: &Path, metadata: TopologyMetadata) -> Result<Self> {
        Self::new_with_limits(
            output_dir,
            metadata,
            DEFAULT_DIRECTED_EDGE_BUFFER_LIMIT,
            ExactRowPlan::default(),
        )
    }

    /// Create a builder with an exact stable cable-identity row capacity.
    ///
    /// The capacity is checked against GraphIR's dense `u32` contract before
    /// allocation. Construction also records it as an exact finish-time
    /// obligation, so a stale lowering plan fails closed instead of silently
    /// becoming an allocation hint.
    pub fn new_with_exact_cable_capacity(
        output_dir: &Path,
        metadata: TopologyMetadata,
        exact_cables: u64,
    ) -> Result<Self> {
        Self::new_with_limits(
            output_dir,
            metadata,
            DEFAULT_DIRECTED_EDGE_BUFFER_LIMIT,
            ExactRowPlan {
                cables: Some(exact_cables),
                ..ExactRowPlan::default()
            },
        )
    }

    /// Create a builder whose complete lowering cardinality is exact.
    ///
    /// `metadata.num_vertices`, `metadata.estimated_edges`, and `exact_cables`
    /// are both allocation capacities and checked obligations. An overrun is
    /// rejected before the corresponding registry grows; an underrun fails at
    /// [`EdgeSink::finish`]. This is the constructor for production callers of
    /// an exact lowering-cardinality oracle.
    pub fn new_with_exact_lowering_capacity(
        output_dir: &Path,
        metadata: TopologyMetadata,
        exact_cables: u64,
    ) -> Result<Self> {
        let exact = ExactRowPlan {
            vertices: Some(metadata.num_vertices),
            edges: Some(metadata.estimated_edges),
            cables: Some(exact_cables),
        };
        Self::new_with_limits(
            output_dir,
            metadata,
            DEFAULT_DIRECTED_EDGE_BUFFER_LIMIT,
            exact,
        )
    }

    /// Create a new graph builder with an explicit directed-edge buffer limit.
    ///
    /// Once the pending directed edge count reaches `max_directed_edges_in_memory`,
    /// the builder spills sorted chunks to disk under the output topology
    /// directory, then k-way merges those chunks into CSR files during finish.
    pub fn new_with_edge_buffer_limit(
        output_dir: &Path,
        metadata: TopologyMetadata,
        max_directed_edges_in_memory: usize,
    ) -> Result<Self> {
        Self::new_with_limits(
            output_dir,
            metadata,
            max_directed_edges_in_memory,
            ExactRowPlan::default(),
        )
    }

    fn new_with_limits(
        output_dir: &Path,
        metadata: TopologyMetadata,
        max_directed_edges_in_memory: usize,
        exact: ExactRowPlan,
    ) -> Result<Self> {
        GRAPH_BUILDERS_CREATED.with(|count| count.set(count.get() + 1));
        let estimated_vertices = checked_dense_index_capacity("vertex", metadata.num_vertices)?;
        checked_dense_index_capacity("edge", metadata.estimated_edges)?;
        let exact_vertex_count = exact
            .vertices
            .map(|count| checked_dense_index_capacity("vertex", count))
            .transpose()?;
        let exact_edge_count = exact
            .edges
            .map(|count| checked_dense_index_capacity("edge", count))
            .transpose()?;
        let exact_cable_capacity = exact
            .cables
            .map(|count| checked_dense_index_capacity("cable identity", count))
            .transpose()?;

        // Create directory structure
        fs::create_dir_all(output_dir)?;
        fs::create_dir_all(output_dir.join("vertices"))?;
        fs::create_dir_all(output_dir.join("edges"))?;
        fs::create_dir_all(output_dir.join("topology"))?;

        // Open vertex files
        let vertex_ids_writer =
            BufWriter::with_capacity(1 << 20, File::create(output_dir.join("vertices/ids.bin"))?);
        let vertex_paths_writer = BufWriter::with_capacity(
            1 << 20,
            File::create(output_dir.join("vertices/paths.txt"))?,
        );
        let vertex_kinds_writer = BufWriter::with_capacity(
            1 << 20,
            File::create(output_dir.join("vertices/kinds.bin"))?,
        );

        // Open edge files
        let edge_ids_writer =
            BufWriter::with_capacity(1 << 20, File::create(output_dir.join("edges/ids.bin"))?);
        let edge_endpoints_writer = BufWriter::with_capacity(
            1 << 20,
            File::create(output_dir.join("edges/endpoints.bin"))?,
        );
        let cable_attrs_writer = BufWriter::with_capacity(
            1 << 20,
            File::create(output_dir.join("edges/cable_attrs.bin"))?,
        );
        let edge_relations_writer = BufWriter::with_capacity(
            1 << 20,
            File::create(output_dir.join("edges/relations.bin"))?,
        );
        let logical_names_writer = BufWriter::with_capacity(
            1 << 20,
            File::create(output_dir.join("edges/logical_names.txt"))?,
        );
        let cable_ids_writer = BufWriter::with_capacity(
            1 << 20,
            File::create(output_dir.join("edges/cable_ids.bin"))?,
        );
        let cable_names_writer = BufWriter::with_capacity(
            1 << 20,
            File::create(output_dir.join("edges/cable_names.txt"))?,
        );

        // Pre-allocate with checked dense-index bounds.
        let edge_buffer = DirectedEdgeBuffer::new(
            output_dir,
            metadata.estimated_edges,
            max_directed_edges_in_memory,
        )?;

        Ok(Self {
            output_dir: output_dir.to_path_buf(),
            metadata,
            vertex_id_to_idx: FxHashMap::with_capacity_and_hasher(
                estimated_vertices,
                Default::default(),
            ),
            vertex_count: 0,
            edge_count: 0,
            vertex_ids_writer,
            vertex_paths_writer,
            vertex_kinds_writer,
            vertex_kinds: KindInterner::new(KindAxis::Vertex),
            edge_ids_writer,
            edge_endpoints_writer,
            cable_attrs_writer,
            cable_attr_rows: 0,
            edge_relations_writer,
            logical_names_writer,
            logical_names: HashSet::new(),
            cable_ids_writer,
            cable_names_writer,
            cable_identities: FxHashMap::with_capacity_and_hasher(
                exact_cable_capacity.unwrap_or(0),
                Default::default(),
            ),
            cable_segment_members: FxHashMap::default(),
            cable_public_flags: Vec::with_capacity(exact_cable_capacity.unwrap_or(0)),
            cable_count: 0,
            cable_registry_revision: 0,
            exact_vertex_count: exact_vertex_count.map(|count| {
                u32::try_from(count)
                    .expect("checked_dense_index_capacity already enforced the u32 contract")
            }),
            exact_edge_count: exact_edge_count.map(|count| {
                u32::try_from(count)
                    .expect("checked_dense_index_capacity already enforced the u32 contract")
            }),
            exact_cable_count: exact.cables.map(|count| {
                u32::try_from(count)
                    .expect("checked_dense_index_capacity already enforced the u32 contract")
            }),
            cable_id_deriver: CableId::from_name,
            poisoned: None,
            #[cfg(test)]
            cable_registration_attempts: 0,
            edge_id_run_limit: DEFAULT_EDGE_ID_RUN_RECORDS,
            #[cfg(test)]
            peak_resident_edge_id_records: 0,
            #[cfg(test)]
            edge_id_merge_failure_after: None,
            edge_buffer,
            vertices_finalized: false,
            typed_identity: None,
        })
    }

    #[cfg(test)]
    fn set_test_cable_id_deriver(&mut self, deriver: fn(&str) -> CableId) {
        self.cable_id_deriver = deriver;
    }

    #[cfg(test)]
    fn set_test_edge_id_run_limit(&mut self, limit: usize) {
        self.edge_id_run_limit = limit.max(1);
    }

    #[cfg(test)]
    fn set_test_edge_id_merge_failure_after(&mut self, records: usize) {
        self.edge_id_merge_failure_after = Some(records);
    }

    /// Per-edge identity records resident outside the finish-time pass.
    ///
    /// The builder has no EdgeId-keyed field; every `(id, row)` record lives
    /// in the bounded duplicate pass and is reported by
    /// [`Self::peak_resident_edge_id_records`].
    #[cfg(test)]
    fn resident_edge_id_records(&self) -> usize {
        0
    }

    /// High-water mark of `(id, row)` records held by the duplicate pass.
    #[cfg(test)]
    fn peak_resident_edge_id_records(&self) -> usize {
        self.peak_resident_edge_id_records
    }

    fn ensure_usable(&self) -> Result<()> {
        if let Some(reason) = &self.poisoned {
            return Err(GraphError::BuilderError(format!(
                "graph builder is poisoned after a partial mutation: {reason}"
            )));
        }
        Ok(())
    }

    fn poison_after_partial_mutation(&mut self, operation: &str, error: &GraphError) {
        if self.poisoned.is_none() {
            self.poisoned = Some(format!("{operation}: {error}"));
        }
    }

    fn register_cable_identity(
        &mut self,
        cable_name: &str,
        is_public_segment: bool,
    ) -> Result<CableOrdinal> {
        #[cfg(test)]
        {
            self.cable_registration_attempts += 1;
        }
        if cable_name.is_empty() || cable_name.contains(['\n', '\r']) {
            return Err(GraphError::BuilderError(
                "canonical cable identity must be non-empty and single-line".into(),
            ));
        }
        let cable_id = (self.cable_id_deriver)(cable_name);
        match self.cable_identities.get(&cable_id) {
            Some((ordinal, existing_name)) if existing_name == cable_name => {
                if is_public_segment && self.cable_public_flags[ordinal.raw() as usize] == 0 {
                    let next_revision =
                        self.cable_registry_revision.checked_add(1).ok_or_else(|| {
                            GraphError::BuilderError(
                                "cable identity registry mutation counter overflowed u64".into(),
                            )
                        })?;
                    self.cable_public_flags[ordinal.raw() as usize] = 1;
                    self.cable_registry_revision = next_revision;
                }
                Ok(*ordinal)
            }
            Some((_, existing_name)) => Err(GraphError::PhysicalIdentityCollision {
                kind: crate::error::PhysicalIdentityKind::Cable,
                id: cable_id.raw(),
                existing_name: existing_name.clone(),
                conflicting_name: cable_name.to_string(),
            }),
            None => {
                if let Some(expected) = self.exact_cable_count {
                    if self.cable_count >= expected {
                        return Err(GraphError::BuilderError(format!(
                            "exact cable identity plan expected {expected} rows but lowering attempted an additional unique identity '{cable_name}'"
                        )));
                    }
                }
                let ordinal = CableOrdinal::from_raw(self.cable_count);
                let next_cable_count = self.cable_count.checked_add(1).ok_or_else(|| {
                    GraphError::BuilderError(
                        "cable identity registry exceeds u32 ordinal capacity".into(),
                    )
                })?;
                let next_revision =
                    self.cable_registry_revision.checked_add(1).ok_or_else(|| {
                        GraphError::BuilderError(
                            "cable identity registry mutation counter overflowed u64".into(),
                        )
                    })?;
                self.cable_count = next_cable_count;
                self.cable_registry_revision = next_revision;
                self.cable_ids_writer
                    .write_all(&cable_id.raw().to_le_bytes())?;
                writeln!(self.cable_names_writer, "{cable_name}")?;
                self.cable_identities
                    .insert(cable_id, (ordinal, cable_name.to_string()));
                self.cable_public_flags.push(u8::from(is_public_segment));
                Ok(ordinal)
            }
        }
    }

    fn prepare_edge_cable<'a, I>(
        &mut self,
        cable_name: &str,
        segment_names: I,
    ) -> Result<PreparedEdgeCable>
    where
        I: Clone + Iterator<Item = &'a str>,
    {
        if cable_name.is_empty() || cable_name.contains(['\n', '\r']) {
            return Err(GraphError::BuilderError(
                "canonical cable identity must be non-empty and single-line".into(),
            ));
        }
        if segment_names.clone().next().is_none() {
            return Err(GraphError::MissingEvidence {
                evidence: "physical cable segment membership",
                format_version: CURRENT_GRAPH_FORMAT_VERSION,
            });
        }

        // Validate the complete witness before mutating the identity registry.
        // This exact scan accepts any authored order and avoids materializing a
        // second set representation solely to validate the persistence input.
        for (index, segment_name) in segment_names.clone().enumerate() {
            if segment_name.is_empty() || segment_name.contains(['\n', '\r']) {
                return Err(GraphError::BuilderError(
                    "canonical cable identity must be non-empty and single-line".into(),
                ));
            }
            if segment_names
                .clone()
                .take(index)
                .any(|prior| prior == segment_name)
            {
                return Err(GraphError::DuplicatePhysicalDeclaration {
                    kind: crate::error::PhysicalIdentityKind::Cable,
                    name: segment_name.to_string(),
                });
            }
        }

        let id = (self.cable_id_deriver)(cable_name);
        let logical_is_public = segment_names.clone().any(|segment| segment == cable_name);
        let ordinal = self.register_cable_identity(cable_name, logical_is_public)?;
        let mut members = Vec::new();
        for segment_name in segment_names {
            // The logical identity was already registered with the correct
            // public flag, so do not repeat its hash-table lookup.
            members.push(if segment_name == cable_name {
                ordinal
            } else {
                self.register_cable_identity(segment_name, true)?
            });
        }
        members.sort_unstable();
        match self.cable_segment_members.get(&ordinal) {
            Some(existing) if *existing == members => {}
            Some(_) => {
                return Err(GraphError::ContradictoryPhysicalDeclaration {
                    kind: crate::error::PhysicalIdentityKind::Cable,
                    name: cable_name.to_string(),
                    details: "failure-domain segment membership changed".into(),
                })
            }
            None => {
                self.cable_registry_revision =
                    self.cable_registry_revision.checked_add(1).ok_or_else(|| {
                        GraphError::BuilderError(
                            "cable identity registry mutation counter overflowed u64".into(),
                        )
                    })?;
                self.cable_segment_members.insert(ordinal, members);
            }
        }
        Ok(PreparedEdgeCable { id, ordinal })
    }

    fn add_prepared_edge(&mut self, row: EdgeBatchRow, cable: PreparedEdgeCable) -> Result<()> {
        let attrs = PackedEdgeAttrs::from_fields(
            cable.id,
            cable.ordinal,
            row.strand_index,
            row.length_nm,
            row.status,
            row.wavelength_nm,
            row.medium,
        );
        self.add_relation_row(row, Some(attrs), PackedEdgeRelation::default())
    }

    fn add_relation_row(
        &mut self,
        row: EdgeBatchRow,
        cable_attrs: Option<PackedEdgeAttrs>,
        mut relation: PackedEdgeRelation,
    ) -> Result<()> {
        self.validate_edge_row(&row)?;
        // A PhysicalCable relation names its cable attribute row; other
        // relations write none (RT-ARCH-779).
        let next_cable_attr_rows = match cable_attrs {
            Some(_) => {
                relation.ordinal = self.cable_attr_rows;
                self.cable_attr_rows.checked_add(1).ok_or_else(|| {
                    GraphError::BuilderError("cable attribute rows exceed u32".into())
                })?
            }
            None => self.cable_attr_rows,
        };

        let next_edge_count = self
            .edge_count
            .checked_add(1)
            .expect("validate_edge_row checked the u32 edge count");
        let a_idx = self.vertex_id_to_idx[&row.a];
        let b_idx = self.vertex_id_to_idx[&row.b];
        let edge_idx = self.edge_count;
        self.edge_count = next_edge_count;

        self.edge_ids_writer
            .write_all(&row.id.raw().to_le_bytes())?;
        let (ep_a, ep_b) = if row.a.raw() <= row.b.raw() {
            (row.a, row.b)
        } else {
            (row.b, row.a)
        };
        self.edge_endpoints_writer
            .write_all(&ep_a.raw().to_le_bytes())?;
        self.edge_endpoints_writer
            .write_all(&ep_b.raw().to_le_bytes())?;

        if let Some(attrs) = cable_attrs {
            self.cable_attrs_writer
                .write_all(bytemuck::bytes_of(&attrs))?;
        }
        self.cable_attr_rows = next_cable_attr_rows;
        self.edge_relations_writer
            .write_all(bytemuck::bytes_of(&relation))?;
        self.edge_buffer
            .push_bidirectional(a_idx, b_idx, edge_idx)?;
        Ok(())
    }

    fn validate_edge_row(&self, row: &EdgeBatchRow) -> Result<()> {
        self.ensure_usable()?;
        if !self.vertices_finalized {
            return Err(GraphError::BuilderError(
                "Must call vertices_complete() before adding edges".into(),
            ));
        }

        if let Some(expected) = self.exact_edge_count {
            if self.edge_count >= expected {
                return Err(GraphError::BuilderError(format!(
                    "exact edge plan expected {expected} rows but lowering attempted an additional edge {:?}",
                    row.id
                )));
            }
        }
        self.edge_count.checked_add(1).ok_or_else(|| {
            GraphError::BuilderError("edge cardinality exceeds u32 dense-index capacity".into())
        })?;
        if !self.vertex_id_to_idx.contains_key(&row.a) {
            return Err(GraphError::VertexNotFound(format!(
                "Vertex {:?} not found",
                row.a
            )));
        }
        if !self.vertex_id_to_idx.contains_key(&row.b) {
            return Err(GraphError::VertexNotFound(format!(
                "Vertex {:?} not found",
                row.b
            )));
        }
        // Duplicate EdgeIds are rejected exactly at finish by the bounded
        // pass in `edge_id_runs`, before any index or metadata is written.
        Ok(())
    }

    /// Enable authoritative typed hierarchy and scope.
    ///
    /// This must be called exactly once before adding any vertices. The
    /// supplied parent and order relations are validated as data; labels are
    /// never parsed to manufacture missing relations.
    pub fn set_typed_identity(
        &mut self,
        hierarchy: Vec<HierarchyNodeSpec>,
        reachability_scope: ReachabilityScopeContract,
    ) -> Result<()> {
        self.ensure_usable()?;
        if self.vertex_count != 0 || self.vertices_finalized {
            return Err(GraphError::BuilderError(
                "typed identity must be configured before adding vertices".into(),
            ));
        }
        if self.typed_identity.is_some() {
            return Err(GraphError::BuilderError(
                "typed identity was configured more than once".into(),
            ));
        }
        if hierarchy.is_empty() {
            return Err(GraphError::BuilderError(
                "typed identity hierarchy must not be empty".into(),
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
        let mut node_id_to_index =
            FxHashMap::with_capacity_and_hasher(hierarchy.len(), Default::default());
        for (index, node) in hierarchy.iter().enumerate() {
            if node.label.contains(['\n', '\r']) {
                return Err(GraphError::BuilderError(format!(
                    "hierarchy node {index} label contains a line break"
                )));
            }
            if node_id_to_index.insert(node.id, index as u32).is_some() {
                return Err(GraphError::BuilderError(format!(
                    "duplicate hierarchy stable ID {:016x}",
                    node.id.raw()
                )));
            }
        }

        let mut traversal_orders = HashSet::with_capacity(hierarchy.len());
        let mut sibling_orders: HashMap<Option<HierarchyNodeId>, HashSet<u32>> = HashMap::new();
        let mut parent_indices = Vec::with_capacity(hierarchy.len());
        for (index, node) in hierarchy.iter().enumerate() {
            let parent = match node.parent {
                Some(parent_id) => {
                    let parent = node_id_to_index.get(&parent_id).copied().ok_or_else(|| {
                        GraphError::BuilderError(format!(
                            "hierarchy node {index} references unknown parent {:016x}",
                            parent_id.raw()
                        ))
                    })?;
                    if parent == index as u32 {
                        return Err(GraphError::BuilderError(format!(
                            "hierarchy parent cycle at node {index}"
                        )));
                    }
                    if hierarchy[parent as usize].traversal_order >= node.traversal_order {
                        return Err(GraphError::BuilderError(format!(
                            "hierarchy parent {} does not precede child {index} in traversal order",
                            parent
                        )));
                    }
                    parent
                }
                None => NO_INDEX,
            };
            parent_indices.push(parent);
            if !traversal_orders.insert(node.traversal_order) {
                return Err(GraphError::BuilderError(format!(
                    "duplicate hierarchy traversal order {}",
                    node.traversal_order
                )));
            }
            if !sibling_orders
                .entry(node.parent)
                .or_default()
                .insert(node.sibling_order)
            {
                return Err(GraphError::BuilderError(format!(
                    "duplicate sibling order {} for hierarchy node {index}",
                    node.sibling_order
                )));
            }
        }
        if !(0..hierarchy.len() as u32).all(|order| traversal_orders.contains(&order)) {
            return Err(GraphError::BuilderError(
                "hierarchy traversal order must be a complete 0-based sequence".into(),
            ));
        }
        for orders in sibling_orders.values() {
            if !(0..orders.len() as u32).all(|order| orders.contains(&order)) {
                return Err(GraphError::BuilderError(
                    "hierarchy sibling order must be a complete 0-based sequence per parent".into(),
                ));
            }
        }
        validate_builder_hierarchy_acyclic(&parent_indices)?;
        let sibling_order_values = hierarchy
            .iter()
            .map(|node| node.sibling_order)
            .collect::<Vec<_>>();
        let traversal_order_values = hierarchy
            .iter()
            .map(|node| node.traversal_order)
            .collect::<Vec<_>>();
        validate_canonical_hierarchy_order(
            &parent_indices,
            &sibling_order_values,
            &traversal_order_values,
        )
        .map_err(GraphError::BuilderError)?;

        let identity_dir = self.output_dir.join("identity");
        fs::create_dir_all(&identity_dir)?;
        let mut hierarchy_writer =
            BufWriter::with_capacity(1 << 20, File::create(identity_dir.join("hierarchy.bin"))?);
        let mut ordinal_writer = BufWriter::new(File::create(
            identity_dir.join("logical_plane_ordinals.bin"),
        )?);
        let mut tier_ordinal_writer =
            BufWriter::new(File::create(identity_dir.join("switch_tier_ordinals.bin"))?);
        let mut labels_writer = BufWriter::with_capacity(
            1 << 20,
            File::create(identity_dir.join("hierarchy_labels.txt"))?,
        );
        // Kind bytes index the first-use hierarchy kind table (RT-ARCH-779).
        let mut hierarchy_kinds = KindInterner::new(KindAxis::Hierarchy);
        let mut kind_indexes = Vec::with_capacity(hierarchy.len());
        for node in &hierarchy {
            kind_indexes.push(
                hierarchy_kinds
                    .intern(node.kind.name(), hierarchy_bits(node.kind.flags()))
                    .map_err(GraphError::BuilderError)?,
            );
        }
        for (index, node) in hierarchy.iter().enumerate() {
            let packed = PackedHierarchyNode {
                id: node.id.raw(),
                parent: parent_indices[index],
                kind: kind_indexes[index],
                _reserved: [0; 3],
                sibling_order: node.sibling_order,
                traversal_order: node.traversal_order,
            };
            hierarchy_writer.write_all(bytemuck::bytes_of(&packed))?;
            ordinal_writer.write_all(&crate::identity::encode_logical_plane_ordinal(
                node.logical_plane_ordinal,
            ))?;
            tier_ordinal_writer.write_all(&crate::identity::encode_logical_plane_ordinal(
                node.switch_tier.as_ref().map(|tier| tier.ordinal),
            ))?;
            writeln!(labels_writer, "{}", node.label)?;
        }
        hierarchy_writer.flush()?;
        ordinal_writer.flush()?;
        tier_ordinal_writer.flush()?;
        labels_writer.flush()?;
        let roles = switch_tiers
            .iter()
            .map(|(role, _)| *role as u8)
            .collect::<Vec<_>>();
        fs::write(identity_dir.join("switch_tier_roles.bin"), roles)?;
        let mut tier_names = String::new();
        for (_, name) in &switch_tiers {
            tier_names.push_str(name);
            tier_names.push('\n');
        }
        fs::write(identity_dir.join("switch_tier_names.txt"), tier_names)?;

        let vertex_parents_writer = BufWriter::with_capacity(
            1 << 20,
            File::create(identity_dir.join("vertex_parents.bin"))?,
        );
        self.typed_identity = Some(BuilderTypedIdentity {
            node_id_to_index,
            node_kinds: hierarchy.iter().map(|node| node.kind.clone()).collect(),
            hierarchy_kinds,
            reachability_scope,
            vertex_parents_writer,
            compute_vertices: Vec::new(),
            reachability_domain_count: None,
        });
        Ok(())
    }

    fn finalize_typed_identity(&mut self) -> Result<u32> {
        let identity = self
            .typed_identity
            .as_mut()
            .ok_or(GraphError::MissingEvidence {
                evidence: "typed hierarchy and reachability scope",
                format_version: CURRENT_GRAPH_FORMAT_VERSION,
            })?;
        identity.vertex_parents_writer.flush()?;
        let identity_dir = self.output_dir.join("identity");
        write_containment_tables(
            &identity_dir,
            identity.node_kinds.len(),
            self.vertex_count as usize,
        )?;
        let explicit_vertex_kinds = matches!(
            identity.reachability_scope,
            ReachabilityScopeContract::Domains(_)
        )
        .then(|| MappedArray::<u8>::open(&self.output_dir.join("vertices/kinds.bin")))
        .transpose()?;
        let switch_port = |vertex: u32| {
            explicit_vertex_kinds.as_ref().is_some_and(|kinds| {
                let kind = kinds.as_slice()[vertex as usize] as usize;
                crate::types::NodeType::from_name(&self.vertex_kinds.entries()[kind].name)
                    .is_some_and(crate::types::NodeType::is_switch_port)
            })
        };
        write_reachability_tables(
            &identity_dir,
            identity,
            &self.vertex_id_to_idx,
            self.vertex_count as usize,
            switch_port,
        )
    }

    /// Get the internal index for a vertex ID.
    pub fn vertex_index(&self, id: VertexId) -> Option<u32> {
        self.vertex_id_to_idx.get(&id).copied()
    }

    /// Build the CSR structures after all edges have been added.
    fn build_csr(&mut self) -> Result<()> {
        let num_vertices = self.vertex_count;
        let topology_dir = self.output_dir.join("topology");
        self.edge_buffer.build_csr(num_vertices, &topology_dir)
    }

    /// Reject repeated EdgeIds exactly, holding at most `edge_id_run_limit`
    /// records. Runs after the CSR spill directory has been removed, so its
    /// 12-byte-per-edge runs stay inside the scratch planner's spill bound.
    fn reject_duplicate_edge_ids(&mut self) -> Result<()> {
        let mut stats = edge_id_runs::EdgeIdPassStats::default();
        #[cfg(test)]
        let interrupt_after = self.edge_id_merge_failure_after;
        #[cfg(not(test))]
        let interrupt_after = None;
        let result = edge_id_runs::find_first_duplicate(
            &self.output_dir,
            &self.output_dir.join("edges/ids.bin"),
            self.edge_count,
            self.edge_id_run_limit,
            interrupt_after,
            &mut stats,
        );
        #[cfg(test)]
        {
            self.peak_resident_edge_id_records = stats.peak_records;
        }
        match result? {
            Some(duplicate) => {
                let first = self.describe_edge_row(duplicate.existing)?;
                let second = self.describe_edge_row(duplicate.attempted)?;
                Err(duplicate.into_error(first, second))
            }
            None => Ok(()),
        }
    }

    /// Describe one written edge row from the flushed edge and vertex files:
    /// `a <-> b position N` for a physical strand, `forwarding a <-> b` and
    /// `logical link <identity>`. Endpoint paths are in ascending order.
    fn describe_edge_row(&self, row: u32) -> Result<String> {
        use std::io::{Read, Seek, SeekFrom};
        fn read_row(path: &Path, row: u32, width: usize) -> Result<Vec<u8>> {
            let mut file = File::open(path)?;
            file.seek(SeekFrom::Start(u64::from(row) * width as u64))?;
            let mut bytes = vec![0; width];
            file.read_exact(&mut bytes)?;
            Ok(bytes)
        }
        let line = |relative: &str, index: usize| -> Result<String> {
            fs::read_to_string(self.output_dir.join(relative))?
                .lines()
                .nth(index)
                .map(str::to_owned)
                .ok_or_else(|| GraphError::BuilderError(format!("{relative} has no row {index}")))
        };
        let edges = self.output_dir.join("edges");
        let relation: PackedEdgeRelation = bytemuck::pod_read_unaligned(&read_row(
            &edges.join("relations.bin"),
            row,
            std::mem::size_of::<PackedEdgeRelation>(),
        )?);
        if relation.kind == 2 {
            let name = line("edges/logical_names.txt", relation.ordinal as usize)?;
            return Ok(format!("logical link {name}"));
        }
        let endpoints = read_row(&edges.join("endpoints.bin"), row, 16)?;
        let mut pair = Vec::with_capacity(2);
        for raw in endpoints.chunks_exact(8) {
            let id = VertexId::from_raw(u64::from_le_bytes(raw.try_into().unwrap()));
            let index = self.vertex_id_to_idx.get(&id).copied().ok_or_else(|| {
                GraphError::BuilderError(format!("edge row {row} has an unknown endpoint {id}"))
            })?;
            pair.push(line("vertices/paths.txt", index as usize)?);
        }
        pair.sort();
        let (a, b) = (&pair[0], &pair[1]);
        if relation.kind == 1 {
            return Ok(format!("forwarding {a} <-> {b}"));
        }
        let attrs: PackedEdgeAttrs = bytemuck::pod_read_unaligned(&read_row(
            &edges.join("cable_attrs.bin"),
            relation.ordinal,
            std::mem::size_of::<PackedEdgeAttrs>(),
        )?);
        let strand = attrs.strand_index;
        Ok(format!("{a} <-> {b} position {strand}"))
    }
}

fn write_u64_table(path: &Path, values: &[u64]) -> Result<()> {
    let mut writer = BufWriter::with_capacity(1 << 20, File::create(path)?);
    for value in values {
        writer.write_all(&value.to_le_bytes())?;
    }
    writer.flush()?;
    Ok(())
}

fn create_u32_mmap(path: &Path, len: usize, initial: u8) -> Result<Option<MmapMut>> {
    let file = OpenOptions::new()
        .create(true)
        .truncate(true)
        .read(true)
        .write(true)
        .open(path)?;
    let byte_len = len
        .checked_mul(std::mem::size_of::<u32>())
        .ok_or_else(|| GraphError::BuilderError("u32 identity table length overflows".into()))?;
    file.set_len(byte_len as u64)?;
    if byte_len == 0 {
        return Ok(None);
    }
    let mut mmap = unsafe { MmapMut::map_mut(&file)? };
    mmap.fill(initial);
    Ok(Some(mmap))
}

fn mmap_get_u32(mmap: &MmapMut, index: usize) -> u32 {
    let start = index * 4;
    u32::from_le_bytes(mmap[start..start + 4].try_into().expect("four-byte slot"))
}

fn mmap_set_u32(mmap: &mut MmapMut, index: usize, value: u32) {
    let start = index * 4;
    mmap[start..start + 4].copy_from_slice(&value.to_le_bytes());
}

fn write_containment_tables(
    identity_dir: &Path,
    node_count: usize,
    vertex_count: usize,
) -> Result<()> {
    let parents: MappedArray<u32> = MappedArray::open(&identity_dir.join("vertex_parents.bin"))?;
    if parents.len() != vertex_count {
        return Err(GraphError::BuilderError(format!(
            "vertex parent table cardinality {} does not equal vertex cardinality {vertex_count}",
            parents.len()
        )));
    }

    let mut counts = vec![0u64; node_count];
    for (vertex, &parent) in parents.as_slice().iter().enumerate() {
        let Some(count) = counts.get_mut(parent as usize) else {
            return Err(GraphError::BuilderError(format!(
                "vertex {vertex} references unknown parent hierarchy index {parent}"
            )));
        };
        *count += 1;
    }
    let mut offsets = Vec::with_capacity(node_count + 1);
    offsets.push(0u64);
    for count in counts {
        offsets.push(offsets.last().copied().unwrap_or(0) + count);
    }
    write_u64_table(&identity_dir.join("containment_offsets.bin"), &offsets)?;

    let mut members = create_u32_mmap(
        &identity_dir.join("containment_members.bin"),
        vertex_count,
        0,
    )?;
    if let Some(members) = members.as_mut() {
        let mut cursors = offsets[..node_count].to_vec();
        for (vertex, &parent) in parents.as_slice().iter().enumerate() {
            let cursor = &mut cursors[parent as usize];
            mmap_set_u32(members, *cursor as usize, vertex as u32);
            *cursor += 1;
        }
        members.flush()?;
    }
    Ok(())
}

fn write_reachability_tables(
    identity_dir: &Path,
    identity: &mut BuilderTypedIdentity,
    vertex_id_to_idx: &FxHashMap<VertexId, u32>,
    vertex_count: usize,
    explicit_switch_port: impl Fn(u32) -> bool,
) -> Result<u32> {
    let scope = std::mem::replace(
        &mut identity.reachability_scope,
        ReachabilityScopeContract::Global,
    );
    let (scope_kind, domain_count) = match &scope {
        ReachabilityScopeContract::Global => (0u8, 1usize),
        ReachabilityScopeContract::Domains(domains) => {
            if domains.is_empty() {
                return Err(GraphError::BuilderError(
                    "explicit reachability scope declares no domains".into(),
                ));
            }
            (1u8, domains.len())
        }
    };
    let domain_count_u32 = u32::try_from(domain_count)
        .map_err(|_| GraphError::BuilderError("reachability domain count exceeds u32".into()))?;

    let header = PackedReachabilityHeader {
        kind: scope_kind,
        _reserved: [0; 3],
        domain_count: domain_count_u32,
    };
    let mut header_writer = File::create(identity_dir.join("reachability_header.bin"))?;
    header_writer.write_all(bytemuck::bytes_of(&header))?;

    let mut members_writer = BufWriter::with_capacity(
        1 << 20,
        File::create(identity_dir.join("reachability_members.bin"))?,
    );
    let mut vertex_domains =
        create_u32_mmap(&identity_dir.join("vertex_domains.bin"), vertex_count, 0xff)?;
    let mut offsets = Vec::with_capacity(domain_count + 1);
    offsets.push(0u64);
    let member_count = std::cell::Cell::new(0u64);

    let mut add_member = |domain: u32, vertex: u32| -> Result<()> {
        if identity.compute_vertices.binary_search(&vertex).is_err()
            && !explicit_switch_port(vertex)
        {
            return Err(GraphError::BuilderError(format!(
                "reachability domain {domain} member vertex {vertex} is not an endpoint vertex"
            )));
        }
        let domains = vertex_domains.as_mut().ok_or_else(|| {
            GraphError::BuilderError(
                "non-empty reachability membership has no vertex-domain table".into(),
            )
        })?;
        let previous = mmap_get_u32(domains, vertex as usize);
        if previous != NO_INDEX {
            return Err(GraphError::BuilderError(format!(
                "endpoint vertex {vertex} appears more than once in reachability domains {previous} and {domain}"
            )));
        }
        mmap_set_u32(domains, vertex as usize, domain);
        members_writer.write_all(&vertex.to_le_bytes())?;
        member_count.set(member_count.get() + 1);
        Ok(())
    };

    match scope {
        ReachabilityScopeContract::Global => {
            for &vertex in &identity.compute_vertices {
                add_member(0, vertex)?;
            }
            offsets.push(member_count.get());
        }
        ReachabilityScopeContract::Domains(domains) => {
            for (domain_index, domain) in domains.into_iter().enumerate() {
                if domain.compute_vertices.is_empty() {
                    return Err(GraphError::BuilderError(format!(
                        "explicit reachability domain {domain_index} is empty"
                    )));
                }
                let domain_index = domain_index as u32;
                for vertex_id in domain.compute_vertices {
                    let vertex = vertex_id_to_idx.get(&vertex_id).copied().ok_or_else(|| {
                        GraphError::BuilderError(format!(
                            "reachability domain {domain_index} contains unknown vertex {vertex_id}"
                        ))
                    })?;
                    add_member(domain_index, vertex)?;
                }
                offsets.push(member_count.get());
            }
        }
    }
    drop(add_member);

    if let Some(domains) = vertex_domains.as_ref() {
        for &vertex in &identity.compute_vertices {
            if mmap_get_u32(domains, vertex as usize) == NO_INDEX {
                return Err(GraphError::BuilderError(format!(
                    "endpoint vertex {vertex} has no reachability domain"
                )));
            }
        }
    } else if !identity.compute_vertices.is_empty() {
        return Err(GraphError::BuilderError(
            "compute vertices have no vertex-domain table".into(),
        ));
    }

    members_writer.flush()?;
    if let Some(domains) = vertex_domains.as_mut() {
        domains.flush()?;
    }
    write_u64_table(&identity_dir.join("reachability_offsets.bin"), &offsets)?;
    Ok(domain_count_u32)
}

impl EdgeSink for GraphBuilder {
    fn set_typed_identity(
        &mut self,
        hierarchy: Vec<HierarchyNodeSpec>,
        reachability_scope: ReachabilityScopeContract,
    ) -> Result<()> {
        GraphBuilder::set_typed_identity(self, hierarchy, reachability_scope)
    }

    fn add_vertex(&mut self, id: VertexId, attrs: VertexAttrs) -> Result<()> {
        self.ensure_usable()?;
        let derived = VertexId::from_path(&attrs.path);
        if id != derived {
            return Err(GraphError::PhysicalIdentityMismatch {
                kind: PhysicalIdentityKind::Vertex,
                name: attrs.path.clone(),
                expected: derived.raw(),
                actual: id.raw(),
            });
        }
        if self.vertices_finalized {
            return Err(GraphError::BuilderError(
                "Cannot add vertices after vertices_complete()".into(),
            ));
        }
        if let Some(expected) = self.exact_vertex_count {
            if self.vertex_count >= expected {
                return Err(GraphError::BuilderError(format!(
                    "exact vertex plan expected {expected} rows but lowering attempted an additional vertex {id:?}"
                )));
            }
        }

        let kind_name = attrs.kind.name();
        let kind_bits = vertex_bits(attrs.kind.flags());
        self.vertex_kinds
            .check(kind_name, kind_bits)
            .map_err(GraphError::BuilderError)?;

        let idx = self.vertex_count;
        let next_vertex_count = self.vertex_count.checked_add(1).ok_or_else(|| {
            GraphError::BuilderError("vertex cardinality exceeds u32 dense-index capacity".into())
        })?;
        let parent_index = if let Some(identity) = self.typed_identity.as_ref() {
            let parent_id = attrs.parent_id.ok_or_else(|| {
                GraphError::BuilderError(format!(
                    "vertex {id} is missing an explicit parent device"
                ))
            })?;
            let parent = identity
                .node_id_to_index
                .get(&parent_id)
                .copied()
                .ok_or_else(|| {
                    GraphError::BuilderError(format!(
                        "vertex {id} references unknown parent device {:016x}",
                        parent_id.raw()
                    ))
                })?;
            let kind = &identity.node_kinds[parent as usize];
            if !kind.flags().owns_ports {
                return Err(GraphError::BuilderError(format!(
                    "vertex {id} parent device {:016x} kind {} cannot own ports",
                    parent_id.raw(),
                    kind.name()
                )));
            }
            Some(parent)
        } else {
            None
        };
        // Use the entry API: one hash + lookup instead of contains_key + insert.
        use std::collections::hash_map::Entry;
        match self.vertex_id_to_idx.entry(id) {
            Entry::Occupied(existing) => {
                let row = *existing.get() as usize;
                self.vertex_paths_writer.flush()?;
                let paths = fs::read_to_string(self.output_dir.join("vertices/paths.txt"))?;
                let existing_path = paths.lines().nth(row).ok_or_else(|| {
                    GraphError::BuilderError(format!(
                        "vertex row {row} is missing from vertices/paths.txt"
                    ))
                })?;
                return Err(duplicate_vertex_error(
                    id,
                    existing_path.to_owned(),
                    attrs.path,
                ));
            }
            Entry::Vacant(slot) => {
                slot.insert(idx);
            }
        }
        self.vertex_count = next_vertex_count;

        // Write vertex ID
        self.vertex_ids_writer.write_all(&id.raw().to_le_bytes())?;

        // Write path
        writeln!(self.vertex_paths_writer, "{}", attrs.path)?;

        // One kind byte per vertex: its index in the first-use vertex kind
        // table (RT-ARCH-779).
        let kind = self
            .vertex_kinds
            .intern(kind_name, kind_bits)
            .expect("vertex kind was checked before any write");
        self.vertex_kinds_writer.write_all(&[kind])?;

        if let (Some(identity), Some(parent)) = (self.typed_identity.as_mut(), parent_index) {
            identity
                .vertex_parents_writer
                .write_all(&parent.to_le_bytes())?;
            if crate::kinds::vertex_flags(kind_bits).endpoint {
                identity.compute_vertices.push(idx);
            }
        }

        Ok(())
    }

    fn add_forwarding_edge(
        &mut self,
        id: EdgeId,
        a: VertexId,
        b: VertexId,
        owner: HierarchyNodeId,
    ) -> Result<()> {
        if !self
            .typed_identity
            .as_ref()
            .is_some_and(|t| t.node_id_to_index.contains_key(&owner))
        {
            return Err(GraphError::BuilderError(
                "logical forwarding references missing typed owner".into(),
            ));
        }
        self.add_relation_row(
            EdgeBatchRow::new(id, a, b, 0, 0),
            None,
            PackedEdgeRelation {
                owner: owner.raw(),
                kind: 1,
                ordinal: 0,
                reserved: [0; 3],
            },
        )
    }

    fn add_internal_link(
        &mut self,
        a: VertexId,
        b: VertexId,
        owner: HierarchyNodeId,
        identity: &str,
    ) -> Result<()> {
        if identity.is_empty()
            || identity.contains(['\n', '\r'])
            || self.logical_names.contains(identity)
        {
            return Err(GraphError::BuilderError(
                "logical link identity must be unique, nonempty and single-line".into(),
            ));
        }
        if !self
            .typed_identity
            .as_ref()
            .is_some_and(|t| t.node_id_to_index.contains_key(&owner))
        {
            return Err(GraphError::BuilderError(
                "logical link lacks typed rack owner".into(),
            ));
        }
        let ordinal = u32::try_from(self.logical_names.len()).map_err(|_| {
            GraphError::BuilderError("logical link identity cardinality overflow".into())
        })?;
        self.add_relation_row(
            EdgeBatchRow::new(EdgeId::from_logical_link(identity), a, b, 0, 0),
            None,
            PackedEdgeRelation {
                owner: owner.raw(),
                ordinal,
                kind: 2,
                reserved: [0; 3],
            },
        )?;
        self.logical_names.insert(identity.to_string());
        writeln!(self.logical_names_writer, "{identity}")?;
        Ok(())
    }

    fn add_edge(&mut self, id: EdgeId, a: VertexId, b: VertexId, attrs: EdgeAttrs) -> Result<()> {
        self.ensure_usable()?;
        let cable_name = attrs
            .cable_name
            .as_deref()
            .ok_or(GraphError::MissingEvidence {
                evidence: "canonical cable identity",
                format_version: CURRENT_GRAPH_FORMAT_VERSION,
            })?;
        let canonical_id = CableId::from_name(cable_name);
        if attrs.cable_id != canonical_id {
            return Err(GraphError::PhysicalIdentityMismatch {
                kind: crate::error::PhysicalIdentityKind::Cable,
                name: cable_name.to_string(),
                expected: canonical_id.raw(),
                actual: attrs.cable_id.raw(),
            });
        }
        let row = EdgeBatchRow {
            id,
            a,
            b,
            strand_index: attrs.strand_index,
            length_nm: attrs.length_nm,
            status: attrs.status,
            wavelength_nm: attrs.wavelength_nm,
            medium: attrs.medium,
        };
        // Preserve the owned API's transactional validation order: a bad row
        // cannot add otherwise-valid cable evidence to the registry.
        self.validate_edge_row(&row)?;
        let cable_revision_before = self.cable_registry_revision;
        let cable = match self.prepare_edge_cable(
            cable_name,
            attrs.segment_cable_names.iter().map(String::as_str),
        ) {
            Ok(cable) => cable,
            Err(error) => {
                if self.cable_registry_revision != cable_revision_before {
                    self.poison_after_partial_mutation("registering edge cable evidence", &error);
                }
                return Err(error);
            }
        };
        if let Err(error) = self.add_prepared_edge(row, cable) {
            self.poison_after_partial_mutation("adding an edge", &error);
            return Err(error);
        }
        Ok(())
    }

    fn add_edge_batch(
        &mut self,
        cable: EdgeCableEvidence<'_>,
        rows: &mut dyn Iterator<Item = EdgeBatchRow>,
    ) -> Result<()> {
        self.ensure_usable()?;
        if !self.vertices_finalized {
            return Err(GraphError::BuilderError(
                "Must call vertices_complete() before adding edges".into(),
            ));
        }
        let Some(first) = rows.next() else {
            return Ok(());
        };
        self.validate_edge_row(&first)?;
        let cable_revision_before = self.cable_registry_revision;
        let prepared = match self
            .prepare_edge_cable(cable.cable_name, cable.segment_cable_names.iter().copied())
        {
            Ok(prepared) => prepared,
            Err(error) => {
                if self.cable_registry_revision != cable_revision_before {
                    self.poison_after_partial_mutation("registering batch cable evidence", &error);
                }
                return Err(error);
            }
        };
        if let Err(error) = self.add_prepared_edge(first, prepared) {
            self.poison_after_partial_mutation("adding the first edge in a batch", &error);
            return Err(error);
        }
        for row in rows {
            if let Err(error) = self.add_prepared_edge(row, prepared) {
                self.poison_after_partial_mutation(
                    "adding an edge after a committed batch prefix",
                    &error,
                );
                return Err(error);
            }
        }
        Ok(())
    }

    fn vertices_complete(&mut self) -> Result<()> {
        self.ensure_usable()?;
        self.vertex_ids_writer.flush()?;
        self.vertex_paths_writer.flush()?;
        self.vertex_kinds_writer.flush()?;
        let domain_count = self.finalize_typed_identity()?;
        if let Some(identity) = self.typed_identity.as_mut() {
            identity.reachability_domain_count = Some(domain_count);
        }
        self.vertices_finalized = true;
        Ok(())
    }

    fn finish(&mut self) -> Result<GraphMetadata> {
        self.ensure_usable()?;
        if !self.vertices_finalized {
            return Err(GraphError::BuilderError(
                "vertices_complete() must succeed before finish()".into(),
            ));
        }
        for (kind, expected, emitted) in [
            ("vertex", self.exact_vertex_count, self.vertex_count),
            ("edge", self.exact_edge_count, self.edge_count),
            ("cable identity", self.exact_cable_count, self.cable_count),
        ] {
            if let Some(expected) = expected {
                if emitted != expected {
                    return Err(GraphError::BuilderError(format!(
                        "exact {kind} plan expected {expected} rows but lowering emitted {emitted}"
                    )));
                }
            }
        }
        // Flush edge files
        self.edge_ids_writer.flush()?;
        self.edge_endpoints_writer.flush()?;
        self.cable_attrs_writer.flush()?;
        self.edge_relations_writer.flush()?;
        self.logical_names_writer.flush()?;
        self.cable_ids_writer.flush()?;
        self.cable_names_writer.flush()?;
        // Canonical (domain ordinal, segment ordinal) pairs in ascending order.
        let mut members: Vec<[u32; 2]> = self
            .cable_segment_members
            .iter()
            .flat_map(|(domain, segments)| {
                segments
                    .iter()
                    .map(move |segment| [domain.raw(), segment.raw()])
            })
            .collect();
        members.sort_unstable();
        std::fs::write(
            self.output_dir.join("edges/cable_segment_members.bin"),
            members
                .iter()
                .flat_map(|pair| pair.iter().flat_map(|value| value.to_le_bytes()))
                .collect::<Vec<u8>>(),
        )?;
        std::fs::write(
            self.output_dir.join("edges/cable_public_flags.bin"),
            &self.cable_public_flags,
        )?;

        // Build CSR structures
        self.build_csr()?;

        // Exact bounded duplicate-EdgeId rejection, before metadata is
        // written. A failure leaves no publishable graph. Readers rebuild
        // both ID maps from the ids.bin tables (RT-ARCH-779).
        if let Err(error) = self.reject_duplicate_edge_ids() {
            self.poison_after_partial_mutation("rejecting duplicate edge IDs", &error);
            return Err(error);
        }

        // Write metadata
        let identity = self
            .typed_identity
            .as_ref()
            .ok_or(GraphError::MissingEvidence {
                evidence: "typed hierarchy and reachability scope",
                format_version: CURRENT_GRAPH_FORMAT_VERSION,
            })?;
        let hierarchy_nodes = identity.node_kinds.len() as u64;
        fs::write(
            self.output_dir.join(KIND_REGISTRY_FILE),
            crate::kinds::encode_registry(
                self.vertex_kinds.entries(),
                identity.hierarchy_kinds.entries(),
            ),
        )?;
        let reachability_domains = identity.reachability_domain_count.ok_or_else(|| {
            GraphError::BuilderError(
                "typed identity was not finalized by vertices_complete()".into(),
            )
        })?;
        let metadata = GraphMetadata {
            version: CURRENT_GRAPH_FORMAT_VERSION,
            id_derivation_version: crate::ids::GRAPH_ID_DERIVATION_VERSION,
            physical_id_derivation_version: PHYSICAL_ID_DERIVATION_VERSION,
            name: self.metadata.name.clone(),
            num_vertices: self.vertex_count as u64,
            num_edges: self.edge_count as u64,
            // Each undirected edge contributes two directed CSR entries.
            num_directed_edges: self.edge_count as u64 * 2,
            hierarchy_nodes,
            reachability_domains,
            num_cables: u64::from(self.cable_count),
        };

        let meta_path = self.output_dir.join("meta.json");
        let meta_file = File::create(meta_path)?;
        serde_json::to_writer_pretty(meta_file, &metadata)?;

        Ok(metadata)
    }
}

/// Classify a second vertex row whose ID is already taken: the same path
/// declared twice, or two paths whose derived 64-bit IDs collide.
fn duplicate_vertex_error(id: VertexId, existing: String, conflicting: String) -> GraphError {
    if existing == conflicting {
        GraphError::DuplicatePhysicalDeclaration {
            kind: PhysicalIdentityKind::Vertex,
            name: conflicting,
        }
    } else {
        GraphError::PhysicalIdentityCollision {
            kind: PhysicalIdentityKind::Vertex,
            id: id.raw(),
            existing_name: existing,
            conflicting_name: conflicting,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::{HierarchyKind, SwitchTierAssignment, SwitchTierRole};
    use crate::physical::CableId;
    use crate::types::NodeType;
    use tempfile::TempDir;

    /// Tiered root switches that own the role-typed port vertices of the
    /// unit fixtures: an untiered owner may not own LeafPort, SpinePort or
    /// CorePort vertices (RT-ARCH-763).
    const TEST_TIERED_SWITCHES: [(&str, SwitchTierRole, NodeType); 3] = [
        ("test-leaf", SwitchTierRole::Leaf, NodeType::LeafPort),
        ("test-spine", SwitchTierRole::Spine, NodeType::SpinePort),
        ("test-core", SwitchTierRole::Core, NodeType::CorePort),
    ];

    fn configure_test_identity(builder: &mut GraphBuilder) -> HierarchyNodeId {
        let owner = HierarchyNodeId::from_stable_name("test-owner");
        let mut rows = vec![HierarchyNodeSpec::new(
            owner,
            None,
            HierarchyKind::Switch,
            0,
            0,
            "test-owner",
        )];
        for (ordinal, (name, role, _)) in TEST_TIERED_SWITCHES.into_iter().enumerate() {
            let ordinal = ordinal as u32;
            rows.push(
                HierarchyNodeSpec::new(
                    HierarchyNodeId::from_stable_name(name),
                    None,
                    HierarchyKind::Switch,
                    ordinal + 1,
                    ordinal + 1,
                    name,
                )
                .with_switch_tier(Some(SwitchTierAssignment {
                    ordinal,
                    role,
                    name: name.trim_start_matches("test-").into(),
                })),
            );
        }
        builder
            .set_typed_identity(rows, ReachabilityScopeContract::Global)
            .unwrap();
        owner
    }

    /// Parents a role-typed port to the tiered test switch of its role and
    /// every other vertex to `owner`.
    fn owned_attrs(node_type: NodeType, path: &str, owner: HierarchyNodeId) -> VertexAttrs {
        let parent = TEST_TIERED_SWITCHES
            .into_iter()
            .find(|(_, _, port)| *port == node_type)
            .map_or(owner, |(name, _, _)| {
                HierarchyNodeId::from_stable_name(name)
            });
        VertexAttrs::new(node_type, path).with_parent_id(parent)
    }

    #[test]
    fn test_graph_builder() {
        let dir = TempDir::new().unwrap();
        let metadata = TopologyMetadata {
            name: "test".into(),
            num_vertices: 3,
            estimated_edges: 2,
        };

        let mut builder = GraphBuilder::new(dir.path(), metadata).unwrap();
        let owner = configure_test_identity(&mut builder);

        // Add vertices
        let v0 = VertexId::from_path("n0");
        let v1 = VertexId::from_path("n1");
        let v2 = VertexId::from_path("n2");

        builder
            .add_vertex(v0, owned_attrs(NodeType::ComputeNic, "n0", owner))
            .unwrap();
        builder
            .add_vertex(v1, owned_attrs(NodeType::ComputeNic, "n1", owner))
            .unwrap();
        builder
            .add_vertex(v2, owned_attrs(NodeType::ComputeNic, "n2", owner))
            .unwrap();
        builder.vertices_complete().unwrap();

        // Add edges
        let e0 = EdgeId::from_path("n0", "n1", 0);
        let e1 = EdgeId::from_path("n1", "n2", 0);

        builder
            .add_edge(e0, v0, v1, EdgeAttrs::new("cable-1", 0, 100))
            .unwrap();
        builder
            .add_edge(e1, v1, v2, EdgeAttrs::new("cable-2", 0, 100))
            .unwrap();

        let meta = builder.finish().unwrap();
        assert_eq!(meta.num_vertices, 3);
        assert_eq!(meta.num_edges, 2);
    }

    #[test]
    fn exact_capacity_hints_avoid_vertex_edge_and_directed_buffer_growth() {
        let dir = TempDir::new().unwrap();
        let metadata = TopologyMetadata {
            name: "exact_capacity".into(),
            num_vertices: 3,
            estimated_edges: 2,
        };
        let mut builder =
            GraphBuilder::new_with_exact_cable_capacity(dir.path(), metadata, 2).unwrap();
        let owner = configure_test_identity(&mut builder);
        let vertex_map_capacity = builder.vertex_id_to_idx.capacity();
        let directed_buffer_capacity = builder.edge_buffer.pending.capacity();
        let cable_map_capacity = builder.cable_identities.capacity();
        let cable_flags_capacity = builder.cable_public_flags.capacity();

        let vertices = [
            (VertexId::from_path("n0"), "n0"),
            (VertexId::from_path("n1"), "n1"),
            (VertexId::from_path("n2"), "n2"),
        ];
        for (vertex, path) in vertices {
            builder
                .add_vertex(vertex, owned_attrs(NodeType::ComputeNic, path, owner))
                .unwrap();
        }
        assert_eq!(builder.vertex_id_to_idx.capacity(), vertex_map_capacity);
        builder.vertices_complete().unwrap();

        for (strand, (a, b)) in [
            (vertices[0].0, vertices[1].0),
            (vertices[1].0, vertices[2].0),
        ]
        .into_iter()
        .enumerate()
        {
            builder
                .add_edge(
                    EdgeId::from_vertices(a, b, strand as u16),
                    a,
                    b,
                    EdgeAttrs::new(format!("cable-{strand}"), strand as u16, 100),
                )
                .unwrap();
        }
        assert_eq!(builder.resident_edge_id_records(), 0);
        assert_eq!(builder.cable_identities.len(), 2);
        assert_eq!(builder.cable_identities.capacity(), cable_map_capacity);
        assert_eq!(builder.cable_public_flags.len(), 2);
        assert_eq!(builder.cable_public_flags.capacity(), cable_flags_capacity);
        assert_eq!(builder.edge_buffer.pending.len(), 4);
        assert_eq!(
            builder.edge_buffer.pending.capacity(),
            directed_buffer_capacity
        );
        builder.finish().unwrap();
    }

    #[test]
    fn shared_cable_batch_registers_exact_evidence_once_for_many_strands() {
        let dir = TempDir::new().unwrap();
        let metadata = TopologyMetadata {
            name: "batched_cable".into(),
            num_vertices: 2,
            estimated_edges: 4,
        };
        let mut builder =
            GraphBuilder::new_with_exact_cable_capacity(dir.path(), metadata, 3).unwrap();
        let owner = configure_test_identity(&mut builder);
        let left = VertexId::from_path("left");
        let right = VertexId::from_path("right");
        builder
            .add_vertex(left, owned_attrs(NodeType::LeafPort, "left", owner))
            .unwrap();
        builder
            .add_vertex(right, owned_attrs(NodeType::SpinePort, "right", owner))
            .unwrap();
        builder.vertices_complete().unwrap();
        let directed_capacity = builder.edge_buffer.pending.capacity();
        let cable_capacity = builder.cable_identities.capacity();
        let public_flags_capacity = builder.cable_public_flags.capacity();

        let segments = ["patch-a", "patch-b"];
        let evidence = EdgeCableEvidence::new(
            "computwin.graph.failure-domain.segment-set.v1|2|7:patch-a|7:patch-b",
            &segments,
        );
        let mut rows = (0..4).map(|strand| {
            EdgeBatchRow::new(
                EdgeId::from_vertices(left, right, strand),
                left,
                right,
                strand,
                100,
            )
        });
        builder.add_edge_batch(evidence, &mut rows).unwrap();

        assert_eq!(builder.edge_count, 4);
        assert_eq!(builder.resident_edge_id_records(), 0);
        assert_eq!(builder.edge_buffer.pending.capacity(), directed_capacity);
        assert_eq!(builder.cable_count, 3);
        assert_eq!(builder.cable_identities.len(), 3);
        assert_eq!(builder.cable_identities.capacity(), cable_capacity);
        assert_eq!(builder.cable_public_flags, [0, 1, 1]);
        assert_eq!(builder.cable_public_flags.capacity(), public_flags_capacity);
        assert_eq!(
            builder.cable_registration_attempts, 3,
            "shared cable evidence must be registered once, not once per strand"
        );
        builder.finish().unwrap();
    }

    #[test]
    fn shared_cable_batch_rejects_duplicate_segments_before_registry_mutation() {
        let dir = TempDir::new().unwrap();
        let metadata = TopologyMetadata {
            name: "duplicate_batch_segment".into(),
            num_vertices: 2,
            estimated_edges: 1,
        };
        let mut builder = GraphBuilder::new(dir.path(), metadata).unwrap();
        let owner = configure_test_identity(&mut builder);
        let left = VertexId::from_path("left");
        let right = VertexId::from_path("right");
        builder
            .add_vertex(left, owned_attrs(NodeType::LeafPort, "left", owner))
            .unwrap();
        builder
            .add_vertex(right, owned_attrs(NodeType::SpinePort, "right", owner))
            .unwrap();
        builder.vertices_complete().unwrap();

        let segments = ["same", "same"];
        let mut rows = std::iter::once(EdgeBatchRow::new(
            EdgeId::from_vertices(left, right, 0),
            left,
            right,
            0,
            100,
        ));
        let error = builder
            .add_edge_batch(EdgeCableEvidence::new("logical", &segments), &mut rows)
            .unwrap_err();

        assert!(matches!(
            error,
            GraphError::DuplicatePhysicalDeclaration {
                kind: crate::error::PhysicalIdentityKind::Cable,
                ref name,
            } if name == "same"
        ));
        assert_eq!(builder.cable_count, 0);
        assert_eq!(builder.edge_count, 0);
        assert_eq!(builder.cable_registration_attempts, 0);
        assert!(builder.poisoned.is_none());
    }

    #[test]
    fn failed_batch_after_partial_cable_registration_poisons_the_builder() {
        let dir = TempDir::new().unwrap();
        let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
            dir.path(),
            TopologyMetadata {
                name: "partial_batch_cable".into(),
                num_vertices: 2,
                estimated_edges: 1,
            },
            1,
        )
        .unwrap();
        let owner = configure_test_identity(&mut builder);
        let left = VertexId::from_path("left");
        let right = VertexId::from_path("right");
        for (vertex, path) in [(left, "left"), (right, "right")] {
            builder
                .add_vertex(vertex, owned_attrs(NodeType::ComputeNic, path, owner))
                .unwrap();
        }
        builder.vertices_complete().unwrap();

        let mut rows = std::iter::once(EdgeBatchRow::new(
            EdgeId::from_vertices(left, right, 0),
            left,
            right,
            0,
            100,
        ));
        let error = builder
            .add_edge_batch(
                EdgeCableEvidence::new("logical", &["logical", "unplanned-segment"]),
                &mut rows,
            )
            .expect_err("the second cable identity exceeds the exact plan")
            .to_string();
        assert!(error.contains("exact cable identity plan"), "{error}");
        assert_eq!(builder.cable_count, 1, "the logical identity was committed");
        assert_eq!(builder.edge_count, 0, "no edge row was committed");

        let finish_error = builder
            .finish()
            .expect_err("partially registered cable evidence must poison the builder")
            .to_string();
        assert!(finish_error.contains("poisoned"), "{finish_error}");
    }

    #[test]
    fn exact_cable_plan_rejects_an_unplanned_identity_before_registry_growth() {
        let dir = TempDir::new().unwrap();
        let metadata = TopologyMetadata {
            name: "underplanned_cables".into(),
            num_vertices: 3,
            estimated_edges: 2,
        };
        let mut builder =
            GraphBuilder::new_with_exact_cable_capacity(dir.path(), metadata, 1).unwrap();
        let owner = configure_test_identity(&mut builder);
        let vertices = ["n0", "n1", "n2"].map(|path| {
            let id = VertexId::from_path(path);
            builder
                .add_vertex(id, owned_attrs(NodeType::ComputeNic, path, owner))
                .unwrap();
            id
        });
        builder.vertices_complete().unwrap();
        builder
            .add_edge(
                EdgeId::from_vertices(vertices[0], vertices[1], 0),
                vertices[0],
                vertices[1],
                EdgeAttrs::new("planned", 0, 100),
            )
            .unwrap();

        let error = builder
            .add_edge(
                EdgeId::from_vertices(vertices[1], vertices[2], 0),
                vertices[1],
                vertices[2],
                EdgeAttrs::new("unplanned", 0, 100),
            )
            .expect_err("an exact plan must reject a second unique identity")
            .to_string();

        assert!(error.contains("exact cable identity plan"), "{error}");
        assert_eq!(builder.cable_identities.len(), 1);
        assert_eq!(builder.cable_public_flags.len(), 1);
        assert_eq!(builder.cable_count, 1);
    }

    #[test]
    fn exact_cable_plan_rejects_missing_rows_at_finish() {
        let dir = TempDir::new().unwrap();
        let metadata = TopologyMetadata {
            name: "overplanned_cables".into(),
            num_vertices: 1,
            estimated_edges: 0,
        };
        let mut builder =
            GraphBuilder::new_with_exact_cable_capacity(dir.path(), metadata, 1).unwrap();
        let owner = configure_test_identity(&mut builder);
        builder
            .add_vertex(
                VertexId::from_path("n0"),
                owned_attrs(NodeType::ComputeNic, "n0", owner),
            )
            .unwrap();
        builder.vertices_complete().unwrap();

        let error = builder
            .finish()
            .expect_err("an overestimated exact cable plan must fail closed")
            .to_string();
        assert!(error.contains("exact cable identity plan"), "{error}");
        assert!(error.contains("expected 1 rows"), "{error}");
        assert!(error.contains("emitted 0"), "{error}");
    }

    #[test]
    fn exact_lowering_plan_rejects_missing_vertex_and_edge_rows_at_finish() {
        let vertex_dir = TempDir::new().unwrap();
        let mut vertex_builder = GraphBuilder::new_with_exact_lowering_capacity(
            vertex_dir.path(),
            TopologyMetadata {
                name: "missing_exact_vertex".into(),
                num_vertices: 2,
                estimated_edges: 0,
            },
            0,
        )
        .unwrap();
        let owner = configure_test_identity(&mut vertex_builder);
        vertex_builder
            .add_vertex(
                VertexId::from_path("only-vertex"),
                owned_attrs(NodeType::ComputeNic, "only-vertex", owner),
            )
            .unwrap();
        vertex_builder.vertices_complete().unwrap();
        let vertex_error = vertex_builder
            .finish()
            .expect_err("an exact vertex under-run must fail")
            .to_string();
        assert!(vertex_error.contains("exact vertex plan"), "{vertex_error}");
        assert!(vertex_error.contains("expected 2 rows"), "{vertex_error}");
        assert!(vertex_error.contains("emitted 1"), "{vertex_error}");

        let edge_dir = TempDir::new().unwrap();
        let mut edge_builder = GraphBuilder::new_with_exact_lowering_capacity(
            edge_dir.path(),
            TopologyMetadata {
                name: "missing_exact_edge".into(),
                num_vertices: 2,
                estimated_edges: 1,
            },
            0,
        )
        .unwrap();
        let owner = configure_test_identity(&mut edge_builder);
        for path in ["left", "right"] {
            edge_builder
                .add_vertex(
                    VertexId::from_path(path),
                    owned_attrs(NodeType::ComputeNic, path, owner),
                )
                .unwrap();
        }
        edge_builder.vertices_complete().unwrap();
        let edge_error = edge_builder
            .finish()
            .expect_err("an exact edge under-run must fail")
            .to_string();
        assert!(edge_error.contains("exact edge plan"), "{edge_error}");
        assert!(edge_error.contains("expected 1 rows"), "{edge_error}");
        assert!(edge_error.contains("emitted 0"), "{edge_error}");
    }

    #[test]
    fn exact_lowering_plan_rejects_vertex_and_edge_overruns_before_growth() {
        let dir = TempDir::new().unwrap();
        let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
            dir.path(),
            TopologyMetadata {
                name: "exact_overrun".into(),
                num_vertices: 2,
                estimated_edges: 1,
            },
            1,
        )
        .unwrap();
        let owner = configure_test_identity(&mut builder);
        let left = VertexId::from_path("left");
        let right = VertexId::from_path("right");
        for (vertex, path) in [(left, "left"), (right, "right")] {
            builder
                .add_vertex(vertex, owned_attrs(NodeType::ComputeNic, path, owner))
                .unwrap();
        }
        let vertex_capacity = builder.vertex_id_to_idx.capacity();
        let vertex_error = builder
            .add_vertex(
                VertexId::from_path("unplanned"),
                owned_attrs(NodeType::ComputeNic, "unplanned", owner),
            )
            .expect_err("an exact vertex overrun must fail before insertion")
            .to_string();
        assert!(vertex_error.contains("exact vertex plan"), "{vertex_error}");
        assert_eq!(builder.vertex_count, 2);
        assert_eq!(builder.vertex_id_to_idx.len(), 2);
        assert_eq!(builder.vertex_id_to_idx.capacity(), vertex_capacity);

        builder.vertices_complete().unwrap();
        builder
            .add_edge(
                EdgeId::from_vertices(left, right, 0),
                left,
                right,
                EdgeAttrs::new("one-cable", 0, 100),
            )
            .unwrap();
        let edge_error = builder
            .add_edge(
                EdgeId::from_vertices(left, right, 1),
                left,
                right,
                EdgeAttrs::new("one-cable", 1, 100),
            )
            .expect_err("an exact edge overrun must fail before insertion")
            .to_string();
        assert!(edge_error.contains("exact edge plan"), "{edge_error}");
        assert_eq!(builder.edge_count, 1);
        assert_eq!(builder.resident_edge_id_records(), 0);
        builder.finish().unwrap();
    }

    #[test]
    fn failed_batch_after_committing_a_prefix_poisons_the_builder() {
        let dir = TempDir::new().unwrap();
        let mut builder = GraphBuilder::new(
            dir.path(),
            TopologyMetadata {
                name: "poisoned_batch".into(),
                num_vertices: 2,
                estimated_edges: 2,
            },
        )
        .unwrap();
        let owner = configure_test_identity(&mut builder);
        let left = VertexId::from_path("left");
        let right = VertexId::from_path("right");
        for (vertex, path) in [(left, "left"), (right, "right")] {
            builder
                .add_vertex(vertex, owned_attrs(NodeType::ComputeNic, path, owner))
                .unwrap();
        }
        builder.vertices_complete().unwrap();

        let missing = VertexId::from_path("missing");
        let mut rows = vec![
            EdgeBatchRow::new(EdgeId::from_vertices(left, right, 0), left, right, 0, 100),
            EdgeBatchRow::new(
                EdgeId::from_vertices(left, missing, 1),
                left,
                missing,
                1,
                100,
            ),
        ]
        .into_iter();
        let error = builder
            .add_edge_batch(
                EdgeCableEvidence::new("batch-cable", &["batch-cable"]),
                &mut rows,
            )
            .expect_err("the second row references an undeclared vertex")
            .to_string();
        assert!(error.contains("not found"), "{error}");
        assert_eq!(builder.edge_count, 1, "the first row was committed");

        let finish_error = builder
            .finish()
            .expect_err("a partially committed builder must be unusable")
            .to_string();
        assert!(finish_error.contains("poisoned"), "{finish_error}");
        let retry_error = builder
            .add_edge(
                EdgeId::from_vertices(left, right, 2),
                left,
                right,
                EdgeAttrs::new("batch-cable", 2, 100),
            )
            .expect_err("a poisoned builder must reject later mutation")
            .to_string();
        assert!(retry_error.contains("poisoned"), "{retry_error}");
    }

    #[test]
    fn builder_rejects_capacity_hints_beyond_u32_before_allocation() {
        for (num_vertices, estimated_edges, expected) in [
            (u64::from(u32::MAX) + 1, 0, "vertex capacity hint"),
            (0, u64::from(u32::MAX) + 1, "edge capacity hint"),
        ] {
            let dir = TempDir::new().unwrap();
            let result = GraphBuilder::new(
                dir.path(),
                TopologyMetadata {
                    name: "oversized_capacity".into(),
                    num_vertices,
                    estimated_edges,
                },
            );
            let error = match result {
                Ok(_) => panic!("{expected} above u32 must fail"),
                Err(error) => error.to_string(),
            };
            assert!(error.contains(expected), "{error}");
            assert!(error.contains("u32"), "{error}");
        }

        let dir = TempDir::new().unwrap();
        let result = GraphBuilder::new_with_exact_cable_capacity(
            dir.path(),
            TopologyMetadata {
                name: "oversized_cable_capacity".into(),
                num_vertices: 0,
                estimated_edges: 0,
            },
            u64::from(u32::MAX) + 1,
        );
        let error = match result {
            Ok(_) => panic!("cable identity capacity above u32 must fail"),
            Err(error) => error.to_string(),
        };
        assert!(error.contains("cable identity capacity hint"), "{error}");
        assert!(error.contains("u32"), "{error}");
    }

    #[test]
    fn builder_row_counters_fail_closed_at_u32_capacity() {
        let vertex_dir = TempDir::new().unwrap();
        let mut vertex_builder = GraphBuilder::new(
            vertex_dir.path(),
            TopologyMetadata {
                name: "vertex_overflow".into(),
                num_vertices: 0,
                estimated_edges: 0,
            },
        )
        .unwrap();
        let owner = configure_test_identity(&mut vertex_builder);
        vertex_builder.vertex_count = u32::MAX;
        let error = vertex_builder
            .add_vertex(
                VertexId::from_path("overflow"),
                owned_attrs(NodeType::ComputeNic, "overflow", owner),
            )
            .expect_err("the vertex counter must not wrap")
            .to_string();
        assert!(error.contains("vertex cardinality"), "{error}");
        assert_eq!(vertex_builder.vertex_count, u32::MAX);
        assert!(vertex_builder.vertex_id_to_idx.is_empty());

        let edge_dir = TempDir::new().unwrap();
        let mut edge_builder = GraphBuilder::new(
            edge_dir.path(),
            TopologyMetadata {
                name: "edge_overflow".into(),
                num_vertices: 2,
                estimated_edges: 0,
            },
        )
        .unwrap();
        let owner = configure_test_identity(&mut edge_builder);
        let a = VertexId::from_path("a");
        let b = VertexId::from_path("b");
        edge_builder
            .add_vertex(a, owned_attrs(NodeType::ComputeNic, "a", owner))
            .unwrap();
        edge_builder
            .add_vertex(b, owned_attrs(NodeType::ComputeNic, "b", owner))
            .unwrap();
        edge_builder.vertices_complete().unwrap();
        edge_builder.edge_count = u32::MAX;
        let error = edge_builder
            .add_edge(
                EdgeId::from_vertices(a, b, 0),
                a,
                b,
                EdgeAttrs::new("overflow", 0, 100),
            )
            .expect_err("the edge counter must not wrap")
            .to_string();
        assert!(error.contains("edge cardinality"), "{error}");
        assert_eq!(edge_builder.edge_count, u32::MAX);
    }

    #[test]
    fn graph_metadata_serializes_without_tier_fields() {
        let metadata = GraphMetadata {
            version: CURRENT_GRAPH_FORMAT_VERSION,
            id_derivation_version: crate::ids::GRAPH_ID_DERIVATION_VERSION,
            physical_id_derivation_version: PHYSICAL_ID_DERIVATION_VERSION,
            name: "no-tier-fields".into(),
            num_vertices: 6,
            num_edges: 0,
            num_directed_edges: 0,
            hierarchy_nodes: 1,
            reachability_domains: 0,
            num_cables: 0,
        };
        let json: serde_json::Value = serde_json::to_value(&metadata).unwrap();
        let keys: Vec<&str> = json
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert!(
            !keys.contains(&"tiers") && !keys.contains(&"tier_ranges"),
            "{keys:?}"
        );
        let round_trip: GraphMetadata = serde_json::from_value(json).unwrap();
        assert_eq!(round_trip.num_vertices, 6);
    }

    #[test]
    fn test_graph_builder_csr_correctness() {
        use crate::FabricGraph;

        let dir = TempDir::new().unwrap();
        let metadata = TopologyMetadata {
            name: "csr_test".into(),
            num_vertices: 4,
            estimated_edges: 4,
        };

        let mut builder = GraphBuilder::new(dir.path(), metadata).unwrap();
        let owner = configure_test_identity(&mut builder);

        let v0 = VertexId::from_path("n0");
        let v1 = VertexId::from_path("n1");
        let v2 = VertexId::from_path("n2");
        let v3 = VertexId::from_path("n3");

        builder
            .add_vertex(v0, owned_attrs(NodeType::ComputeNic, "n0", owner))
            .unwrap();
        builder
            .add_vertex(v1, owned_attrs(NodeType::LeafPort, "n1", owner))
            .unwrap();
        builder
            .add_vertex(v2, owned_attrs(NodeType::LeafPort, "n2", owner))
            .unwrap();
        builder
            .add_vertex(v3, owned_attrs(NodeType::SpinePort, "n3", owner))
            .unwrap();
        builder.vertices_complete().unwrap();

        let e0 = EdgeId::from_path("n0", "n1", 0);
        let e1 = EdgeId::from_path("n1", "n2", 0);
        let e2 = EdgeId::from_path("n2", "n3", 0);
        let e3 = EdgeId::from_path("n0", "n3", 0);

        builder
            .add_edge(e0, v0, v1, EdgeAttrs::new("cable-1", 0, 100))
            .unwrap();
        builder
            .add_edge(e1, v1, v2, EdgeAttrs::new("cable-2", 0, 100))
            .unwrap();
        builder
            .add_edge(e2, v2, v3, EdgeAttrs::new("cable-3", 0, 100))
            .unwrap();
        builder
            .add_edge(e3, v0, v3, EdgeAttrs::new("cable-4", 0, 100))
            .unwrap();

        let meta = builder.finish().unwrap();
        assert_eq!(meta.num_vertices, 4);
        assert_eq!(meta.num_edges, 4);

        // Read back and verify CSR structure
        let graph = FabricGraph::open(dir.path()).unwrap();
        // n0 (idx 0) should have 2 neighbors (n1 and n3, bidirectional)
        assert_eq!(graph.neighbors(0).len(), 2);
        // n1 (idx 1) should have 2 neighbors (n0 and n2)
        assert_eq!(graph.neighbors(1).len(), 2);
        // n2 (idx 2) should have 2 neighbors (n1 and n3)
        assert_eq!(graph.neighbors(2).len(), 2);
        // n3 (idx 3) should have 2 neighbors (n0 and n2)
        assert_eq!(graph.neighbors(3).len(), 2);

        // Forward adjacency carries both directions; no reverse copy is written.
        assert_no_reverse_csr(dir.path());
    }

    fn assert_no_reverse_csr(dir: &Path) {
        for suffix in ["offsets", "neighbors", "edge_idx"] {
            assert!(
                !dir.join(format!("topology/reverse.{suffix}")).exists(),
                "GraphIR must not write topology/reverse.{suffix}"
            );
        }
    }

    #[test]
    fn test_graph_builder_keeps_small_edge_buffer_in_memory() {
        use crate::FabricGraph;

        let dir = TempDir::new().unwrap();
        let metadata = TopologyMetadata {
            name: "in_memory_edge_buffer_test".into(),
            num_vertices: 3,
            estimated_edges: 2,
        };

        let mut builder =
            GraphBuilder::new_with_edge_buffer_limit(dir.path(), metadata, 16).unwrap();
        let owner = configure_test_identity(&mut builder);

        let v0 = VertexId::from_path("n0");
        let v1 = VertexId::from_path("n1");
        let v2 = VertexId::from_path("n2");

        builder
            .add_vertex(v0, owned_attrs(NodeType::ComputeNic, "n0", owner))
            .unwrap();
        builder
            .add_vertex(v1, owned_attrs(NodeType::LeafPort, "n1", owner))
            .unwrap();
        builder
            .add_vertex(v2, owned_attrs(NodeType::SpinePort, "n2", owner))
            .unwrap();
        builder.vertices_complete().unwrap();

        builder
            .add_edge(
                EdgeId::from_path("n0", "n1", 0),
                v0,
                v1,
                EdgeAttrs::new("cable-1", 0, 100),
            )
            .unwrap();
        builder
            .add_edge(
                EdgeId::from_path("n1", "n2", 0),
                v1,
                v2,
                EdgeAttrs::new("cable-2", 0, 100),
            )
            .unwrap();

        assert!(!builder.edge_buffer.has_spilled());
        assert_eq!(builder.edge_buffer.pending.len(), 4);

        builder.finish().unwrap();

        assert!(!dir.path().join("topology/edge-chunks.tmp").exists());
        let graph = FabricGraph::open(dir.path()).unwrap();
        assert_eq!(graph.neighbors(0), &[1]);
        assert_eq!(graph.neighbors(1), &[0, 2]);
        assert_eq!(graph.neighbors(2), &[1]);
    }

    #[test]
    fn test_graph_builder_spills_and_merges_chunked_edge_buffer() {
        use crate::FabricGraph;

        let dir = TempDir::new().unwrap();
        let metadata = TopologyMetadata {
            name: "chunked_edge_buffer_test".into(),
            num_vertices: 4,
            estimated_edges: 3,
        };

        let mut builder =
            GraphBuilder::new_with_edge_buffer_limit(dir.path(), metadata, 3).unwrap();
        let owner = configure_test_identity(&mut builder);

        let v0 = VertexId::from_path("n0");
        let v1 = VertexId::from_path("n1");
        let v2 = VertexId::from_path("n2");
        let v3 = VertexId::from_path("n3");

        for (id, path) in [(v0, "n0"), (v1, "n1"), (v2, "n2"), (v3, "n3")] {
            builder
                .add_vertex(id, owned_attrs(NodeType::ComputeNic, path, owner))
                .unwrap();
        }
        builder.vertices_complete().unwrap();

        builder
            .add_edge(
                EdgeId::from_path("n2", "n3", 0),
                v2,
                v3,
                EdgeAttrs::new("cable-1", 0, 100),
            )
            .unwrap();
        builder
            .add_edge(
                EdgeId::from_path("n0", "n2", 0),
                v0,
                v2,
                EdgeAttrs::new("cable-2", 0, 100),
            )
            .unwrap();

        assert!(builder.edge_buffer.has_spilled());
        assert_eq!(builder.edge_buffer.pending.len(), 0);
        assert!(dir.path().join("topology/edge-chunks.tmp").exists());

        builder
            .add_edge(
                EdgeId::from_path("n1", "n3", 0),
                v1,
                v3,
                EdgeAttrs::new("cable-3", 0, 100),
            )
            .unwrap();

        let meta = builder.finish().unwrap();
        assert_eq!(meta.num_directed_edges, 6);
        assert!(!dir.path().join("topology/edge-chunks.tmp").exists());

        let graph = FabricGraph::open(dir.path()).unwrap();
        assert_eq!(graph.neighbors(0), &[2]);
        assert_eq!(graph.neighbors(1), &[3]);
        assert_eq!(graph.neighbors(2), &[0, 3]);
        assert_eq!(graph.neighbors(3), &[1, 2]);

        assert_no_reverse_csr(dir.path());
    }

    #[test]
    fn test_duplicate_vertex_id_rejected() {
        let dir = TempDir::new().unwrap();
        let metadata = TopologyMetadata {
            name: "dup_vertex_test".into(),
            num_vertices: 2,
            estimated_edges: 0,
        };

        let mut builder = GraphBuilder::new(dir.path(), metadata).unwrap();
        let owner = configure_test_identity(&mut builder);

        let v0 = VertexId::from_path("n0");

        // First add should succeed
        builder
            .add_vertex(v0, owned_attrs(NodeType::ComputeNic, "n0", owner))
            .unwrap();

        // Second add with the same VertexId must be rejected
        let second_result = builder.add_vertex(v0, owned_attrs(NodeType::ComputeNic, "n0", owner));
        assert!(
            second_result.is_err(),
            "duplicate vertex ID should be rejected"
        );

        // RT-ARCH-775: the error is typed and names the repeated path.
        match second_result.unwrap_err() {
            GraphError::DuplicatePhysicalDeclaration { kind, name } => {
                assert_eq!(kind, crate::error::PhysicalIdentityKind::Vertex);
                assert_eq!(name, "n0");
            }
            other => panic!("expected a duplicate vertex declaration, got {other}"),
        }

        // Verify internal state was not corrupted: count should still be 1
        assert_eq!(
            builder.vertex_count, 1,
            "vertex_count should not increment on duplicate"
        );
        assert_eq!(
            builder.vertex_id_to_idx.len(),
            1,
            "id map should still have 1 entry"
        );
    }

    /// RT-ARCH-775: a vertex ID must be the one its path derives.
    #[test]
    fn add_vertex_rejects_id_not_derived_from_its_path() {
        let dir = TempDir::new().unwrap();
        let metadata = TopologyMetadata {
            name: "underived_vertex_test".into(),
            num_vertices: 1,
            estimated_edges: 0,
        };
        let mut builder = GraphBuilder::new(dir.path(), metadata).unwrap();
        let owner = configure_test_identity(&mut builder);
        let error = builder
            .add_vertex(
                VertexId::from_path("n0"),
                owned_attrs(NodeType::ComputeNic, "n1", owner),
            )
            .unwrap_err();
        match error {
            GraphError::PhysicalIdentityMismatch {
                kind,
                name,
                expected,
                actual,
            } => {
                assert_eq!(kind, crate::error::PhysicalIdentityKind::Vertex);
                assert_eq!(name, "n1");
                assert_eq!(expected, VertexId::from_path("n1").raw());
                assert_eq!(actual, VertexId::from_path("n0").raw());
            }
            other => panic!("expected a vertex identity mismatch, got {other}"),
        }
        assert_eq!(builder.vertex_count, 0);
    }

    /// RT-ARCH-775: a repeated path and two paths sharing one 64-bit ID are
    /// different faults and are reported as such, naming both paths.
    #[test]
    fn duplicate_vertex_error_distinguishes_repeat_from_collision() {
        let id = VertexId::from_path("n0");
        match duplicate_vertex_error(id, "n0".into(), "n0".into()) {
            GraphError::DuplicatePhysicalDeclaration { kind, name } => {
                assert_eq!(kind, crate::error::PhysicalIdentityKind::Vertex);
                assert_eq!(name, "n0");
            }
            other => panic!("expected a duplicate declaration, got {other}"),
        }
        match duplicate_vertex_error(id, "n0".into(), "elsewhere".into()) {
            GraphError::PhysicalIdentityCollision {
                kind,
                id: collided,
                existing_name,
                conflicting_name,
            } => {
                assert_eq!(kind, crate::error::PhysicalIdentityKind::Vertex);
                assert_eq!(collided, id.raw());
                assert_eq!(existing_name, "n0");
                assert_eq!(conflicting_name, "elsewhere");
            }
            other => panic!("expected an identity collision, got {other}"),
        }
    }

    /// RT-ARCH-775: declaring one strand twice is reported as a repeat, not
    /// as two distinct edges colliding.
    #[test]
    fn repeated_edge_declaration_is_reported_as_the_same_edge() {
        let dir = TempDir::new().unwrap();
        let metadata = TopologyMetadata {
            name: "repeated_edge_test".into(),
            num_vertices: 2,
            estimated_edges: 2,
        };
        let mut builder = GraphBuilder::new(dir.path(), metadata).unwrap();
        let owner = configure_test_identity(&mut builder);
        let v0 = VertexId::from_path("n0");
        let v1 = VertexId::from_path("n1");
        builder
            .add_vertex(v0, owned_attrs(NodeType::ComputeNic, "n0", owner))
            .unwrap();
        builder
            .add_vertex(v1, owned_attrs(NodeType::LeafPort, "n1", owner))
            .unwrap();
        builder.vertices_complete().unwrap();
        let e0 = EdgeId::from_path("n0", "n1", 0);
        for _ in 0..2 {
            builder
                .add_edge(e0, v0, v1, EdgeAttrs::new("cable-1", 0, 100))
                .unwrap();
        }
        let error = builder.finish().expect_err("a repeated edge is rejected");
        assert!(
            matches!(error, GraphError::DuplicateEdgeId { .. }),
            "{error}"
        );
        assert_eq!(
            error.to_string(),
            GraphError::DuplicateEdgeId {
                id: e0.raw(),
                first_row: 0,
                second_row: 1,
                first: "n0 <-> n1 position 0".into(),
                second: "n0 <-> n1 position 0".into(),
                same_identity: true,
            }
            .to_string()
        );
    }

    #[test]
    fn test_duplicate_edge_id_rejected() {
        let dir = TempDir::new().unwrap();
        let metadata = TopologyMetadata {
            name: "dup_edge_test".into(),
            num_vertices: 3,
            estimated_edges: 2,
        };

        let mut builder = GraphBuilder::new(dir.path(), metadata).unwrap();
        let owner = configure_test_identity(&mut builder);

        let v0 = VertexId::from_path("n0");
        let v1 = VertexId::from_path("n1");
        let v2 = VertexId::from_path("n2");

        builder
            .add_vertex(v0, owned_attrs(NodeType::ComputeNic, "n0", owner))
            .unwrap();
        builder
            .add_vertex(v1, owned_attrs(NodeType::LeafPort, "n1", owner))
            .unwrap();
        builder
            .add_vertex(v2, owned_attrs(NodeType::LeafPort, "n2", owner))
            .unwrap();
        builder.vertices_complete().unwrap();

        let e0 = EdgeId::from_path("n0", "n1", 0);

        // First edge add should succeed
        builder
            .add_edge(e0, v0, v1, EdgeAttrs::new("cable-1", 0, 100))
            .unwrap();

        // The same EdgeId with different endpoints is admitted to the row
        // stream and rejected exactly by the bounded pass at finish, with
        // both row witnesses, before any index or metadata is written.
        builder
            .add_edge(e0, v1, v2, EdgeAttrs::new("cable-2", 0, 100))
            .unwrap();
        assert_eq!(builder.resident_edge_id_records(), 0);

        // RT-ARCH-775: the error names both rows and says the edges differ.
        let error = builder
            .finish()
            .expect_err("duplicate edge ID should be rejected");
        assert!(
            matches!(error, GraphError::DuplicateEdgeId { .. }),
            "{error}"
        );
        assert_eq!(
            error.to_string(),
            GraphError::DuplicateEdgeId {
                id: e0.raw(),
                first_row: 0,
                second_row: 1,
                first: "n0 <-> n1 position 0".into(),
                second: "n1 <-> n2 position 0".into(),
                same_identity: false,
            }
            .to_string()
        );
        assert!(!dir.path().join("meta.json").exists());
        assert!(crate::FabricGraph::open(dir.path()).is_err());
        assert!(builder
            .finish()
            .expect_err("a rejected builder must stay unusable")
            .to_string()
            .contains("poisoned"));
    }

    #[test]
    fn cable_identity_collision_is_typed_and_retains_both_witnesses() {
        fn collide(_: &str) -> CableId {
            CableId::from_raw(0x1234)
        }

        let dir = TempDir::new().unwrap();
        let mut builder = GraphBuilder::new(
            dir.path(),
            TopologyMetadata {
                name: "collision".into(),
                num_vertices: 2,
                estimated_edges: 2,
            },
        )
        .unwrap();
        let owner = configure_test_identity(&mut builder);
        builder.set_test_cable_id_deriver(collide);
        let left = VertexId::from_path("left");
        let right = VertexId::from_path("right");
        builder
            .add_vertex(left, owned_attrs(NodeType::LeafPort, "left", owner))
            .unwrap();
        builder
            .add_vertex(right, owned_attrs(NodeType::LeafPort, "right", owner))
            .unwrap();
        builder.vertices_complete().unwrap();
        builder
            .add_edge(
                EdgeId::from_path("left", "right", 0),
                left,
                right,
                EdgeAttrs::new("opaque-a", 0, 100),
            )
            .unwrap();
        let error = builder
            .add_edge(
                EdgeId::from_path("left", "right", 1),
                left,
                right,
                EdgeAttrs::new("opaque-b", 1, 100),
            )
            .unwrap_err();
        assert!(matches!(
            error,
            GraphError::PhysicalIdentityCollision {
                kind: crate::error::PhysicalIdentityKind::Cable,
                id: 0x1234,
                ref existing_name,
                ref conflicting_name,
            } if existing_name == "opaque-a" && conflicting_name == "opaque-b"
        ));
    }

    // ---- RT-ARCH-064: bounded duplicate-EdgeId detection ----

    const EDGE_ID_RUN_DIR_REL: &str = "topology/edge-id-runs.tmp";

    /// First duplicate in insertion order, exactly as a resident map reports it.
    fn in_memory_first_duplicate(ids: &[EdgeId]) -> Option<(EdgeId, usize, usize)> {
        let mut seen: FxHashMap<EdgeId, usize> = FxHashMap::default();
        for (idx, &id) in ids.iter().enumerate() {
            if let Some(&first) = seen.get(&id) {
                return Some((id, first, idx));
            }
            seen.insert(id, idx);
        }
        None
    }

    /// The error the finish-time pass must report for the oracle's witness
    /// rows, describing each row as `lower_corpus` lowered it.
    fn duplicate_message(
        rows: &[CorpusRow],
        id: EdgeId,
        existing: usize,
        attempted: usize,
    ) -> String {
        let describe = |row: CorpusRow| match row {
            CorpusRow::Strand(strand) => format!("left <-> right position {strand}"),
            CorpusRow::Forwarding(_) => "forwarding hub <-> left".to_string(),
        };
        let first = describe(rows[existing]);
        let second = describe(rows[attempted]);
        GraphError::DuplicateEdgeId {
            id: id.raw(),
            first_row: existing as u32,
            second_row: attempted as u32,
            same_identity: first == second,
            first,
            second,
        }
        .to_string()
    }

    fn lcg(state: &mut u64) -> u64 {
        *state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        *state ^ (*state >> 29)
    }

    /// One lowered row: a physical strand on a shared cable, or a forwarding
    /// relation with an arbitrary raw id (both share the EdgeId space).
    #[derive(Clone, Copy)]
    enum CorpusRow {
        Strand(u16),
        Forwarding(EdgeId),
    }

    struct CorpusBuild {
        dir: TempDir,
        builder: GraphBuilder,
        ids: Vec<EdgeId>,
    }

    fn lower_corpus(rows: &[CorpusRow], capacity: u64, run_limit: Option<usize>) -> CorpusBuild {
        let dir = TempDir::new().unwrap();
        let mut builder = GraphBuilder::new(
            dir.path(),
            TopologyMetadata {
                name: "edge_id_corpus".into(),
                num_vertices: 3,
                estimated_edges: capacity,
            },
        )
        .unwrap();
        if let Some(limit) = run_limit {
            builder.set_test_edge_id_run_limit(limit);
        }
        let owner = configure_test_identity(&mut builder);
        let left = VertexId::from_path("left");
        let right = VertexId::from_path("right");
        builder
            .add_vertex(left, owned_attrs(NodeType::LeafPort, "left", owner))
            .unwrap();
        builder
            .add_vertex(right, owned_attrs(NodeType::SpinePort, "right", owner))
            .unwrap();
        // The hub forwards for `left`, so it shares left's tiered leaf owner.
        let leaf_owner = HierarchyNodeId::from_stable_name("test-leaf");
        let hub = VertexId::from_path("hub");
        builder
            .add_vertex(hub, owned_attrs(NodeType::CrossbarPort, "hub", leaf_owner))
            .unwrap();
        builder.vertices_complete().unwrap();
        let mut ids = Vec::with_capacity(rows.len());
        let mut start = 0;
        while start < rows.len() {
            match rows[start] {
                CorpusRow::Forwarding(id) => {
                    builder
                        .add_forwarding_edge(id, left, hub, leaf_owner)
                        .expect("duplicate EdgeIds are rejected by the finish-time pass");
                    ids.push(id);
                    start += 1;
                }
                CorpusRow::Strand(_) => {
                    let mut end = start;
                    while end < rows.len()
                        && end - start < 16
                        && matches!(rows[end], CorpusRow::Strand(_))
                    {
                        end += 1;
                    }
                    let cable = format!("corpus-cable-{start}");
                    let segments = [cable.as_str()];
                    let batch: Vec<EdgeBatchRow> = rows[start..end]
                        .iter()
                        .map(|row| {
                            let CorpusRow::Strand(strand) = *row else {
                                unreachable!()
                            };
                            EdgeBatchRow::new(
                                EdgeId::from_vertices(left, right, strand),
                                left,
                                right,
                                strand,
                                100,
                            )
                        })
                        .collect();
                    ids.extend(batch.iter().map(|row| row.id));
                    builder
                        .add_edge_batch(
                            EdgeCableEvidence::new(&cable, &segments),
                            &mut batch.into_iter(),
                        )
                        .expect("duplicate EdgeIds are rejected by the finish-time pass");
                    start = end;
                }
            }
        }
        CorpusBuild { dir, builder, ids }
    }

    fn assert_no_partial_publication(dir: &Path) {
        assert!(
            !dir.join(EDGE_ID_RUN_DIR_REL).exists(),
            "sort runs must be removed"
        );
        assert!(
            !dir.join("meta.json").exists(),
            "a failed build must not write meta.json"
        );
        assert!(crate::FabricGraph::open(dir).is_err());
    }

    #[test]
    fn duplicate_edge_id_is_rejected_at_finish_with_the_first_insertion_order_witness() {
        // Sorted id order (C, E, B, D, A) differs from row order, B occurs
        // three times, and A's first occurrence is earliest but its repeat is
        // not: the witness is B at rows 1 and 5, as a resident map reports it.
        let [a, b, c, d, e] = [900, 500, 100, 700, 300].map(EdgeId::from_raw);
        let rows: Vec<CorpusRow> = [a, b, c, d, e, b, b, c, a, e]
            .into_iter()
            .map(CorpusRow::Forwarding)
            .collect();
        for run_limit in [None, Some(1), Some(2), Some(3)] {
            let mut build = lower_corpus(&rows, 10, run_limit);
            assert_eq!(
                in_memory_first_duplicate(&build.ids),
                Some((b, 1, 5)),
                "fixture oracle"
            );
            let error = build
                .builder
                .finish()
                .expect_err("duplicate EdgeIds must be rejected")
                .to_string();
            assert_eq!(
                error,
                duplicate_message(&rows, b, 1, 5),
                "run_limit={run_limit:?}"
            );
            assert_no_partial_publication(build.dir.path());
            let retry = build
                .builder
                .finish()
                .expect_err("finish must not retry")
                .to_string();
            assert!(retry.contains("poisoned"), "{retry}");
        }

        // A forwarding row may not reuse a physical strand's EdgeId.
        let left = VertexId::from_path("left");
        let right = VertexId::from_path("right");
        let strand0 = EdgeId::from_vertices(left, right, 0);
        let rows = [
            CorpusRow::Strand(0),
            CorpusRow::Strand(1),
            CorpusRow::Forwarding(EdgeId::from_raw(7)),
            CorpusRow::Forwarding(strand0),
        ];
        for run_limit in [None, Some(1)] {
            let mut build = lower_corpus(&rows, 4, run_limit);
            let error = build.builder.finish().unwrap_err().to_string();
            assert_eq!(error, duplicate_message(&rows, strand0, 0, 3));
            assert_no_partial_publication(build.dir.path());
        }
    }

    #[test]
    fn duplicate_detection_agrees_with_the_in_memory_oracle_on_a_generated_corpus() {
        let mut duplicates = 0;
        for seed in 0..48_u64 {
            let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
            let len = 1 + (seed as usize * 37) % 300;
            let domain = [u64::MAX, len as u64 * 4, len as u64, 3][seed as usize % 4];
            let rows: Vec<CorpusRow> = (0..len)
                .map(|_| CorpusRow::Forwarding(EdgeId::from_raw(lcg(&mut state) % domain)))
                .collect();
            for run_limit in [None, Some(1), Some(2), Some(5), Some(64)] {
                let mut build = lower_corpus(&rows, len as u64, run_limit);
                match in_memory_first_duplicate(&build.ids) {
                    Some((id, existing, attempted)) => {
                        duplicates += 1;
                        let error = build.builder.finish().unwrap_err().to_string();
                        assert_eq!(
                            error,
                            duplicate_message(&rows, id, existing, attempted),
                            "seed={seed} run_limit={run_limit:?}"
                        );
                        assert_no_partial_publication(build.dir.path());
                    }
                    None => {
                        build.builder.finish().unwrap();
                        assert_every_edge_id_resolves_to_its_row(&build);
                    }
                }
            }
        }
        assert!(duplicates > 0, "the corpus must exercise rejection");
    }

    #[test]
    fn duplicate_pass_holds_at_most_the_run_limit_and_no_construction_state() {
        let rows: Vec<CorpusRow> = (0..100).map(CorpusRow::Strand).collect();
        let mut build = lower_corpus(&rows, 100, Some(4));
        assert_eq!(
            build.builder.resident_edge_id_records(),
            0,
            "construction must not retain per-edge identity records"
        );
        build.builder.finish().unwrap();
        let peak = build.builder.peak_resident_edge_id_records();
        assert!(
            (1..=4).contains(&peak),
            "duplicate pass resident records {peak} must be in 1..=run limit 4"
        );
        assert_every_edge_id_resolves_to_its_row(&build);
    }

    fn assert_every_edge_id_resolves_to_its_row(build: &CorpusBuild) {
        assert!(!build.dir.path().join(EDGE_ID_RUN_DIR_REL).exists());
        let graph = crate::FabricGraph::open(build.dir.path()).unwrap();
        for (idx, &id) in build.ids.iter().enumerate() {
            assert_eq!(
                graph.edge_by_id(id).map(|edge| edge.index()),
                Some(idx as u32)
            );
        }
    }

    #[test]
    fn interrupted_duplicate_merge_removes_runs_and_publishes_no_graph() {
        let rows: Vec<CorpusRow> = (0..20).map(CorpusRow::Strand).collect();
        let mut build = lower_corpus(&rows, 20, Some(2));
        build.builder.set_test_edge_id_merge_failure_after(5);
        let error = build
            .builder
            .finish()
            .expect_err("an interrupted duplicate merge must fail the build")
            .to_string();
        assert!(
            error.contains("injected edge-id merge interruption"),
            "{error}"
        );
        assert_no_partial_publication(build.dir.path());
        let retry = build.builder.finish().unwrap_err().to_string();
        assert!(retry.contains("poisoned"), "{retry}");
    }

    #[test]
    fn physical_strands_round_trip_exact_ordinal_length_identity_and_segments() {
        use crate::types::StrandStatus;
        for run_limit in [None, Some(1)] {
            let dir = TempDir::new().unwrap();
            let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
                dir.path(),
                TopologyMetadata {
                    name: "strand_round_trip".into(),
                    num_vertices: 3,
                    estimated_edges: 6,
                },
                4,
            )
            .unwrap();
            if let Some(limit) = run_limit {
                builder.set_test_edge_id_run_limit(limit);
            }
            let owner = configure_test_identity(&mut builder);
            let [x, y, z] = ["x", "y", "z"].map(VertexId::from_path);
            for (vertex, path) in [(x, "x"), (y, "y"), (z, "z")] {
                builder
                    .add_vertex(vertex, owned_attrs(NodeType::LeafPort, path, owner))
                    .unwrap();
            }
            builder.vertices_complete().unwrap();

            // (id, a, b, cable, segments, strand, length, status, wavelength)
            type Expected = (
                EdgeId,
                VertexId,
                VertexId,
                &'static str,
                Vec<&'static str>,
                u16,
                Option<u64>,
                StrandStatus,
                Option<u16>,
                crate::physical::CableMedium,
            );
            let mut expected: Vec<Expected> = Vec::new();
            let domain_segments = ["patch-b", "patch-a"];
            let domain_rows = [
                EdgeBatchRow::new(EdgeId::from_vertices(x, y, 0), x, y, 0, 100)
                    .with_medium(crate::physical::CableMedium::Copper),
                EdgeBatchRow::new(EdgeId::from_vertices(x, y, 3), x, y, 3, 250)
                    .with_status(StrandStatus::Degraded)
                    .with_wavelength(1310),
                EdgeBatchRow::new(EdgeId::from_vertices(y, x, 65535), y, x, 65535, 4_000_000)
                    .with_status(StrandStatus::Maintenance)
                    .with_wavelength(1550),
            ];
            for row in &domain_rows {
                expected.push((
                    row.id,
                    row.a,
                    row.b,
                    "domain-x",
                    vec!["patch-a", "patch-b"],
                    row.strand_index,
                    row.length_nm,
                    row.status,
                    row.wavelength_nm,
                    row.medium,
                ));
            }
            builder
                .add_edge_batch(
                    EdgeCableEvidence::new("domain-x", &domain_segments),
                    &mut domain_rows.into_iter(),
                )
                .unwrap();
            let patch_rows = [
                EdgeBatchRow::new(EdgeId::from_vertices(y, z, 1), y, z, 1, 17),
                // RT-ARCH-794: an explicitly unknown length round-trips as unknown.
                EdgeBatchRow::new(EdgeId::from_vertices(y, z, 2), y, z, 2, 18)
                    .with_unknown_length(),
            ];
            for row in &patch_rows {
                expected.push((
                    row.id,
                    row.a,
                    row.b,
                    "patch-a",
                    vec!["patch-a"],
                    row.strand_index,
                    row.length_nm,
                    row.status,
                    row.wavelength_nm,
                    row.medium,
                ));
            }
            builder
                .add_edge_batch(
                    EdgeCableEvidence::new("patch-a", &["patch-a"]),
                    &mut patch_rows.into_iter(),
                )
                .unwrap();
            let owned = EdgeId::from_vertices(x, z, 7);
            builder
                .add_edge(owned, x, z, EdgeAttrs::new("trunk-z", 7, 1))
                .unwrap();
            expected.push((
                owned,
                x,
                z,
                "trunk-z",
                vec!["trunk-z"],
                7,
                Some(1),
                StrandStatus::Active,
                None,
                crate::physical::CableMedium::Unknown,
            ));

            let meta = builder.finish().unwrap();
            assert_eq!(meta.num_edges, 6);
            assert_eq!(meta.num_cables, 4, "domain-x, patch-a, patch-b, trunk-z");
            let graph = crate::FabricGraph::open(dir.path()).unwrap();
            for (idx, (id, a, b, cable, segments, strand, length, status, wavelength, medium)) in
                expected.into_iter().enumerate()
            {
                let edge = graph.edge(idx as u32).unwrap();
                assert_eq!(edge.id(), id, "row {idx}");
                assert_eq!(graph.edge_by_id(id).map(|e| e.index()), Some(idx as u32));
                let (ea, eb) = edge.endpoints().unwrap();
                let mut got = [ea.id(), eb.id()];
                let mut want = [a, b];
                got.sort();
                want.sort();
                assert_eq!(got, want, "row {idx} endpoints");
                let attrs = edge.attrs_ref().unwrap();
                assert_eq!(attrs.cable_id, CableId::from_name(cable), "row {idx}");
                assert_eq!(attrs.cable_name, Some(cable), "row {idx}");
                let mut got_segments: Vec<&str> = attrs
                    .segment_cable_names
                    .iter()
                    .map(String::as_str)
                    .collect();
                got_segments.sort_unstable();
                assert_eq!(got_segments, segments, "row {idx} segment membership");
                assert_eq!(attrs.strand_index, strand, "row {idx} strand ordinal");
                assert_eq!(attrs.length_nm, length, "row {idx} length");
                assert_eq!(attrs.status, status, "row {idx} status");
                assert_eq!(attrs.wavelength_nm, wavelength, "row {idx} wavelength");
                assert_eq!(attrs.medium, medium, "row {idx} medium");
            }
        }
    }

    #[test]
    fn reopen_rejects_a_duplicate_edge_id_row_written_behind_the_builder() {
        let rows: Vec<CorpusRow> = (0..4).map(CorpusRow::Strand).collect();
        let mut build = lower_corpus(&rows, 4, None);
        build.builder.finish().unwrap();
        assert!(crate::FabricGraph::open(build.dir.path()).is_ok());
        let ids_path = build.dir.path().join("edges/ids.bin");
        let mut bytes = std::fs::read(&ids_path).unwrap();
        let row1: [u8; 8] = bytes[8..16].try_into().unwrap();
        bytes[24..32].copy_from_slice(&row1);
        std::fs::write(&ids_path, bytes).unwrap();
        let error = crate::FabricGraph::open(build.dir.path())
            .err()
            .expect("a repeated edge ID row must fail open")
            .to_string();
        assert!(error.contains("at rows 1 and 3"), "{error}");
    }
}
