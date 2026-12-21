//! Exact authored device choices projected onto disjoint ranges of placements.
use super::{assess_bindings, is_device_choice, DevicePreferenceAssessment};
use crate::build::{
    constraints::{cell_index, render_chain_in, resolve_through, term_in, Whole},
    placement_runs::{self as runs, Context as Region},
    scoped::ScopedSets,
    set_nodes::{saved_cell_inventory, SetArena},
    wiring::Structure,
    BuildCx,
};
use crate::constraint_blocks::{merge_placed_obligations, placed_obligation};
use anyhow::{ensure, Context, Result};
use fabric_model::normalized::{Model, TermKey};
use fabric_verilog::{
    constraints::{
        ClauseTarget, ConstraintObligation, ConstraintSet, Evaluated, ObjectKind, ScopedClause,
        SetRef,
    },
    specification::{ComponentKind, SpecificationRegistry},
};
use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap},
    sync::Arc,
};
#[derive(Clone, Copy)]
enum Rule {
    Root(usize),
    Selected { index: usize, depth: usize },
    Scoped { index: usize, depth: usize },
}

#[derive(Clone)]
struct Class {
    region: Region,
    rules: Vec<Rule>,
}

// Partition the new rule and existing regions together. Only equal-depth paths
// through the same sequence of term definitions can overlap.
fn overlay(classes: &mut Vec<Class>, region: Region, rule: Rule) {
    let mut uncovered = vec![region.clone()];
    let mut next = Vec::new();
    for class in std::mem::take(classes) {
        let Some(common) = runs::intersect(&class.region, &region) else {
            next.push(class);
            continue;
        };
        for rest in runs::subtract(&class.region, &common) {
            next.push(Class {
                region: rest,
                rules: class.rules.clone(),
            });
        }
        uncovered = uncovered
            .into_iter()
            .flat_map(|part| runs::subtract(&part, &common))
            .collect();
        let mut rules = class.rules;
        rules.push(rule);
        next.push(Class {
            region: common,
            rules,
        });
    }
    next.extend(uncovered.into_iter().map(|region| Class {
        region,
        rules: vec![rule],
    }));
    *classes = next;
}

fn clauses_at(
    shape: &dyn Structure,
    root: &ConstraintSet,
    blocks: &[(TermKey, ScopedClause)],
    rules: &[Rule],
    chain: &crate::build::Chain,
) -> Result<Vec<ConstraintObligation>> {
    let mut direct = Vec::new();
    let mut placed = Vec::new();
    for rule in rules {
        match *rule {
            Rule::Root(i) => direct.push(root.obligations[i].clone()),
            Rule::Selected { index, depth } => {
                if depth == 0 {
                    let mut clause = blocks[index].1.clone();
                    clause.target = ClauseTarget::Name(render_chain_in(shape, chain));
                    direct.push(clause.as_obligation()?);
                } else {
                    let mut clause = blocks[index].1.clone();
                    clause.target = ClauseTarget::Name(render_chain_in(shape, &chain[depth..]));
                    placed.push(placed_obligation(
                        &clause,
                        &render_chain_in(shape, &chain[..depth]),
                    )?);
                }
            }
            Rule::Scoped { index, depth } => placed.push(placed_obligation(
                &blocks[index].1,
                &render_chain_in(shape, &chain[..depth]),
            )?),
        }
    }
    if rules
        .iter()
        .any(|rule| matches!(rule, Rule::Selected { depth: 0, .. }))
    {
        // A literal root target and one or more root sets can restate one
        // assignment. Keep its original clause and all author occurrences.
        direct.sort_by_key(|clause| clause.origins.iter().min().cloned());
        let mut merged = BTreeMap::<_, ConstraintObligation>::new();
        for clause in direct {
            match merged.entry(clause.property) {
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(clause);
                }
                std::collections::btree_map::Entry::Occupied(mut entry) => {
                    let prior = entry.get_mut();
                    if prior.value != clause.value {
                        return Err(crate::constraint_blocks::conflict(root, prior, &clause));
                    }
                    prior.origins.extend(clause.origins);
                    prior.origins.sort();
                    prior.origins.dedup();
                }
            }
        }
        direct = merged.into_values().collect();
    }
    merge_placed_obligations(root, direct, placed)
}

pub(crate) struct Fold {
    templates: Vec<(Region, DevicePreferenceAssessment)>,
}

impl Fold {
    pub(crate) fn into_classes(self) -> Vec<super::DevicePreferenceClass> {
        self.templates
            .into_iter()
            .map(|(region, assessment)| super::DevicePreferenceClass {
                placement: region
                    .into_iter()
                    .map(|hop| (hop.parent.0, hop.run.start, hop.run.end))
                    .collect(),
                assessment,
            })
            .collect()
    }

    // Absolute names belong in the requested public inspection, once per target.
    pub(crate) fn assessments(&self, shape: &dyn Structure) -> Vec<DevicePreferenceAssessment> {
        let mut out = Vec::new();
        for (region, assessment) in &self.templates {
            for ordinal in 0..runs::count(region) {
                out.push(DevicePreferenceAssessment {
                    device: render_chain_in(shape, &runs::chain_at(region, ordinal)),
                    ..assessment.clone()
                });
            }
        }
        out.sort_by(|a, b| (&a.device, &a.specification).cmp(&(&b.device, &b.specification)));
        out
    }

    pub(crate) fn ranks(&self, shape: &dyn Structure) -> Result<Vec<u64>> {
        if self.templates.is_empty() {
            return Ok(vec![]);
        }
        let first = self.templates[0].1.rank;
        if self.templates.iter().all(|(_, a)| a.rank == first) {
            let count = self
                .templates
                .iter()
                .try_fold(0usize, |total, (r, _)| {
                    total.checked_add(usize::try_from(runs::count(r)).ok()?)
                })
                .context("device rank vector exceeds the address space")?;
            return Ok(vec![first; count]);
        }
        let ids = (0..self.templates.len()).collect::<Vec<_>>();
        let mut memo = HashMap::new();
        Ok(self
            .children(shape, shape.root(), 0, &ids, &mut memo)
            .to_vec())
    }

    // Group all equal descendant selections by their relative positions. Generated
    // cells sort by their public path bytes. A device and its descendants have
    // separate sort keys so e.g. "a-b" precedes "a/child".
    fn children(
        &self,
        shape: &dyn Structure,
        term: TermKey,
        depth: usize,
        ids: &[usize],
        memo: &mut HashMap<(usize, TermKey, Vec<usize>), Arc<[u64]>>,
    ) -> Arc<[u64]> {
        let key = (depth, term, ids.to_vec());
        if let Some(found) = memo.get(&key) {
            return found.clone();
        }
        let mut cells = BTreeMap::new();
        for &id in ids {
            let step = &self.templates[id].0[depth];
            debug_assert_eq!(step.parent, term);
            for slot in step.run.start..step.run.end {
                let entry = cells
                    .entry(slot)
                    .or_insert_with(|| (Vec::new(), Vec::new()));
                if depth + 1 == self.templates[id].0.len() {
                    entry.0.push(self.templates[id].1.rank);
                } else {
                    entry.1.push(id);
                }
            }
        }
        let mut parts = Vec::new();
        for (slot, (own, below)) in cells {
            let slot = crate::build::LocalCell(slot);
            let name = shape.render_cell(term, slot);
            if !own.is_empty() {
                parts.push((name.clone(), Arc::<[u64]>::from(own)));
            }
            if !below.is_empty() {
                parts.push((
                    format!("{name}/"),
                    self.children(shape, shape.child(term, slot), depth + 1, &below, memo),
                ));
            }
        }
        parts.sort_by(|a, b| a.0.cmp(&b.0));
        let mut ordered = Vec::new();
        for (_, r) in parts {
            ordered.extend_from_slice(&r);
        }
        let ordered: Arc<[u64]> = ordered.into();
        memo.insert(key, ordered.clone());
        ordered
    }
}

type SelectorRegions = Vec<(TermKey, Region)>;

/// Translate the selector DAG into the existing disjoint placement ranges.
/// Equal suffix nodes share one projection, and consecutive selected child
/// cells contribute a single axis in each resulting range.
fn selector_regions(arena: &SetArena, digest: &str) -> Arc<SelectorRegions> {
    fn at<'a>(
        arena: &'a SetArena,
        digest: &'a str,
        memo: &mut HashMap<&'a str, Arc<SelectorRegions>>,
    ) -> Arc<SelectorRegions> {
        if let Some(found) = memo.get(digest) {
            return Arc::clone(found);
        }
        let node = arena.node(digest);
        let mut children = BTreeMap::<&str, Vec<u32>>::new();
        for (cell, below) in &node.edges {
            children.entry(below).or_default().push(cell.0);
        }
        let mut regions = Vec::new();
        if node.own {
            regions.push((node.term, Region::new()));
        }
        for (below, cells) in children {
            let suffixes = at(arena, below, memo);
            for run in runs::runs_of(cells) {
                for (target, suffix) in suffixes.iter() {
                    let mut region = Vec::with_capacity(1 + suffix.len());
                    region.push(runs::Hop {
                        parent: node.term,
                        run,
                    });
                    region.extend_from_slice(suffix);
                    regions.push((*target, region));
                }
            }
        }
        let regions = Arc::new(regions);
        memo.insert(digest, Arc::clone(&regions));
        regions
    }
    at(arena, digest, &mut HashMap::new())
}

pub(crate) fn fold_source(cx: &BuildCx<'_>, constraints: &Evaluated) -> Result<Option<Fold>> {
    let (from, blocks): (Vec<_>, Vec<_>) = constraints
        .scoped
        .iter()
        .enumerate()
        .filter(|(_, entry)| is_device_choice(entry.obligation.property))
        .map(|(index, entry)| (index, (TermKey(entry.term), entry.obligation.clone())))
        .unzip();
    fold(
        cx,
        &constraints.root,
        &blocks,
        Some(cx.registry()),
        |index, _| {
            let sets = cx.get::<ScopedSets>(Whole)?;
            let set = sets
                .clauses
                .get(from[index])
                .and_then(|set| set.target.as_ref())
                .context("device selector lacks its authenticated source membership")?;
            let arena = sets.arena();
            Ok(selector_regions(&arena, &set.digest))
        },
        |term| {
            use crate::build::parts::Bound;
            Ok(cx
                .get::<Bound>(term)?
                .as_ref()
                .as_ref()
                .map(|bound| (bound.specification.kind, bound.specification.id.clone())))
        },
    )
}

pub(crate) fn fold_saved(
    model: &Model,
    root: &ConstraintSet,
    blocks: &[(TermKey, ScopedClause)],
    binding: impl FnMut(TermKey) -> Result<Option<(ComponentKind, String)>>,
) -> Result<Option<Fold>> {
    let mut inventory = None;
    let mut arena = SetArena::new();
    fold(
        model,
        root,
        blocks,
        None,
        |_, selector| {
            ensure!(
                !selector.digest.is_empty(),
                "saved device selector lacks its membership digest"
            );
            if inventory.is_none() {
                inventory = Some(saved_cell_inventory(model)?);
            }
            let (blocks, slots) = inventory
                .as_ref()
                .context("saved device selector lacks its cells")?;
            let set = arena
                .add_ref(blocks, selector, 0, slots)?
                .context("saved device selector has no members")?;
            ensure!(
                arena.count(&set.digest) > 1,
                "saved device selector does not have multiple members"
            );
            Ok(selector_regions(&arena, &set.digest))
        },
        binding,
    )
}

fn fold(
    shape: &dyn Structure,
    root: &ConstraintSet,
    blocks: &[(TermKey, ScopedClause)],
    registry: Option<&SpecificationRegistry>,
    mut select: impl FnMut(usize, &SetRef) -> Result<Arc<SelectorRegions>>,
    mut binding: impl FnMut(TermKey) -> Result<Option<(ComponentKind, String)>>,
) -> Result<Option<Fold>> {
    let mut groups: BTreeMap<TermKey, Vec<Class>> = BTreeMap::new();
    let mut indexes = HashMap::new();
    let mut resolve = |term, target: &str| {
        resolve_through(shape, term, target, &mut |t| {
            Ok(indexes
                .entry(t)
                .or_insert_with(|| Arc::new(cell_index(shape, t)))
                .clone())
        })
    };
    for (i, c) in root
        .obligations
        .iter()
        .enumerate()
        .filter(|(_, c)| is_device_choice(c.property))
    {
        ensure!(
            c.kind == ObjectKind::Cell,
            "device choice requires an exact cell"
        );
        let Some(r) = resolve(shape.root(), &c.target)?.filter(|r| r.tail.is_empty()) else {
            return Ok(None);
        };
        let term = term_in(shape, &r.chain);
        overlay(
            groups.entry(term).or_default(),
            r.chain
                .into_iter()
                .map(|(t, c)| runs::hop_of(t, c))
                .collect(),
            Rule::Root(i),
        );
    }
    let mut owners = BTreeMap::new();
    let mut selectors = BTreeMap::new();
    for (index, (owner, c)) in blocks.iter().enumerate() {
        ensure!(
            c.kind == ObjectKind::Cell,
            "device choice requires an exact cell"
        );
        let target = match &c.target {
            ClauseTarget::Name(target) => target,
            ClauseTarget::Set(selector) => {
                ensure!(
                    selector.scope == owner.0 && selector.kind == ObjectKind::Cell,
                    "device selector has another declaring scope"
                );
                let selected = match selectors.entry(selector) {
                    std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        entry.insert(select(index, selector)?)
                    }
                };
                if *owner == shape.root() {
                    for (term, region) in selected.iter() {
                        overlay(
                            groups.entry(*term).or_default(),
                            region.clone(),
                            Rule::Selected { index, depth: 0 },
                        );
                    }
                } else {
                    for prefix in owners
                        .entry(*owner)
                        .or_insert_with(|| runs::contexts_of(shape, *owner))
                        .iter()
                    {
                        for (term, suffix) in selected.iter() {
                            let mut region = prefix.clone();
                            region.extend_from_slice(suffix);
                            overlay(
                                groups.entry(*term).or_default(),
                                region,
                                Rule::Selected {
                                    index,
                                    depth: prefix.len(),
                                },
                            );
                        }
                    }
                }
                continue;
            }
        };
        let Some(r) = resolve(*owner, target)?.filter(|r| r.tail.is_empty()) else {
            return Ok(None);
        };
        let term = term_in(shape, &r.chain);
        let suffix: Vec<_> = r
            .chain
            .into_iter()
            .map(|(t, c)| runs::hop_of(t, c))
            .collect();
        for prefix in owners
            .entry(*owner)
            .or_insert_with(|| runs::contexts_of(shape, *owner))
            .iter()
        {
            let mut region = prefix.clone();
            region.extend_from_slice(&suffix);
            overlay(
                groups.entry(term).or_default(),
                region,
                Rule::Scoped {
                    index,
                    depth: prefix.len(),
                },
            );
        }
    }
    let mut sets = root.clone();
    sets.obligations.clear();
    let mut bindings = BTreeMap::new();
    let mut regions = BTreeMap::new();
    for (term, classes) in groups {
        let bound = binding(term)?;
        for class in classes {
            let first = runs::min_text_chain(shape, &class.region, '\0');
            let name = render_chain_in(shape, &first);
            sets.obligations
                .extend(clauses_at(shape, root, blocks, &class.rules, &first)?);
            if let Some(bound) = &bound {
                bindings.insert(name.clone(), bound.clone());
            }
            regions.insert(name, class.region);
        }
    }
    sets.obligations
        .sort_by(|a, b| (&a.target, a.kind, a.property).cmp(&(&b.target, b.kind, b.property)));
    let representatives = assess_bindings(&sets, registry, |p| {
        Ok(bindings
            .get(p)
            .map(|(k, id)| (*k, Cow::Borrowed(id.as_str()))))
    })?;
    let mut templates = vec![];
    for assessment in representatives {
        let region = regions
            .get(&assessment.device)
            .context("ranked device has no placement class")?
            .clone();
        templates.push((region, assessment));
    }
    Ok(Some(Fold { templates }))
}
