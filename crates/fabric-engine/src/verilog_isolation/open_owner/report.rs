//! Rebase the final named reports of verified disjoint exterior classes.

use super::super::{
    closed_owner::{Crossing, RoutePhase, Verdict},
    shared_finding,
    threshold_findings::{BelowMinimum, FailureOrder},
    ContractSpec, Kind,
};
use super::{Class, Placement};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn placed(class: &Class, location: &Placement, name: &str) -> Option<String> {
    for ((origin, _), (target, _)) in class.placed.first()?.roots.iter().zip(&location.roots) {
        if let Some(tail) = name.strip_prefix(origin) {
            if tail.is_empty() || tail.starts_with('/') || tail.starts_with('#') {
                return Some(format!("{target}{tail}"));
            }
        }
    }
    None
}

/// The pair judge orients a witness by intact component signature. The first
/// active switch component suffices across physically disjoint groups. Keep
/// the two least endpoint names from distinct groups in the remaining suffix.
fn cross_group_sample(mut classes: Vec<(String, usize, String)>) -> Option<[String; 2]> {
    classes.sort_unstable();
    let mut least = Vec::<(String, usize)>::new();
    let mut sample = None;
    for (_, group, endpoint) in classes.into_iter().rev() {
        if let Some((other, _)) = least.iter().find(|(_, origin)| *origin != group) {
            let pair = [endpoint.clone(), other.clone()];
            if sample.as_ref().is_none_or(|prior| &pair < prior) {
                sample = Some(pair);
            }
        }
        if let Some((prior, _)) = least.iter_mut().find(|(_, origin)| *origin == group) {
            if endpoint < *prior {
                *prior = endpoint;
            }
        } else {
            least.push((endpoint, group));
        }
        least.sort_unstable();
        least.truncate(2);
    }
    sample
}

struct Totals {
    endpoints: u64,
    within_group_pairs: u64,
    classes: u64,
    endpoint_local_cuts: u64,
}

impl Totals {
    fn by_class(classes: &[Class]) -> Option<Self> {
        let mut total = Self {
            endpoints: 0,
            within_group_pairs: 0,
            classes: 0,
            endpoint_local_cuts: 0,
        };
        for class in classes {
            let weight = u64::try_from(class.placed.len()).ok()?;
            total.endpoints = total
                .endpoints
                .checked_add(weight.checked_mul(class.record.endpoints)?)?;
            total.within_group_pairs = total
                .within_group_pairs
                .checked_add(weight.checked_mul(class.record.pairs)?)?;
            total.classes = total
                .classes
                .checked_add(weight.checked_mul(class.record.classes)?)?;
            total.endpoint_local_cuts = total
                .endpoint_local_cuts
                .checked_add(weight.checked_mul(class.record.endpoint_local_cuts)?)?;
        }
        Some(total)
    }
}

pub(super) fn compose(contract: &ContractSpec<'_>, classes: &[Class]) -> Option<Verdict> {
    let first = classes.first()?;
    let support: Vec<_> = first
        .evidence
        .plane_endpoints
        .iter()
        .map(|members| !members.is_empty())
        .collect();
    if !support.iter().any(|&active| active) {
        return None;
    }
    let mut signatures = Vec::new();
    let mut group = 0usize;
    for class in classes {
        let planes = &class.evidence.plane_endpoints;
        let members = planes.iter().find(|members| !members.is_empty())?;
        if members.len() as u64 != class.record.endpoints
            || planes.len() != support.len()
            || planes.iter().zip(&support).any(|(ports, &active)| {
                if active {
                    ports != members
                } else {
                    !ports.is_empty()
                }
            })
            || class.record.recomputed_elements != 0
        {
            return None;
        }
        let roots = class.evidence.thresholds.leading_components.as_ref()?;
        if roots.len() as u64 != class.record.classes {
            return None;
        }
        for prefix in &class.placed {
            for (root, endpoint) in roots {
                signatures.push((
                    placed(class, prefix, root)?,
                    group,
                    placed(class, prefix, endpoint)?,
                ));
            }
            group += 1;
        }
    }
    let first_two = cross_group_sample(signatures)?;

    let totals = Totals::by_class(classes)?;
    let mut record = first.record.clone();
    record.endpoints = totals.endpoints;
    record.classes = totals.classes;
    let n = u128::from(record.endpoints);
    record.pairs = u64::try_from(n * n.saturating_sub(1) / 2).ok()?;
    record.min_connected = 0;
    record.endpoint_local_cuts = totals.endpoint_local_cuts;
    record.cuts.clear();
    let (mut findings, switches) = structural(contract, classes, &[])?;
    record.plane_switches = switches;

    let mut below = BTreeMap::<u32, BelowMinimum>::new();
    let mut failures = Vec::new();
    for class in classes {
        for event in &class.evidence.thresholds.below {
            let mut sample = None;
            for location in &class.placed {
                let pair = [
                    placed(class, location, &event.sample[0])?,
                    placed(class, location, &event.sample[1])?,
                ];
                if sample.as_ref().is_none_or(|prior| &pair < prior) {
                    sample = Some(pair);
                }
            }
            accumulate_below(
                &mut below,
                BelowMinimum {
                    connected: event.connected,
                    pairs: event
                        .pairs
                        .checked_mul(u64::try_from(class.placed.len()).ok()?)?,
                    sample: sample?,
                },
            )?;
        }
        for prefix in &class.placed {
            for cut in &class.record.cuts {
                let mut cut = cut.clone();
                cut.element = placed(class, prefix, &cut.element)?;
                record.cuts.push(cut);
            }
            for event in &class.evidence.thresholds.failures {
                // A direct scalar cable contributes one route. Its public
                // cable name preserves the route sort within the first plane.
                if matches!(event.order, FailureOrder::Element { .. })
                    && (event.kind != Kind::Cable
                        || matches!(
                            event.order,
                            FailureOrder::Element {
                                phase: RoutePhase::Panel,
                                ..
                            }
                        ))
                {
                    return None;
                }
                let mut failure = event.clone();
                failure.name = placed(class, prefix, &event.name)?;
                for endpoint in &mut failure.sample {
                    *endpoint = placed(class, prefix, endpoint)?;
                }
                failures.push((
                    (failure.order, failure.name.clone()),
                    failure.finding(contract),
                ));
            }
        }
    }

    let mut threshold_rows = Vec::new();
    if let Some(min) = contract.min_planes {
        let cross = record.pairs.checked_sub(totals.within_group_pairs)?;
        if min > 0 && cross > 0 {
            accumulate_below(
                &mut below,
                BelowMinimum {
                    connected: 0,
                    pairs: cross,
                    sample: first_two,
                },
            )?;
        }
        threshold_rows.extend(
            below
                .into_values()
                .map(|group| group.finding(contract, min)),
        );
    }
    failures.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    record
        .cuts
        .sort_unstable_by(|a, b| (&a.element_kind, &a.element).cmp(&(&b.element_kind, &b.element)));

    findings.extend(threshold_rows);
    findings.extend(failures.into_iter().map(|(_, row)| row));
    Some((findings, record))
}

/// Structural events do not depend on whether the parent transit cables
/// connect the branch endpoint sets. Only two sample names per plane matter.
pub(super) fn structural(
    contract: &ContractSpec<'_>,
    classes: &[Class],
    transits: &[super::parent::Transit],
) -> Option<(
    Vec<fabric_model::isolation::IsolationFinding>,
    BTreeMap<String, Vec<u32>>,
)> {
    let mut plane_witnesses = vec![BTreeSet::new(); contract.planes.len()];
    for class in classes {
        for prefix in &class.placed {
            for (witnesses, ports) in plane_witnesses
                .iter_mut()
                .zip(&class.evidence.plane_endpoints)
            {
                for name in ports.iter().take(2) {
                    witnesses.insert(placed(class, prefix, name)?);
                    if witnesses.len() > 2 {
                        witnesses.pop_last();
                    }
                }
            }
        }
    }
    let mut switches = BTreeMap::new();
    let mut at_switch = BTreeMap::<_, Vec<_>>::new();
    for transit in transits {
        for path in &transit.switches {
            at_switch.entry(path.as_str()).or_default().push(transit);
        }
    }
    let mut native = BTreeMap::new();
    let mut shared = Vec::new();
    let mut crossings = Vec::new();
    for class in classes {
        for prefix in &class.placed {
            for (path, planes) in &class.evidence.native_switches {
                native.insert(placed(class, prefix, path)?, planes);
            }
            for (path, slots) in &class.record.plane_switches {
                if switches
                    .insert(placed(class, prefix, path)?, slots.clone())
                    .is_some()
                {
                    return None;
                }
            }
            for event in &class.evidence.shared {
                let element = (event.element.0, placed(class, prefix, &event.element.1)?);
                let planes: Vec<_> = event.planes.iter().map(String::as_str).collect();
                let mut via = Vec::new();
                let new_links = match element.0 {
                    Kind::Switch => Some(&class.evidence.native_switches),
                    Kind::Crossbar => Some(&class.evidence.native_crossbars),
                    _ => None,
                }
                .and_then(|native| {
                    at_switch
                        .get(element.1.as_str())
                        .map(|links| (native, links))
                });
                if let Some((native, links)) = new_links {
                    let mut ordered = BTreeMap::new();
                    for ports in &event.via {
                        let cable = class.evidence.scalar_links.get(ports)?;
                        ordered.insert(
                            placed(class, prefix, cable)?,
                            format!(
                                "{} - {}",
                                placed(class, prefix, &ports[0])?,
                                placed(class, prefix, &ports[1])?
                            ),
                        );
                    }
                    for transit in links {
                        if transit.planes.iter().any(|p| {
                            event.planes.contains(&contract.planes[*p])
                                && !native
                                    .get(&event.element.1)
                                    .is_some_and(|owners| owners.contains(p))
                        }) {
                            ordered.insert(
                                transit.cable.clone(),
                                format!("{} - {}", transit.ports[0], transit.ports[1]),
                            );
                        }
                    }
                    via.extend(ordered.into_values());
                } else {
                    for [a, b] in &event.via {
                        via.push(format!(
                            "{} - {}",
                            placed(class, prefix, a)?,
                            placed(class, prefix, b)?
                        ));
                    }
                }
                let parent = match &event.parent {
                    Some(name) => Some(placed(class, prefix, name)?),
                    None => None,
                };
                let finding = shared_finding(contract, &element, planes, parent, via);
                shared.push((element, finding));
            }
            for event in &class.evidence.crossing {
                let [cable] = event.assembly.as_slice() else {
                    return None;
                };
                let cable = placed(class, prefix, cable)?;
                let mut landing = Vec::new();
                for (switch, plane) in &event.landing {
                    landing.push((placed(class, prefix, switch)?, plane.clone()));
                }
                let crossing = Crossing {
                    planes: event.planes.clone(),
                    ports: [
                        placed(class, prefix, &event.ports[0])?,
                        placed(class, prefix, &event.ports[1])?,
                    ],
                    assembly: vec![cable.clone()],
                    landing,
                };
                crossings.push(((cable, event.planes.clone()), crossing.finding(contract)));
            }
        }
    }
    for transit in transits {
        let mut landings = BTreeMap::<[String; 2], BTreeSet<(String, String)>>::new();
        for path in &transit.switches {
            let local = switches.get(path)?;
            if !transit
                .planes
                .iter()
                .all(|p| u32::try_from(*p).ok().is_some_and(|p| local.contains(&p)))
            {
                return None;
            }
            if let Some(owners) = native.get(path) {
                for p in transit.planes.iter().filter(|p| !owners.contains(p)) {
                    for q in owners.iter() {
                        let mut pair = [contract.planes[*p].clone(), contract.planes[*q].clone()];
                        pair.sort_unstable();
                        landings
                            .entry(pair)
                            .or_default()
                            .insert((path.clone(), contract.planes[*q].clone()));
                    }
                }
            }
        }
        for (planes, landing) in landings {
            let crossing = Crossing {
                planes: planes.clone(),
                ports: transit.ports.clone(),
                assembly: vec![transit.cable.clone()],
                landing: landing.into_iter().collect(),
            };
            crossings.push(((transit.cable.clone(), planes), crossing.finding(contract)));
        }
        if transit.planes.len() > 1 && !transit.allowed && contract.disjoint.contains(&Kind::Cable)
        {
            let element = (Kind::Cable, transit.cable.clone());
            let mut planes: Vec<_> = transit
                .planes
                .iter()
                .map(|p| contract.planes[*p].as_str())
                .collect();
            planes.sort_unstable();
            let finding = shared_finding(contract, &element, planes, None, Vec::new());
            shared.push((element, finding));
        }
    }
    for (_, finding) in &mut shared {
        let mut samples = BTreeSet::new();
        for name in &finding.planes {
            let slot = contract.planes.iter().position(|p| p == name)?;
            samples.extend(plane_witnesses[slot].iter().take(2));
        }
        let mut pair = samples.into_iter();
        if let (Some(a), Some(b)) = (pair.next(), pair.next()) {
            finding
                .message
                .push_str(&format!("; sample pair {a} <-> {b}"));
            finding.sample_pair = vec![a.clone(), b.clone()];
        }
    }
    shared.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    crossings.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    let findings = shared
        .into_iter()
        .map(|(_, row)| row)
        .chain(crossings.into_iter().map(|(_, row)| row))
        .collect();
    Some((findings, switches))
}

fn accumulate_below(
    groups: &mut BTreeMap<u32, BelowMinimum>,
    incoming: BelowMinimum,
) -> Option<()> {
    match groups.entry(incoming.connected) {
        std::collections::btree_map::Entry::Occupied(mut slot) => {
            let current = slot.get_mut();
            current.pairs = current.pairs.checked_add(incoming.pairs)?;
            if incoming.sample < current.sample {
                current.sample = incoming.sample;
            }
        }
        std::collections::btree_map::Entry::Vacant(slot) => {
            slot.insert(incoming);
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::cross_group_sample;

    #[test]
    fn cross_group_witness_preserves_component_orientation_and_skips_its_own_group() {
        // The first two endpoints can belong to the same group. Interleave
        // the components independently of the endpoint names.
        let endpoints = ["a", "b", "c", "d"];
        for first in 0..3 {
            for second in 0..3 {
                for third in 0..3 {
                    let groups = [0, first, second, third];
                    let rows: Vec<_> = [2, 0, 3, 1]
                        .iter()
                        .enumerate()
                        .map(|(i, rank)| (rank.to_string(), groups[i], endpoints[i].to_owned()))
                        .collect();
                    let independent = rows
                        .iter()
                        .flat_map(|(left_rank, left_group, left)| {
                            rows.iter()
                                .filter_map(move |(right_rank, right_group, right)| {
                                    (left_rank < right_rank && left_group != right_group)
                                        .then(|| [left.clone(), right.clone()])
                                })
                        })
                        .min();
                    assert_eq!(cross_group_sample(rows), independent, "{groups:?}");
                }
            }
        }
    }
}
