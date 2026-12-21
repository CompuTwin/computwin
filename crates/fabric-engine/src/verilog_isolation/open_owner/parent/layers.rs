//! Joint losses on connected per-plane switch backbones. A branch groups
//! endpoints by the planes they use and their surviving switch components.
//! Each group retains its population and first two endpoint paths for witnesses.
use super::*;
use crate::term_graph::connectivity::Dsu;
use crate::verilog_plane_resilience as resilience;

#[derive(Clone)]
struct Meta {
    planes: BTreeSet<usize>,
    kind: Kind,
    attachment: bool,
    allowed: bool,
}

struct Location {
    class: usize,
    pos: usize,
}

/// Wire order matters to the flat judge: joining A to B retains B's component
/// identity. A local join that overwrites the landing representative therefore
/// affects the winner of the entire parent component.
struct Local {
    events: Vec<(String, Event)>,
    ends: Vec<Vec<Connection>>,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Connection {
    Landing(usize),
    Internal(String),
}

fn partial(
    branch: &Branch,
    plane: usize,
    anchors: &[usize],
    failure: Option<&str>,
) -> Option<Local> {
    let mut edges: Vec<_> = branch
        .routes
        .iter()
        .filter(|r| r.planes.contains(&plane))
        .collect();
    edges.sort_unstable_by_key(|r| &r.cable);
    let mut merged = Dsu::new(branch.switches.len());
    let mut retained = BTreeMap::new();
    let mut events = Vec::new();
    let mut ports = vec![None; branch.switches.len()];
    for (port, &switch) in anchors.iter().enumerate() {
        ports[switch] = Some(port);
    }
    let mut attaches = vec![BTreeSet::new(); branch.endpoints.len()];
    for route in edges {
        if failure == Some(&route.cable)
            || route
                .ends
                .iter()
                .any(|e| matches!(e,End::Switch(s) if failure==Some(&branch.switches[*s as usize])))
        {
            continue;
        }
        match route.ends {
            [End::Switch(a), End::Switch(b)] => {
                let (a, b) = (merged.find(a as usize), merged.find(b as usize));
                if a == b {
                    continue;
                }
                if let Some(left) = ports[a] {
                    if let Some(right) = ports[b] {
                        events.push((route.cable.clone(), Event::Join(left, right)));
                    } else {
                        retained.insert(
                            left,
                            (
                                route.cable.clone(),
                                Event::Set(left, branch.switches[b].clone()),
                            ),
                        );
                        ports[b] = Some(left);
                    }
                }
                merged.union_into(a, b);
            }
            [End::Endpoint(e), End::Switch(s)] | [End::Switch(s), End::Endpoint(e)] => {
                attaches.get_mut(e as usize)?.insert(s as usize);
            }
            _ => return None,
        }
    }
    let ends = attaches
        .into_iter()
        .map(|switches| {
            switches
                .into_iter()
                .map(|s| {
                    let id = merged.find(s);
                    if let Some(port) = ports[id] {
                        Connection::Landing(port)
                    } else {
                        Connection::Internal(branch.switches[id].clone())
                    }
                })
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect()
        })
        .collect();
    events.extend(retained.into_values());
    Some(Local { events, ends })
}

struct Layer {
    intact: Option<Boundary>,
    simple: bool,
    plane: usize,
    ports: Vec<String>,
    anchors: Vec<Vec<(usize, usize)>>,
    transits: BTreeMap<String, (usize, usize)>,
    locals: BTreeMap<(usize, Vec<usize>, Option<String>), Local>,
    parts: BTreeMap<String, Parts>,
}

fn multiple_landings(branch: &Branch, plane: usize) -> bool {
    let mut landings = BTreeMap::new();
    branch
        .routes
        .iter()
        .filter(|r| r.planes.contains(&plane))
        .any(|r| match r.ends {
            [End::Switch(s), End::Endpoint(e)] | [End::Endpoint(e), End::Switch(s)] => {
                landings.insert(e, s).is_some_and(|prior| prior != s)
            }
            _ => false,
        })
}

/// A multiply attached host is not a transit vertex. The flat prefilter
/// gives each of its physical attachments one occurrence in the cut graph;
/// the judge then intersects the surviving switch-component sets of the host.
fn projection(
    branch: &Branch,
    plane: usize,
    simple: bool,
) -> Option<(Branch, BTreeMap<String, String>)> {
    let mut projected = Branch::default();
    let mut switches = BTreeMap::new();
    let mut endpoints = BTreeMap::new();
    let mut owners = BTreeMap::new();
    for r in branch.routes.iter().filter(|r| r.planes.contains(&plane)) {
        let mut ends = r.ends;
        for end in &mut ends {
            match *end {
                End::Switch(s) => {
                    let id = *switches.entry(s).or_insert_with(|| {
                        let n = projected.switches.len() as u32;
                        projected.switches.push(branch.switches[s as usize].clone());
                        n
                    });
                    *end = End::Switch(id);
                }
                End::Endpoint(e) => {
                    let name = &branch.endpoints[e as usize];
                    let occurrence = if simple { name } else { &r.cable };
                    let id = *endpoints.entry(occurrence.clone()).or_insert_with(|| {
                        let n = projected.endpoints.len() as u32;
                        projected.endpoints.push(occurrence.clone());
                        n
                    });
                    owners.insert(occurrence.clone(), name.clone());
                    *end = End::Endpoint(id);
                }
            }
        }
        projected.routes.push(Route {
            cable: r.cable.clone(),
            ends,
            planes: vec![plane],
        });
    }
    Some((projected, owners))
}

fn metadata(branch: &Branch) -> BTreeMap<String, Meta> {
    let mut map = BTreeMap::<String, Meta>::new();
    for r in &branch.routes {
        let mut add = |kind, name: &String, attachment: bool| {
            map.entry(name.clone())
                .or_insert_with(|| Meta {
                    planes: BTreeSet::new(),
                    kind,
                    attachment,
                    allowed: branch.allowed.contains(name),
                })
                .planes
                .extend(&r.planes);
        };
        add(
            Kind::Cable,
            &r.cable,
            r.ends.iter().any(|e| matches!(e, End::Endpoint(_))),
        );
        for end in r.ends {
            if let End::Switch(s) = end {
                add(Kind::Switch, &branch.switches[s as usize], false);
            }
        }
    }
    map
}

fn source<'a>(roots: &BTreeMap<&'a str, (usize, &'a str)>, name: &str) -> Option<(usize, String)> {
    for end in name
        .match_indices('/')
        .map(|(i, _)| i)
        .chain(std::iter::once(name.len()))
    {
        if let Some(&(slot, original)) = roots.get(&name[..end]) {
            return Some((slot, format!("{original}{}", &name[end..])));
        }
    }
    None
}

#[derive(PartialEq, Eq)]
enum Event {
    Join(usize, usize),
    Set(usize, String),
}

#[derive(Clone)]
enum Boundary {
    Joined(String),
    Split(Vec<String>),
}

impl Boundary {
    fn name(&self, port: usize) -> &String {
        match self {
            Self::Joined(s) => s,
            Self::Split(all) => &all[port],
        }
    }
}

impl Layer {
    /// Union only the stored boundary events. A branch with P landing
    /// switches contributes at most P-1 joins and P last representative
    /// overrides: groups never split while processing a single failed state.
    fn representatives(
        &mut self,
        classes: &[Class],
        branches: &[Branch],
        locations: &[Location],
        changed: Option<(usize, &str)>,
        failed_name: &str,
    ) -> Option<Boundary> {
        if let Some((slot, fail)) = changed.filter(|_| {
            self.ports
                .binary_search_by(|p| p.as_str().cmp(failed_name))
                .is_err()
        }) {
            let l = &locations[slot];
            let pins = self.anchors[slot].iter().map(|p| p.0).collect::<Vec<_>>();
            let key = (l.class, pins.clone(), Some(fail.to_owned()));
            if !self.locals.contains_key(&key) {
                self.locals.insert(
                    key.clone(),
                    partial(&branches[l.class], self.plane, &pins, Some(fail))?,
                );
            }
            // Only the named branch changed, and its port identity and joins
            // are intact. Reuse the complete parent answer for every placement.
            if let Some(baseline) = &self.intact {
                if self.locals[&key].events == self.locals[&(l.class, pins, None)].events {
                    return Some(baseline.clone());
                }
            }
        }
        let mut events = BTreeMap::new();
        for (cable, &(a, b)) in &self.transits {
            if cable != failed_name && self.ports[a] != failed_name && self.ports[b] != failed_name
            {
                events.insert(cable.clone(), Event::Join(a, b));
            }
        }
        for (slot, l) in locations.iter().enumerate() {
            let pins = &self.anchors[slot];
            let local_ports: Vec<_> = pins.iter().map(|p| p.0).collect();
            let key = (
                l.class,
                local_ports,
                changed
                    .filter(|(s, _)| *s == slot)
                    .map(|(_, f)| f.to_owned()),
            );
            if !self.locals.contains_key(&key) {
                self.locals.insert(
                    key.clone(),
                    partial(&branches[l.class], self.plane, &key.1, key.2.as_deref())?,
                );
            }
            let placed = |s: &str| {
                super::super::report::placed(&classes[l.class], &classes[l.class].placed[l.pos], s)
            };
            for (cable, event) in &self.locals[&key].events {
                let event = match event {
                    Event::Join(a, b) => Event::Join(pins[*a].1, pins[*b].1),
                    Event::Set(a, name) => Event::Set(pins[*a].1, placed(name)?),
                };
                if events.insert(placed(cable)?, event).is_some() {
                    return None;
                }
            }
        }
        let mut groups = Dsu::new(self.ports.len());
        let mut labels = self.ports.clone();
        for event in events.into_values() {
            match event {
                Event::Join(a, b) => groups.union_into(a, b),
                Event::Set(slot, name) => {
                    let root = groups.find(slot);
                    labels[root] = name;
                }
            }
        }
        let labels: Vec<_> = (0..self.ports.len())
            .map(|s| labels[groups.find(s)].clone())
            .collect();
        if labels.iter().all(|s| s == &labels[0]) {
            Some(Boundary::Joined(labels.first()?.clone()))
        } else {
            Some(Boundary::Split(labels))
        }
    }
}

fn merge<K: Ord>(
    groups: &mut BTreeMap<K, (u64, [String; 2])>,
    key: K,
    n: u64,
    pair: [String; 2],
) -> Option<()> {
    match groups.entry(key) {
        std::collections::btree_map::Entry::Vacant(entry) => {
            entry.insert((n, pair));
        }
        std::collections::btree_map::Entry::Occupied(mut entry) => {
            let (count, previous) = entry.get_mut();
            let mut candidates = vec![&previous[0], &pair[0]];
            if *count > 1 {
                candidates.push(&previous[1]);
            }
            if n > 1 {
                candidates.push(&pair[1]);
            }
            candidates.sort_unstable();
            *previous = [candidates[0].clone(), candidates[1].clone()];
            *count = count.checked_add(n)?;
        }
    }
    Some(())
}

pub(super) fn evaluate(
    contract: &ContractSpec<'_>,
    classes: &[Class],
    branches: &[Branch],
    transits: &[Transit],
    active: &[usize],
) -> Option<(ContractRecord, ThresholdFindings)> {
    if active.is_empty() || classes.len() != branches.len() || !contract.endpoints.is_empty() {
        return None;
    }
    let mut locations = Vec::new();
    let mut roots = BTreeMap::new();
    let metadata: Vec<_> = branches.iter().map(metadata).collect();
    let mut masks = Vec::new();
    let mut signatures = BTreeSet::new();
    for b in branches {
        let mut mask = vec![vec![false; contract.planes.len()]; b.endpoints.len()];
        for r in &b.routes {
            for end in r.ends {
                if let End::Endpoint(i) = end {
                    for &p in &r.planes {
                        *mask.get_mut(i as usize)?.get_mut(p)? = true;
                    }
                }
            }
        }
        signatures.extend(mask.iter().cloned());
        masks.push(mask);
    }
    let signatures: Vec<_> = signatures.into_iter().collect();
    let class_ids: Vec<Vec<_>> = masks
        .iter()
        .map(|m| {
            m.iter()
                .map(|s| signatures.binary_search(s).unwrap())
                .collect()
        })
        .collect();
    let mut template_pops = Vec::new();
    let mut name_classes = Vec::new();
    for (ci, b) in branches.iter().enumerate() {
        let mut pop = BTreeMap::new();
        let mut names = BTreeMap::new();
        for (e, name) in b.endpoints.iter().enumerate() {
            let id = class_ids[ci][e];
            merge(&mut pop, id, 1, [name.clone(), name.clone()])?;
            names.insert(name.clone(), id);
        }
        template_pops.push(pop);
        name_classes.push(names);
    }
    let mut baseline = BTreeMap::new();
    // Two ordered samples from each branch suffice when one branch fails.
    let mut witnesses = BTreeMap::<usize, Vec<(String, usize)>>::new();
    for (ci, class) in classes.iter().enumerate() {
        for (pi, p) in class.placed.iter().enumerate() {
            let slot = locations.len();
            locations.push(Location { class: ci, pos: pi });
            for ((placed, _), (rep, _)) in p.roots.iter().zip(&class.placed.first()?.roots) {
                if roots
                    .insert(placed.as_str(), (slot, rep.as_str()))
                    .is_some()
                {
                    return None;
                }
            }
            for (&id, (n, [a, b])) in &template_pops[ci] {
                let pair = [
                    super::super::report::placed(class, p, a)?,
                    super::super::report::placed(class, p, b)?,
                ];
                witnesses
                    .entry(id)
                    .or_default()
                    .push((pair[0].clone(), slot));
                if *n > 1 {
                    witnesses.get_mut(&id)?.push((pair[1].clone(), slot));
                }
                merge(&mut baseline, id, *n, pair)?;
            }
        }
    }
    for samples in witnesses.values_mut() {
        samples.sort_unstable();
    }
    let mut layers = Vec::new();
    let mut candidates = BTreeSet::new();
    let transit_by_name: BTreeMap<_, _> = transits.iter().map(|t| (t.cable.as_str(), t)).collect();
    for &plane in active {
        let pts: Vec<_> = transits
            .iter()
            .filter(|t| t.planes.contains(&plane))
            .map(|t| Transit {
                ports: t.ports.clone(),
                planes: vec![plane],
                switches: t.switches.clone(),
                cable: t.cable.clone(),
                allowed: false,
            })
            .collect();
        let simple = !branches.iter().any(|b| multiple_landings(b, plane));
        let projected: Vec<_> = branches
            .iter()
            .map(|b| projection(b, plane, simple))
            .collect::<Option<_>>()?;
        let (projected, owners): (Vec<_>, Vec<_>) = projected.into_iter().unzip();
        let mut partitions = BTreeMap::<String, Parts>::new();
        for (id, _) in signatures.iter().enumerate().filter(|(_, s)| s[plane]) {
            visit_parts(
                classes,
                &projected,
                &pts,
                |ci, name| name_classes[ci][&owners[ci][name]] == id,
                |name, rows| {
                    let parts = partitions.entry(name.to_owned()).or_default();
                    for (part, n, sample) in rows {
                        parts
                            .entry(*part)
                            .or_default()
                            .insert(id, (*n, sample.clone()));
                    }
                },
            )?;
        }
        candidates.extend(
            partitions
                .iter()
                .filter(|(_, parts)| parts.len() > 1)
                .map(|(n, _)| n.clone()),
        );
        let ports: Vec<_> = pts
            .iter()
            .flat_map(|t| t.switches.iter().cloned())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let mut anchors = vec![BTreeMap::new(); locations.len()];
        let mut wires = BTreeMap::new();
        for (port, name) in ports.iter().enumerate() {
            let (slot, rep) = source(&roots, name)?;
            let branch = &branches[locations[slot].class];
            anchors[slot].insert(branch.switches.iter().position(|n| *n == rep)?, port);
        }
        for t in pts {
            let [a, b] = t.switches;
            wires.insert(
                t.cable,
                (ports.binary_search(&a).ok()?, ports.binary_search(&b).ok()?),
            );
        }
        let mut layer = Layer {
            intact: None,
            simple,
            plane,
            ports,
            anchors: anchors
                .into_iter()
                .map(|p| p.into_iter().collect())
                .collect(),
            transits: wires,
            locals: BTreeMap::new(),
            parts: partitions,
        };
        if !simple || active.len() > 1 {
            layer.intact = Some(layer.representatives(classes, branches, &locations, None, "")?);
        }
        layers.push(layer);
    }
    let mut record = ContractRecord {
        contract: contract.name.into(),
        planes: contract.planes.clone(),
        min_planes: contract.min_planes,
        max_planes_lost: contract.max_planes_lost,
        endpoints: baseline.values().map(|(n, _)| n).sum(),
        pairs: 0,
        classes: baseline.len() as u64,
        min_connected: u32::MAX,
        endpoint_local_cuts: 0,
        recomputed_elements: 0,
        cuts: Vec::new(),
        plane_switches: BTreeMap::new(),
    };
    let mut findings = ThresholdFindings::default();
    let mut below = BTreeMap::<u32, BelowMinimum>::new();
    for (&a, (na, pa)) in &baseline {
        for (&b, (nb, pb)) in baseline.range(a..) {
            let n = if a == b {
                na.checked_mul(na.saturating_sub(1))? / 2
            } else {
                na.checked_mul(*nb)?
            };
            if n == 0 {
                continue;
            }
            record.pairs = record.pairs.checked_add(n)?;
            let connected = common(&signatures[a], &signatures[b]).len() as u32;
            record.min_connected = record.min_connected.min(connected);
            if contract.min_planes.is_some_and(|k| connected < k) {
                let sample = if a == b {
                    pa.clone()
                } else {
                    [pa[0].clone(), pb[0].clone()]
                };
                let group = below.entry(connected).or_insert_with(|| BelowMinimum {
                    connected,
                    pairs: 0,
                    sample: sample.clone(),
                });
                group.pairs += n;
                if sample < group.sample {
                    group.sample = sample;
                }
            }
        }
    }
    if record.pairs == 0 {
        record.min_connected = 0;
    }
    findings.below = below.into_values().collect();
    let mut profiles = BTreeMap::new();
    for name in candidates {
        let origin = (!transit_by_name.contains_key(name.as_str()))
            .then(|| source(&roots, &name))
            .flatten();
        let meta = if let Some(t) = transit_by_name.get(name.as_str()) {
            Meta {
                kind: Kind::Cable,
                planes: t.planes.iter().copied().collect(),
                allowed: t.allowed,
                attachment: false,
            }
        } else {
            let (slot, rep) = origin.as_ref()?;
            metadata[locations[*slot].class].get(rep)?.clone()
        };
        let touched: Vec<_> = meta.planes.iter().copied().collect();
        let minimum = contract.min_planes.unwrap_or(1);
        let (affected, below, max_lost, by_lost, local, sample, lost, remaining) =
            if touched.len() == 1 && layers.iter().find(|l| l.plane == touched[0])?.simple {
                let layer = layers.iter().find(|l| l.plane == touched[0])?;
                single(&layer.parts[&name], &signatures, layer.plane, minimum)?
            } else {
                let change = origin.as_ref().map(|(s, r)| (*s, r.as_str()));
                let mut root_labels = Vec::new();
                for layer in layers.iter_mut().filter(|l| touched.contains(&l.plane)) {
                    root_labels
                        .push(layer.representatives(classes, branches, &locations, change, &name)?);
                }
                let mut groups = BTreeMap::new();
                let affected: Vec<_> = layers
                    .iter()
                    .filter(|layer| touched.contains(&layer.plane))
                    .collect();
                // With joined boundaries, every unaffected branch has the same
                // exterior label per served plane. Subtract the failed branch's
                // precomputed counts; at most four stored samples are inspected.
                let joined = root_labels.iter().all(|b| matches!(b, Boundary::Joined(_)));
                let mut slots = 0..locations.len();
                if joined {
                    for (&id, (total, _)) in &baseline {
                        let excluded = change
                            .and_then(|(slot, _)| template_pops[locations[slot].class].get(&id))
                            .map_or(0, |p| p.0);
                        let n = total.checked_sub(excluded)?;
                        if n == 0 {
                            continue;
                        }
                        let mut samples = witnesses[&id]
                            .iter()
                            .filter(|(_, s)| change.is_none_or(|(slot, _)| *s != slot));
                        let a = samples.next()?.0.clone();
                        let b = if n > 1 {
                            samples.next()?.0.clone()
                        } else {
                            a.clone()
                        };
                        let after = touched
                            .iter()
                            .zip(&root_labels)
                            .map(|(p, b)| {
                                if signatures[id][*p] {
                                    vec![b.name(0).clone()]
                                } else {
                                    Vec::new()
                                }
                            })
                            .collect();
                        merge(&mut groups, (id, after), n, [a, b])?;
                    }
                    slots = change.map_or(0..0, |(slot, _)| slot..slot + 1);
                }
                for slot in slots {
                    let l = &locations[slot];
                    let term_ports: Vec<_> = affected
                        .iter()
                        .map(|layer| {
                            (
                                layer.plane,
                                layer.anchors[slot].iter().map(|p| p.0).collect::<Vec<_>>(),
                            )
                        })
                        .collect();
                    let failure = change
                        .filter(|(s, _)| *s == slot)
                        .map(|(_, rep)| rep.to_owned());
                    let key = (l.class, term_ports, failure);
                    let shape = match profiles.entry(key) {
                        std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                        std::collections::btree_map::Entry::Vacant(entry) => {
                            let key = entry.key();
                            let locals: Vec<_> = affected
                                .iter()
                                .zip(&key.1)
                                .map(|(layer, (_, ports))| {
                                    &layer.locals[&(l.class, ports.clone(), key.2.clone())]
                                })
                                .collect();
                            let mut shape = BTreeMap::new();
                            for (e, name) in branches[l.class].endpoints.iter().enumerate() {
                                let sig = locals
                                    .iter()
                                    .map(|summary| summary.ends[e].clone())
                                    .collect::<Vec<_>>();
                                merge(
                                    &mut shape,
                                    (class_ids[l.class][e], sig),
                                    1,
                                    [name.clone(), name.clone()],
                                )?;
                            }
                            entry.insert(shape)
                        }
                    };
                    let class = &classes[l.class];
                    let placed =
                        |s: &str| super::super::report::placed(class, &class.placed[l.pos], s);
                    for ((id, local), (weight, pair)) in shape.iter() {
                        let mut after = Vec::new();
                        for (layer, (reference, labels)) in
                            affected.iter().zip(local.iter().zip(&root_labels))
                        {
                            let mut set = BTreeSet::new();
                            for connection in reference {
                                set.insert(match connection {
                                    Connection::Landing(p) => {
                                        labels.name(layer.anchors[slot][*p].1).clone()
                                    }
                                    Connection::Internal(s) => placed(s)?,
                                });
                            }
                            after.push(set.into_iter().collect());
                        }
                        merge(
                            &mut groups,
                            (*id, after),
                            *weight,
                            [placed(&pair[0])?, placed(&pair[1])?],
                        )?;
                    }
                }
                record.recomputed_elements += 1;
                let Some((cut, sample)) =
                    resilience::weighted_cut(&touched, &signatures, minimum, &groups)
                else {
                    continue;
                };
                (
                    cut.pairs_affected,
                    cut.pairs_below_min,
                    cut.max_lost,
                    cut.pairs_by_lost,
                    cut.local,
                    sample,
                    cut.planes_lost,
                    cut.remaining,
                )
            };
        record.endpoint_local_cuts += u64::from(local);
        let names = |planes: &[usize]| {
            planes
                .iter()
                .map(|p| contract.planes[*p].clone())
                .collect::<Vec<_>>()
        };
        if !local || meta.kind == Kind::Cable && !meta.attachment {
            record.cuts.push(ElementCut {
                element_kind: meta.kind.name().into(),
                element: name.clone(),
                planes: names(&touched),
                pairs_affected: affected,
                pairs_below_min: below,
                max_lost,
                local,
            });
        }
        let kind = if contract.failure_kinds.contains(&meta.kind) {
            Some(meta.kind)
        } else if meta.kind == Kind::Switch && contract.failure_kinds.contains(&Kind::Crossbar) {
            Some(Kind::Crossbar)
        } else {
            None
        };
        let over_max = contract.max_planes_lost.is_some_and(|m| max_lost > m);
        let below_min = below > 0 && contract.min_planes.is_some();
        if let Some(kind) = kind.filter(|_| {
            !meta.allowed && (!local || contract.judge_endpoint_local) && (over_max || below_min)
        }) {
            let affected = if over_max {
                by_lost
                    .iter()
                    .filter(|(lost, _)| **lost > contract.max_planes_lost.unwrap())
                    .map(|(_, n)| *n)
                    .sum::<u64>()
                    .max(below)
            } else {
                below
            };
            findings.failures.push(Failure {
                order: if meta.kind == Kind::Switch {
                    FailureOrder::Switch
                } else {
                    FailureOrder::Element {
                        first_plane: touched[0],
                        phase: RoutePhase::Direct,
                    }
                },
                kind,
                name,
                planes: names(&touched),
                lost: names(&lost),
                remaining: names(&remaining),
                sample,
                affected,
                over_max,
                below_min,
            });
        }
    }
    record
        .cuts
        .sort_by(|a, b| (&a.element_kind, &a.element).cmp(&(&b.element_kind, &b.element)));
    findings
        .failures
        .sort_by(|a, b| (a.order, &a.name).cmp(&(b.order, &b.name)));
    Some((record, findings))
}

/// Separating DFS child (the complement sorts last), then intact signature.
type Parts = BTreeMap<usize, BTreeMap<usize, (u64, String)>>;
type Loss = (
    u64,
    u64,
    u32,
    BTreeMap<u32, u64>,
    bool,
    [String; 2],
    Vec<usize>,
    Vec<usize>,
);

fn common(a: &[bool], b: &[bool]) -> Vec<usize> {
    a.iter()
        .zip(b)
        .enumerate()
        .filter_map(|(p, (a, b))| (*a && *b).then_some(p))
        .collect()
}

fn single(parts: &Parts, signatures: &[Vec<bool>], plane: usize, minimum: u32) -> Option<Loss> {
    let mut totals = BTreeMap::<usize, u64>::new();
    let mut smallest = u64::MAX;
    for members in parts.values() {
        let mut n = 0;
        for (&id, (weight, _)) in members {
            *totals.entry(id).or_default() += weight;
            n += weight;
        }
        smallest = smallest.min(n);
    }
    let mut affected = 0;
    let mut below = 0;
    let mut sample: Option<(bool, [String; 2], Vec<usize>)> = None;
    for (&a, &na) in &totals {
        for (&b, &nb) in totals.range(a..) {
            let product = |x: u64, y: u64| {
                if a == b {
                    x.checked_mul(x.saturating_sub(1)).map(|v| v / 2)
                } else {
                    x.checked_mul(y)
                }
            };
            let mut count = product(na, nb)?;
            for inside in parts.values() {
                if let (Some((x, _)), Some((y, _))) = (inside.get(&a), inside.get(&b)) {
                    count = count.checked_sub(product(*x, *y)?)?;
                }
            }
            if count == 0 {
                continue;
            }
            affected += count;
            let mut kept = common(&signatures[a], &signatures[b]);
            let critical = kept.len() as u32 == minimum;
            if critical {
                below += count;
            }
            if sample
                .as_ref()
                .is_none_or(|(prior, _, _)| critical && !*prior)
            {
                let mut witness = None;
                'first: for (i, ap) in parts {
                    let Some((_, x)) = ap.get(&a) else { continue };
                    for (j, bp) in parts {
                        if i != j {
                            if let Some((_, y)) = bp.get(&b) {
                                let mut pair = [x.clone(), y.clone()];
                                pair.sort();
                                witness = Some(pair);
                                break 'first;
                            }
                        }
                    }
                }
                kept.retain(|&p| p != plane);
                sample = Some((critical, witness?, kept));
            }
        }
    }
    let (_, sample, remaining) = sample?;
    Some((
        affected,
        below,
        1,
        BTreeMap::from([(1, affected)]),
        parts.len() == 2 && smallest == 1,
        sample,
        vec![plane],
        remaining,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_private_union_preserves_the_ordered_component_name() {
        let branch = Branch {
            switches: ["outside", "routed", "leaf"].map(String::from).into(),
            routes: [(0, 1, "first"), (1, 2, "last")]
                .map(|(a, b, cable)| Route {
                    ends: [End::Switch(a), End::Switch(b)],
                    cable: cable.into(),
                    planes: vec![0],
                })
                .into(),
            ..Default::default()
        };
        for (failure, expected) in [(None, "leaf"), (Some("last"), "routed")] {
            let summary = partial(&branch, 0, &[0], failure).unwrap();
            assert!(
                matches!(summary.events.as_slice(), [(_, Event::Set(0, name))] if name == expected)
            );
        }
    }
}
