//! Reuse cut values across loss patterns with the same weighted signatures. Witnesses use the
//! actual endpoints in each cut's ordered groups.

use super::super::{Analyzer, Cut, Failing, FailureGroup, Members};
use std::collections::BTreeMap;

type Signatures = BTreeMap<u32, Vec<Vec<u32>>>;

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct LossPattern {
    planes: Vec<usize>,
    // (Original signature class, surviving component sets, number of changed endpoints).
    groups: Vec<(u32, Vec<Vec<u32>>, u64)>,
}

#[derive(Clone, Copy)]
enum WitnessGroup {
    Changed(usize),
    Original(u32),
}

#[derive(Clone, Copy)]
struct EndpointWitness {
    group: WitnessGroup,
    second: bool,
}

struct CachedCut {
    cut: Cut,
    sample: (EndpointWitness, EndpointWitness),
    below_sample: Option<(EndpointWitness, EndpointWitness)>,
}

#[derive(Default)]
pub(super) struct Outcomes {
    by_pattern: BTreeMap<LossPattern, Option<CachedCut>>,
}

impl Outcomes {
    pub(super) fn evaluate(
        &mut self,
        analyzer: &Analyzer<'_>,
        failing: Failing,
        planes: &[usize],
        signatures: &Signatures,
    ) -> Option<Cut> {
        let mut changed = BTreeMap::<(u32, Vec<Vec<u32>>), Members>::new();
        for (&endpoint, after) in signatures {
            let class = analyzer.class_of[endpoint as usize];
            changed
                .entry((class, after.clone()))
                .or_default()
                .push(endpoint);
        }
        let mut pattern = LossPattern {
            planes: planes.to_vec(),
            groups: Vec::new(),
        };
        let mut moved = Vec::new();
        for ((class, after), members) in changed {
            pattern.groups.push((class, after, members.count));
            moved.push(members);
        }
        if let Some(prior) = self.by_pattern.get(&pattern) {
            return prior
                .as_ref()
                .map(|prior| prior.named(failing, analyzer, signatures, &moved));
        }

        let groups = groups(analyzer, &pattern, signatures, &moved);
        let cut = analyzer.cut_from_groups(failing, planes, &groups);
        let cached = cut.as_ref().map(|cut| {
            let witness = |endpoint| {
                EndpointWitness::resolve(analyzer, &pattern, signatures, &moved, endpoint)
            };
            let pair = |(a, b)| (witness(a), witness(b));
            CachedCut {
                cut: cut.clone(),
                sample: pair(cut.sample),
                below_sample: cut.below_sample.map(pair),
            }
        });
        super::super::SPARSE_ATTACHMENT_PATTERNS.with(|count| count.set(count.get() + 1));
        self.by_pattern.insert(pattern, cached);
        cut
    }
}

impl EndpointWitness {
    fn resolve(
        analyzer: &Analyzer<'_>,
        pattern: &LossPattern,
        signatures: &Signatures,
        moved: &[Members],
        endpoint: u32,
    ) -> Self {
        let class = analyzer.class_of[endpoint as usize];
        if let Some(after) = signatures.get(&endpoint) {
            let ordinal = pattern
                .groups
                .binary_search_by(|(c, sig, _)| (*c, sig).cmp(&(class, after)))
                .expect("a changed endpoint has an outcome group");
            Self {
                group: WitnessGroup::Changed(ordinal),
                second: moved[ordinal].first != endpoint,
            }
        } else {
            let first = original_members(analyzer, class, signatures).next();
            Self {
                group: WitnessGroup::Original(class),
                second: first != Some(endpoint),
            }
        }
    }
}

impl CachedCut {
    fn named(
        &self,
        failing: Failing,
        analyzer: &Analyzer<'_>,
        signatures: &Signatures,
        moved: &[Members],
    ) -> Cut {
        let endpoint = |witness: EndpointWitness| match witness.group {
            WitnessGroup::Changed(ordinal) => {
                let members = moved[ordinal];
                if witness.second {
                    members.second
                } else {
                    members.first
                }
            }
            WitnessGroup::Original(class) => original_members(analyzer, class, signatures)
                .nth(usize::from(witness.second))
                .expect("the same loss pattern has the same group sizes"),
        };
        let pair = |(a, b)| {
            let (a, b) = (endpoint(a), endpoint(b));
            (a.min(b), a.max(b))
        };
        let mut cut = self.cut.clone();
        cut.failing = failing;
        cut.sample = pair(self.sample);
        cut.below_sample = self.below_sample.map(pair);
        cut
    }
}

fn original_members<'a>(
    analyzer: &'a Analyzer<'_>,
    class: u32,
    signatures: &'a Signatures,
) -> impl Iterator<Item = u32> + 'a {
    analyzer.class_members[class as usize]
        .iter()
        .copied()
        .filter(|e| !signatures.contains_key(e))
}

fn groups(
    analyzer: &Analyzer<'_>,
    pattern: &LossPattern,
    signatures: &Signatures,
    moved: &[Members],
) -> Vec<FailureGroup> {
    let mut departures = BTreeMap::<u32, u64>::new();
    for &(class, _, count) in &pattern.groups {
        *departures.entry(class).or_default() += count;
    }
    let mut out = Vec::with_capacity(analyzer.class_members.len() + moved.len());
    for (class, endpoints) in analyzer.class_members.iter().enumerate() {
        let class = class as u32;
        let count = endpoints.len() as u64 - departures.get(&class).copied().unwrap_or(0);
        if count == 0 {
            continue;
        }
        let mut members = Members::default();
        for endpoint in original_members(analyzer, class, signatures).take(2) {
            members.push(endpoint);
        }
        members.count = count;
        out.push(FailureGroup {
            class,
            after: pattern
                .planes
                .iter()
                .map(|&p| analyzer.class_sig[class as usize][p].clone())
                .collect(),
            members,
            changed: false,
        });
    }
    out.extend(
        pattern
            .groups
            .iter()
            .zip(moved)
            .map(|((class, after, _), &members)| FailureGroup {
                class: *class,
                after: after.clone(),
                members,
                changed: true,
            }),
    );
    // The dense evaluator orders by original class, then after-signature in plane order.
    // This remains significant when several pair groups have the same loss.
    out.sort_by(|a, b| (a.class, &a.after).cmp(&(b.class, &b.after)));
    out
}
