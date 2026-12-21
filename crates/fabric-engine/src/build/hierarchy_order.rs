//! Sparse authored pins addressed through the term tree. Untargeted rows keep their typed order.
use super::{
    constraints::{render_chain, resolve_from},
    parts::{render_exposed, Parts},
    scoped::singleton_selector,
    BuildCx,
};
use anyhow::{ensure, Context, Result};
use fabric_model::normalized::{join, Model, Table, TermKey, REL};
use fabric_verilog::constraints::{ConstraintProperty::SiblingOrder, ConstraintValue, ObjectKind};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub(crate) const FACT: &str = "authored_hierarchy_pins";

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pin {
    author: String,
    owner: String,
    target: String,
    slot: u32,
}

struct BoundPin<'a> {
    pin: Pin,
    // Every enclosing authoring term and the path from it to this pin's owning group.
    owners: Vec<(&'a str, String)>,
}

fn bind<'a>(
    cx: &'a BuildCx<'_>,
    author: TermKey,
    target: &str,
    kind: ObjectKind,
    value: &ConstraintValue,
    authored: bool,
    model: &Model,
) -> Result<Vec<BoundPin<'a>>> {
    ensure!(
        kind == ObjectKind::Cell && authored,
        "RT_SIBLING_ORDER requires an authored cell pin"
    );
    let ConstraintValue::Unsigned(slot) = value else {
        anyhow::bail!("RT_SIBLING_ORDER requires a nonnegative integer");
    };
    if let Some(pin) = within(cx, author, target, *slot)? {
        return Ok(vec![pin]);
    }
    // A transparent block can author a pin for one of its exposed children. The physical
    // parent is above the author. Lift the recipe along cell definitions to the first owning
    // group in each use, without listing placements of any of these definitions.
    let parts = cx.get::<Parts>(author)?;
    for exposed in &parts.exposed {
        if render_exposed(cx, author, exposed)?.0 == target {
            return above(cx, model, author, target, *slot);
        }
    }
    anyhow::bail!("RT_SIBLING_ORDER target is not a modeled hierarchy node")
}

fn above<'a>(
    cx: &'a BuildCx<'_>,
    model: &Model,
    author: TermKey,
    target: &str,
    slot: u64,
) -> Result<Vec<BoundPin<'a>>> {
    let mut parents = HashMap::<_, Vec<_>>::new();
    for (&parent, cells) in &model.cells {
        for cell in cells {
            parents
                .entry(cell.child)
                .or_default()
                .push((parent, &cell.name));
        }
    }
    let mut pending = vec![(author, target.to_owned())];
    let mut pins = Vec::new();
    while let Some((term, path)) = pending.pop() {
        let uses = parents
            .get(&term)
            .context("RT_SIBLING_ORDER target is not a modeled hierarchy node")?;
        for &(parent, cell) in uses {
            let target = join(cell, &path);
            match within(cx, parent, &target, slot)? {
                Some(pin) => pins.push(pin),
                None => pending.push((parent, target)),
            }
        }
    }
    Ok(pins)
}

fn within<'a>(
    cx: &'a BuildCx<'_>,
    author: TermKey,
    target: &str,
    slot: u64,
) -> Result<Option<BoundPin<'a>>> {
    let Some(resolved) = resolve_from(cx, author, target)?.filter(|r| r.tail.is_empty()) else {
        return Ok(None);
    };
    let ids = cx.ids();
    for (depth, &(term, _)) in resolved.chain.iter().enumerate() {
        let local = render_chain(ids, &resolved.chain[depth..]);
        let parts = cx.get::<Parts>(term)?;
        let siblings = parts
            .rows
            .iter()
            .filter(|row| row.table == Table::GraphHierarchy);
        let target_is_owned = siblings.clone().any(|row| {
            row.value["path"].as_str().map(|path| {
                path.strip_prefix(REL)
                    .unwrap_or(path)
                    .trim_start_matches('/')
            }) == Some(local.as_str())
        });
        if !target_is_owned {
            continue;
        }
        ensure!(
            slot < siblings.count() as u64,
            "RT_SIBLING_ORDER outside exact sibling population"
        );
        return Ok(Some(BoundPin {
            pin: Pin {
                author: ids.name(author).to_owned(),
                owner: render_chain(ids, &resolved.chain[..depth]),
                target: local,
                slot: u32::try_from(slot)?,
            },
            owners: (0..=depth)
                .map(|index| {
                    (
                        ids.name(resolved.chain[index].0),
                        render_chain(ids, &resolved.chain[index..depth]),
                    )
                })
                .collect(),
        }));
    }
    Ok(None)
}

fn add<'a>(pins: &mut Vec<BoundPin<'a>>, candidate: BoundPin<'a>) -> Result<()> {
    let shares_group = |a: &BoundPin<'_>, b: &BoundPin<'_>| {
        a.owners
            .iter()
            .any(|(term, path)| *term == b.pin.author && *path == b.pin.owner)
    };
    for previous in pins.iter() {
        if shares_group(previous, &candidate) || shares_group(&candidate, previous) {
            if candidate.pin.target == previous.pin.target {
                ensure!(
                    candidate.pin.slot == previous.pin.slot,
                    "conflicting RT_SIBLING_ORDER assignments"
                );
            } else {
                ensure!(
                    candidate.pin.slot != previous.pin.slot,
                    "RT_SIBLING_ORDER duplicate pin under the same parent"
                );
            }
        }
    }
    pins.push(candidate);
    Ok(())
}

/// Bind each target once from its authoring term. Two pins can share a physical group only when
/// one author is on the other's chain to that group, with the same remaining cell path.
pub(crate) fn capture(cx: &BuildCx<'_>, model: &mut Model) -> Result<()> {
    let mut pins = Vec::new();
    let root = cx.scoped().map(|scoped| &scoped.root).or(cx.constraints());
    for clause in root
        .into_iter()
        .flat_map(|root| &root.obligations)
        .filter(|clause| clause.property == SiblingOrder)
    {
        bind(
            cx,
            cx.ids().root(),
            &clause.target,
            clause.kind,
            &clause.value,
            !clause.is_default && !clause.origins.is_empty(),
            model,
        )
        .and_then(|bound| bound.into_iter().try_for_each(|pin| add(&mut pins, pin)))
        .with_context(|| {
            format!(
                "{}: RT_SIBLING_ORDER on {}",
                clause.source_description(),
                clause.target
            )
        })?;
    }
    if let Some(scoped) = cx.scoped() {
        for (index, clause) in scoped
            .scoped
            .iter()
            .enumerate()
            .filter(|(_, clause)| clause.obligation.property == SiblingOrder)
        {
            let obligation = &clause.obligation;
            let target = singleton_selector(cx, index, clause)?;
            bind(
                cx,
                TermKey(clause.term),
                &target,
                obligation.kind,
                &obligation.value,
                !obligation.is_default && !obligation.origins.is_empty(),
                model,
            )
            .and_then(|bound| bound.into_iter().try_for_each(|pin| add(&mut pins, pin)))
            .with_context(|| {
                format!(
                    "{}: RT_SIBLING_ORDER on {target}",
                    obligation.source_description()
                )
            })?;
        }
    }
    if !pins.is_empty() {
        let pins: BTreeSet<_> = pins.into_iter().map(|bound| bound.pin).collect();
        model
            .root_facts
            .insert(FACT.into(), serde_json::to_value(pins)?);
    }
    Ok(())
}

type GroupPins = BTreeMap<String, u32>;

/// Compose the sparse facts with the placements of this read. A scoped read lists just its
/// chain and selected descendants. Every hierarchy row of a listed owner is still in one group.
pub(crate) fn at_groups(model: &Model, paths: &[String]) -> Result<HashMap<String, GroupPins>> {
    at_placements(model, &model.placements, paths)
}

pub(crate) fn at_placements(
    model: &Model,
    placements: &[fabric_model::normalized::Placement<TermKey>],
    paths: &[String],
) -> Result<HashMap<String, GroupPins>> {
    at_locations(
        model,
        placements
            .iter()
            .zip(paths)
            .map(|(placement, path)| (placement.term, path.as_str())),
    )
}

pub(crate) fn at_locations<'a>(
    model: &Model,
    locations: impl Iterator<Item = (TermKey, &'a str)>,
) -> Result<HashMap<String, GroupPins>> {
    let Some(fact) = model.root_facts.get(FACT) else {
        return Ok(HashMap::new());
    };
    let pins: Vec<Pin> = serde_json::from_value(fact.clone())?;
    place_at(model, locations, &pins)
}

/// List the placed pins for the complete inspect document. Only their owning classes participate.
pub(crate) fn saved_pin_groups(model: &Model) -> Result<HashMap<String, GroupPins>> {
    let Some(fact) = model.root_facts.get(FACT) else {
        return Ok(HashMap::new());
    };
    let pins: Vec<Pin> = serde_json::from_value(fact.clone())?;
    let terms: HashMap<_, _> = model
        .terms
        .iter()
        .filter(|(_, term)| term.variant_of.is_none())
        .map(|(&id, term)| (term.label.as_str(), id))
        .collect();
    let mut locations = Vec::new();
    let authors: BTreeSet<_> = pins.iter().map(|pin| pin.author.as_str()).collect();
    for author in authors {
        let term = *terms
            .get(author)
            .with_context(|| format!("unknown saved sibling author {author}"))?;
        for index in 0..model.placement_counts[&term] {
            let owner = model
                .family_path_at(term, index)?
                .context("missing saved sibling author placement")?;
            locations.push((term, owner));
        }
    }
    place_at(
        model,
        locations.iter().map(|(term, path)| (*term, path.as_str())),
        &pins,
    )
}

fn place_at<'a>(
    model: &Model,
    locations: impl Iterator<Item = (TermKey, &'a str)>,
    pins: &[Pin],
) -> Result<HashMap<String, GroupPins>> {
    let mut authored = HashMap::<&str, Vec<&Pin>>::new();
    for pin in pins {
        authored.entry(&pin.author).or_default().push(pin);
    }
    let mut groups = HashMap::<_, GroupPins>::new();
    for (term, address) in locations {
        let label = model.terms[&term].label.as_str();
        for pin in authored.get(label).into_iter().flatten() {
            let owner = join(address, &pin.owner);
            let target = join(&owner, &pin.target);
            let group = groups.entry(owner).or_default();
            ensure!(
                group
                    .insert(target.clone(), pin.slot)
                    .is_none_or(|previous| previous == pin.slot),
                "conflicting saved RT_SIBLING_ORDER assignments on {target}"
            );
        }
    }
    Ok(groups)
}

/// The saved rank order for one complete sibling group, from its ancestor term classes.
/// Without authored pins for this group, its stored order already supplies the result.
pub fn saved_children_order<'a>(
    model: &Model,
    ancestors: &[(TermKey, String)],
    parent: &str,
    children: usize,
    path_of: impl Fn(usize) -> &'a str,
) -> Result<Option<Vec<usize>>> {
    let groups = at_locations(
        model,
        ancestors.iter().map(|(term, path)| (*term, path.as_str())),
    )?;
    let Some(pins) = groups.get(parent) else {
        return Ok(None);
    };
    ensure!(
        children > 0,
        "saved RT_SIBLING_ORDER target is not a modeled hierarchy node"
    );
    let mut ordered: Vec<_> = (0..children).collect();
    rank(&mut ordered, pins, path_of)?;
    Ok(Some(ordered))
}

/// Use the stored sequence as the stable order for the unpinned nodes.
pub(crate) fn rank<'a>(
    group: &mut [usize],
    pins: &GroupPins,
    path_of: impl Fn(usize) -> &'a str,
) -> Result<()> {
    if group.is_empty() {
        // A consumer may omit this owner's entire hierarchy table from a slice.
        return Ok(());
    }
    let mut pinned = vec![None; group.len()];
    let mut remaining = Vec::new();
    let mut seen = 0;
    for &item in group.iter() {
        let path = path_of(item);
        let Some(&slot) = pins.get(path) else {
            remaining.push(item);
            continue;
        };
        let position = pinned.get_mut(slot as usize).with_context(|| {
            format!("saved RT_SIBLING_ORDER on {path} outside exact sibling population")
        })?;
        ensure!(
            position.replace(item).is_none(),
            "saved RT_SIBLING_ORDER duplicate pin under the same parent on {path}"
        );
        seen += 1;
    }
    ensure!(
        seen == pins.len(),
        "saved RT_SIBLING_ORDER target is not a modeled hierarchy node"
    );
    let mut remaining = remaining.into_iter();
    for (item, pin) in group.iter_mut().zip(pinned) {
        *item = pin.unwrap_or_else(|| remaining.next().expect("one item per sibling slot"));
    }
    Ok(())
}
