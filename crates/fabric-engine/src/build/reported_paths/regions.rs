use std::collections::{BTreeSet, VecDeque};

/// A block-cut tree of one held physical component. Its internal block nodes
/// retain the original edge ranks, including parallel strands. A simple path
/// between two terminals may use any edge of a block on their tree path. At
/// an unused block it would have to return through the same articulation.
pub(super) struct RegionIndex {
    vertex_count: usize,
    blocks: Vec<Vec<usize>>,
    parents: Vec<usize>,
    depths: Vec<usize>,
    degrees: Vec<(u8, bool)>,
}

impl RegionIndex {
    pub(super) fn new(vertices: usize, edges: &[(usize, usize)]) -> Option<Self> {
        if vertices == 0 {
            return None;
        }
        let mut adjacency = vec![Vec::new(); vertices];
        for (edge, &(left, right)) in edges.iter().enumerate() {
            adjacency.get_mut(left)?.push((right, edge));
            if left != right {
                adjacency.get_mut(right)?.push((left, edge));
            }
        }
        let degrees = adjacency
            .iter()
            .enumerate()
            .map(|(point, neighbors)| {
                let mut seen = [usize::MAX; 3];
                let mut unique = 0;
                for &(peer, _) in neighbors {
                    if !seen[..unique].contains(&peer) {
                        seen[unique] = peer;
                        unique += 1;
                        if unique == seen.len() {
                            break;
                        }
                    }
                }
                (
                    unique as u8,
                    neighbors.iter().any(|(peer, _)| *peer == point),
                )
            })
            .collect();
        let blocks = blocks(&adjacency)?;
        let mut tree = vec![Vec::new(); vertices + blocks.len()];
        for (index, block) in blocks.iter().enumerate() {
            let id = vertices + index;
            let leaves: BTreeSet<_> = block
                .iter()
                .flat_map(|&edge| {
                    let (left, right) = edges[edge];
                    [left, right]
                })
                .collect();
            for leaf in leaves {
                tree[leaf].push(id);
                tree[id].push(leaf);
            }
        }
        let mut parents = vec![usize::MAX; tree.len()];
        let mut depths = vec![0; tree.len()];
        parents[0] = 0;
        let mut todo = VecDeque::from([0]);
        while let Some(point) = todo.pop_front() {
            for &peer in &tree[point] {
                if peer == parents[point] {
                    continue;
                }
                if parents[peer] != usize::MAX {
                    return None;
                }
                parents[peer] = point;
                depths[peer] = depths[point] + 1;
                todo.push_back(peer);
            }
        }
        if parents.contains(&usize::MAX) {
            return None;
        }
        Some(Self {
            vertex_count: vertices,
            blocks,
            parents,
            depths,
            degrees,
        })
    }

    pub(super) fn degree(&self, vertex: usize) -> (u8, bool) {
        self.degrees[vertex]
    }

    /// Connect every member to the first on the unique block-tree paths.
    /// Visit a branch only once per requested member set.
    pub(super) fn edges(&self, members: &[usize]) -> Option<BTreeSet<usize>> {
        let (first, rest) = members.split_first()?;
        if members.iter().any(|&member| member >= self.vertex_count) {
            return None;
        }
        let mut selected = BTreeSet::from([*first]);
        let mut root = *first;
        for &member in rest {
            let mut at = member;
            while self.depths[at] > self.depths[root] && selected.insert(at) {
                at = self.parents[at];
            }
            if selected.contains(&at) {
                continue;
            }
            while self.depths[root] > self.depths[at] {
                root = self.parents[root];
                selected.insert(root);
            }
            while at != root {
                if !selected.insert(at) {
                    break;
                }
                at = self.parents[at];
                root = self.parents[root];
                selected.insert(root);
            }
        }
        Some(
            selected
                .into_iter()
                .filter_map(|point| point.checked_sub(self.vertex_count))
                .flat_map(|block| self.blocks[block].iter().copied())
                .collect(),
        )
    }
}

/// Iterative lowpoint traversal, with edge identity as parent rather than
/// peer identity so the second of two parallel strands remains in the block.
fn blocks(adjacency: &[Vec<(usize, usize)>]) -> Option<Vec<Vec<usize>>> {
    let vertices = adjacency.len();
    let mut discovery = vec![usize::MAX; vertices];
    let mut low = vec![0; vertices];
    let mut pending = Vec::new();
    let mut blocks = Vec::new();
    let mut stack = vec![(0usize, usize::MAX, 0usize)];
    discovery[0] = 0;
    let mut next = 1;
    while let Some((at, parent_edge, offset)) = stack.last_mut() {
        let point = *at;
        if let Some(&(peer, edge)) = adjacency[point].get(*offset) {
            *offset += 1;
            if edge == *parent_edge {
                continue;
            }
            if discovery[peer] == usize::MAX {
                pending.push(edge);
                discovery[peer] = next;
                low[peer] = next;
                next += 1;
                stack.push((peer, edge, 0));
            } else if discovery[peer] < discovery[point] {
                pending.push(edge);
                low[point] = low[point].min(discovery[peer]);
            }
        } else {
            let (_, edge, _) = stack.pop()?;
            let Some(&(parent, _, _)) = stack.last() else {
                break;
            };
            low[parent] = low[parent].min(low[point]);
            if low[point] >= discovery[parent] {
                let mut block = Vec::new();
                loop {
                    let closed = pending.pop()?;
                    block.push(closed);
                    if closed == edge {
                        break;
                    }
                }
                blocks.push(block);
            }
        }
    }
    (next == vertices && pending.is_empty()).then_some(blocks)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn member_routes_include_every_alternative_but_no_single_articulation_detours() {
        let edges = [
            (0, 1),
            (1, 2),
            (1, 2),
            (2, 3),
            (3, 1),
            (3, 4),
            (2, 5),
            (5, 6),
            (6, 2),
            (1, 7),
        ];
        let index = RegionIndex::new(8, &edges).unwrap();
        assert_eq!(index.edges(&[0, 4]), Some((0..=5).collect()));
        assert_eq!(index.edges(&[0, 7, 4]), Some((0..=5).chain([9]).collect()));
        assert_eq!(index.edges(&[6, 5, 4]), Some((1..=8).collect()));
        assert_eq!(index.edges(&[3]), Some(BTreeSet::new()));
        assert_eq!(index.edges(&[3, 8]), None);
        assert!(RegionIndex::new(9, &edges).is_none());
    }
}
