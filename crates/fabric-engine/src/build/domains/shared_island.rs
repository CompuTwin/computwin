//! One physical component for each copy of a shared domain island.
use super::{domain_classes, member_order, merge_boxes, render_chain_in, KeyForm, RunContext};
use crate::{
    build::placement_runs as runs,
    term_graph::{
        connectivity::{Counts, Engine, LocalGraph, KIND_ENDPOINT, KIND_SWITCH, KIND_VERTEX},
        local_graph::{LocalGraphs, TermRows, TierRole, VClass},
        physical_cuts::{self, Cuts},
    },
};
use anyhow::{Context, Result};
use fabric_analysis::check_summary::{PartitionShort, PartitionSummary};
use fabric_model::normalized::{join, Model, Table, TermKey};
use fabric_verilog::identity::{cell_segments, elaborated_local_name};
use std::collections::{BTreeMap, BTreeSet};

struct Class {
    id: u32,
    declaring: TermKey,
    context: RunContext,
    form: KeyForm,
    first_member: String,
    domains: u128,
    endpoints: u128,
}

struct Island {
    owner: TermKey,
    copies: u128,
    prefix: RunContext,
    vertices: u128,
    classes: Vec<Class>,
    components: Vec<Component>,
}

struct Component {
    vertices: u128,
    classes: Vec<usize>,
    tier: usize,
    first_switch: Vec<String>,
    first_slot: u32,
}

impl Component {
    fn members_in(&self, island: &Island, counts: &Counts) -> bool {
        self.classes.iter().all(|&id| {
            let class = &island.classes[id];
            counts.get(&(KIND_ENDPOINT, class.id)) == Some(&class.endpoints)
        })
    }
}

/// The exact population and first witnesses of physically separate repeated components.
pub struct SharedIsland {
    groups: Vec<Island>,
}

impl SharedIsland {
    /// Repeated owners cover the root graph without external connectivity.
    /// Give every declaring class its complete physical component.
    pub fn prove(model: &Model, graph: &LocalGraphs) -> Result<Option<Self>> {
        if !model.variant_contexts.is_empty()
            || !model.context_overrides.is_empty()
            || !model.placement_overrides.is_empty()
            || model.rows.keys().any(|row| {
                matches!(
                    row.table,
                    Table::TopoInstances | Table::TopoLogicalLinks | Table::PowerParts
                )
            })
            || !graph.terms[graph.root].ports.is_empty()
        {
            return Ok(None);
        }
        let definitions = domain_classes(model, model)?;
        if definitions.is_empty()
            || definitions
                .iter()
                .any(|(_, _, _, _, _, form)| !matches!(form, KeyForm::Named { prefix: None, .. }))
        {
            return Ok(None);
        }

        // A repeated ancestor with no physical boundary isolates every copy.
        // Its occurrence count establishes that all copies of that term use
        // this prefix, so two distinct owner groups cannot share a placement.
        let mut families: BTreeMap<TermKey, (RunContext, u128, Vec<Class>)> = BTreeMap::new();
        let mut placements = BTreeMap::new();
        for (id, (_, declaring, entries, count, context, form)) in
            definitions.into_iter().enumerate()
        {
            let owner = context.iter().enumerate().rev().find_map(|(i, hop)| {
                let prefix = &context[..=i];
                let copies = runs::count(prefix);
                let owner = model
                    .cells_of(hop.parent)
                    .get(hop.run.start as usize)?
                    .child;
                let &term = graph.ids.get(&i64::from(owner.0))?;
                (copies > 1
                    && model.variant_count(owner) == copies
                    && graph.terms[term].ports.is_empty())
                .then_some((owner, copies, prefix))
            });
            let Some((owner, copies, prefix)) = owner else {
                return Ok(None);
            };
            let family = families
                .entry(owner)
                .or_insert_with(|| (prefix.to_vec(), copies, Vec::new()));
            if family.0 != prefix {
                return Ok(None);
            }
            let domains = count / copies;
            if placements_below(model, owner, declaring, &mut placements)? != domains {
                return Ok(None);
            }
            let boxes = merge_boxes(entries);
            let Some(first_member) = boxes
                .iter()
                .map(|(tail, path)| {
                    join(
                        &render_chain_in(model, &runs::natural_first_chain(model, path)),
                        tail,
                    )
                })
                .min_by(|a, b| member_order(a, b))
            else {
                return Ok(None);
            };
            let per_domain = boxes
                .iter()
                .map(|(_, path)| runs::count(path))
                .sum::<u128>();
            let endpoints = domains
                .checked_mul(per_domain)
                .context("island endpoint count overflow")?;
            family.2.push(Class {
                id: u32::try_from(id)?,
                declaring,
                context,
                form,
                first_member,
                domains,
                endpoints,
            });
        }

        let mut tier_order = BTreeMap::new();
        let Some(root_tiers) = switch_tiers(model, graph, model.root, &mut tier_order)? else {
            return Ok(None);
        };
        let mut terms = graph.physical_terms();
        let tiers = graph
            .info
            .iter()
            .map(|info| {
                info.iter()
                    .enumerate()
                    .filter_map(|(vertex, info)| {
                        if info.proxy || info.class != VClass::Switching {
                            return None;
                        }
                        let tier = root_tiers
                            .iter()
                            .position(|tier| Some(*tier) == info.tier)?;
                        Some((vertex as u32, tier))
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        for (term, ranked) in terms.iter_mut().zip(&tiers) {
            term.weights.extend(
                ranked
                    .iter()
                    .map(|&(vertex, tier)| (vertex, KIND_SWITCH, tier as u32 + 1, 1)),
            );
        }
        let mut engine = Engine::default();
        let physical = engine.summarize(&terms, graph.root, &[]);
        let mut groups = Vec::with_capacity(families.len());
        let mut total_vertices = 0u128;
        let mut sizes = BTreeMap::new();
        for (owner, (prefix, copies, classes)) in families {
            let term = graph.ids[&i64::from(owner.0)];
            let local = engine.summarize(&terms, term, &[]);
            let mut island = Island {
                owner,
                prefix,
                copies,
                classes,
                vertices: 0,
                components: Vec::new(),
            };
            let mut covered = BTreeSet::new();
            for (counts, &n) in &local.closed_by_counts {
                let Some(&vertices) = counts.get(&(KIND_VERTEX, 0)) else {
                    continue;
                };
                let mut members = Vec::new();
                for (index, class) in island.classes.iter().enumerate() {
                    if let Some(&actual) = counts.get(&(KIND_ENDPOINT, class.id)) {
                        if actual != class.endpoints || !covered.insert(index) {
                            return Ok(None);
                        }
                        members.push(index);
                    }
                }
                let Some(tier) = (0..root_tiers.len())
                    .find(|tier| counts.contains_key(&(KIND_SWITCH, *tier as u32 + 1)))
                else {
                    return Ok(None);
                };
                if n != 1 || members.is_empty() {
                    return Ok(None);
                }
                let mut component = Component {
                    vertices,
                    classes: members,
                    tier,
                    first_switch: Vec::new(),
                    first_slot: 0,
                };
                let mut search = SwitchSearch {
                    model,
                    graph,
                    terms: &terms,
                    engine: &mut engine,
                    tiers: &tiers,
                    root: term,
                    island: &island,
                    component: &component,
                };
                let Some((first_switch, first_slot)) =
                    search.first_in(owner, &mut Vec::new(), &mut Vec::new())?
                else {
                    return Ok(None);
                };
                component.first_switch = first_switch;
                component.first_slot = first_slot;
                island.components.push(component);
                island.vertices = island
                    .vertices
                    .checked_add(vertices)
                    .context("island vertex count overflow")?;
                *sizes.entry((KIND_VERTEX, 0, vertices)).or_insert(0u128) += copies;
            }
            if covered.len() != island.classes.len() {
                return Ok(None);
            }
            total_vertices = total_vertices
                .checked_add(
                    island
                        .vertices
                        .checked_mul(copies)
                        .context("island vertex count overflow")?,
                )
                .context("island vertex count overflow")?;
            groups.push(island);
        }
        if physical.closed_counts.get(&(KIND_VERTEX, 0)) != Some(&total_vertices)
            || !sizes
                .iter()
                .all(|(size, count)| physical.closed_components.get(size) == Some(count))
            || !groups.iter().any(|island| {
                island.components.iter().any(|component| {
                    component
                        .classes
                        .iter()
                        .map(|&id| island.classes[id].domains)
                        .sum::<u128>()
                        > 1
                })
            })
        {
            return Ok(None);
        }
        Ok(Some(Self { groups }))
    }

    pub fn matches_counts(&self, vertices: u128, endpoints: u128) -> bool {
        self.groups
            .iter()
            .map(|island| island.vertices * island.copies)
            .sum::<u128>()
            == vertices
            && self
                .groups
                .iter()
                .map(|island| {
                    island
                        .classes
                        .iter()
                        .map(|class| class.endpoints)
                        .sum::<u128>()
                        * island.copies
                })
                .sum::<u128>()
                == endpoints
    }

    /// The packet projection is a subgraph of the proved physical islands.
    /// All marked members of each island must remain in one component.
    pub fn packet_connected(&self, graph: &LocalGraphs) -> bool {
        let mut engine = Engine::default();
        self.groups.iter().all(|island| {
            graph
                .ids
                .get(&i64::from(island.owner.0))
                .is_some_and(|&owner| {
                    let local = engine.summarize(&graph.terms, owner, &[]);
                    local.classes.is_empty()
                        && island.components.iter().all(|component| {
                            component.members_in(island, &local.closed_counts)
                                && local.closed_by_counts.iter().any(|(counts, &copies)| {
                                    copies == 1 && component.members_in(island, counts)
                                })
                        })
                })
        })
    }

    /// Each declaring type may publish several placement classes. Keep only
    /// the class marks proved active in this physical owner, while retaining
    /// the original declaring term as the scope of every required pair.
    pub fn cuts(&self, model: &Model, rows: &[TermRows], sample: usize) -> Result<Option<Cuts>> {
        let mut result = Cuts::default();
        let templates = rows
            .iter()
            .map(|row| (row.id, row))
            .collect::<BTreeMap<_, _>>();
        for island in &self.groups {
            let owner = i64::from(island.owner.0);
            let ids = island
                .classes
                .iter()
                .map(|class| class.id)
                .collect::<BTreeSet<_>>();
            let mut seen = BTreeSet::new();
            let mut pending = vec![owner];
            let mut local = Vec::new();
            while let Some(id) = pending.pop() {
                if !seen.insert(id) {
                    continue;
                }
                let Some(row) = templates.get(&id) else {
                    return Ok(None);
                };
                pending.extend(&row.cells);
                let mut row = (**row).clone();
                row.domains
                    .retain(|mark| mark.kind != KIND_ENDPOINT || ids.contains(&mark.domain));
                local.push(row);
            }
            let graph = LocalGraphs::from_owned_rows(local, owner)?;
            if !graph.terms[graph.root].ports.is_empty() {
                return Ok(None);
            }
            let scopes = island
                .classes
                .iter()
                .filter(|class| class.declaring != island.owner)
                .map(|class| (class.id, graph.ids[&i64::from(class.declaring.0)]))
                .collect();
            let Some(cuts) = physical_cuts::scoped_bridge_facts(&graph, sample, true, &scopes)
            else {
                return Ok(None);
            };
            let prefixes = (0..island.copies)
                .map(|copy| render_chain_in(model, &runs::chain_at(&island.prefix, copy)));
            physical_cuts::merge_closed_island_cuts(
                &mut result,
                &cuts,
                island.copies,
                prefixes,
                sample,
            );
        }
        Ok(Some(result))
    }

    /// Only the public short names and their first members are expanded.
    pub fn partitions(&self, model: &Model) -> Result<PartitionSummary> {
        let mut num_components = 0usize;
        let mut declared_domains = 0usize;
        let mut shorts = Vec::new();
        for island in &self.groups {
            let copies = usize::try_from(island.copies)?;
            for component in &island.components {
                let mut names = Vec::new();
                for &id in &component.classes {
                    let class = &island.classes[id];
                    for suffix in 0..class.domains {
                        let path = render_chain_in(model, &runs::chain_at(&class.context, suffix));
                        names.push((class.form.key(&path), id, suffix));
                    }
                }
                num_components = num_components
                    .checked_add(copies)
                    .context("island count overflow")?;
                declared_domains = declared_domains
                    .checked_add(
                        names
                            .len()
                            .checked_mul(copies)
                            .context("island domain count overflow")?,
                    )
                    .context("island domain count overflow")?;
                if names.len() < 2 {
                    continue;
                }
                names.sort_unstable();
                let vertices = u64::try_from(component.vertices)?;
                shorts.try_reserve_exact(copies)?;
                for copy in 0..island.copies {
                    let mut key = runs::chain_at(&island.prefix, copy)
                        .iter()
                        .map(|&(term, cell)| source_name(&model.cells_of(term)[cell.index()].name))
                        .collect::<Result<Vec<_>>>()?;
                    key.extend(component.first_switch.iter().cloned());
                    let domains = names
                        .iter()
                        .map(|(_, id, suffix)| {
                            let class = &island.classes[*id];
                            let instance = copy * class.domains + suffix;
                            let path =
                                render_chain_in(model, &runs::chain_at(&class.context, instance));
                            let key = class.form.key(&path);
                            let name = key.strip_prefix("domain:").unwrap_or(&key).to_owned();
                            (name, join(&path, &class.first_member))
                        })
                        .collect();
                    shorts.push((
                        (component.tier, key, component.first_slot),
                        PartitionShort {
                            domains,
                            vertices,
                            accepted_by_plane_contract: None,
                        },
                    ));
                }
            }
        }
        // GraphIR groups switches by the order of the first occurrence of
        // their tier. Within a tier the first switch follows authored order.
        shorts.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        Ok(PartitionSummary::Shorts {
            num_components,
            declared_domains,
            shorts: shorts.into_iter().map(|(_, short)| short).collect(),
        })
    }
}

struct SwitchSearch<'a> {
    model: &'a Model,
    graph: &'a LocalGraphs,
    terms: &'a [LocalGraph],
    engine: &'a mut Engine,
    tiers: &'a [Vec<(u32, usize)>],
    root: usize,
    island: &'a Island,
    component: &'a Component,
}

impl SwitchSearch<'_> {
    /// Find the first authored switch in a known physical component. A
    /// subtree probe skips repeated descendants that cannot supply a witness.
    fn first_in(
        &mut self,
        key: TermKey,
        path: &mut crate::term_graph::local_graph::Path,
        names: &mut Vec<String>,
    ) -> Result<Option<(Vec<String>, u32)>> {
        let term = self.graph.ids[&i64::from(key.0)];
        for &(vertex, tier) in &self.tiers[term] {
            if tier == self.component.tier {
                let hit =
                    self.engine
                        .probe_components(self.terms, self.root, &[], &[(path, vertex)]);
                if self.component.members_in(self.island, &hit[0]) {
                    return Ok(Some((names.clone(), vertex)));
                }
            }
        }
        let mut children = self
            .model
            .cells_of(key)
            .iter()
            .enumerate()
            .map(|(index, cell)| Ok((source_name(&cell.name)?, index, cell.child)))
            .collect::<Result<Vec<_>>>()?;
        children.sort_unstable();
        for (name, index, child) in children {
            path.push(self.graph.cell_at[term][index]);
            let marked = (KIND_SWITCH, u32::MAX);
            let probe = self.engine.probe_subtree_members(
                self.terms,
                self.root,
                path,
                (KIND_SWITCH, self.component.tier as u32 + 1),
                marked,
            );
            if probe.closed_by_counts.keys().any(|counts| {
                counts.contains_key(&marked) && self.component.members_in(self.island, counts)
            }) {
                names.push(name);
                let result = self.first_in(child, path, names)?;
                if result.is_some() {
                    return Ok(result);
                }
                names.pop();
            }
            path.pop();
        }
        Ok(None)
    }
}

fn source_name(name: &str) -> Result<String> {
    elaborated_local_name(&cell_segments(name)?).context("island placement has no source name")
}

/// First occurrence of each ordinary switch tier in each term template.
/// This is the GraphIR device prefix relevant to a closed component.
fn switch_tiers(
    model: &Model,
    graph: &LocalGraphs,
    key: TermKey,
    memo: &mut BTreeMap<TermKey, Vec<TierRole>>,
) -> Result<Option<Vec<TierRole>>> {
    if let Some(tiers) = memo.get(&key) {
        return Ok(Some(tiers.clone()));
    }
    let Some(&term) = graph.ids.get(&i64::from(key.0)) else {
        return Ok(None);
    };
    let mut tiers = Vec::new();
    for vertex in &graph.info[term][..graph.own_vertices[term] as usize] {
        if vertex.class == VClass::Switching {
            let Some(tier @ (TierRole::Leaf | TierRole::Spine | TierRole::Core)) = vertex.tier
            else {
                return Ok(None);
            };
            if tiers.last() != Some(&tier) {
                if !tiers.is_empty() {
                    return Ok(None);
                }
                tiers.push(tier);
            }
        }
    }
    let mut children = model
        .cells_of(key)
        .iter()
        .map(|cell| Ok((source_name(&cell.name)?, cell.child)))
        .collect::<Result<Vec<_>>>()?;
    children.sort_unstable();
    for (_, child) in children {
        let Some(child_tiers) = switch_tiers(model, graph, child, memo)? else {
            return Ok(None);
        };
        for tier in child_tiers {
            if !tiers.contains(&tier) {
                tiers.push(tier);
            }
        }
    }
    memo.insert(key, tiers.clone());
    Ok(Some(tiers))
}

fn placements_below(
    model: &Model,
    owner: TermKey,
    target: TermKey,
    memo: &mut BTreeMap<(TermKey, TermKey), u128>,
) -> Result<u128> {
    if owner == target {
        return Ok(1);
    }
    if let Some(&count) = memo.get(&(owner, target)) {
        return Ok(count);
    }
    let mut count = 0u128;
    for child in model.cells_of(owner) {
        count = count
            .checked_add(placements_below(model, child.child, target, memo)?)
            .context("local domain placement count overflow")?;
    }
    memo.insert((owner, target), count);
    Ok(count)
}
