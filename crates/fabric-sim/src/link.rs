//! Logical link abstraction — coalesces per-strand CSR edges into per-cable links.

use std::collections::{BTreeMap, HashMap};

use fabric_graph::{CableId, FabricGraph};
use rustc_hash::FxHashMap;

use crate::error::{Result, SimError};
use crate::topology::PacketTopology;

/// A logical link between two vertices, representing one cable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LogicalLink {
    /// Neighbor vertex index
    pub neighbor_idx: u32,
    /// Cable ID (from edge attrs)
    pub cable_id: Option<CableId>,
    /// Number of strands in this cable
    pub strand_count: Option<u16>,
    /// First edge index in CSR (for reference)
    pub first_edge_idx: u32,
    /// Index into the neighbor's link array that points back to us
    pub reverse_link_idx: u16,
}

pub(crate) fn group_strands<T>(
    groups: &mut FxHashMap<(u32, Option<CableId>), (u16, T)>,
    neighbor: u32,
    cable: Option<CableId>,
    first: T,
) -> &mut u16 {
    &mut groups.entry((neighbor, cable)).or_insert((0, first)).0
}

fn group_links(
    graph: &(impl PacketTopology + ?Sized),
    vertex: u32,
) -> Result<impl Iterator<Item = LogicalLink>> {
    let mut seen: FxHashMap<(u32, Option<CableId>), (u16, u32)> = FxHashMap::default();
    graph.visit_neighbors(vertex, &mut |neighbor, cable, edge| {
        *group_strands(&mut seen, neighbor, cable, edge) += 1;
    })?;
    // This iteration order is the existing local link order used by ECMP.
    Ok(seen.into_iter().map(
        |((neighbor_idx, cable_id), (strands, first_edge_idx))| LogicalLink {
            neighbor_idx,
            cable_id,
            strand_count: cable_id.map(|_| strands),
            first_edge_idx,
            reverse_link_idx: 0,
        },
    ))
}

pub(crate) fn local_links(
    graph: &(impl PacketTopology + ?Sized),
    vertex: u32,
) -> Result<Vec<LogicalLink>> {
    if u64::from(vertex) >= graph.num_vertices() {
        return Ok(Vec::new());
    }
    let mut links: Vec<_> = group_links(graph, vertex)?.collect();
    let mut peers = FxHashMap::<u32, Vec<LogicalLink>>::default();
    for index in 0..links.len() {
        let link = links[index];
        let peer = link.neighbor_idx;
        let reverse_links = if peer == vertex {
            links.as_slice()
        } else {
            if u64::from(peer) >= graph.num_vertices() {
                continue;
            }
            use std::collections::hash_map::Entry;
            match peers.entry(peer) {
                Entry::Occupied(known) => known.into_mut().as_slice(),
                Entry::Vacant(slot) => slot.insert(group_links(graph, peer)?.collect()).as_slice(),
            }
        };
        if let Some(reverse) = reverse_links
            .iter()
            .position(|other| other.neighbor_idx == vertex && other.cable_id == link.cable_id)
        {
            debug_assert!(reverse <= u16::MAX as usize);
            links[index].reverse_link_idx = reverse as u16;
        }
    }
    Ok(links)
}

/// Table of logical links per vertex, stored in CSR-like layout.
pub struct LinkTable<L = LogicalLink> {
    /// Offset array: links for vertex v are in `links[offsets[v]..offsets[v+1]]`
    offsets: Vec<u32>,
    /// Maps canonical vertex IDs to the buffer rows of a fixed incast.
    selected: Option<Vec<u32>>,
    /// Flat array of all logical links
    links: Vec<L>,
    /// Total number of vertices
    num_vertices: u32,
    /// Largest number of links of one vertex, computed once at build.
    max_degree: usize,
}

impl LinkTable {
    /// Build a LinkTable from a FabricGraph by coalescing per-strand edges into per-cable links.
    ///
    /// Two-pass build:
    /// 1. Collect unique (vertex, neighbor, cable_id) triples → LogicalLinks
    /// 2. Fill reverse_link_idx for each link
    pub fn build(graph: &FabricGraph) -> Result<Self> {
        Self::from_topology(graph)
    }

    pub(crate) fn from_topology(graph: &(impl PacketTopology + ?Sized)) -> Result<Self> {
        let nv = u32::try_from(graph.num_vertices()).map_err(|_| {
            SimError::LinkTableBuild("vertex count exceeds the simulation index range".into())
        })?;
        if nv == 0 {
            return Ok(Self {
                offsets: vec![0],
                selected: None,
                links: Vec::new(),
                num_vertices: 0,
                max_degree: 0,
            });
        }

        // Collect each vertex's logical links directly in the CSR layout.
        let mut offsets = Vec::with_capacity(nv as usize + 1);
        let mut links = Vec::new();
        for v in 0..nv {
            offsets.push(u32::try_from(links.len()).map_err(|_| {
                SimError::LinkTableBuild("link count exceeds the simulation index range".into())
            })?);
            links.extend(group_links(graph, v)?);
        }
        offsets.push(u32::try_from(links.len()).map_err(|_| {
            SimError::LinkTableBuild("link count exceeds the simulation index range".into())
        })?);

        // Build a lookup: (vertex, neighbor, cable_id) → link index in flat array
        let mut link_lookup: HashMap<(u32, u32, Option<CableId>), u32> = HashMap::new();
        for v in 0..nv {
            let start = offsets[v as usize] as usize;
            let end = offsets[v as usize + 1] as usize;
            for (i, link) in links[start..end].iter().enumerate() {
                link_lookup.insert((v, link.neighbor_idx, link.cable_id), (start + i) as u32);
            }
        }

        // Pass 2: fill reverse_link_idx
        for v in 0..nv {
            let start = offsets[v as usize] as usize;
            let end = offsets[v as usize + 1] as usize;
            for li in start..end {
                let link = &links[li];
                let neighbor = link.neighbor_idx;
                let cable_id = link.cable_id;

                // Find the reverse link: neighbor's link back to v with same cable_id
                if let Some(&rev_global_idx) = link_lookup.get(&(neighbor, v, cable_id)) {
                    let neighbor_start = offsets[neighbor as usize];
                    let local_idx = rev_global_idx - neighbor_start;
                    debug_assert!(
                        local_idx <= u16::MAX as u32,
                        "reverse_link_idx overflow: vertex {} has {} links to neighbor {}",
                        v,
                        local_idx,
                        neighbor
                    );
                    links[li].reverse_link_idx = local_idx as u16;
                }
            }
        }

        let max_degree = offsets
            .windows(2)
            .map(|pair| (pair[1] - pair[0]) as usize)
            .max()
            .unwrap_or(0);
        Ok(Self {
            selected: None,
            offsets,
            links,
            num_vertices: nv,
            max_degree,
        })
    }
}

impl<L> LinkTable<L> {
    pub(crate) fn for_rows(num_vertices: u32, rows: BTreeMap<u32, Vec<L>>) -> Result<Self> {
        let mut offsets = vec![0];
        let mut links = Vec::new();
        let mut row_vertices = Vec::with_capacity(rows.len());
        let mut max_degree = 0;
        for (vertex, row) in rows {
            row_vertices.push(vertex);
            max_degree = max_degree.max(row.len());
            links.extend(row);
            offsets.push(u32::try_from(links.len()).map_err(|_| {
                SimError::LinkTableBuild("link count exceeds the simulation index range".into())
            })?);
        }
        Ok(Self {
            offsets,
            links,
            selected: Some(row_vertices),
            num_vertices,
            max_degree,
        })
    }

    fn row(&self, vertex: u32) -> Option<usize> {
        if vertex >= self.num_vertices {
            return None;
        }
        match &self.selected {
            Some(selected) => selected.binary_search(&vertex).ok(),
            None => Some(vertex as usize),
        }
    }

    /// Invert a buffer slot to its canonical vertex and local forward ordinal.
    pub(crate) fn coordinates(&self, slot: usize) -> Option<(u32, usize)> {
        if slot >= self.links.len() {
            return None;
        }
        let row = self
            .offsets
            .partition_point(|&offset| offset as usize <= slot)
            - 1;
        let vertex = self
            .selected
            .as_ref()
            .map_or(row as u32, |vertices| vertices[row]);
        Some((vertex, slot - self.offsets[row] as usize))
    }

    /// Largest number of links of one vertex.
    #[inline]
    pub fn max_degree(&self) -> usize {
        self.max_degree
    }

    /// Get the logical links for a vertex.
    #[inline]
    pub fn links_of(&self, v: u32) -> &[L] {
        let Some(row) = self.row(v) else {
            return &[];
        };
        let start = self.offsets[row] as usize;
        let end = self.offsets[row + 1] as usize;
        &self.links[start..end]
    }

    /// Total number of directed logical links.
    pub fn total_links(&self) -> usize {
        self.links.len()
    }

    /// Number of vertices.
    pub fn num_vertices(&self) -> u32 {
        self.num_vertices
    }

    /// Get the global link index for vertex v, local link index li.
    /// Returns `usize::MAX` if `v` is out of bounds.
    #[inline]
    pub fn global_link_idx(&self, v: u32, li: usize) -> usize {
        self.row(v)
            .map_or(usize::MAX, |row| self.offsets[row] as usize + li)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // LinkTable tests require a real graph, tested in integration tests
    #[test]
    fn test_empty_link_table() {
        let table: LinkTable = LinkTable {
            offsets: vec![0],
            selected: None,
            links: Vec::new(),
            num_vertices: 0,
            max_degree: 0,
        };
        assert_eq!(table.total_links(), 0);
        assert_eq!(table.max_degree(), 0);
        assert_eq!(table.num_vertices(), 0);
    }
}
