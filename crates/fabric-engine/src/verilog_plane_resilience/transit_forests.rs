//! A transit-only failure cannot change endpoint connectivity when the switch components keep
//! an intact spanning forest. Use actual physical element incidence to prove that property.

use super::{find, Analyzer, End, Failing, PlaneIdx};
use std::collections::{BTreeMap, BTreeSet};

mod failure_ranges;

#[derive(Default)]
pub(super) struct TransitForests {
    planes: BTreeMap<usize, PlaneForests>,
}

struct PlaneForests {
    component: Vec<u32>,
    first_elements: BTreeSet<u32>,
    alternate_spans: Vec<bool>,
    exact: Option<BTreeSet<u32>>,
}

pub(super) fn preserves_switch_components(
    analyzer: &Analyzer<'_>,
    forests: &mut Option<TransitForests>,
    failing: Failing,
    touched: &[usize],
) -> bool {
    let Failing::Element(element) = failing else {
        return false;
    };
    if !touched.iter().all(|&p| {
        let plane = &analyzer.plane_idx[p];
        plane.by_element[&element].iter().all(|&i| {
            let link = &plane.links[i];
            matches!((link.a, link.b), (End::Switch(_), End::Switch(_)))
        })
    }) {
        return false;
    }
    let forests = forests.get_or_insert_with(TransitForests::default);
    let proved = touched.iter().all(|&p| {
        let plane = &analyzer.plane_idx[p];
        let forest = forests
            .planes
            .entry(p)
            .or_insert_with(|| PlaneForests::new(plane, analyzer.net.switches));
        !forest.first_elements.contains(&element)
            || plane.by_element[&element].iter().all(|&i| {
                let End::Switch(a) = plane.links[i].a else {
                    unreachable!("the failed routes are transit-only");
                };
                forest.alternate_spans[forest.component[a as usize] as usize]
            })
            || forest
                .exact
                .get_or_insert_with(|| {
                    let failures: Vec<_> = forest.first_elements.iter().copied().collect();
                    failure_ranges::unchanged(plane, &forest.component, &failures)
                })
                .contains(&element)
    });
    if proved {
        super::INTACT_TRANSIT_EVALUATIONS.with(|count| count.set(count.get() + 1));
    }
    proved
}

impl PlaneForests {
    fn new(plane: &PlaneIdx<'_>, switches: usize) -> Self {
        let mut first_elements = BTreeSet::new();
        let component = forest(plane, switches, |elements| {
            first_elements.extend(elements);
            true
        });
        // The second forest excludes every element whose loss can damage the first.
        // An exact alternate component is an independent witness for any such loss.
        let alternate = forest(plane, switches, |elements| {
            elements.iter().all(|key| !first_elements.contains(key))
        });
        let mut alternate_spans = vec![true; switches];
        for (vertex, &root) in component.iter().enumerate() {
            alternate_spans[root as usize] &= alternate[root as usize] == alternate[vertex];
        }
        Self {
            component,
            first_elements,
            alternate_spans,
            exact: None,
        }
    }
}

fn forest(
    plane: &PlaneIdx<'_>,
    switches: usize,
    mut retains: impl FnMut(&[u32]) -> bool,
) -> Vec<u32> {
    let mut parent: Vec<u32> = (0..switches as u32).collect();
    for link in plane.links {
        let (End::Switch(a), End::Switch(b)) = (link.a, link.b) else {
            continue;
        };
        let a = find(&mut parent, a);
        let b = find(&mut parent, b);
        if a != b && retains(&link.elements) {
            parent[a as usize] = b;
        }
    }
    (0..switches as u32)
        .map(|vertex| find(&mut parent, vertex))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::verilog_plane_resilience::{analyze, analyze_terms, Link, Net, Params};

    #[test]
    fn distinct_failure_ranges_reuse_switch_connectivity() {
        let mut plane: Vec<Link> = (0..4)
            .map(|e| Link {
                a: End::Endpoint(e),
                b: End::Switch(e % 3),
                elements: Vec::new(),
            })
            .collect();
        plane.extend([
            Link {
                a: End::Switch(0),
                b: End::Switch(1),
                elements: vec![0, 3],
            },
            Link {
                a: End::Switch(1),
                b: End::Switch(2),
                elements: vec![1, 3],
            },
            Link {
                a: End::Switch(0),
                b: End::Switch(2),
                elements: vec![2],
            },
        ]);
        let net = Net {
            endpoints: 4,
            switches: 3,
            elements: 4,
            judged: vec![true; 4],
            planes: vec![plane],
        };
        let params = Params {
            min_planes: 1,
            force_recompute: false,
            broken_bridge_count: false,
        };
        let analyzer = Analyzer::new(&net, params);
        let mut index = None;
        assert!(preserves_switch_components(
            &analyzer,
            &mut index,
            Failing::Element(0),
            &[0]
        ));
        assert!(preserves_switch_components(
            &analyzer,
            &mut index,
            Failing::Element(1),
            &[0]
        ));
        assert!(!preserves_switch_components(
            &analyzer,
            &mut index,
            Failing::Element(3),
            &[0]
        ));
        let exact = analyze(&net, params);
        let cut = exact
            .cuts
            .iter()
            .find(|cut| cut.failing == Failing::Element(3))
            .unwrap();
        assert_eq!(cut.pairs_affected, 3);
        assert_eq!(cut.sample, (0, 1));
        assert_eq!(analyze_terms(&net, params), exact);
    }

    #[test]
    fn distinct_physical_elements_must_protect_the_whole_switch_component() {
        let route = |a, b, element| Link {
            a: End::Switch(a),
            b: End::Switch(b),
            elements: vec![element],
        };
        let mut plane: Vec<Link> = (0..4)
            .map(|e| Link {
                a: End::Endpoint(e),
                b: End::Switch(e),
                elements: Vec::new(),
            })
            .collect();
        plane.extend([
            route(0, 1, 0),
            route(1, 2, 0),
            route(2, 3, 0),
            route(0, 2, 1),
            route(2, 1, 1),
            route(1, 3, 1),
        ]);
        let mut net = Net {
            endpoints: 4,
            switches: 4,
            elements: 2,
            judged: vec![true; 4],
            planes: vec![plane],
        };
        let params = Params {
            min_planes: 1,
            force_recompute: false,
            broken_bridge_count: false,
        };
        let fail = Failing::Element(0);
        {
            let analyzer = Analyzer::new(&net, params);
            assert!(preserves_switch_components(
                &analyzer,
                &mut None,
                fail,
                &[0]
            ));
            let before = super::super::intact_transit_evaluations();
            assert_eq!(analyze_terms(&net, params), analyze(&net, params));
            assert!(super::super::intact_transit_evaluations() > before);
        }
        net.planes[0].pop();
        let analyzer = Analyzer::new(&net, params);
        assert!(!preserves_switch_components(
            &analyzer,
            &mut None,
            fail,
            &[0]
        ));
        let exact = analyze(&net, params);
        let cut = exact.cuts.iter().find(|cut| cut.failing == fail).unwrap();
        assert_eq!(cut.pairs_affected, 3);
        assert_eq!(cut.sample, (0, 3));
        assert_eq!(analyze_terms(&net, params), exact);
    }
}
