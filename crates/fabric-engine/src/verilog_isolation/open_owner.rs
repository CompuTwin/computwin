//! Relative routed reports for electrically closed groups of open root children.

use super::{
    closed_owner::{self, Evidence, Verdict},
    ContractSpec, PlaneSpec,
};
use crate::build::{
    flat_order::{DeviceInfo, Seq},
    internal::{End, LocalPin},
    routes::ModelSource,
    wiring::WireSource,
    LocalCell,
};
use anyhow::Result;
use fabric_model::{
    isolation::ContractRecord,
    normalized::{Model, TermKey},
};
use fabric_verilog::specification::ComponentKind;
use std::collections::{BTreeMap, BTreeSet};

mod connected;
pub(super) mod parent;
mod report;

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Exterior {
    switch_term: TermKey,
    ordered_roots: Vec<RootRole>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum RootRole {
    ExteriorSwitch,
    AttachedOwner(LocalPin),
}

struct Placement {
    roots: Vec<(String, TermKey)>,
    members: BTreeMap<String, Vec<String>>,
    allowances: Vec<String>,
}

struct Class {
    placed: Vec<Placement>,
    record: ContractRecord,
    evidence: Evidence,
}

pub(super) fn fold<'a>(
    model: &Model,
    planes: &BTreeMap<&str, PlaneSpec<'_>>,
    contract: &ContractSpec<'_>,
    info: impl Fn(TermKey) -> Option<&'a DeviceInfo>,
) -> Result<Option<Verdict>> {
    let Some(owners) = scoped_owners(planes, contract) else {
        return Ok(None);
    };
    if owners.contains(&model.root) {
        return Ok(None);
    }
    let has_root_members = contract
        .planes
        .iter()
        .any(|name| !planes[name.as_str()].elements.is_empty());
    // A term-scoped declaration that distinguishes effective switch variants
    // needs selection inside the corresponding root context.
    for variant in model.variant_contexts.keys() {
        let base = model.terms[variant].variant_of;
        if contract.planes.iter().any(|name| {
            planes[name.as_str()].scoped.iter().any(|(terms, _)| {
                terms.contains(variant) != base.is_some_and(|term| terms.contains(&term))
            })
        }) {
            return Ok(None);
        }
    }
    let direct = if has_root_members
        || !contract.allow.is_empty()
        || owners.len() != 1
        || !model.variant_contexts.is_empty()
    {
        None
    } else {
        incidence_groups(model, *owners.first().expect("one scoped term"), &info)
            .map(|classes| classes.into_values().collect())
    };
    let Some(mut partition) = direct
        .map(|classes| connected::Partition {
            classes,
            transits: Vec::new(),
        })
        .or_else(|| connected::groups(model, planes, contract, false))
    else {
        return Ok(None);
    };
    if partition
        .classes
        .iter()
        .all(|placements| placements.len() == 1)
    {
        let Some(split) = connected::groups(model, planes, contract, true) else {
            return Ok(None);
        };
        if split.classes.iter().all(|placements| placements.len() == 1) {
            return Ok(None);
        }
        partition = split;
    }
    let joined = !partition.transits.is_empty();
    let mut branches = Vec::new();
    let mut templates = Vec::new();
    let mut local_contract = contract.clone();
    let mut relative_members = BTreeMap::new();
    for placements in partition.classes {
        let first = &placements[0];
        let mut scoped = BTreeMap::new();
        for name in &contract.planes {
            let source = &planes[name.as_str()];
            let mut plane = PlaneSpec {
                elements: first.members.get(name).cloned().unwrap_or_default(),
                scoped: Vec::new(),
                domain: None,
                clauses: source.clauses.clone(),
            };
            for (root_name, root_term) in &first.roots {
                let key = (*root_term, name);
                if let std::collections::btree_map::Entry::Vacant(entry) =
                    relative_members.entry(key)
                {
                    let mut elements = Vec::new();
                    for (terms, clause) in &source.scoped {
                        let ranges: Vec<_> = terms
                            .iter()
                            .flat_map(|term| {
                                crate::build::placement_runs::contexts_from(
                                    model, *root_term, *term,
                                )
                            })
                            .collect();
                        let ranges: Vec<_> = ranges.iter().collect();
                        if super::plane_members::visit(model, &ranges, clause, &mut elements)
                            .is_err()
                        {
                            return Ok(None);
                        }
                    }
                    entry.insert(elements);
                }
                for member in &relative_members[&key] {
                    let Ok(placed) =
                        crate::constraint_blocks::placed_plane_member(root_name, member)
                    else {
                        return Ok(None);
                    };
                    plane.elements.push(placed);
                }
            }
            scoped.insert(name.as_str(), plane);
        }
        if first.allowances.is_empty() && scoped.values().all(|plane| plane.elements.is_empty()) {
            continue;
        }
        local_contract.allow.clone_from(&first.allowances);
        let Some((mut evidence, record)) = closed_owner::analyze_scope(
            model,
            model.root,
            &scoped,
            &local_contract,
            &info,
            true,
            joined,
        )?
        else {
            return Ok(None);
        };
        if evidence.direct_scalar_routes != Some(true) {
            return Ok(None);
        }
        if joined {
            let Some(branch) = evidence.branch.take() else {
                return Ok(None);
            };
            branches.push(branch);
        }
        templates.push(Class {
            placed: placements,
            record,
            evidence,
        });
    }
    if !joined {
        return Ok(report::compose(contract, &templates));
    }
    let Some((mut findings, switches)) =
        report::structural(contract, &templates, &partition.transits)
    else {
        return Ok(None);
    };
    let Some((mut global, thresholds)) =
        parent::evaluate(contract, &templates, &branches, &partition.transits)
    else {
        return Ok(None);
    };
    global.plane_switches = switches;
    if let Some(minimum) = contract.min_planes {
        findings.extend(
            thresholds
                .below
                .into_iter()
                .map(|row| row.finding(contract, minimum)),
        );
    }
    findings.extend(
        thresholds
            .failures
            .into_iter()
            .map(|row| row.finding(contract)),
    );
    Ok(Some((findings, global)))
}

fn scoped_owners(
    planes: &BTreeMap<&str, PlaneSpec<'_>>,
    contract: &ContractSpec<'_>,
) -> Option<BTreeSet<TermKey>> {
    let mut owners = BTreeSet::new();
    for name in &contract.planes {
        let plane = &planes[name.as_str()];
        if plane.domain.is_some() {
            return None;
        }
        for (terms, _) in &plane.scoped {
            owners.extend(terms.iter().copied());
        }
    }
    Some(owners)
}

/// Partition the physically connected root cells, before interpreting any name
/// prefixes. Every root stub reaches one exterior switch pin. Other root nets
/// may be idle but cannot connect switches to each other or leave this root.
fn incidence_groups<'a>(
    model: &Model,
    owner: TermKey,
    info: &impl Fn(TermKey) -> Option<&'a DeviceInfo>,
) -> Option<BTreeMap<Exterior, Vec<Placement>>> {
    let root = model.root;
    let source = ModelSource::new(model, model);
    let root_pins = source.pins(root).ok()?;
    let owner_pins = source.pins(owner).ok()?;
    let [boundary] = owner_pins.stubs.as_slice() else {
        return None;
    };
    if boundary.len != 1
        || !root_pins.stubs.is_empty()
        || root_pins
            .nets
            .iter()
            .any(|net| !exterior_intervals_are_disjoint(&net.ends))
        || source.kind(root).ok()?.is_some_and(|kind| kind.is_device())
        || source
            .kind(owner)
            .ok()?
            .is_some_and(|kind| kind.is_device())
        || !source.exports(owner).ok()?.is_empty()
    {
        return None;
    }
    let cells = model.cells_of(root);
    let mut wanted = BTreeSet::new();
    let mut names = BTreeSet::new();
    let mut groups: BTreeMap<LocalCell, BTreeMap<LocalPin, LocalCell>> = BTreeMap::new();
    let mut exterior_nets = BTreeMap::new();
    for (index, cell) in cells.iter().enumerate() {
        if !names.insert(cell.name.as_str()) {
            return None;
        }
        let slot = LocalCell(u32::try_from(index).ok()?);
        if cell.child == owner {
            wanted.insert(slot);
        } else {
            if let std::collections::btree_map::Entry::Vacant(entry) =
                exterior_nets.entry(cell.child)
            {
                if source.kind(cell.child).ok()? != Some(ComponentKind::Switch)
                    || !info(cell.child).is_some_and(|info| info.seq == Seq::Switch)
                    || !model.cells_of(cell.child).is_empty()
                    || !source.exports(cell.child).ok()?.is_empty()
                {
                    return None;
                }
                let pins = source.pins(cell.child).ok()?;
                if pins.nets.iter().any(|net| !net.ends.is_empty()) {
                    return None;
                }
                entry.insert(pins.nets.len());
            }
            groups.insert(slot, BTreeMap::new());
        }
    }
    if !prefix_free(&names) {
        return None;
    }
    for run in &root_pins.up_runs {
        let child = cells.get(run.cell.0 as usize)?.child;
        if child != owner {
            if run.class.0 as usize >= *exterior_nets.get(&child)? {
                return None;
            }
            continue;
        }
        if run.len != 1
            || run.class != boundary.net
            || run.lo != boundary.net_offset
            || !wanted.remove(&run.cell)
        {
            return None;
        }
        // A leaf switch port has both a physical Part row and a structural
        // Stub row. Descending the latter yields no terminal: its entire
        // child net has no ends. Keep the authoritative switch Part row.
        let mut ends = root_pins.ends_covering(run.net, run.offset);
        ends.retain(|row| match row.end {
            End::Stub { cell, .. } => !groups.contains_key(&cell),
            End::Part { .. } => true,
        });
        let [first, second]: [_; 2] = ends.try_into().ok()?;
        let (inside, outside) = if matches!(first.end, End::Stub { .. }) {
            (first, second)
        } else {
            (second, first)
        };
        if inside.end
            != (End::Stub {
                cell: run.cell,
                class: run.class,
                offset: run.lo,
            })
            || inside.offset != run.offset
        {
            return None;
        }
        let End::Part { cell, pin } = outside.end else {
            return None;
        };
        let delta = run.offset.checked_sub(outside.offset)?;
        let pin = LocalPin(pin.0.checked_add(u32::try_from(delta).ok()?)?);
        if root_pins.net_of_pin(cell, pin) != Some((run.net, run.offset))
            || groups.get_mut(&cell)?.insert(pin, run.cell).is_some()
        {
            return None;
        }
    }
    if !wanted.is_empty() {
        return None;
    }
    let mut classes = BTreeMap::<_, Vec<_>>::new();
    for (slot, peers) in groups {
        if peers.is_empty() {
            return None;
        }
        let switch = &cells[slot.0 as usize];
        let mut roots = vec![(switch.name.clone(), RootRole::ExteriorSwitch)];
        for (pin, pod) in peers {
            roots.push((
                cells[pod.0 as usize].name.clone(),
                RootRole::AttachedOwner(pin),
            ));
        }
        roots.sort_unstable();
        // A report row at a root, or under it, must retain its position relative
        // to the other roots after substituting the names of another placement.
        if roots
            .windows(2)
            .any(|pair| pair[1].0.starts_with(&pair[0].0))
        {
            return None;
        }
        let context = Exterior {
            switch_term: switch.child,
            ordered_roots: roots.iter().map(|(_, role)| *role).collect(),
        };
        classes.entry(context).or_default().push(Placement {
            roots: roots
                .into_iter()
                .map(|(name, role)| {
                    (
                        name,
                        if matches!(role, RootRole::AttachedOwner(_)) {
                            owner
                        } else {
                            switch.child
                        },
                    )
                })
                .collect(),
            members: BTreeMap::new(),
            allowances: Vec::new(),
        });
    }
    Some(classes)
}

fn exterior_intervals_are_disjoint(rows: &[crate::build::internal::NetEnd]) -> bool {
    let mut part: Vec<_> = rows
        .iter()
        .filter(|row| matches!(row.end, End::Part { .. }))
        .map(|row| (row.offset, row.len))
        .collect();
    part.sort_unstable();
    part.windows(2).all(|rows| {
        rows[0]
            .0
            .checked_add(rows[0].1)
            .is_some_and(|end| end <= rows[1].0)
    })
}

fn prefix_free(names: &BTreeSet<&str>) -> bool {
    names.iter().all(|path| {
        path.match_indices('/')
            .all(|(index, _)| !names.contains(&path[..index]))
    })
}

pub(super) fn parent_branch(
    net: &crate::verilog_plane_resilience::Net,
    endpoints: &[String],
    switches: &[String],
    elements: &[super::Element],
    allowed: impl Fn(&super::Element) -> bool,
) -> Option<parent::Branch> {
    if net.judged.iter().any(|judged| !judged) {
        return None;
    }
    let mut routes = BTreeMap::new();
    for (plane, links) in net.planes.iter().enumerate() {
        for link in links {
            let [id] = link.elements.as_slice() else {
                return None;
            };
            let (super::Kind::Cable, cable) = &elements[*id as usize] else {
                return None;
            };
            let route = routes.entry(*id).or_insert_with(|| parent::Route {
                cable: cable.clone(),
                ends: [link.a, link.b],
                planes: Vec::new(),
            });
            if route.ends != [link.a, link.b] || route.planes.last() == Some(&plane) {
                return None;
            }
            route.planes.push(plane);
        }
    }
    let allowed = switches
        .iter()
        .map(|name| (super::Kind::Switch, name.clone()))
        .chain(elements.iter().cloned())
        .filter(allowed)
        .map(|(_, name)| name)
        .collect();
    Some(parent::Branch {
        switches: switches.to_vec(),
        endpoints: endpoints.to_vec(),
        routes: routes.into_values().collect(),
        allowed,
    })
}
