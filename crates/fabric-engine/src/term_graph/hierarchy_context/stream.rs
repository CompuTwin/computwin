//! Stream the native hierarchy document using the saved per-term hierarchy rows.
use super::has_projected_local_id;
use crate::build::scoped::hierarchy_clauses;
use crate::model_store::StoredModel;
use crate::verilog_placement::HierarchyContextFormat;
use anyhow::{ensure, Context, Result};
use fabric_model::normalized::{absolutize_str, Model, Table, TermKey, REL};
use fabric_model::schema::NodeKind;
use fabric_verilog::hierarchy::{HierarchyOrderDecision, HierarchyOrderProvenance};
use fabric_verilog::identity::{cell_segments, elaborated_local_name, PathSegment};
use serde::ser::{SerializeMap, SerializeSeq, SerializeStruct};
use serde::{Serialize, Serializer};
use std::collections::{BTreeMap, BTreeSet};

/// Prepare the unpinned hierarchy and validate every placed recipe before the CLI writes JSON.
/// Authored selectors with clause provenance use the existing general reader.
pub fn prepare_hierarchy_context(stored: &StoredModel) -> Result<Option<impl Serialize + '_>> {
    let model = &stored.model;
    if stored.producer.contains_key("hierarchy_context")
        || !model.present.contains(&Table::GraphHierarchy)
        || model.placement_counts.is_empty()
        || !model.placements.is_empty()
        || model
            .root_facts
            .contains_key(crate::build::rack_hierarchy::FACT)
        || model
            .root_facts
            .contains_key(crate::build::hierarchy_order::FACT)
    {
        return Ok(None);
    }
    let completed_empty = stored
        .graph
        .term_fact(i64::from(model.root.0), hierarchy_clauses::FACT)
        == Some("[]");
    if completed_empty {
        hierarchy_clauses::placed(stored)?;
    } else if hierarchy_clauses::has_receipt(stored)
        || hierarchy_clauses::has_captured_clauses(stored)
    {
        return Ok(None);
    }
    if model.context_overrides.iter().any(|change| {
        matches!(
            change.table,
            Table::GraphHierarchy | Table::PlacementFrames | Table::DeviceRackPlacements
        )
    }) || model
        .rows
        .keys()
        .any(|key| relevant(key.table) && model.terms[&key.term].variant_of.is_some())
        || model.rows.keys().any(|key| {
            matches!(
                key.table,
                Table::PlacementFrames | Table::DeviceRackPlacements
            ) && key.key == REL.to_string()
        })
    {
        return Ok(None);
    }
    Plan::prepare(model, completed_empty).map(Some)
}

fn relevant(table: Table) -> bool {
    matches!(
        table,
        Table::GraphHierarchy | Table::PlacementFrames | Table::DeviceRackPlacements
    )
}

#[derive(Default)]
struct Recipe {
    children: BTreeMap<u32, Self>,
    scope: Option<Scope>,
    frame: bool,
    equipment: bool,
}

impl Recipe {
    fn target(&mut self, chain: &[u32]) -> &mut Self {
        chain
            .iter()
            .fold(self, |here, &cell| here.children.entry(cell).or_default())
    }
}

struct Scope {
    kind: NodeKind,
    rank: HierarchyOrderDecision,
}

struct Cell<'m> {
    raw: &'m str,
    child: TermKey,
    local_id: String,
    segments: Vec<PathSegment>,
}

#[derive(Clone, Copy)]
struct Step {
    child: u32,
    descend: bool,
}

struct Class<'m> {
    cells: Vec<Cell<'m>>,
    in_source_order: Vec<Step>,
    in_key_order: Vec<Step>,
    recipe: Recipe,
    owns_group: bool,
    subtree_has_records: bool,
}

impl<'m> Class<'m> {
    fn read(
        model: &'m Model,
        term: TermKey,
        recipe: Recipe,
        owns_group: bool,
        subtree_has_records: bool,
    ) -> Result<Self> {
        let cells: Vec<_> = model
            .cells_of(term)
            .iter()
            .map(|cell| {
                let segments = cell_segments(&cell.name)?;
                let local_id =
                    elaborated_local_name(&segments).context("saved cell has no local identity")?;
                Ok(Cell {
                    raw: &cell.name,
                    child: cell.child,
                    local_id,
                    segments,
                })
            })
            .collect::<Result<_>>()?;
        let mut indices: Vec<_> = (0..u32::try_from(cells.len())?).collect();
        indices.sort_by(|&left, &right| {
            cells[left as usize]
                .local_id
                .cmp(&cells[right as usize].local_id)
        });
        ensure!(
            indices
                .windows(2)
                .all(|pair| cells[pair[0] as usize].local_id != cells[pair[1] as usize].local_id),
            "duplicate source cell names in term {}",
            term.0
        );
        let in_source_order: Vec<_> = indices
            .into_iter()
            .flat_map(|child| {
                [
                    Step {
                        child,
                        descend: false,
                    },
                    Step {
                        child,
                        descend: true,
                    },
                ]
            })
            .collect();
        // A cell's key and the prefix of its subtree can have different lexical positions
        // relative to a neighboring cell. Split their visits so maps retain String key order.
        let mut in_key_order = in_source_order.clone();
        in_key_order.sort_by_cached_key(|step| {
            let raw = cells[step.child as usize].raw;
            if step.descend {
                format!("{raw}/")
            } else {
                raw.to_owned()
            }
        });
        Ok(Self {
            cells,
            in_source_order,
            in_key_order,
            recipe,
            owns_group,
            subtree_has_records,
        })
    }
}

struct Plan<'m> {
    root: TermKey,
    classes: BTreeMap<TermKey, Class<'m>>,
}

impl<'m> Plan<'m> {
    fn prepare(model: &'m Model, completed_empty: bool) -> Result<Self> {
        let mut recipes = BTreeMap::<TermKey, Recipe>::new();
        let mut groups = BTreeMap::<TermKey, Vec<(Vec<PathSegment>, Vec<u32>, NodeKind)>>::new();
        let mut owner_paths = BTreeMap::new();
        let mut expected_scopes = 0u128;
        let mut expected_equipment = 0u128;
        for (key, value) in model.rows.iter().filter(|(key, _)| relevant(key.table)) {
            let weight = model
                .placement_counts
                .get(&key.term)
                .copied()
                .unwrap_or_default();
            if weight == 0 {
                continue;
            }
            let (owner, owner_chain) = match owner_paths.entry(key.term) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    let owner = model
                        .family_path_at(key.term, 0)?
                        .context("saved hierarchy class has no placement")?;
                    let chain = model
                        .chain_of_path(&owner)
                        .context("invalid saved hierarchy owner")?;
                    entry.insert((owner, chain))
                }
            };
            let target = |path: &str| recipe_target(model, key.term, owner, owner_chain, path);
            match key.table {
                Table::GraphHierarchy => {
                    let node = super::hierarchy_node(value)?;
                    ensure!(node.kind != NodeKind::Row || completed_empty,
                         "This seal has physical rows without the authored RT_ROW target identities.");
                    let root = key.term == model.root;
                    let relative = REL.to_string();
                    ensure!(
                        node.parent_path.as_deref() == (!root).then_some(relative.as_str()),
                        "invalid saved hierarchy parent for {}",
                        absolutize_str(&node.path, owner)
                    );
                    let (chain, typed) = target(&node.path)?;
                    let local_id =
                        elaborated_local_name(&typed).context("empty hierarchy identity")?;
                    ensure!(
                        has_projected_local_id(model, key.term, &node)?
                            || local_id == node.local_id,
                        "saved hierarchy local identity differs at {}",
                        absolutize_str(&node.path, owner)
                    );
                    groups
                        .entry(key.term)
                        .or_default()
                        .push((typed, chain, node.kind));
                    expected_scopes = expected_scopes
                        .checked_add(weight)
                        .context("saved hierarchy census overflow")?;
                }
                Table::PlacementFrames => {
                    let (chain, _) = target(&key.key)?;
                    recipes.entry(key.term).or_default().target(&chain).frame = true;
                }
                Table::DeviceRackPlacements => {
                    let (chain, _) = target(&key.key)?;
                    recipes
                        .entry(key.term)
                        .or_default()
                        .target(&chain)
                        .equipment = true;
                    expected_equipment = expected_equipment
                        .checked_add(weight)
                        .context("saved rack-unit census overflow")?;
                }
                _ => unreachable!("only hierarchy recipe tables are in this scan"),
            }
        }
        let owners: BTreeSet<_> = groups.keys().copied().collect();
        for (term, mut group) in groups {
            group.sort_by(|left, right| left.0.cmp(&right.0));
            for (index, (_, chain, kind)) in group.into_iter().enumerate() {
                let row = recipes.entry(term).or_default().target(&chain);
                ensure!(
                    row.scope.is_none(),
                    "duplicate saved hierarchy target in term {}",
                    term.0
                );
                row.scope = Some(Scope {
                    kind,
                    rank: HierarchyOrderDecision {
                        sibling_order: u32::try_from(index)?,
                        provenance: HierarchyOrderProvenance::Selected {},
                    },
                });
            }
        }
        let mut needed = BTreeMap::new();
        needed_below(
            model,
            model.root,
            &recipes,
            &mut BTreeSet::new(),
            &mut needed,
        )?;
        // Every term can also be visited on a recipe from an enclosing owner, even when
        // it holds no hierarchy recipes itself.
        let mut classes = BTreeMap::new();
        for (term, has_records) in needed {
            classes.insert(
                term,
                Class::read(
                    model,
                    term,
                    recipes.remove(&term).unwrap_or_default(),
                    owners.contains(&term),
                    has_records,
                )?,
            );
        }
        let plan = Self {
            root: model.root,
            classes,
        };
        plan.check_placements(expected_scopes, expected_equipment)?;
        Ok(plan)
    }

    fn check_placements(&self, expected_scopes: u128, expected_equipment: u128) -> Result<()> {
        let mut scopes = 0u128;
        let mut equipment = 0u128;
        self.visit(false, |place| {
            let count = place.recipes.iter().filter(|r| r.scope.is_some()).count();
            ensure!(count <= 1, "duplicate saved hierarchy target {}", place.path);
            ensure!(!place.owns_group || count == 1, "saved hierarchy owner is not a modeled scope at {}", place.path);
            let rack_units = place.recipes.iter().filter(|r| r.equipment).count();
            ensure!(rack_units == 0 || (rack_units == 1 && count == 1),
                "This seal has supplemental rack-unit placements without complete authored target identities at {}", place.path);
            scopes += count as u128;
            equipment += rack_units as u128;
            Ok(())
        })?;
        ensure!(
            scopes == expected_scopes && equipment == expected_equipment,
            "saved hierarchy placement census differs"
        );
        Ok(())
    }

    fn visit<E>(
        &self,
        key_order: bool,
        mut visit: impl FnMut(Place<'_>) -> Result<(), E>,
    ) -> Result<(), E> {
        let mut cursor = Cursor {
            path: String::new(),
            segments: Vec::new(),
            key_order,
        };
        self.below(self.root, &[], &mut cursor, &mut visit)
    }

    fn below<'p, E>(
        &'p self,
        term: TermKey,
        active: &[&'p Recipe],
        cursor: &mut Cursor<'p>,
        visit: &mut impl FnMut(Place<'_>) -> Result<(), E>,
    ) -> Result<(), E> {
        let class = &self.classes[&term];
        let order = if cursor.key_order {
            &class.in_key_order
        } else {
            &class.in_source_order
        };
        let mut selected = Vec::new();
        for step in order {
            let cell = &class.cells[step.child as usize];
            selected.clear();
            selected.extend(
                active
                    .iter()
                    .filter_map(|path| path.children.get(&step.child))
                    .chain(class.recipe.children.get(&step.child)),
            );
            let child_class = &self.classes[&cell.child];
            let relevant = if step.descend {
                child_class.subtree_has_records
                    || selected.iter().any(|recipe| !recipe.children.is_empty())
            } else {
                !selected.is_empty() || child_class.owns_group
            };
            if !relevant {
                continue;
            }
            let old_path = cursor.path.len();
            let old_segments = cursor.segments.len();
            if old_path != 0 {
                cursor.path.push('/');
            }
            cursor.path.push_str(cell.raw);
            cursor.segments.extend(cell.segments.iter());
            if step.descend {
                self.below(cell.child, &selected, cursor, visit)?;
            } else {
                visit(Place {
                    path: &cursor.path,
                    segments: &cursor.segments,
                    local_id: &cell.local_id,
                    recipes: &selected,
                    owns_group: child_class.owns_group,
                })?;
            }
            cursor.path.truncate(old_path);
            cursor.segments.truncate(old_segments);
        }
        Ok(())
    }
}

fn needed_below(
    model: &Model,
    term: TermKey,
    recipes: &BTreeMap<TermKey, Recipe>,
    active: &mut BTreeSet<TermKey>,
    known: &mut BTreeMap<TermKey, bool>,
) -> Result<bool> {
    if let Some(&needed) = known.get(&term) {
        return Ok(needed);
    }
    ensure!(
        active.insert(term),
        "cycle in saved hierarchy at term {}",
        term.0
    );
    let mut needed = recipes.contains_key(&term);
    for cell in model.cells_of(term) {
        needed |= needed_below(model, cell.child, recipes, active, known)?;
    }
    active.remove(&term);
    known.insert(term, needed);
    Ok(needed)
}

fn recipe_target(
    model: &Model,
    term: TermKey,
    owner: &str,
    owner_chain: &[u32],
    path: &str,
) -> Result<(Vec<u32>, Vec<PathSegment>)> {
    let absolute = absolutize_str(path, owner);
    let target = model
        .chain_of_path(&absolute)
        .with_context(|| format!("saved hierarchy target has no cell identity: {absolute}"))?;
    ensure!(
        model.chain_path(&target)? == absolute,
        "invalid saved hierarchy cell path {absolute}"
    );
    let below = target
        .strip_prefix(owner_chain)
        .filter(|tail| !tail.is_empty())
        .context("saved hierarchy row is outside its owner")?;
    let mut parent = term;
    let mut typed = Vec::new();
    for &index in below {
        let cell = &model.cells_of(parent)[index as usize];
        typed.extend(cell_segments(&cell.name)?);
        parent = cell.child;
    }
    Ok((below.to_vec(), typed))
}

struct Cursor<'p> {
    path: String,
    segments: Vec<&'p PathSegment>,
    key_order: bool,
}

struct Place<'p> {
    path: &'p str,
    segments: &'p [&'p PathSegment],
    local_id: &'p str,
    recipes: &'p [&'p Recipe],
    owns_group: bool,
}

impl Place<'_> {
    fn scope(&self) -> Option<&Scope> {
        self.recipes.iter().find_map(|recipe| recipe.scope.as_ref())
    }
}

impl Serialize for Plan<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut context = serializer.serialize_struct("HierarchyContext", 5)?;
        context.serialize_field("format", &HierarchyContextFormat::V1)?;
        context.serialize_field("hierarchy", &Entries(self, true))?;
        context.serialize_field("modeled_scopes", &Scopes(self))?;
        context.serialize_field("row_scopes", &BTreeMap::<String, String>::new())?;
        context.serialize_field("sibling_order", &Entries(self, false))?;
        context.end()
    }
}

struct Scopes<'a, 'm>(&'a Plan<'m>);

#[derive(Serialize)]
struct Modeled<'a> {
    local_id: &'a str,
    path: &'a [&'a PathSegment],
}

impl Serialize for Scopes<'_, '_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut sequence = serializer.serialize_seq(None)?;
        self.0.visit(false, |place| {
            if place.scope().is_some() {
                sequence.serialize_element(&Modeled {
                    local_id: place.local_id,
                    path: place.segments,
                })?;
            }
            Ok(())
        })?;
        sequence.end()
    }
}

struct Entries<'a, 'm>(&'a Plan<'m>, bool);

impl Serialize for Entries<'_, '_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        self.0.visit(true, |place| {
            if let Some(scope) = place.scope() {
                if !self.1 {
                    map.serialize_entry(place.path, &scope.rank)?;
                } else if scope.kind == NodeKind::Rack
                    && place.recipes.iter().any(|recipe| recipe.frame)
                {
                    map.serialize_entry(place.path, place.segments)?;
                }
            }
            Ok(())
        })?;
        map.end()
    }
}
