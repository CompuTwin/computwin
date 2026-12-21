//! Diameter of a connected switch graph with commuting port permutations.
use std::collections::{BTreeMap, VecDeque};

/// Each port label acts as a translation if it permutes the switches and
/// commutes with every other label. On a connected graph these translations
/// carry the first switch to every switch while preserving all link distances.
pub(super) fn radius(neighbors: &[BTreeMap<u32, usize>]) -> Option<u32> {
    translations(neighbors)?;
    distances(neighbors, 0)?.into_iter().max()
}

pub(super) fn translations(neighbors: &[BTreeMap<u32, usize>]) -> Option<()> {
    let labels = neighbors.first()?.keys().copied().collect::<Vec<_>>();
    let mut translations = Vec::new();
    for label in &labels {
        let mut seen = vec![false; neighbors.len()];
        let mut translation = Vec::with_capacity(neighbors.len());
        for links in neighbors {
            if links.len() != labels.len() {
                return None;
            }
            let peer = *links.get(label)?;
            if std::mem::replace(seen.get_mut(peer)?, true) {
                return None;
            }
            translation.push(peer);
        }
        translations.push(translation);
    }
    for (i, a) in translations.iter().enumerate() {
        for b in &translations[..i] {
            if (0..neighbors.len()).any(|v| a[b[v]] != b[a[v]]) {
                return None;
            }
        }
    }
    Some(())
}

pub(super) fn distances(neighbors: &[BTreeMap<u32, usize>], start: usize) -> Option<Vec<u32>> {
    let mut distances = vec![u32::MAX; neighbors.len()];
    *distances.get_mut(start)? = 0;
    let mut queue = VecDeque::from([start]);
    while let Some(vertex) = queue.pop_front() {
        for peer in neighbors[vertex].values().copied() {
            if distances[peer] == u32::MAX {
                distances[peer] = distances[vertex].checked_add(1)?;
                queue.push_back(peer);
            }
        }
    }
    (!distances.contains(&u32::MAX)).then_some(distances)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incomplete_or_noncommuting_ports_cannot_certify_a_diameter() {
        let mut cycle: Vec<_> = (0..6)
            .map(|i| BTreeMap::from([(0, (i + 1) % 6), (1, (i + 5) % 6)]))
            .collect();
        assert_eq!(radius(&cycle), Some(3));
        let mut incomplete = cycle.clone();
        incomplete[0].remove(&0);
        assert_eq!(radius(&incomplete), None);

        let disconnected: Vec<_> = (0..6)
            .map(|i| BTreeMap::from([(0, (i + 2) % 6), (1, (i + 4) % 6)]))
            .collect();
        assert_eq!(radius(&disconnected), None);

        for (i, links) in cycle.iter_mut().enumerate() {
            links.insert(2, 5 - i);
        }
        assert_eq!(radius(&cycle), None);
    }
}
