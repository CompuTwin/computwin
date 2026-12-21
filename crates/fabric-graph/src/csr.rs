//! Compressed Sparse Row (CSR) graph representation.
//!
//! CSR is highly cache-efficient for graph traversals and supports
//! memory-mapped access for billion-edge graphs.

use bytemuck::cast_slice;
use memmap2::Mmap;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::ops::Range;
use std::path::Path;

use crate::builder::GraphMetadata;
use crate::error::{GraphError, Result};
use crate::format::{EdgeData, VertexData};
use crate::GraphArtifactSnapshot;

/// Memory-mapped CSR view for read-only access.
pub struct CsrView {
    /// Cumulative edge counts per vertex: offsets[v] is the start of v's edges
    offsets_mmap: Option<Mmap>,
    /// Neighbor vertex indices
    neighbors_mmap: Option<Mmap>,
    /// Edge indices (for attribute lookup)
    edge_idx_mmap: Option<Mmap>,
    /// Number of vertices
    num_vertices: u32,
    /// Number of edges (directed, so bidirectional edges are counted twice)
    num_edges: u64,
}

impl CsrView {
    /// Open a CSR from memory-mapped files.
    pub fn open(dir: &Path, prefix: &str) -> Result<Self> {
        let offsets_path = dir.join(format!("{}.offsets", prefix));
        let neighbors_path = dir.join(format!("{}.neighbors", prefix));
        let edge_idx_path = dir.join(format!("{}.edge_idx", prefix));

        let offsets_file = File::open(&offsets_path)?;
        let neighbors_file = File::open(&neighbors_path)?;
        let edge_idx_file = File::open(&edge_idx_path)?;

        Self::from_files(
            offsets_file,
            neighbors_file,
            edge_idx_file,
            &offsets_path,
            &neighbors_path,
            &edge_idx_path,
        )
    }

    pub(crate) fn open_snapshot(
        snapshot: &GraphArtifactSnapshot,
        relative_dir: &Path,
        prefix: &str,
    ) -> Result<Self> {
        let offsets_path = relative_dir.join(format!("{prefix}.offsets"));
        let neighbors_path = relative_dir.join(format!("{prefix}.neighbors"));
        let edge_idx_path = relative_dir.join(format!("{prefix}.edge_idx"));
        Self::from_files(
            snapshot.open_file(&offsets_path)?,
            snapshot.open_file(&neighbors_path)?,
            snapshot.open_file(&edge_idx_path)?,
            &offsets_path,
            &neighbors_path,
            &edge_idx_path,
        )
    }

    fn from_files(
        offsets_file: File,
        neighbors_file: File,
        edge_idx_file: File,
        offsets_path: &Path,
        neighbors_path: &Path,
        edge_idx_path: &Path,
    ) -> Result<Self> {
        let offsets_len = usize::try_from(offsets_file.metadata()?.len()).map_err(|_| {
            GraphError::InvalidFormat(format!(
                "CSR offsets '{}' do not fit this platform",
                offsets_path.display()
            ))
        })?;
        let neighbors_len = usize::try_from(neighbors_file.metadata()?.len()).map_err(|_| {
            GraphError::InvalidFormat(format!(
                "CSR neighbors '{}' do not fit this platform",
                neighbors_path.display()
            ))
        })?;
        let edge_idx_len = usize::try_from(edge_idx_file.metadata()?.len()).map_err(|_| {
            GraphError::InvalidFormat(format!(
                "CSR edge indices '{}' do not fit this platform",
                edge_idx_path.display()
            ))
        })?;
        if offsets_len < 8 || offsets_len % 8 != 0 {
            return Err(GraphError::InvalidFormat(format!(
                "CSR offsets '{}' byte length {offsets_len} must be a non-zero multiple of 8",
                offsets_path.display()
            )));
        }
        if neighbors_len % 4 != 0 {
            return Err(GraphError::InvalidFormat(format!(
                "CSR neighbors '{}' byte length {neighbors_len} is not a multiple of 4",
                neighbors_path.display()
            )));
        }
        if edge_idx_len % 4 != 0 {
            return Err(GraphError::InvalidFormat(format!(
                "CSR edge indices '{}' byte length {edge_idx_len} is not a multiple of 4",
                edge_idx_path.display()
            )));
        }
        if neighbors_len != edge_idx_len {
            return Err(GraphError::InvalidFormat(format!(
                "CSR neighbors contain {} rows but edge indices contain {} rows",
                neighbors_len / 4,
                edge_idx_len / 4
            )));
        }

        let offsets_mmap = Some(unsafe { Mmap::map(&offsets_file)? });
        let neighbors_mmap = if neighbors_len == 0 {
            None
        } else {
            Some(unsafe { Mmap::map(&neighbors_file)? })
        };
        let edge_idx_mmap = if edge_idx_len == 0 {
            None
        } else {
            Some(unsafe { Mmap::map(&edge_idx_file)? })
        };
        let offsets: &[u64] = cast_slice(offsets_mmap.as_deref().unwrap_or_default());
        let directed_rows = neighbors_len / 4;
        if offsets[0] != 0 {
            return Err(GraphError::InvalidFormat(format!(
                "CSR offsets must start at zero, found {}",
                offsets[0]
            )));
        }
        for (index, pair) in offsets.windows(2).enumerate() {
            if pair[0] > pair[1] {
                return Err(GraphError::InvalidFormat(format!(
                    "CSR offsets are not monotone at rows {index} and {}",
                    index + 1
                )));
            }
            if pair[1] > directed_rows as u64 {
                return Err(GraphError::InvalidFormat(format!(
                    "CSR offset {} exceeds directed row count {directed_rows}",
                    pair[1]
                )));
            }
        }
        if offsets.last().copied() != Some(directed_rows as u64) {
            return Err(GraphError::InvalidFormat(format!(
                "CSR final offset {} does not equal directed row count {directed_rows}",
                offsets.last().copied().unwrap_or_default()
            )));
        }
        let vertex_rows = offsets.len() - 1;
        let num_vertices = u32::try_from(vertex_rows).map_err(|_| {
            GraphError::InvalidFormat(format!("CSR vertex count {vertex_rows} exceeds u32"))
        })?;
        let num_edges = u64::try_from(directed_rows)
            .map_err(|_| GraphError::InvalidFormat("CSR directed row count exceeds u64".into()))?;

        Ok(Self {
            offsets_mmap,
            neighbors_mmap,
            edge_idx_mmap,
            num_vertices,
            num_edges,
        })
    }

    pub(crate) fn validate_against_graph(
        &self,
        metadata: &GraphMetadata,
        vertices: &VertexData,
        edges: &EdgeData,
    ) -> Result<()> {
        if u64::from(self.num_vertices) != metadata.num_vertices {
            return Err(GraphError::InvalidFormat(format!(
                "CSR vertex count {} does not equal metadata vertex count {}",
                self.num_vertices, metadata.num_vertices
            )));
        }
        let expected_directed = metadata.num_edges.checked_mul(2).ok_or_else(|| {
            GraphError::InvalidFormat("metadata edge count overflows directed cardinality".into())
        })?;
        if metadata.num_directed_edges != expected_directed {
            return Err(GraphError::InvalidFormat(format!(
                "metadata directed edge count {} does not equal twice edge count {expected_directed}",
                metadata.num_directed_edges
            )));
        }
        if self.num_edges != expected_directed {
            return Err(GraphError::InvalidFormat(format!(
                "CSR directed row count {} does not equal metadata directed edge count {expected_directed}",
                self.num_edges
            )));
        }

        let edge_count = usize::try_from(metadata.num_edges).map_err(|_| {
            GraphError::InvalidFormat("metadata edge count does not fit this platform".into())
        })?;
        // RT-ARCH-775: one row per endpoint side. Bit 0 is the row under
        // endpoints[0], bit 1 the row under endpoints[1]; a self-loop takes
        // bit 0 then bit 1 from its one vertex.
        let mut sides = vec![0u8; edge_count];
        let neighbors = self.neighbors();
        let edge_indices = self.edge_indices();
        for source in 0..self.num_vertices {
            let source_id = vertices.ids.as_slice()[source as usize];
            for position in self.edge_range(source) {
                let neighbor = neighbors[position];
                if neighbor >= self.num_vertices {
                    return Err(GraphError::InvalidFormat(format!(
                        "CSR row {position} references neighbor {neighbor} outside {} vertices",
                        self.num_vertices
                    )));
                }
                let edge_index = edge_indices[position] as usize;
                let Some(endpoints) = edges.endpoints.as_slice().get(edge_index) else {
                    return Err(GraphError::InvalidFormat(format!(
                        "CSR row {position} references edge index {edge_index} outside {edge_count} edges"
                    )));
                };
                let neighbor_id = vertices.ids.as_slice()[neighbor as usize];
                let matches = (endpoints[0] == source_id && endpoints[1] == neighbor_id)
                    || (endpoints[1] == source_id && endpoints[0] == neighbor_id);
                if !matches {
                    return Err(GraphError::InvalidFormat(format!(
                        "CSR row {position} source {source} neighbor {neighbor} contradicts edge {edge_index} endpoints"
                    )));
                }
                let mask = &mut sides[edge_index];
                let side = if endpoints[0] == endpoints[1] {
                    if *mask & 1 == 0 {
                        1
                    } else {
                        2
                    }
                } else if endpoints[0] == source_id {
                    1
                } else {
                    2
                };
                if *mask & side != 0 {
                    return Err(GraphError::InvalidFormat(format!(
                        "CSR edge index {edge_index} is listed twice under endpoint {source}"
                    )));
                }
                *mask |= side;
            }
        }
        if let Some(edge_index) = sides.iter().position(|mask| *mask != 0b11) {
            return Err(GraphError::InvalidFormat(format!(
                "CSR edge index {edge_index} has no row under one of its endpoints"
            )));
        }
        Ok(())
    }

    /// Get the offsets array.
    #[inline]
    fn offsets(&self) -> &[u64] {
        match &self.offsets_mmap {
            Some(mmap) => cast_slice(mmap),
            None => &[],
        }
    }

    /// Get the neighbors array.
    #[inline]
    fn neighbors(&self) -> &[u32] {
        match &self.neighbors_mmap {
            Some(mmap) => cast_slice(mmap),
            None => &[],
        }
    }

    /// Get the edge indices array.
    #[inline]
    fn edge_indices(&self) -> &[u32] {
        match &self.edge_idx_mmap {
            Some(mmap) => cast_slice(mmap),
            None => &[],
        }
    }

    /// Number of vertices.
    #[inline]
    pub fn num_vertices(&self) -> u32 {
        self.num_vertices
    }

    /// Number of directed edges.
    #[inline]
    pub fn num_edges(&self) -> u64 {
        self.num_edges
    }

    /// Get the edge range for a vertex.
    /// Returns an empty range if `v` is out of bounds.
    #[inline]
    pub fn edge_range(&self, v: u32) -> Range<usize> {
        let offsets = self.offsets();
        let vi = v as usize;
        if vi + 1 >= offsets.len() {
            return 0..0;
        }
        let start = offsets[vi] as usize;
        let end = offsets[vi + 1] as usize;
        start..end
    }

    /// Get neighbors of a vertex.
    /// Returns an empty slice if `v` is out of bounds.
    #[inline]
    pub fn neighbors_of(&self, v: u32) -> &[u32] {
        let range = self.edge_range(v);
        if range.is_empty() {
            return &[];
        }
        &self.neighbors()[range]
    }

    /// Get neighbors and edge indices for a vertex.
    /// Returns an empty iterator if `v` is out of bounds.
    #[inline]
    pub fn neighbors_with_edges(&self, v: u32) -> impl Iterator<Item = (u32, u32)> + '_ {
        let range = self.edge_range(v);
        let neighbors = if range.is_empty() {
            &[] as &[u32]
        } else {
            &self.neighbors()[range.clone()]
        };
        let edges = if range.is_empty() {
            &[] as &[u32]
        } else {
            &self.edge_indices()[range]
        };
        neighbors.iter().copied().zip(edges.iter().copied())
    }

    /// Get degree (number of neighbors) of a vertex.
    /// Returns 0 if `v` is out of bounds.
    #[inline]
    pub fn degree(&self, v: u32) -> usize {
        let range = self.edge_range(v);
        range.len()
    }

    /// Iterate all vertices with their neighbor slices.
    pub fn iter_vertices(&self) -> impl Iterator<Item = (u32, &[u32])> {
        (0..self.num_vertices).map(move |v| (v, self.neighbors_of(v)))
    }
}

/// Builder for CSR files using streaming two-pass construction.
///
/// Pass 1: Count degrees
/// Pass 2: Write edges in CSR order
pub struct CsrBuilder {
    num_vertices: u32,
    degrees: Vec<u64>,
    offsets: Vec<u64>,
    current_positions: Vec<u64>,

    neighbors_writer: BufWriter<File>,
    edge_idx_writer: BufWriter<File>,

    pass: BuilderPass,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BuilderPass {
    CountingDegrees,
    WritingEdges,
    Finished,
}

impl CsrBuilder {
    /// Create a new CSR builder.
    pub fn new(num_vertices: u32, dir: &Path, prefix: &str) -> Result<Self> {
        let neighbors_path = dir.join(format!("{}.neighbors", prefix));
        let edge_idx_path = dir.join(format!("{}.edge_idx", prefix));

        let neighbors_file = File::create(neighbors_path)?;
        let edge_idx_file = File::create(edge_idx_path)?;

        Ok(Self {
            num_vertices,
            degrees: vec![0u64; num_vertices as usize],
            offsets: Vec::new(),
            current_positions: Vec::new(),
            neighbors_writer: BufWriter::with_capacity(1 << 20, neighbors_file),
            edge_idx_writer: BufWriter::with_capacity(1 << 20, edge_idx_file),
            pass: BuilderPass::CountingDegrees,
        })
    }

    /// Pass 1: Count an edge (increments degree of source vertex).
    pub fn count_edge(&mut self, src: u32) {
        debug_assert_eq!(self.pass, BuilderPass::CountingDegrees);
        self.degrees[src as usize] += 1;
    }

    /// Transition from pass 1 to pass 2: compute offsets.
    pub fn finalize_counts(&mut self, dir: &Path, prefix: &str) -> Result<()> {
        debug_assert_eq!(self.pass, BuilderPass::CountingDegrees);

        // Compute cumulative offsets
        self.offsets = Vec::with_capacity(self.num_vertices as usize + 1);
        let mut offset = 0u64;
        for &degree in &self.degrees {
            self.offsets.push(offset);
            offset += degree;
        }
        self.offsets.push(offset);

        // Write offsets file
        let offsets_path = dir.join(format!("{}.offsets", prefix));
        let mut offsets_file = BufWriter::new(File::create(offsets_path)?);
        for &o in &self.offsets {
            offsets_file.write_all(&o.to_le_bytes())?;
        }
        offsets_file.flush()?;

        // Pre-allocate neighbor and edge_idx files
        let total_edges = offset;
        self.neighbors_writer.get_ref().set_len(total_edges * 4)?;
        self.edge_idx_writer.get_ref().set_len(total_edges * 4)?;

        // Initialize position trackers
        self.current_positions = self.offsets.clone();
        self.current_positions.pop(); // Remove the last sentinel

        self.pass = BuilderPass::WritingEdges;
        Ok(())
    }

    /// Pass 2: Write an edge.
    pub fn write_edge(&mut self, src: u32, dst: u32, edge_idx: u32) -> Result<()> {
        debug_assert_eq!(self.pass, BuilderPass::WritingEdges);

        let pos = self.current_positions[src as usize];
        self.current_positions[src as usize] += 1;

        // Seek and write neighbor
        use std::io::{Seek, SeekFrom};
        self.neighbors_writer.seek(SeekFrom::Start(pos * 4))?;
        self.neighbors_writer.write_all(&dst.to_le_bytes())?;

        // Seek and write edge index
        self.edge_idx_writer.seek(SeekFrom::Start(pos * 4))?;
        self.edge_idx_writer.write_all(&edge_idx.to_le_bytes())?;

        Ok(())
    }

    /// Finish building and flush all files.
    pub fn finish(mut self) -> Result<()> {
        self.neighbors_writer.flush()?;
        self.edge_idx_writer.flush()?;
        self.pass = BuilderPass::Finished;
        Ok(())
    }
}

/// Single-pass CSR builder for when edges arrive sorted by source vertex.
pub struct StreamingCsrBuilder {
    current_vertex: u32,
    current_offset: u64,
    num_vertices: u32,
    started: bool,

    offsets_writer: BufWriter<File>,
    neighbors_writer: BufWriter<File>,
    edge_idx_writer: BufWriter<File>,
}

impl StreamingCsrBuilder {
    /// Create a new streaming CSR builder.
    pub fn new(num_vertices: u32, dir: &Path, prefix: &str) -> Result<Self> {
        let offsets_path = dir.join(format!("{}.offsets", prefix));
        let neighbors_path = dir.join(format!("{}.neighbors", prefix));
        let edge_idx_path = dir.join(format!("{}.edge_idx", prefix));

        Ok(Self {
            current_vertex: 0,
            current_offset: 0,
            num_vertices,
            started: false,
            offsets_writer: BufWriter::with_capacity(1 << 20, File::create(offsets_path)?),
            neighbors_writer: BufWriter::with_capacity(1 << 20, File::create(neighbors_path)?),
            edge_idx_writer: BufWriter::with_capacity(1 << 20, File::create(edge_idx_path)?),
        })
    }

    /// Add an edge. Edges must arrive sorted by source vertex!
    pub fn add_edge(&mut self, src: u32, dst: u32, edge_idx: u32) -> Result<()> {
        if !self.started {
            // Emit offsets for vertices 0..=src (first edge defines first active vertex).
            for _ in 0..=src {
                self.offsets_writer
                    .write_all(&self.current_offset.to_le_bytes())?;
            }
            self.current_vertex = src;
            self.started = true;
        } else {
            assert!(
                src >= self.current_vertex,
                "Edges must be sorted by source vertex"
            );

            // Emit offset entries for any skipped vertices
            if src > self.current_vertex {
                for _ in (self.current_vertex + 1)..=src {
                    self.offsets_writer
                        .write_all(&self.current_offset.to_le_bytes())?;
                }
                self.current_vertex = src;
            }
        }

        // Write neighbor and edge index
        self.neighbors_writer.write_all(&dst.to_le_bytes())?;
        self.edge_idx_writer.write_all(&edge_idx.to_le_bytes())?;
        self.current_offset += 1;

        Ok(())
    }

    /// Finish building.
    pub fn finish(mut self) -> Result<u64> {
        // Write remaining vertex offsets
        if !self.started {
            for _ in 0..=self.num_vertices {
                self.offsets_writer
                    .write_all(&self.current_offset.to_le_bytes())?;
            }
        } else {
            for _ in (self.current_vertex + 1)..=self.num_vertices {
                self.offsets_writer
                    .write_all(&self.current_offset.to_le_bytes())?;
            }
        }

        self.offsets_writer.flush()?;
        self.neighbors_writer.flush()?;
        self.edge_idx_writer.flush()?;

        Ok(self.current_offset)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn test_streaming_csr_builder() {
        let dir = TempDir::new().unwrap();
        let path = dir.path();

        // Build a simple graph: 0 -> 1, 0 -> 2, 1 -> 2
        let mut builder = StreamingCsrBuilder::new(3, path, "test").unwrap();
        builder.add_edge(0, 1, 0).unwrap();
        builder.add_edge(0, 2, 1).unwrap();
        builder.add_edge(1, 2, 2).unwrap();
        builder.finish().unwrap();

        // Read it back
        let csr = CsrView::open(path, "test").unwrap();
        assert_eq!(csr.num_vertices(), 3);
        assert_eq!(csr.neighbors_of(0), &[1, 2]);
        assert_eq!(csr.neighbors_of(1), &[2]);
        assert_eq!(csr.neighbors_of(2), &[] as &[u32]);
    }
}

/// Kani bounded model checking harnesses for CSR construction invariants.
///
/// These harnesses prove correctness properties for all inputs up to a bound.
/// They are compiled only under `cargo kani` and ignored by normal builds/tests.
#[cfg(kani)]
mod kani_proofs {
    /// Prove that cumulative offset computation from vertex degrees:
    /// - Never overflows (for bounded inputs)
    /// - Produces a monotonically non-decreasing array
    /// - Has offsets[0] == 0
    /// - Has offsets[n] == total edge count
    ///
    /// Models the algorithm in `CsrBuilder::finalize_counts` using symbolic
    /// inputs without file I/O.
    #[kani::proof]
    #[kani::unwind(10)]
    fn csr_offsets_no_overflow() {
        // Symbolic vertex count: 1..=8
        let n: usize = kani::any_where(|&n: &usize| n > 0 && n <= 8);

        // Build a symbolic degree array. Each degree is 0..=128.
        let mut degrees = [0u64; 8];
        for i in 0..8 {
            if i < n {
                degrees[i] = kani::any_where(|&d: &u64| d <= 128);
            }
        }

        // Compute cumulative offsets (mirrors CsrBuilder::finalize_counts logic)
        let mut offsets = [0u64; 9]; // n+1 entries, max n=8
        let mut offset: u64 = 0;
        for i in 0..8 {
            if i < n {
                offsets[i] = offset;
                // Prove no overflow: max total = 8 * 128 = 1024, fits in u64
                let new_offset = offset.checked_add(degrees[i]);
                assert!(new_offset.is_some(), "offset computation must not overflow");
                offset = new_offset.unwrap();
            }
        }
        offsets[n] = offset;

        // Property 1: offsets[0] == 0
        assert!(offsets[0] == 0, "first offset must be zero");

        // Property 2: monotonically non-decreasing
        for i in 0..8 {
            if i < n {
                assert!(
                    offsets[i] <= offsets[i + 1],
                    "offsets must be monotonically non-decreasing"
                );
            }
        }

        // Property 3: offsets[n] == sum of all degrees
        let mut total: u64 = 0;
        for i in 0..8 {
            if i < n {
                total += degrees[i];
            }
        }
        assert!(
            offsets[n] == total,
            "last offset must equal total edge count"
        );
    }

    /// Prove that for any valid CSR structure (up to 8 vertices, up to 64 total
    /// edges), looking up neighbors for any valid vertex index returns a valid
    /// slice (start <= end, end <= neighbors.len()).
    ///
    /// Models the `edge_range` logic from `CsrView` using in-memory arrays
    /// without file I/O or memory mapping.
    #[kani::proof]
    #[kani::unwind(10)]
    fn csr_neighbor_lookup_in_bounds() {
        // Symbolic vertex count: 1..=8
        let n: usize = kani::any_where(|&n: &usize| n > 0 && n <= 8);

        // Build symbolic degrees, each 0..=8 (total bounded by 64)
        let mut degrees = [0u64; 8];
        for i in 0..8 {
            if i < n {
                degrees[i] = kani::any_where(|&d: &u64| d <= 8);
            }
        }

        // Compute offsets
        let mut offsets = [0u64; 9];
        let mut offset: u64 = 0;
        for i in 0..8 {
            if i < n {
                offsets[i] = offset;
                offset += degrees[i];
            }
        }
        offsets[n] = offset;

        // Total edges (the neighbors array length)
        let total_edges = offset;

        // Bound total edges to keep verification tractable
        kani::assume(total_edges <= 64);

        // Pick any valid vertex index to look up
        let v: usize = kani::any_where(|&v: &usize| v < 8);

        // Model the edge_range logic from CsrView::edge_range
        if v < n {
            let start = offsets[v] as usize;
            let end = offsets[v + 1] as usize;

            // Property 1: start <= end (from monotonicity)
            assert!(start <= end, "edge range start must not exceed end");

            // Property 2: end <= total neighbor array length
            assert!(
                end <= total_edges as usize,
                "edge range end must not exceed neighbors array length"
            );

            // Property 3: start <= total neighbor array length
            assert!(
                start <= total_edges as usize,
                "edge range start must not exceed neighbors array length"
            );
        } else {
            // Out-of-bounds vertex: CsrView returns empty range 0..0
            // Just verify the logic doesn't panic — no assertions needed
            // beyond the fact that we reach this point without panic.
        }
    }
}
