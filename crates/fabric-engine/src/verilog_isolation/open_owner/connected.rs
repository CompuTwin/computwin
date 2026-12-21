//! A connected exterior is reusable when its root cells, declared claims and
//! pin-to-pin incidences agree under the same order-preserving name mapping.
use super::*;
use crate::build::internal::{LocalNet, NetEnd};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Terminal {
    Part(u32),
    Stub(LocalNet, u64),
}

impl Terminal {
    fn coordinate(self) -> (Option<LocalNet>, u64) {
        match self {
            Self::Part(pin) => (None, u64::from(pin)),
            Self::Stub(net, offset) => (Some(net), offset),
        }
    }
}

fn terminal(row: &NetEnd, at: u64) -> Option<(usize, Terminal)> {
    let delta = at.checked_sub(row.offset)?;
    Some(match row.end {
        End::Part { cell, pin } => (
            cell.0 as usize,
            Terminal::Part(pin.0.checked_add(delta.try_into().ok()?)?),
        ),
        End::Stub {
            cell,
            class,
            offset,
        } => (
            cell.0 as usize,
            Terminal::Stub(class, offset.checked_add(delta)?),
        ),
    })
}

pub(super) struct Partition {
    pub(super) classes: Vec<Vec<Placement>>,
    pub(super) transits: Vec<parent::Transit>,
}

pub(super) fn groups(
    model: &Model,
    planes: &BTreeMap<&str, PlaneSpec<'_>>,
    contract: &ContractSpec<'_>,
    split_transits: bool,
) -> Option<Partition> {
    let source = ModelSource::new(model, model);
    let mut owner = model.root;
    let mut ancestry = Vec::new();
    let mut prefix = String::new();
    let mut owner_context = 0;
    // A structural wrapper with no pins or wires contributes only a path
    // segment. Judge the actual enclosing net table, keeping the full path
    // for terminal lookups, named findings and detached replay.
    let pins = loop {
        let pins = source.pins(owner).ok()?;
        if !pins.stubs.is_empty()
            || !source.exports(owner).ok()?.is_empty()
            || source.kind(owner).ok()?.is_some_and(|k| k.is_device())
        {
            return None;
        }
        let [only] = model.cells_of(owner) else {
            break pins;
        };
        if !pins.nets.is_empty()
            || model.cells_of(only.child).is_empty()
            || planes
                .values()
                .any(|plane| plane.scoped.iter().any(|(terms, _)| terms.contains(&owner)))
        {
            break pins;
        }
        if !model.variant_contexts.is_empty() {
            let mut matching = model
                .contexts
                .terms
                .get(only.child.0 as usize)?
                .iter()
                .filter(|variant| {
                    variant.edges.iter().any(|edge| {
                        edge.parent_term == owner.0
                            && edge.parent_context == owner_context
                            && edge.cells.start == 0
                            && edge.cells.end > 0
                    })
                });
            let ordinal = matching.next()?.key.ordinal;
            if matching.next().is_some() {
                return None;
            }
            owner_context = ordinal;
        }
        ancestry.push(LocalCell(0));
        prefix.push_str(&only.name);
        prefix.push('/');
        owner = only.child;
    };
    let cells = model.cells_of(owner);
    let names: BTreeMap<_, _> = cells
        .iter()
        .enumerate()
        .map(|(i, c)| (c.name.as_str(), i))
        .collect();
    if names.len() != cells.len() || !prefix_free(&names.keys().copied().collect()) {
        return None;
    }
    // A parent context and a child slot determine the child's effective
    // topology, recursively. Keep the actual root ordinal in the class key
    // even when two base switches have identical exterior cable incidence.
    let mut contexts = vec![None; cells.len()];
    if !model.variant_contexts.is_empty() {
        for (term, variants) in model.contexts.terms.iter().enumerate() {
            for variant in variants {
                for edge in &variant.edges {
                    if edge.parent_term != owner.0 || edge.parent_context != owner_context {
                        continue;
                    }
                    for slot in edge.cells.start as usize..edge.cells.end as usize {
                        if cells.get(slot)?.child.0 as usize != term
                            || contexts[slot].replace(variant.key.ordinal).is_some()
                        {
                            return None;
                        }
                    }
                }
            }
        }
        if cells
            .iter()
            .zip(&contexts)
            .any(|(cell, context)| context.is_none() && !model.cells_of(cell.child).is_empty())
        {
            return None;
        }
    }
    let mut claims = vec![Vec::new(); cells.len()];
    let declared = contract
        .planes
        .iter()
        .flat_map(|name| {
            planes[name.as_str()]
                .elements
                .iter()
                .map(move |member| (Some(name), member))
        })
        .chain(contract.allow.iter().map(|member| (None, member)));
    for (plane, member) in declared {
        let (kind, path) = member.split_once(':')?;
        if !matches!(kind, "cell" | "lane" | "assembly" | "crossbar") {
            return None;
        }
        let path = path.strip_prefix(&prefix)?;
        let (slot, tail) = path
            .match_indices(['/', '#'])
            .map(|(i, _)| i)
            .chain(std::iter::once(path.len()))
            .find_map(|i| names.get(&path[..i]).map(|&slot| (slot, &path[i..])))?;
        claims[slot].push((plane, kind, tail));
    }
    // Keep ranges intact. A bundle contributes one edge per overlapping
    // pair of stored rows, even when many consecutive pins share that edge.
    let mut adjacency = vec![Vec::new(); cells.len()];

    for net in &pins.nets {
        let mut rows: Vec<_> = net.ends.iter().collect();
        rows.sort_unstable_by_key(|row| row.offset);
        for (i, a) in rows.iter().enumerate() {
            for b in &rows[i + 1..] {
                if b.offset >= a.offset.checked_add(a.len)? {
                    break;
                }
                let start = a.offset.max(b.offset);
                let end = a
                    .offset
                    .checked_add(a.len)?
                    .min(b.offset.checked_add(b.len)?);
                if start >= end {
                    continue;
                }
                let (left, a_pin) = terminal(a, start)?;
                let (right, b_pin) = terminal(b, start)?;
                adjacency
                    .get_mut(left)?
                    .push((a_pin, right, b_pin, end - start));
                adjacency
                    .get_mut(right)?
                    .push((b_pin, left, a_pin, end - start));
            }
        }
    }
    let mut transits = Vec::new();
    let mut detached = BTreeSet::new();
    if split_transits {
        for (slot, cell) in cells.iter().enumerate() {
            if claims[slot].is_empty()
                || claims[slot]
                    .iter()
                    .any(|(_, kind, tail)| *kind != "cell" || !tail.is_empty())
            {
                continue;
            }
            if source.kind(cell.child).ok()? != Some(ComponentKind::Cable) {
                continue;
            }
            let cable = format!("{prefix}{}", cell.name);
            let mut chain = ancestry.clone();
            chain.push(LocalCell(slot.try_into().ok()?));
            let Some(ends) =
                crate::build::routes::scalar_parent_landings(&source, &chain, &cable).ok()?
            else {
                continue;
            };
            let ([left], [right]) = (
                ends[0].chain.strip_prefix(ancestry.as_slice())?,
                ends[1].chain.strip_prefix(ancestry.as_slice())?,
            ) else {
                continue;
            };
            if left == right {
                continue;
            }
            let left_slot = left.0 as usize;
            let right_slot = right.0 as usize;
            if [left_slot, right_slot]
                .iter()
                .any(|&i| source.kind(cells[i].child).ok() != Some(Some(ComponentKind::Switch)))
            {
                continue;
            }
            // Deduce group separation only when the actual route landings and
            // every stored terminal incidence agree. Other attached wires can
            // couple components even when they do not appear on this route.
            if adjacency[slot]
                .iter()
                .any(|&(_, peer, _, _)| peer != slot && peer != left_slot && peer != right_slot)
            {
                continue;
            }
            let landed = ends.iter().all(|end| {
                adjacency[slot].iter().any(|&(from, peer, to, len)| {
                    matches!(from, Terminal::Part(_))
                        && peer == end.chain[ancestry.len()].0 as usize
                        && matches!(to, Terminal::Part(pin) if pin <= end.pin.0 && u64::from(end.pin.0 - pin) < len)
                })
            });
            if !landed {
                continue;
            }
            let mut plane_indices = BTreeSet::new();
            let mut allowed = false;
            for (plane, _, _) in &claims[slot] {
                if let Some(name) = plane {
                    plane_indices.insert(contract.planes.iter().position(|p| p == *name)?);
                } else {
                    allowed = true;
                }
            }
            if plane_indices.is_empty() {
                continue;
            }
            detached.insert(slot);
            let ports = [
                crate::build::wiring::render_terminal(&source, model.root, &ends[0]).ok()?,
                crate::build::wiring::render_terminal(&source, model.root, &ends[1]).ok()?,
            ];
            transits.push(parent::Transit {
                ports,
                cable,
                switches: [
                    format!("{prefix}{}", cells[left_slot].name),
                    format!("{prefix}{}", cells[right_slot].name),
                ],
                planes: plane_indices.into_iter().collect(),
                allowed,
            });
        }
        if transits.is_empty() {
            return None;
        }
    }
    let mut components = crate::term_graph::connectivity::Dsu::new(cells.len());
    for (slot, edges) in adjacency.iter().enumerate() {
        if detached.contains(&slot) {
            continue;
        }
        for &(_, peer, _, _) in edges {
            if !detached.contains(&peer) {
                components.union(slot, peer);
            }
        }
    }
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for slot in 0..cells.len() {
        if detached.contains(&slot) {
            continue;
        }
        groups.entry(components.find(slot)).or_default().push(slot);
    }
    let mut classes = BTreeMap::<_, Vec<Placement>>::new();
    for mut group in groups.into_values() {
        group.sort_unstable_by_key(|&slot| &cells[slot].name);
        if group
            .windows(2)
            .any(|pair| cells[pair[1]].name.starts_with(&cells[pair[0]].name))
        {
            return None;
        }
        let relative: BTreeMap<_, _> = group
            .iter()
            .enumerate()
            .map(|(ordinal, &slot)| (slot, ordinal))
            .collect();
        let mut roots = Vec::new();
        let mut members = BTreeMap::<String, Vec<String>>::new();
        let mut allowances = Vec::new();
        let mut signature = Vec::new();
        for slot in group {
            let cell = &cells[slot];
            // A wire that touches a removed transit may have split an
            // otherwise continuous stored bundle. Compare the surviving
            // pin-to-pin relation independently of those storage boundaries.
            let mut bands = BTreeMap::<_, Vec<(u64, u64)>>::new();
            for &(pin, peer, other, len) in &adjacency[slot] {
                if detached.contains(&peer) {
                    continue;
                }
                let (from, at) = pin.coordinate();
                let (to, landing) = other.coordinate();
                let delta = i128::from(landing) - i128::from(at);
                bands
                    .entry((relative[&peer], from, to, delta))
                    .or_default()
                    .push((at, at.checked_add(len)?));
            }
            let mut incident = Vec::new();
            for (relation, mut runs) in bands {
                runs.sort_unstable();
                let mut merged = Vec::<(u64, u64)>::new();
                for (start, end) in runs {
                    if let Some(last) = merged.last_mut().filter(|last| last.1 == start) {
                        last.1 = end;
                    } else {
                        merged.push((start, end));
                    }
                }
                incident.push((relation, merged));
            }
            signature.push((cell.child, contexts[slot], claims[slot].clone(), incident));
            roots.push((format!("{prefix}{}", cell.name), cell.child));
            for (name, kind, tail) in &claims[slot] {
                let placed = format!("{kind}:{prefix}{}{tail}", cell.name);
                match name {
                    Some(name) => members.entry((*name).clone()).or_default().push(placed),
                    None => allowances.push(placed),
                }
            }
        }
        classes.entry(signature).or_default().push(Placement {
            roots,
            members,
            allowances,
        });
    }
    Some(Partition {
        classes: classes.into_values().collect(),
        transits,
    })
}
