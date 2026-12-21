//! Update the signatures of the endpoints that lose an attachment. The switch components and
//! every other endpoint's signature retain their original identity.

use super::{find, switch_components, Analyzer, Cut, End, Failing, NONE};
use std::collections::{BTreeMap, BTreeSet};

mod patterns;

/// Each plane's attachments by endpoint, with their original switch component.
pub(super) type PlaneAttachments = Vec<Vec<(usize, u32)>>;

#[derive(Default)]
pub(super) struct AttachmentIndex {
    planes: BTreeMap<usize, PlaneAttachments>,
    outcomes: patterns::Outcomes,
}

impl AttachmentIndex {
    pub(super) fn plane(&mut self, analyzer: &Analyzer<'_>, plane: usize) -> &PlaneAttachments {
        self.planes
            .entry(plane)
            .or_insert_with(|| read_plane(analyzer, plane))
    }

    pub(super) fn cut(
        &mut self,
        analyzer: &Analyzer<'_>,
        failing: Failing,
        planes: &[usize],
        signatures: &BTreeMap<u32, Vec<Vec<u32>>>,
    ) -> Option<Cut> {
        if signatures.is_empty() {
            return None;
        }
        self.outcomes
            .evaluate(analyzer, failing, planes, signatures)
    }
}

/// Outer `None` means the switch graph might change and needs the full evaluator.
pub(super) fn evaluate(
    analyzer: &Analyzer<'_>,
    index: &mut Option<AttachmentIndex>,
    failing: Failing,
    planes: &[usize],
) -> Option<Option<Cut>> {
    let Failing::Element(element) = failing else {
        return None;
    };
    let mut affected = Vec::with_capacity(planes.len());
    for &p in planes {
        let plane = &analyzer.plane_idx[p];
        let lost = plane.by_element.get(&element)?;
        let mut endpoints = BTreeSet::new();
        for &route in lost {
            let link = &plane.links[route];
            let endpoint = match (link.a, link.b) {
                (End::Endpoint(e), End::Switch(_)) | (End::Switch(_), End::Endpoint(e)) => e,
                _ => return None,
            };
            if analyzer.class_of[endpoint as usize] != NONE {
                endpoints.insert(endpoint);
            }
        }
        affected.push((endpoints, lost));
    }

    super::SPARSE_ATTACHMENT_EVALUATIONS.with(|count| count.set(count.get() + 1));

    let index = index.get_or_insert_with(AttachmentIndex::default);
    let mut signatures: BTreeMap<u32, Vec<Vec<u32>>> = BTreeMap::new();
    for (slot, (&p, (endpoints, lost))) in planes.iter().zip(affected).enumerate() {
        if endpoints.is_empty() {
            continue;
        }
        let attachments = index.plane(analyzer, p);
        for endpoint in endpoints {
            let before = &analyzer.base[p][endpoint as usize];
            let mut after: Vec<u32> = attachments[endpoint as usize]
                .iter()
                // The element index appends routes in plane order.
                .filter_map(|&(route, id)| lost.binary_search(&route).is_err().then_some(id))
                .collect();
            after.sort_unstable();
            after.dedup();
            if after != *before {
                let outcome = signatures.entry(endpoint).or_insert_with(|| {
                    planes
                        .iter()
                        .map(|&p| analyzer.base[p][endpoint as usize].clone())
                        .collect()
                });
                outcome[slot] = after;
            }
        }
    }
    Some(index.cut(analyzer, failing, planes, &signatures))
}

fn read_plane(analyzer: &Analyzer<'_>, plane: usize) -> PlaneAttachments {
    let plane = &analyzer.plane_idx[plane];
    let mut components = switch_components(plane, analyzer.net.switches, &|_, _| true);
    let mut endpoints = vec![Vec::new(); analyzer.net.endpoints];
    for (route, link) in plane.links.iter().enumerate() {
        if let (End::Endpoint(e), End::Switch(s)) | (End::Switch(s), End::Endpoint(e)) =
            (link.a, link.b)
        {
            endpoints[e as usize].push((route, find(&mut components, s)));
        }
    }
    endpoints
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::verilog_plane_resilience::{analyze, analyze_terms, Link, Net, Params};

    fn link(endpoint: u32, switch: u32, elements: Vec<u32>) -> Link {
        Link {
            a: End::Endpoint(endpoint),
            b: End::Switch(switch),
            elements,
        }
    }

    #[test]
    fn repeated_loss_patterns_name_the_actual_cut_witnesses() {
        let net = Net {
            endpoints: 5,
            switches: 3,
            elements: 2,
            judged: vec![true; 5],
            planes: vec![
                vec![
                    link(0, 0, vec![0]),
                    link(0, 1, vec![]),
                    link(1, 0, vec![]),
                    link(2, 0, vec![]),
                    link(3, 1, vec![]),
                    link(4, 0, vec![1]),
                    link(4, 1, vec![]),
                ],
                (0..5).map(|endpoint| link(endpoint, 2, vec![])).collect(),
            ],
        };
        let params = Params {
            min_planes: 2,
            force_recompute: false,
            broken_bridge_count: false,
        };
        let analyzer = Analyzer::new(&net, params);
        let mut index = None;
        let before = super::super::sparse_attachment_patterns();
        for (element, sample) in [(0, (0, 1)), (1, (1, 4))] {
            let failing = Failing::Element(element);
            let exact = analyzer.recompute(failing, &[0]).unwrap();
            assert_eq!(exact.sample, sample);
            assert_eq!(exact.below_sample, Some(sample));
            assert_eq!(
                evaluate(&analyzer, &mut index, failing, &[0]),
                Some(Some(exact))
            );
        }
        assert_eq!(super::super::sparse_attachment_patterns() - before, 1);
        assert_eq!(analyze_terms(&net, params), analyze(&net, params));
    }

    #[test]
    fn a_shared_footprint_changes_only_the_lost_component_signatures() {
        let mut net = Net {
            endpoints: 5,
            switches: 3,
            elements: 1,
            judged: vec![true; 5],
            planes: vec![
                vec![
                    link(0, 0, vec![0]),
                    link(0, 1, vec![]),
                    link(1, 0, vec![]),
                    link(2, 0, vec![]),
                    link(3, 1, vec![]),
                    link(4, 0, vec![0]),
                    link(4, 1, vec![]),
                ],
                (0..5).map(|endpoint| link(endpoint, 2, vec![])).collect(),
            ],
        };
        let params = Params {
            min_planes: 2,
            force_recompute: false,
            broken_bridge_count: false,
        };
        for (expected_lost, expected_sample, is_local) in [(4, (0, 1), false), (2, (1, 4), true)] {
            let exact = analyze(&net, params);
            let expected = exact
                .cuts
                .iter()
                .find(|v| v.failing == Failing::Element(0))
                .unwrap();
            assert_eq!(expected.pairs_affected, expected_lost);
            assert_eq!(expected.pairs_below_min, expected_lost);
            assert_eq!(expected.sample, expected_sample);
            assert_eq!(expected.local, is_local);
            assert_eq!(expected.planes_lost, [0]);
            assert_eq!(expected.remaining, [1]);
            let evaluated = super::super::sparse_attachment_evaluations();
            assert_eq!(analyze_terms(&net, params), exact);
            assert!(super::super::sparse_attachment_evaluations() > evaluated);
            // An alternate physical attachment to the same component keeps endpoint zero in it.
            net.planes[0].push(link(0, 0, vec![]));
        }

        // Addition of a switch-to-switch route to the same failed element changes the proof.
        net.planes[0].push(Link {
            a: End::Switch(0),
            b: End::Switch(1),
            elements: vec![0],
        });
        let analyzer = Analyzer::new(&net, params);
        assert!(evaluate(&analyzer, &mut None, Failing::Element(0), &[0]).is_none());
        assert_eq!(analyze_terms(&net, params), analyze(&net, params));
    }
}
