//! Use the intact switch core and original hosting incidence to isolate exact attachment losses
//! caused by one switch failure. A genuinely split core still uses the ordered dense evaluator.

use super::{
    decompose, find, sparse_attachments::AttachmentIndex, switch_components, Analyzer, Cut, End,
    Failing, NONE,
};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct SwitchCuts {
    planes: BTreeMap<usize, SwitchPlane>,
}

pub(super) fn evaluate(
    analyzer: &Analyzer<'_>,
    cuts: &mut Option<SwitchCuts>,
    attachments: &mut Option<AttachmentIndex>,
    failing: Failing,
    planes: &[usize],
) -> Option<Option<Cut>> {
    let Failing::Switch(switch) = failing else {
        return None;
    };
    let cuts = cuts.get_or_insert_with(SwitchCuts::default);
    for &p in planes {
        cuts.planes
            .entry(p)
            .or_insert_with(|| SwitchPlane::new(analyzer, p));
    }
    if planes
        .iter()
        .all(|p| cuts.planes[p].untouched_anchor(switch))
    {
        count_proof();
        return Some(None);
    }
    if planes
        .iter()
        .any(|p| cuts.planes[p].separates[switch as usize])
    {
        return None;
    }

    let attachments = attachments.get_or_insert_with(AttachmentIndex::default);
    let mut signatures = BTreeMap::<u32, Vec<Vec<u32>>>::new();
    for (slot, &p) in planes.iter().enumerate() {
        let index = &cuts.planes[&p];
        let Some(endpoints) = index.at_switch.get(&switch) else {
            continue;
        };
        let component = index.component[switch as usize];
        let incidence = attachments.plane(analyzer, p);
        for &endpoint in endpoints {
            if incidence[endpoint as usize].iter().any(|&(route, c)| {
                let link = &analyzer.plane_idx[p].links[route];
                c == component && link.a != End::Switch(switch) && link.b != End::Switch(switch)
            }) {
                continue;
            }
            let outcome = signatures.entry(endpoint).or_insert_with(|| {
                planes
                    .iter()
                    .map(|&q| analyzer.base[q][endpoint as usize].clone())
                    .collect()
            });
            outcome[slot].retain(|&current| current != component);
        }
    }
    if !keeps_group_order(analyzer, planes, &signatures) {
        return None;
    }
    count_proof();
    Some(attachments.cut(analyzer, failing, planes, &signatures))
}

fn count_proof() {
    super::SPARSE_SWITCH_EVALUATIONS.with(|count| count.set(count.get() + 1));
}

struct ClassChanges<'a> {
    first: &'a [Vec<u32>],
    count: usize,
    uniform: bool,
    empty_sets_only: bool,
}

/// Surviving components may be relabeled by the dense evaluator's ordered unions.
/// Group order is invariant when a class has one outcome, or when every change within
/// it empties a plane signature. An empty set sorts first under either labeling.
fn keeps_group_order(
    analyzer: &Analyzer<'_>,
    planes: &[usize],
    signatures: &BTreeMap<u32, Vec<Vec<u32>>>,
) -> bool {
    let mut classes = BTreeMap::<u32, ClassChanges<'_>>::new();
    for (&endpoint, after) in signatures {
        let class = analyzer.class_of[endpoint as usize];
        let entry = classes.entry(class).or_insert(ClassChanges {
            first: after,
            count: 0,
            uniform: true,
            empty_sets_only: true,
        });
        entry.count += 1;
        entry.uniform &= entry.first == after;
        entry.empty_sets_only &= after.iter().zip(planes).all(|(signature, &p)| {
            signature.is_empty() || *signature == analyzer.class_sig[class as usize][p]
        });
    }
    classes.into_iter().all(|(class, changes)| {
        changes.empty_sets_only
            || (changes.uniform && changes.count == analyzer.class_members[class as usize].len())
    })
}

struct SwitchPlane {
    separates: Vec<bool>,
    component: Vec<u32>,
    at_switch: BTreeMap<u32, Vec<u32>>,
    covering_components: Vec<u32>,
}

impl SwitchPlane {
    fn new(analyzer: &Analyzer<'_>, p: usize) -> Self {
        let plane = &analyzer.plane_idx[p];
        let mut adjacent = vec![Vec::new(); analyzer.net.switches];
        let mut at_switch = BTreeMap::<u32, Vec<u32>>::new();
        for link in plane.links {
            match (link.a, link.b) {
                (End::Switch(a), End::Switch(b)) => {
                    adjacent[a as usize].push(b);
                    adjacent[b as usize].push(a);
                }
                (End::Endpoint(e), End::Switch(s)) | (End::Switch(s), End::Endpoint(e))
                    if analyzer.net.judged[e as usize] =>
                {
                    at_switch.entry(s).or_default().push(e);
                }
                _ => {}
            }
        }
        for endpoints in at_switch.values_mut() {
            endpoints.sort_unstable();
            endpoints.dedup();
        }
        let traversal = decompose(&adjacent, &[], 0);
        let separates = traversal
            .sep
            .iter()
            .zip(traversal.parent)
            .map(|(parts, parent)| parts.len() + usize::from(parent != NONE) > 1)
            .collect();
        let mut parent = switch_components(plane, analyzer.net.switches, &|_, _| true);
        let component = (0..parent.len() as u32)
            .map(|s| find(&mut parent, s))
            .collect();
        let covering_components = analyzer
            .class_sig
            .first()
            .into_iter()
            .flat_map(|signature| &signature[p])
            .copied()
            .filter(|c| {
                analyzer
                    .class_sig
                    .iter()
                    .all(|other| other[p].binary_search(c).is_ok())
            })
            .take(2)
            .collect();
        Self {
            separates,
            component,
            at_switch,
            covering_components,
        }
    }

    fn untouched_anchor(&self, switch: u32) -> bool {
        let damaged = self.component[switch as usize];
        self.covering_components.iter().any(|&c| c != damaged)
    }
}

#[cfg(test)]
mod tests {
    use crate::verilog_plane_resilience::{
        analyze, analyze_terms, dense_failure_link_visits, End, Failing, Link, Net, Params,
    };

    fn route(a: End, b: End) -> Link {
        Link {
            a,
            b,
            elements: Vec::new(),
        }
    }

    #[test]
    fn intact_transit_preserves_the_order_of_whole_class_attachment_cuts() {
        let mut net = Net {
            endpoints: 5,
            switches: 6,
            elements: 0,
            judged: vec![true; 5],
            planes: vec![
                vec![
                    route(End::Switch(0), End::Switch(1)),
                    route(End::Endpoint(0), End::Switch(0)),
                    route(End::Endpoint(1), End::Switch(0)),
                    route(End::Endpoint(0), End::Switch(2)),
                    route(End::Endpoint(1), End::Switch(2)),
                    route(End::Endpoint(2), End::Switch(1)),
                    route(End::Endpoint(3), End::Switch(1)),
                    route(End::Endpoint(2), End::Switch(3)),
                    route(End::Endpoint(3), End::Switch(3)),
                    route(End::Endpoint(4), End::Switch(1)),
                ],
                vec![
                    route(End::Endpoint(0), End::Switch(5)),
                    route(End::Endpoint(1), End::Switch(5)),
                    route(End::Endpoint(2), End::Switch(5)),
                    route(End::Endpoint(3), End::Switch(5)),
                    route(End::Endpoint(4), End::Switch(0)),
                ],
            ],
        };
        let params = Params {
            min_planes: 1,
            force_recompute: false,
            broken_bridge_count: false,
        };
        let exact = analyze(&net, params);
        let cut = exact
            .cuts
            .iter()
            .find(|cut| cut.failing == Failing::Switch(0))
            .unwrap();
        assert_eq!(cut.pairs_affected, 6);
        assert_eq!(cut.pairs_below_min, 2);
        assert_eq!(cut.sample, (0, 4));
        assert_eq!(cut.below_sample, Some((0, 4)));
        let dense_before = dense_failure_link_visits();
        assert_eq!(analyze_terms(&net, params), exact);
        assert_eq!(dense_failure_link_visits() - dense_before, 0);

        // This attachment retains the component for one member of an otherwise identical
        // witness class. The relative order of its two surviving signatures is unproved.
        net.planes[0].push(route(End::Endpoint(1), End::Switch(1)));
        let exact = analyze(&net, params);
        let dense_before = dense_failure_link_visits();
        assert_eq!(analyze_terms(&net, params), exact);
        assert!(dense_failure_link_visits() > dense_before);
    }

    #[test]
    fn a_switch_split_retains_the_dense_proof() {
        let net = Net {
            endpoints: 5,
            switches: 6,
            elements: 0,
            judged: vec![true; 5],
            planes: vec![
                vec![
                    route(End::Switch(0), End::Switch(1)),
                    route(End::Switch(1), End::Switch(2)),
                    route(End::Switch(2), End::Switch(3)),
                    route(End::Endpoint(0), End::Switch(0)),
                    route(End::Endpoint(1), End::Switch(0)),
                    route(End::Endpoint(2), End::Switch(2)),
                    route(End::Endpoint(3), End::Switch(3)),
                    route(End::Endpoint(4), End::Switch(1)),
                ],
                vec![
                    route(End::Endpoint(0), End::Switch(4)),
                    route(End::Endpoint(1), End::Switch(4)),
                    route(End::Endpoint(2), End::Switch(5)),
                    route(End::Endpoint(3), End::Switch(5)),
                    route(End::Endpoint(4), End::Switch(1)),
                ],
            ],
        };
        let params = Params {
            min_planes: 1,
            force_recompute: false,
            broken_bridge_count: false,
        };
        let exact = analyze(&net, params);
        let cut = exact
            .cuts
            .iter()
            .find(|cut| cut.failing == Failing::Switch(1))
            .unwrap();
        assert_eq!(cut.pairs_affected, 8);
        assert_eq!(cut.sample, (0, 4));
        assert_eq!(cut.below_sample, Some((0, 4)));
        let start = dense_failure_link_visits();
        assert_eq!(analyze_terms(&net, params), exact);
        assert_eq!(dense_failure_link_visits() - start, 13);
    }
}
