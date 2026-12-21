//! Stable identifiers for vertices, edges, and cables.
//!
//! IDs are derived from the logical path in the topology hierarchy,
//! ensuring they remain stable across graph regeneration from the same DSL source.

use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;

/// Metadata discriminator for the domain-separated SHA-256 ID derivation.
pub(crate) const GRAPH_ID_DERIVATION_VERSION: u32 = 1;

fn digest_u64(hasher: Sha256) -> u64 {
    let digest = hasher.finalize();
    u64::from_be_bytes(
        digest[..8]
            .try_into()
            .expect("SHA-256 always has at least eight bytes"),
    )
}

fn hash_sized_bytes(hasher: &mut Sha256, bytes: &[u8]) {
    let length = u64::try_from(bytes.len()).expect("a Rust slice length always fits u64");
    hasher.update(length.to_be_bytes());
    hasher.update(bytes);
}

/// Stable identifier for a vertex, derived from its topology path.
///
/// The ID is a 64-bit hash of the vertex's hierarchical path (e.g., "g3.sw7.port12").
/// This ensures the same DSL source always produces the same vertex IDs.
#[derive(
    Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Pod, Zeroable, Serialize, Deserialize,
)]
#[repr(transparent)]
pub struct VertexId(pub u64);

impl VertexId {
    /// Create a vertex ID from a hierarchical path.
    ///
    /// # Example
    /// ```
    /// use fabric_graph::VertexId;
    /// let id = VertexId::from_path("g0.sw1.port5");
    /// ```
    pub fn from_path(path: &str) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(b"computwin.vertex-id.v1\0");
        hasher.update(path.as_bytes());
        VertexId(digest_u64(hasher))
    }

    /// Create a vertex ID from raw bytes (for deserialization).
    #[inline]
    pub const fn from_raw(raw: u64) -> Self {
        VertexId(raw)
    }

    /// Get the raw u64 value.
    #[inline]
    pub const fn raw(self) -> u64 {
        self.0
    }
}

impl fmt::Debug for VertexId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "V({:016x})", self.0)
    }
}

impl fmt::Display for VertexId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:016x}", self.0)
    }
}

/// Stable identifier for an edge (fiber link).
///
/// The ID is derived from both endpoint paths plus the strand index,
/// ensuring stability across regeneration. The endpoints are canonicalized
/// (sorted) so A→B and B→A produce the same ID.
#[derive(
    Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Pod, Zeroable, Serialize, Deserialize,
)]
#[repr(transparent)]
pub struct EdgeId(pub u64);

impl EdgeId {
    /// Stable authored logical-link identity, in a separate domain from strands.
    pub fn from_logical_link(identity: &str) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(b"computwin.logical-link-id.v1\0");
        hash_sized_bytes(&mut hasher, identity.as_bytes());
        Self(digest_u64(hasher))
    }

    /// Create an edge ID from endpoint paths and strand index.
    ///
    /// Endpoints are canonicalized to ensure A→B == B→A.
    ///
    /// # Example
    /// ```
    /// use fabric_graph::EdgeId;
    /// let id = EdgeId::from_path("g0.sw0.port1", "g0.sw1.port3", 0);
    /// ```
    pub fn from_path(src: &str, dst: &str, strand_index: u16) -> Self {
        // Canonicalize: always hash (min, max) to ensure A→B == B→A
        let (a, b) = if src <= dst { (src, dst) } else { (dst, src) };
        let mut hasher = Sha256::new();
        hasher.update(b"computwin.edge-path-id.v1\0");
        hash_sized_bytes(&mut hasher, a.as_bytes());
        hash_sized_bytes(&mut hasher, b.as_bytes());
        hasher.update(strand_index.to_be_bytes());

        EdgeId(digest_u64(hasher))
    }

    /// Create an edge ID from vertex IDs and strand index.
    pub fn from_vertices(a: VertexId, b: VertexId, strand_index: u16) -> Self {
        // Canonicalize
        let (x, y) = if a.0 <= b.0 { (a, b) } else { (b, a) };
        let mut hasher = Sha256::new();
        hasher.update(b"computwin.edge-vertex-id.v1\0");
        hasher.update(x.0.to_be_bytes());
        hasher.update(y.0.to_be_bytes());
        hasher.update(strand_index.to_be_bytes());

        EdgeId(digest_u64(hasher))
    }

    /// Create an edge ID from raw bytes (for deserialization).
    #[inline]
    pub const fn from_raw(raw: u64) -> Self {
        EdgeId(raw)
    }

    /// Get the raw u64 value.
    #[inline]
    pub const fn raw(self) -> u64 {
        self.0
    }
}

impl fmt::Debug for EdgeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "E({:016x})", self.0)
    }
}

impl fmt::Display for EdgeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:016x}", self.0)
    }
}

// NOTE: CableId is now in the physical module for the compositional model.
// This type alias is kept for backwards compatibility.
// pub use crate::physical::CableId;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logical_link_and_vertex_ids_have_independent_vectors() {
        assert_eq!(
            EdgeId::from_logical_link("opaque/example").raw(),
            0xd765_60f7_a223_01b3
        );
        assert_eq!(
            VertexId::from_path("g0.sw1.port5").raw(),
            0x2ab3_7119_fd5b_ad3f
        );
    }

    #[test]
    fn test_vertex_id_deterministic() {
        let id1 = VertexId::from_path("g0.sw1.port5");
        let id2 = VertexId::from_path("g0.sw1.port5");
        assert_eq!(id1, id2);
    }

    #[test]
    fn stable_graph_ids_have_cross_toolchain_vectors() {
        assert_eq!(
            VertexId::from_path("g0.sw1.port5").raw(),
            0x2ab3_7119_fd5b_ad3f,
        );
        assert_eq!(
            EdgeId::from_path("g0.sw0.port1", "g0.sw1.port3", 7).raw(),
            0x62b5_c2e9_16ca_69a4,
        );
        assert_eq!(
            EdgeId::from_vertices(
                VertexId::from_path("g0.sw0.port1"),
                VertexId::from_path("g0.sw1.port3"),
                7,
            )
            .raw(),
            0x5aa8_e865_b269_e2fa,
        );
    }

    #[test]
    fn test_vertex_id_different_paths() {
        let id1 = VertexId::from_path("g0.sw1.port5");
        let id2 = VertexId::from_path("g0.sw1.port6");
        assert_ne!(id1, id2);
    }

    #[test]
    fn test_edge_id_canonical() {
        // A→B should equal B→A
        let id1 = EdgeId::from_path("g0.sw0.port1", "g0.sw1.port3", 0);
        let id2 = EdgeId::from_path("g0.sw1.port3", "g0.sw0.port1", 0);
        assert_eq!(id1, id2);
    }

    #[test]
    fn test_edge_id_different_strands() {
        let id1 = EdgeId::from_path("g0.sw0.port1", "g0.sw1.port3", 0);
        let id2 = EdgeId::from_path("g0.sw0.port1", "g0.sw1.port3", 1);
        assert_ne!(id1, id2);
    }
}
