//! A repeated endpoint class whose failures remove only its own switch attachments.

use super::{Analyzer, Cut, End, Failing, PlaneIdx};
use crate::{
    build::isolation::{judge, ElementCut},
    term_graph::{
        connectivity::{Addr, Placement, Target, Wire, WireRun},
        connectivity_joint::{JEdge, JTerm, Member},
    },
};
use std::collections::BTreeMap;

pub(super) struct AttachmentFolds {
    terms: [JTerm; 2],
    active_planes: Vec<usize>,
    single_losses: BTreeMap<Vec<usize>, ElementCut>,
}

impl AttachmentFolds {
    pub(super) fn new(analyzer: &Analyzer<'_>) -> Option<Self> {
        let [members] = analyzer.class_members.as_slice() else {
            return None;
        };
        if members.len() < 2
            || !analyzer
                .plane_idx
                .iter()
                .all(|plane| plane.unique_attachments)
        {
            return None;
        }
        // The single baseline signature ensures that all judged endpoints use the same
        // switch component in each plane. A candidate is admitted only when its failure
        // leaves those switch components intact.
        let signature = &analyzer.class_sig[0];
        let active_planes: Vec<usize> = signature
            .iter()
            .enumerate()
            .filter_map(|(plane, component)| (!component.is_empty()).then_some(plane))
            .collect();
        let width = u32::try_from(signature.len()).ok()?;
        let edges = active_planes
            .iter()
            .map(|&plane| JEdge {
                a: 0,
                b: plane as u32 + 1,
                id: plane as u32,
                layer: plane,
            })
            .collect();
        let wires = signature
            .iter()
            .enumerate()
            .map(|(plane, component)| {
                (!component.is_empty()).then_some(Wire {
                    base: plane as i64,
                    step: 0,
                })
            })
            .collect();
        let cells = members.len() as u64;
        let root = JTerm {
            vertices: width,
            children: vec![Placement {
                term: 1,
                cells,
                runs: vec![WireRun {
                    start: 0,
                    len: cells,
                    wires,
                }],
            }],
            ..Default::default()
        };
        let endpoint = JTerm {
            vertices: width.checked_add(1)?,
            edges,
            endpoints: vec![Member::endpoint(0, 1)],
            ports: (1..=width).collect(),
            ..Default::default()
        };
        Some(Self {
            terms: [root, endpoint],
            active_planes,
            single_losses: BTreeMap::new(),
        })
    }

    pub(super) fn cut(
        &mut self,
        analyzer: &Analyzer<'_>,
        failing: Failing,
        planes: &[usize],
    ) -> Option<Cut> {
        let endpoint = attachment_owner(&analyzer.plane_idx, failing, planes)?;
        let members = &analyzer.class_members[0];
        if members.binary_search(&endpoint).is_err() {
            return None;
        }
        let min = analyzer.params.min_planes;
        let counts = self
            .single_losses
            .entry(planes.to_vec())
            .or_insert_with(|| {
                // Swapping two endpoint cells in this run preserves all plane components.
                // One evaluation therefore covers every failure with the same plane mask.
                impact(&self.terms, self.terms[1].ports.len(), min, [(0, planes)])
            });
        let remaining = self
            .active_planes
            .iter()
            .copied()
            .filter(|plane| planes.binary_search(plane).is_err())
            .collect();
        // The original dense evaluator has exactly two after-groups. The sole changed
        // endpoint and the first unchanged endpoint give its selected witness.
        let other = members[usize::from(members[0] == endpoint)];
        let sample = (endpoint.min(other), endpoint.max(other));
        Some(Cut {
            failing,
            planes: planes.to_vec(),
            pairs_affected: u64::try_from(counts.pairs_affected).ok()?,
            pairs_by_lost: counts
                .pairs_by_lost
                .iter()
                .map(|(&planes, &count)| Some((planes, u64::try_from(count).ok()?)))
                .collect::<Option<_>>()?,
            pairs_below_min: u64::try_from(counts.pairs_below_min).ok()?,
            max_lost: counts.max_lost,
            sample,
            planes_lost: planes.to_vec(),
            remaining,
            local: true,
            below_sample: (counts.pairs_below_min > 0).then_some(sample),
        })
    }
}

fn attachment_owner(planes: &[PlaneIdx<'_>], failing: Failing, touched: &[usize]) -> Option<u32> {
    let Failing::Element(element) = failing else {
        return None;
    };
    let mut owner = None;
    for &plane in touched {
        let plane = &planes[plane];
        let &[link] = plane.by_element.get(&element)?.as_slice() else {
            return None;
        };
        let link = &plane.links[link];
        let endpoint = match (link.a, link.b) {
            (End::Switch(_), End::Endpoint(endpoint))
            | (End::Endpoint(endpoint), End::Switch(_)) => endpoint,
            _ => return None,
        };
        if owner
            .replace(endpoint)
            .is_some_and(|other| other != endpoint)
        {
            return None;
        }
    }
    owner
}

fn impact<'a>(
    terms: &[JTerm; 2],
    planes: usize,
    min: u32,
    losses: impl IntoIterator<Item = (u64, &'a [usize])>,
) -> ElementCut {
    super::ATTACHMENT_FAILURE_FOLDS.with(|count| count.set(count.get() + 1));
    let failed = losses
        .into_iter()
        .flat_map(|(cell, planes)| {
            planes.iter().map(move |&plane| Addr {
                path: vec![(0, cell)],
                target: Target::Edge(plane as u32),
            })
        })
        .collect();
    judge(terms, planes, 0, min, &[failed]).cuts.remove(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::verilog_plane_resilience::{
        analyze, analyze_terms, intersects, plane_sets, Link, Net, Params,
    };

    fn striped() -> Net {
        Net {
            switches: 4,
            endpoints: 4,
            elements: 16,
            judged: vec![true; 4],
            planes: (0..3)
                .map(|plane| {
                    (0..4)
                        .map(|endpoint| Link {
                            a: End::Endpoint(endpoint),
                            b: End::Switch(plane),
                            elements: vec![endpoint, 4 + 3 * endpoint + plane],
                        })
                        .collect()
                })
                .collect(),
        }
    }

    fn params() -> Params {
        Params {
            min_planes: 2,
            force_recompute: false,
            broken_bridge_count: false,
        }
    }

    #[test]
    fn simultaneous_attachment_losses_match_plain_pair_replay() {
        let net = striped();
        let analyzer = Analyzer::new(&net, params());
        let fold = AttachmentFolds::new(&analyzer).unwrap();
        for failed in [[0, 1], [4, 0], [4, 8], [0, 0]] {
            let losses: Vec<_> = failed
                .iter()
                .map(|&element| {
                    let touched: Vec<_> = analyzer
                        .plane_idx
                        .iter()
                        .enumerate()
                        .filter_map(|(p, plane)| {
                            plane.by_element.contains_key(&element).then_some(p)
                        })
                        .collect();
                    let endpoint =
                        attachment_owner(&analyzer.plane_idx, Failing::Element(element), &touched)
                            .unwrap();
                    (u64::from(endpoint), touched)
                })
                .collect();
            let weighted = impact(
                &fold.terms,
                net.planes.len(),
                2,
                losses
                    .iter()
                    .map(|(endpoint, planes)| (*endpoint, planes.as_slice())),
            );
            let after: Vec<_> = analyzer
                .plane_idx
                .iter()
                .map(|plane| {
                    plane_sets(
                        plane,
                        &net,
                        &|link| {
                            plane.links[link]
                                .elements
                                .iter()
                                .any(|e| failed.contains(e))
                        },
                        None,
                    )
                })
                .collect();
            let mut by_lost = BTreeMap::new();
            let mut below = 0;
            for a in 0..net.endpoints {
                for b in a + 1..net.endpoints {
                    let connected = after
                        .iter()
                        .filter(|plane| intersects(&plane[a], &plane[b]))
                        .count();
                    let lost = (net.planes.len() - connected) as u32;
                    if lost > 0 {
                        *by_lost.entry(lost).or_insert(0u128) += 1;
                    }
                    if connected < 2 {
                        below += 1;
                    }
                }
            }
            assert_eq!(
                weighted.pairs_affected,
                by_lost.values().sum(),
                "{failed:?}"
            );
            assert_eq!(weighted.pairs_by_lost, by_lost, "{failed:?}");
            assert_eq!(weighted.pairs_below_min, below, "{failed:?}");
            assert_eq!(
                weighted.max_lost,
                *by_lost.keys().next_back().unwrap(),
                "{failed:?}"
            );
        }
    }

    #[test]
    fn a_parallel_or_transit_route_retains_the_dense_proof() {
        let mut parallel = striped();
        parallel.planes[0].push(Link {
            a: End::Endpoint(0),
            b: End::Switch(0),
            elements: Vec::new(),
        });
        let analyzer = Analyzer::new(&parallel, params());
        assert!(AttachmentFolds::new(&analyzer).is_none());
        assert_eq!(
            analyze_terms(&parallel, params()),
            analyze(&parallel, params())
        );

        let mut transit = striped();
        transit.planes[2].push(Link {
            a: End::Switch(2),
            b: End::Switch(3),
            elements: vec![0],
        });
        let analyzer = Analyzer::new(&transit, params());
        let mut fold = AttachmentFolds::new(&analyzer).unwrap();
        assert!(fold
            .cut(&analyzer, Failing::Element(0), &[0, 1, 2])
            .is_none());
        assert_eq!(
            analyze_terms(&transit, params()),
            analyze(&transit, params())
        );
    }
}
