//! Evaluated authored Tcl on original block definitions, before specialization consumes clauses.
use crate::build::{ids::TermIds, port_pools};
use crate::model_store::{SourceArtifact, StoredModel};
use crate::verilog_isolation::plane_members::{self, Binding};
use anyhow::{ensure, Context, Result};
use fabric_model::normalized::{Model, TermKey};
use fabric_verilog::{
    constraint_domains::NetworkDomain,
    constraints::{
        ClauseTarget, ConstraintObligation, ConstraintProperty, ConstraintSet, Evaluated,
        ObjectKind, SetRef,
    },
    elaborate::BlockDesign,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const FACT: &str = "constraint_evaluation";

pub(super) type HierarchyClause<'a> = (TermKey, ConstraintObligation, Option<&'a SetRef>);

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Capture {
    root: ConstraintSet,
    root_block: u32,
    blocks: BTreeMap<u32, Scope>,
    // The saved isolation/device readers see the original post-specialization subset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    retained_root: Option<Vec<usize>>,
    /// Only an author whose normalized types changed needs an explicit binding.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    plane_scopes: BTreeMap<u32, Vec<Binding>>,
    /// A repeated passive-mode declaration can split into effective placing types.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    passive_mode_scopes: BTreeMap<u32, Vec<Binding>>,
}

pub(crate) struct ScopedPowerClause<'a> {
    pub term: TermKey,
    pub placements: u128,
    pub obligation: &'a ConstraintObligation,
}

pub(crate) struct RankedPassiveBlock<'a> {
    pub(crate) author: TermKey,
    pub(crate) definition: &'a str,
    pub(crate) placements: &'a str,
    pub(crate) constraints: ConstraintSet,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Scope {
    definition: String,
    placements: String,
    obligations: Vec<Clause>,
    domains: Vec<Domain>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Clause {
    pub(crate) ordinal: usize,
    pub(crate) obligation: ConstraintObligation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) target_set: Option<SetRef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) value_sets: Vec<SetRef>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Domain {
    domain: NetworkDomain,
    includes: Vec<String>,
}

#[cfg(test)]
pub(crate) fn write(
    design: &BlockDesign,
    evaluated: &Evaluated,
    retained: Option<&ConstraintSet>,
    plane_members: Option<&plane_members::Plan>,
    passive_mode_scopes: BTreeMap<u32, Vec<Binding>>,
    stored: &mut StoredModel,
) -> Result<()> {
    if evaluated.root.source_documents.is_empty() {
        return Ok(());
    }
    let capture = from_evaluation(
        design,
        evaluated,
        retained,
        plane_members,
        passive_mode_scopes,
    )?;
    capture.validate(&stored.sources)?;
    stored
        .producer
        .insert(FACT.to_owned(), serde_json::to_value(capture)?);
    Ok(())
}

pub(crate) fn from_evaluation(
    design: &BlockDesign,
    evaluated: &Evaluated,
    retained: Option<&ConstraintSet>,
    plane_members: Option<&plane_members::Plan>,
    passive_mode_scopes: BTreeMap<u32, Vec<Binding>>,
) -> Result<Capture> {
    let ids = TermIds::new(&design.tree, &design.top)?;
    let authors: BTreeSet<_> = evaluated
        .scoped
        .iter()
        .map(|entry| entry.term)
        .chain(evaluated.scoped_domains.iter().map(|entry| entry.term))
        .collect();
    let mut blocks: BTreeMap<_, _> = authors
        .into_iter()
        .map(|key| {
            let term = TermKey(key);
            (
                key,
                Scope {
                    definition: ids.name(term).to_owned(),
                    placements: ids.block(term).placements.to_string(),
                    obligations: Vec::new(),
                    domains: Vec::new(),
                },
            )
        })
        .collect();
    for (ordinal, scoped) in evaluated.scoped.iter().enumerate() {
        let clause = &scoped.obligation;
        let target_set = match &clause.target {
            ClauseTarget::Set(set) => Some(set.clone()),
            ClauseTarget::Name(_) => None,
        };
        blocks
            .get_mut(&scoped.term)
            .unwrap()
            .obligations
            .push(Clause {
                ordinal,
                obligation: ConstraintObligation {
                    target: clause.target.text(),
                    kind: clause.kind,
                    property: clause.property,
                    value: clause.value.clone(),
                    origins: clause.origins.clone(),
                    is_default: clause.is_default,
                    scope: clause.scope.clone(),
                },
                target_set,
                value_sets: scoped.value_sets.clone(),
            });
    }
    for scoped in &evaluated.scoped_domains {
        blocks.get_mut(&scoped.term).unwrap().domains.push(Domain {
            domain: scoped.domain.clone(),
            includes: scoped.includes.clone(),
        });
    }
    let mut capture = Capture {
        root: evaluated.root.clone(),
        root_block: ids.root().0,
        blocks,
        retained_root: None,
        plane_scopes: plane_members.map_or_else(BTreeMap::new, |plan| plan.bindings.clone()),
        passive_mode_scopes,
    };
    if let Some(retained) = retained {
        let mut source = capture.root.obligations.iter().enumerate();
        let indices = retained
            .obligations
            .iter()
            .map(|clause| {
                source
                    .find_map(|(index, original)| (original == clause).then_some(index))
                    .context("retained root constraint is absent from the authored evaluation")
            })
            .collect::<Result<Vec<_>>>()?;
        capture.retained_root = Some(indices);
        ensure!(
            capture.declarations()?.as_ref() == Some(retained),
            "retained root declarations differ from the authored evaluation"
        );
    }
    Ok(capture)
}

impl Capture {
    pub(crate) fn has_device_preferences(stored: &StoredModel) -> bool {
        let Some(capture) = stored.producer.get(FACT) else {
            return false;
        };
        let mut scoped_choice = false;
        let preferred = capture["root"]["obligations"]
            .as_array()
            .is_some_and(|clauses| clauses.iter().any(|c| c["property"] == "PreferredDevice"));
        if let Some(blocks) = capture["blocks"].as_object() {
            for clause in blocks
                .values()
                .filter_map(|b| b["obligations"].as_array())
                .flatten()
            {
                match clause["obligation"]["property"].as_str() {
                    Some("PreferredDevice") => return true,
                    Some("AllowedDevices") => scoped_choice = true,
                    _ => {}
                }
            }
        }
        preferred && scoped_choice
    }

    pub(crate) fn device_choice_blocks(
        &self,
        model: &Model,
    ) -> Result<
        Option<(
            &ConstraintSet,
            Vec<(TermKey, fabric_verilog::constraints::ScopedClause)>,
        )>,
    > {
        self.choice_blocks(model, crate::verilog_devices::is_device_choice, "device")
    }

    pub(crate) fn choice_blocks(
        &self,
        model: &Model,
        relevant_property: fn(ConstraintProperty) -> bool,
        kind: &str,
    ) -> Result<
        Option<(
            &ConstraintSet,
            Vec<(TermKey, fabric_verilog::constraints::ScopedClause)>,
        )>,
    > {
        use fabric_verilog::constraints::ScopedClause;
        let mut entries = Vec::new();
        for (&id, scope) in &self.blocks {
            let relevant: Vec<_> = scope
                .obligations
                .iter()
                .filter(|c| relevant_property(c.obligation.property))
                .collect();
            if relevant.is_empty() {
                continue;
            }
            let author = TermKey(id);
            let bases: std::collections::BTreeSet<TermKey> = model
                .terms
                .iter()
                .filter(|(_, t)| {
                    t.variant_of.is_none() && Self::is_placed_author(&t.label, &scope.definition)
                })
                .map(|(k, _)| *k)
                .collect();
            ensure!(
                !bases.is_empty(),
                "saved {kind} choices name a different declaring term for {}",
                scope.definition
            );
            let mut total = 0u128;
            for (key, _) in model.terms.iter().filter(|(key, t)| {
                bases.contains(key) || t.variant_of.is_some_and(|base| bases.contains(&base))
            }) {
                let count = *model
                    .placement_counts
                    .get(key)
                    .with_context(|| format!("missing {kind} choice placement count"))?;
                total = total
                    .checked_add(count)
                    .with_context(|| format!("{kind} choice placement count overflow"))?;
                if count == 0 {
                    continue;
                }
                for entry in &relevant {
                    ensure!(
                        entry.value_sets.is_empty(),
                        "unsupported value set in saved {kind} choice"
                    );
                    let mut clause = ScopedClause::named(entry.obligation.clone());
                    if let Some(set) = &entry.target_set {
                        let mut set = set.clone();
                        if set.scope == author.0 {
                            set.scope = key.0;
                        }
                        clause.target = ClauseTarget::Set(set);
                    }
                    entries.push((entry.ordinal, *key, clause));
                }
            }
            ensure!(
                total > 0 && scope.placements.parse::<u128>() == Ok(total),
                "saved {kind} choice placement count differs for {}",
                scope.definition
            );
        }
        if entries.is_empty() {
            return Ok(None);
        }
        ensure!(
            self.is_captured_root(model),
            "saved {kind} choices name a different root"
        );
        entries.sort_by_key(|(order, key, _)| (*order, *key));
        Ok(Some((
            &self.root,
            entries
                .into_iter()
                .map(|(_, key, clause)| (key, clause))
                .collect(),
        )))
    }

    pub(super) fn fixed_port_clauses(
        &self,
        model: &Model,
    ) -> Result<Vec<(TermKey, u128, ConstraintObligation)>> {
        use ConstraintProperty::PhysicalPort;
        ensure!(
            self.root_block == model.root.0,
            "saved fixed pin declarations name a different root term"
        );
        let is_pin = |clause: &ConstraintObligation| {
            clause.property == PhysicalPort && clause.kind == ObjectKind::Pin
        };
        let mut result: Vec<_> = self
            .root
            .obligations
            .iter()
            .filter(|clause| is_pin(clause))
            .cloned()
            .map(|clause| (model.root, 1, clause))
            .collect();
        for (&term, scope) in &self.blocks {
            let mut clauses = scope
                .obligations
                .iter()
                .filter(|clause| is_pin(&clause.obligation))
                .peekable();
            if clauses.peek().is_none() {
                continue;
            }
            let term = TermKey(term);
            ensure!(
                model
                    .terms
                    .get(&term)
                    .is_some_and(|definition| definition.variant_of.is_none()
                        && definition.label == scope.definition),
                "saved fixed pin declarations name a different declaring term for {}",
                scope.definition
            );
            let count = model
                .terms
                .iter()
                .filter(|(key, t)| **key == term || t.variant_of == Some(term))
                .try_fold(0u128, |total, (key, _)| {
                    total.checked_add(*model.placement_counts.get(key)?)
                })
                .context("saved fixed pin declaring term has no complete placement count")?;
            ensure!(
                count > 0 && scope.placements.parse::<u128>() == Ok(count),
                "saved fixed pin placement count differs for {}",
                scope.definition
            );
            for entry in clauses {
                ensure!(
                    entry.target_set.is_none() && entry.value_sets.is_empty(),
                    "saved fixed pin explanation requires an exact named pin"
                );
                let mut clause = entry.obligation.clone();
                clause.scope = Some(String::new());
                result.push((term, count, clause));
            }
        }
        Ok(result)
    }

    pub(super) fn has_hierarchy_authoring(stored: &StoredModel) -> bool {
        let Some(capture) = stored.producer.get(FACT) else {
            return false;
        };
        let relevant = |obligation: &serde_json::Value| {
            matches!(
                obligation["property"].as_str(),
                Some("Row" | "SiblingOrder")
            )
        };
        capture["root"]["obligations"]
            .as_array()
            .is_some_and(|clauses| clauses.iter().any(relevant))
            || capture["blocks"].as_object().is_some_and(|blocks| {
                blocks.values().any(|block| {
                    block["obligations"].as_array().is_some_and(|clauses| {
                        clauses.iter().any(|clause| relevant(&clause["obligation"]))
                    })
                })
            })
    }

    /// Restore the same source order and scope rules as the hierarchy writer. A root set still
    /// names one authored declaration; its placed targets are proved by the hierarchy reader.
    pub(super) fn hierarchy_clauses(&self, model: &Model) -> Result<Vec<HierarchyClause<'_>>> {
        use ConstraintProperty::{Row, SiblingOrder};
        ensure!(
            self.root_block == model.root.0,
            "saved hierarchy authoring names a different root term"
        );
        let relevant = |c: &ConstraintObligation| matches!(c.property, Row | SiblingOrder);
        let mut output: Vec<_> = self
            .root
            .obligations
            .iter()
            .filter(|c| relevant(c))
            .cloned()
            .map(|c| (model.root, c, None))
            .collect();
        let mut scoped = BTreeMap::new();
        for (&key, scope) in &self.blocks {
            let term = TermKey(key);
            let mut clauses = scope
                .obligations
                .iter()
                .filter(|c| relevant(&c.obligation))
                .peekable();
            if clauses.peek().is_none() {
                continue;
            }
            ensure!(
                model
                    .terms
                    .get(&term)
                    .is_some_and(|definition| definition.variant_of.is_none()
                        && definition.label == scope.definition),
                "saved hierarchy authoring names a different declaring term for {}",
                scope.definition
            );
            let placements = model
                .terms
                .iter()
                .filter(|(key, t)| **key == term || t.variant_of == Some(term))
                .try_fold(0u128, |total, (key, _)| {
                    total.checked_add(*model.placement_counts.get(key)?)
                });
            ensure!(placements.is_some_and(|count| count > 0 && scope.placements.parse::<u128>() == Ok(count)),
                "saved hierarchy authoring has a different placement count for {}", scope.definition);
            for clause in clauses {
                ensure!(
                    clause.value_sets.is_empty(),
                    "saved hierarchy authoring has an unsupported value set"
                );
                let target_set = clause.target_set.as_ref();
                let mut obligation = clause.obligation.clone();
                if target_set.is_none() {
                    obligation.scope = Some(String::new());
                }
                ensure!(
                    scoped
                        .insert(clause.ordinal, (term, obligation, target_set))
                        .is_none(),
                    "repeated saved hierarchy source order"
                );
            }
        }
        output.extend(scoped.into_values());
        Ok(output)
    }

    pub(super) fn named_root_nets(&self) -> BTreeSet<&str> {
        self.root
            .obligations
            .iter()
            .filter(|clause| clause.kind == ObjectKind::Net)
            .map(|clause| clause.target.as_str())
            .collect()
    }

    pub(super) fn block_nets(
        &self,
        model: &Model,
    ) -> Result<BTreeMap<TermKey, BTreeSet<super::net_bindings::NetTarget<'_>>>> {
        let mut scopes = BTreeMap::new();
        let placed_pool_clauses = self.has_only_placed_pool_clauses();
        for (&block, scope) in &self.blocks {
            let term = TermKey(block);
            let mut targets = BTreeSet::new();
            for clause in scope
                .obligations
                .iter()
                .filter(|c| c.obligation.kind == ObjectKind::Net)
            {
                use super::net_bindings::NetTarget;
                let target = match &clause.target_set {
                    Some(set) => {
                        ensure!(
                            set.scope == block
                                && set.kind == ObjectKind::Net
                                && !set.digest.is_empty()
                                && set.marker() == clause.obligation.target,
                            "saved net selector differs from its declaring scope or target"
                        );
                        NetTarget::Set(set)
                    }
                    None => NetTarget::Name(clause.obligation.target.as_str()),
                };
                targets.insert(target);
            }
            if targets.is_empty() {
                continue;
            }
            if self.passive_mode_scopes.contains_key(&block) {
                for effective in self.passive_mode_terms(model, term)? {
                    scopes.insert(effective, targets.clone());
                }
                continue;
            }
            if placed_pool_clauses && scope.placements != "1" {
                for owner in Self::placed_port_authors(model, scope)?.into_keys() {
                    scopes.insert(owner, targets.clone());
                }
                continue;
            }
            let direct = model.terms.get(&term).is_some_and(|definition| {
                definition.variant_of.is_none() && definition.label == scope.definition
            }) && model
                .placement_counts
                .get(&term)
                .is_some_and(|&count| count != 0 && scope.placements.parse::<u128>() == Ok(count));
            let owner = if direct {
                term
            } else {
                ensure!(
                    self.has_scoped_port_preferences(),
                    "saved net binding has a different declaring term for {}",
                    scope.definition
                );
                Self::placed_port_author(model, scope)?
            };
            scopes.insert(owner, targets);
        }
        Ok(scopes)
    }

    pub(crate) fn read(stored: &StoredModel) -> Result<Option<Self>> {
        let Some(value) = stored.producer.get(FACT) else {
            return Ok(None);
        };
        let capture = Self::deserialize(value)?;
        capture.validate(&stored.sources)?;
        Ok(Some(capture))
    }

    pub(super) fn literal_root_rack_units(
        &self,
    ) -> Option<impl Iterator<Item = &ConstraintObligation>> {
        let applies = |clause: &ConstraintObligation| {
            matches!(
                clause.property,
                ConstraintProperty::RackU
                    | ConstraintProperty::AllowedRackU
                    | ConstraintProperty::PreferredRackU
            )
        };
        if self.blocks.values().any(|scope| {
            scope
                .obligations
                .iter()
                .any(|entry| applies(&entry.obligation))
        }) || self
            .root
            .obligations
            .iter()
            .any(|clause| applies(clause) && clause.property != ConstraintProperty::RackU)
        {
            return None;
        }
        Some(
            self.root
                .obligations
                .iter()
                .filter(move |clause| applies(clause)),
        )
    }

    pub(crate) fn declarations(&self) -> Result<Option<ConstraintSet>> {
        let Some(indices) = &self.retained_root else {
            return Ok(None);
        };
        ensure!(
            indices.windows(2).all(|pair| pair[0] < pair[1]),
            "retained root constraints are not in their original order"
        );
        let mut root = self.root.clone();
        root.obligations = indices
            .iter()
            .map(|&index| {
                self.root
                    .obligations
                    .get(index)
                    .cloned()
                    .context("retained root constraint index is out of range")
            })
            .collect::<Result<_>>()?;
        Ok(Some(root))
    }

    /// Resolve the same root pin-set clauses that the source wiring judge consumes.
    pub(crate) fn replay_wiring(
        &self,
        model: &Model,
        mut select: impl FnMut(&SetRef) -> Result<Vec<String>>,
    ) -> Result<Option<ConstraintSet>> {
        use fabric_verilog::constraints::ConstraintValue;
        if self.root_block != model.root.0 {
            return Ok(None);
        }
        let mut root = self.root.clone();
        for (&term, block) in &self.blocks {
            for entry in block
                .obligations
                .iter()
                .filter(|entry| entry.obligation.kind == ObjectKind::WiringRule)
            {
                if term != self.root_block
                    || entry.target_set.is_some()
                    || !matches!(
                        entry.obligation.property,
                        ConstraintProperty::WiringFrom | ConstraintProperty::WiringTo
                    )
                {
                    return Ok(None);
                }
                let mut obligation = entry.obligation.clone();
                let ConstraintValue::PinReferences { pins } = &mut obligation.value else {
                    anyhow::bail!("saved wiring selector does not name pins");
                };
                for set in &entry.value_sets {
                    pins.extend(select(set)?);
                }
                root.obligations.push(obligation);
            }
        }
        root.validate_source_origins()?;
        Ok(Some(root))
    }

    /// The authored members of each root plane and their normalized placing types.
    pub(crate) fn replay_isolation_members(
        &self,
        model: &Model,
    ) -> Result<Option<Vec<plane_members::ScopedClause>>> {
        let mut result = Vec::new();
        for (&author, scope) in &self.blocks {
            let mut clauses = scope
                .obligations
                .iter()
                .filter(|entry| {
                    matches!(
                        entry.obligation.kind,
                        ObjectKind::Plane | ObjectKind::Contract
                    )
                })
                .peekable();
            if clauses.peek().is_none() {
                continue;
            }
            let terms = if let Some(bindings) = self.plane_scopes.get(&author) {
                let mut terms = Vec::with_capacity(bindings.len());
                for binding in bindings {
                    let term = TermKey(binding.term);
                    if !model.terms.get(&term).is_some_and(|body| {
                        body.variant_of.is_none() && body.label == binding.definition
                    }) {
                        return Ok(None);
                    }
                    terms.push(term);
                }
                terms
            } else {
                let mut terms = model.terms.iter().filter_map(|(&term, body)| {
                    (body.variant_of.is_none() && body.label == scope.definition).then_some(term)
                });
                let Some(term) = terms.next() else {
                    return Ok(None);
                };
                if terms.next().is_some() {
                    return Ok(None);
                }
                vec![term]
            };
            let weight = terms.iter().try_fold(0u128, |n, term| {
                n.checked_add(*model.placement_counts.get(term)?)
            });
            if weight != Some(scope.placements.parse()?) {
                return Ok(None);
            }
            for entry in clauses {
                let clause = &entry.obligation;
                if !plane_members::is_plane_members(clause.kind, clause.property)
                    || entry.target_set.is_some()
                    || !entry.value_sets.is_empty()
                {
                    return Ok(None);
                }
                result.push((entry.ordinal, (terms.clone(), clause.clone())));
            }
        }
        result.sort_by_key(|(ordinal, _)| *ordinal);
        Ok(Some(result.into_iter().map(|(_, clause)| clause).collect()))
    }

    pub(crate) fn has_scoped_power(stored: &StoredModel) -> bool {
        let Some(capture) = stored.producer.get(FACT) else {
            return false;
        };
        let root = capture["root_block"].as_u64().map(|root| root.to_string());
        capture["blocks"].as_object().is_some_and(|blocks| {
            blocks.iter().any(|(id, block)| {
                Some(id) != root.as_ref()
                    && block["obligations"].as_array().is_some_and(|clauses| {
                        clauses.iter().any(|entry| {
                            matches!(
                                entry["obligation"]["property"].as_str(),
                                Some("PowerMembers" | "MaxPowerMilliwatts")
                            )
                        })
                    })
            })
        })
    }

    /// Replay power selected below a block in its original authored order.
    pub(crate) fn scoped_power_clauses(
        &self,
        model: &Model,
    ) -> Result<Option<Vec<ScopedPowerClause<'_>>>> {
        let mut clauses = Vec::new();
        for (&id, scope) in &self.blocks {
            if id == self.root_block {
                continue;
            }
            for entry in &scope.obligations {
                let obligation = &entry.obligation;
                if !crate::verilog_power::is_power(obligation.property) {
                    continue;
                }
                let term = TermKey(id);
                if !entry.value_sets.is_empty() {
                    return Ok(None);
                }
                if !model.terms.get(&term).is_some_and(|legal| {
                    legal.variant_of.is_none() && legal.label == scope.definition
                }) {
                    // An older or specialized capture may lack a direct binding
                    // between its original author's term and the saved hierarchy.
                    return Ok(None);
                }
                ensure!(
                    self.root_block == model.root.0
                        && obligation.kind == ObjectKind::Cell
                        && entry.target_set.is_none(),
                    "invalid saved scoped power-budget declaration"
                );
                clauses.push(ScopedPowerClause {
                    term,
                    placements: scope.placements.parse()?,
                    obligation,
                });
            }
        }
        Ok(Some(clauses))
    }

    /// Root-authored budget whose members are one captured cell selector.
    pub(crate) fn root_power_set(&self, root: u32, target: &str) -> Option<(&SetRef, u64)> {
        use fabric_verilog::constraints::ConstraintValue;
        let is_power = |clause: &ConstraintObligation| {
            matches!(
                clause.property,
                ConstraintProperty::PowerMembers | ConstraintProperty::MaxPowerMilliwatts
            )
        };
        if root != self.root_block {
            return None;
        }
        let mut cap = None;
        for clause in self
            .root
            .obligations
            .iter()
            .filter(|c| c.target == target && is_power(c))
        {
            let (
                ObjectKind::Cell,
                ConstraintProperty::MaxPowerMilliwatts,
                ConstraintValue::Unsigned(value),
            ) = (clause.kind, clause.property, &clause.value)
            else {
                return None;
            };
            cap = Some(cap.map_or(*value, |previous: u64| previous.min(*value)));
        }
        let mut selected = None;
        if let Some(block) = self.blocks.get(&root) {
            for clause in block.obligations.iter().filter(|c| is_power(&c.obligation)) {
                if clause.target_set.is_some() {
                    return None;
                }
                if clause.obligation.target != target {
                    continue;
                }
                let (
                    ObjectKind::Cell,
                    ConstraintProperty::PowerMembers,
                    ConstraintValue::CellReferences { cells },
                    [set],
                ) = (
                    clause.obligation.kind,
                    clause.obligation.property,
                    &clause.obligation.value,
                    clause.value_sets.as_slice(),
                )
                else {
                    return None;
                };
                if !cells.is_empty()
                    || set.scope != root
                    || set.kind != ObjectKind::Cell
                    || set.digest.is_empty()
                    || selected.is_some_and(|previous| previous != set)
                {
                    return None;
                }
                selected = Some(set);
            }
        }
        Some((selected?, cap?))
    }

    pub(crate) fn scoped_request_stock(
        &self,
        model: &Model,
    ) -> Result<Option<(&ConstraintSet, (TermKey, ConstraintObligation))>> {
        let mut found = None;
        for scope in self.blocks.values() {
            for clause in &scope.obligations {
                if clause.obligation.property != ConstraintProperty::PreferredCableStock
                    || clause.obligation.kind != ObjectKind::Net
                {
                    continue;
                }
                if !self.is_captured_root(model)
                    || !scope.domains.is_empty()
                    || clause.target_set.is_some()
                    || !clause.value_sets.is_empty()
                    || found.is_some()
                {
                    return Ok(None);
                }
                let author = Self::placed_single_author(model, scope, "stock")?;
                found = Some((&self.root, (author, clause.obligation.clone())));
            }
        }
        Ok(found)
    }

    pub(crate) fn installed_cable_stock_scopes(
        &self,
        model: &Model,
    ) -> Result<Vec<(TermKey, ConstraintObligation)>> {
        self.installed_cable_stock_block_rules(model, ConstraintProperty::AllowedCableStock)
    }

    pub(crate) fn installed_cable_stock_preferences(
        &self,
        model: &Model,
    ) -> Result<Vec<(TermKey, ConstraintObligation)>> {
        self.installed_cable_stock_block_rules(model, ConstraintProperty::PreferredCableStock)
    }

    fn installed_cable_stock_block_rules(
        &self,
        model: &Model,
        property: ConstraintProperty,
    ) -> Result<Vec<(TermKey, ConstraintObligation)>> {
        let mut ordered = BTreeMap::new();
        for (&author, scope) in &self.blocks {
            let term = TermKey(author);
            for clause in scope.obligations.iter().filter(|clause| {
                clause.obligation.property == property && clause.obligation.kind == ObjectKind::Net
            }) {
                ensure!(
                    clause.target_set.is_none()
                        && clause.value_sets.is_empty()
                        && model.terms.get(&term).is_some_and(|definition| {
                            definition.variant_of.is_none() && definition.label == scope.definition
                        })
                        && model.placement_counts.get(&term).is_some_and(|&count| {
                            count != 0 && scope.placements.parse::<u128>() == Ok(count)
                        }),
                    "saved scoped installed stock has an unproved named net owner"
                );
                ensure!(
                    ordered
                        .insert(clause.ordinal, (term, clause.obligation.clone()))
                        .is_none(),
                    "repeated saved installed-stock clause order"
                );
            }
        }
        Ok(ordered.into_values().collect())
    }

    pub(crate) fn ranked_root_net_sets(
        &self,
    ) -> Option<(&ConstraintSet, Vec<(&SetRef, &ConstraintObligation)>)> {
        if self.blocks.iter().any(|(&author, block)| {
            !block.domains.is_empty()
                || (author != self.root_block
                    && block.obligations.iter().any(|clause| {
                        !super::super::passive_requirements::is_orthogonal_non_mode_clause(
                            clause.obligation.property,
                        )
                    }))
        }) {
            return None;
        }
        let scope = self.blocks.get(&self.root_block)?;
        if scope.placements != "1" {
            return None;
        }
        let mut sets = Vec::new();
        let root = TermKey(self.root_block);
        for clause in &scope.obligations {
            if super::super::passive_requirements::is_orthogonal_non_mode_clause(
                clause.obligation.property,
            ) {
                continue;
            }
            let selector = clause.target_set.as_ref()?;
            if !clause.value_sets.is_empty()
                || !super::super::passive_requirements::stock_modes::selectors::root_rule(
                    root,
                    selector,
                    &clause.obligation,
                )
            {
                return None;
            }
            sets.push((selector, &clause.obligation));
        }
        (!sets.is_empty()).then_some((&self.root, sets))
    }

    pub(crate) fn ranked_stock_modes_with(
        &self,
        slots: &[crate::verilog_link_requests::Slot<'_>],
        allow_hard_only: bool,
    ) -> Option<(
        super::super::passive_requirements::stock_modes::Scope,
        Vec<RankedPassiveBlock<'_>>,
    )> {
        let declarations = self.blocks.values().any(|scope| !scope.domains.is_empty());
        let has_scoped_modes = self.blocks.values().any(|scope| {
            scope.obligations.iter().any(|clause| {
                !super::super::passive_requirements::is_orthogonal_non_mode_clause(
                    clause.obligation.property,
                )
            })
        });
        let scope = super::super::passive_requirements::stock_modes::Scope::from_root_with(
            &self.root,
            declarations,
            has_scoped_modes,
            slots,
            allow_hard_only,
        )?;
        let blocks = if !has_scoped_modes || self.ranked_root_net_sets().is_some() {
            Vec::new()
        } else {
            self.ranked_passive_blocks_with_root(&scope.modes)?
        };
        Some((scope, blocks))
    }

    pub(crate) fn placed_stock_constraints(
        &self,
        model: &Model,
        total_requests: u128,
        mut is_link_request: impl FnMut(&str) -> Result<bool>,
    ) -> Result<Option<ConstraintSet>> {
        use crate::verilog_link_requests::stock_property;
        use fabric_verilog::constraints_paths::{Kind, PathSets};

        if !self.has_scoped_cell_stock_clauses()
            || self.has_scoped_net_stock_clauses()
            || total_requests == 0
            || total_requests > 64
            || !self.is_captured_root(model)
        {
            return Ok(None);
        }
        let needs_sets = self.blocks.values().any(|scope| {
            scope.obligations.iter().any(|entry| {
                stock_property(entry.obligation.property)
                    && entry.obligation.kind == ObjectKind::Cell
                    && entry.target_set.is_some()
            })
        });
        let inventory = needs_sets
            .then(|| super::super::set_nodes::saved_cell_inventory(model).map(|(inv, _)| inv))
            .transpose()?;
        let mut placed_clauses = Vec::new();
        for scope in self.blocks.values() {
            let cell_clauses: Vec<_> = scope
                .obligations
                .iter()
                .filter(|entry| {
                    stock_property(entry.obligation.property)
                        && entry.obligation.kind == ObjectKind::Cell
                })
                .collect();
            if cell_clauses.is_empty() {
                continue;
            }
            if cell_clauses
                .iter()
                .any(|entry| !entry.value_sets.is_empty())
            {
                return Ok(None);
            }
            let authors = Self::placed_port_authors(model, scope)?;
            for (owner_term, population) in authors {
                if population > 64 {
                    return Ok(None);
                }
                for ordinal in 0..population {
                    let prefix = model
                        .family_path_at(owner_term, ordinal)?
                        .context("saved stock block has no placement")?;
                    for entry in &cell_clauses {
                        if let Some(set) = &entry.target_set {
                            let inv = inventory
                                .as_ref()
                                .context("saved stock selector has no cell inventory")?;
                            let mut paths = PathSets::of_kind_at(
                                inv,
                                owner_term.0,
                                set.compile()?,
                                Kind::Cell,
                                u64::from(u32::MAX),
                            )?;
                            ensure!(
                                paths.digest() == set.digest,
                                "saved stock cell selector differs from its captured membership"
                            );
                            let Some(mut members) = paths.iter() else {
                                continue;
                            };
                            while let Some((rel, _, _)) = members.next(&paths) {
                                let target = super::super::least::join(&prefix, &rel);
                                if is_link_request(&target)? {
                                    placed_clauses.push((
                                        entry.ordinal,
                                        ConstraintObligation {
                                            target,
                                            scope: None,
                                            ..entry.obligation.clone()
                                        },
                                    ));
                                }
                            }
                        } else {
                            let clause = super::super::specialize::placed_stock_clause(
                                prefix.clone(),
                                entry.obligation.clone(),
                            );
                            if is_link_request(&clause.target)? {
                                placed_clauses.push((entry.ordinal, clause));
                            }
                        }
                    }
                }
            }
        }
        placed_clauses.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.target.cmp(&b.1.target)));
        let mut root = self.root.clone();
        root.obligations
            .extend(placed_clauses.into_iter().map(|(_, clause)| clause));
        Ok(Some(root))
    }

    pub(crate) fn uses_fixed_routes(&self) -> bool {
        use crate::verilog_fixed_routes::relevant;
        self.root
            .obligations
            .iter()
            .any(|clause| relevant(clause.property))
            || self.blocks.values().any(|scope| {
                scope
                    .obligations
                    .iter()
                    .any(|clause| relevant(clause.obligation.property))
            })
    }

    pub(crate) fn root_connector_position_constraints(&self) -> Option<&ConstraintSet> {
        use crate::verilog_fixed_routes::relevant;

        let positions = self
            .root
            .obligations
            .iter()
            .filter(|clause| relevant(clause.property));
        (positions.clone().next().is_some()
            && positions.into_iter().all(|clause| {
                clause.kind == ObjectKind::Pin
                    && clause.property == ConstraintProperty::ConnectorPositionMm
            })
            && self.blocks.values().all(|scope| {
                scope
                    .obligations
                    .iter()
                    .all(|entry| !relevant(entry.obligation.property))
            }))
        .then_some(&self.root)
    }

    pub(crate) fn named_route_constraints(&self) -> Option<&ConstraintSet> {
        use crate::verilog_route_choice::{has_permitted_routes, route_choice_property};
        let only_root = self.blocks.values().all(|scope| {
            scope
                .obligations
                .iter()
                .all(|clause| !route_choice_property(clause.obligation.property))
        });
        (only_root && has_permitted_routes(&self.root)).then_some(&self.root)
    }

    pub(crate) fn root_constraints(&self) -> &ConstraintSet {
        &self.root
    }

    pub(crate) fn has_scoped_fixed_route_clauses(&self) -> bool {
        self.blocks.values().any(|scope| {
            scope
                .obligations
                .iter()
                .any(|entry| crate::verilog_fixed_routes::relevant(entry.obligation.property))
        })
    }

    pub(crate) fn block_rack_clauses(
        &self,
        owner: TermKey,
        author: TermKey,
    ) -> Vec<fabric_verilog::constraints::ScopedClause> {
        use fabric_verilog::constraints::ScopedClause;
        let Some(scope) = self
            .blocks
            .get(&owner.0)
            .or_else(|| self.blocks.get(&author.0))
        else {
            return Vec::new();
        };
        scope
            .obligations
            .iter()
            .filter(|entry| {
                entry.obligation.property == ConstraintProperty::RackU
                    && entry.value_sets.is_empty()
            })
            .map(|entry| {
                let mut clause = ScopedClause::named(entry.obligation.clone());
                if let Some(set) = &entry.target_set {
                    clause.target = ClauseTarget::Set(set.clone());
                }
                clause
            })
            .collect()
    }

    pub(crate) fn has_scoped_rack_units(&self) -> bool {
        self.blocks.values().any(|scope| {
            scope.obligations.iter().any(|clause| {
                crate::verilog_placement_choice::rack_unit_input(clause.obligation.property)
            })
        })
    }

    pub(crate) fn source_documents(&self) -> &BTreeMap<String, String> {
        &self.root.source_documents
    }

    pub(crate) fn has_mode_constraints(&self) -> bool {
        let is_mode = |kind, property| {
            kind == ObjectKind::Net
                && (property == ConstraintProperty::PreferredMode
                    || super::super::passive_requirements::hard_requirement(property))
        };
        self.root
            .obligations
            .iter()
            .any(|clause| is_mode(clause.kind, clause.property))
            || self.blocks.values().any(|scope| {
                scope
                    .obligations
                    .iter()
                    .any(|clause| is_mode(clause.obligation.kind, clause.obligation.property))
            })
    }

    /// A shared stock rank orders the installed cables on scoped nets. No stock
    /// can vary between the route candidates in that resolution.
    pub(crate) fn only_installed_stock_preferences(&self) -> bool {
        let is_stock = crate::verilog_link_requests::stock_property;
        self.root
            .obligations
            .iter()
            .all(|rule| !is_stock(rule.property))
            && self
                .blocks
                .values()
                .flat_map(|scope| &scope.obligations)
                .all(|entry| {
                    let rule = &entry.obligation;
                    !is_stock(rule.property)
                        || (rule.property == ConstraintProperty::PreferredCableStock
                            && rule.kind == ObjectKind::Net)
                })
    }

    pub(crate) fn pinned_stock_constraints(&self) -> Option<&ConstraintSet> {
        self.blocks
            .values()
            .all(|scope| {
                scope.obligations.iter().all(|clause| {
                    !crate::verilog_link_requests::stock_property(clause.obligation.property)
                        && !crate::verilog_fixed_routes::relevant(clause.obligation.property)
                        && !crate::verilog_route_choice::route_choice_property(
                            clause.obligation.property,
                        )
                })
            })
            .then_some(&self.root)
    }

    pub(crate) fn root_fixed_route_constraints(&self) -> Option<&ConstraintSet> {
        self.named_route_constraints().filter(|_| {
            self.blocks.values().all(|scope| {
                scope.obligations.iter().all(|clause| {
                    !crate::verilog_fixed_routes::relevant(clause.obligation.property)
                })
            })
        })
    }

    pub(crate) fn has_scoped_route_search(&self) -> bool {
        use fabric_verilog::constraints::ConstraintValue;
        self.blocks.values().any(|scope| scope.obligations.iter().any(|clause| {
            clause.obligation.property == ConstraintProperty::RequiredRoute
                && matches!(&clause.obligation.value, ConstraintValue::Alternatives(values) if values.len() > 1)
        }))
    }

    fn has_scoped_port_preferences(&self) -> bool {
        self.root
            .obligations
            .iter()
            .any(|entry| entry.property == ConstraintProperty::PreferredPort)
            || self
                .blocks
                .values()
                .flat_map(|scope| &scope.obligations)
                .any(|entry| entry.obligation.property == ConstraintProperty::PreferredPort)
    }

    /// Port and mode selection can each specialize the same enclosing module.
    /// Resolve its original declaration through both edits, then require one actual placement.
    fn placed_port_author(model: &Model, scope: &Scope) -> Result<TermKey> {
        Self::placed_single_author(model, scope, "port")
    }

    pub(crate) fn is_placed_author(mut label: &str, definition: &str) -> bool {
        while label != definition {
            let Some((parent, _)) = label.rsplit_once("@[") else {
                return false;
            };
            if !super::super::specialize::is_derived_block(parent, label) {
                return false;
            }
            label = parent;
        }
        true
    }

    fn placed_single_author(model: &Model, scope: &Scope, kind: &str) -> Result<TermKey> {
        let mut owners = model.terms.iter().filter(|(term, body)| {
            body.variant_of.is_none()
                && model.placement_counts.get(term).copied().unwrap_or(0) != 0
                && Self::is_placed_author(&body.label, &scope.definition)
        });
        let (&term, _) = owners
            .next()
            .with_context(|| format!("saved {kind} block has no declaring placement"))?;
        ensure!(
            owners.next().is_none()
                && scope.placements.parse::<u128>()? == 1
                && model.placement_counts.get(&term) == Some(&1),
            "saved {kind} block has a different declaring placement"
        );
        Ok(term)
    }

    fn placed_port_authors(model: &Model, scope: &Scope) -> Result<BTreeMap<TermKey, u128>> {
        let mut owners = BTreeMap::<TermKey, u128>::new();
        let mut population = 0u128;
        for (&term, body) in &model.terms {
            let base = body.variant_of.unwrap_or(term);
            let definition = model
                .terms
                .get(&base)
                .context("saved port variant has no original term")?;
            if !Self::is_placed_author(&definition.label, &scope.definition) {
                continue;
            }
            let count = model
                .placement_counts
                .get(&term)
                .copied()
                .context("saved port declaring term has no placement count")?;
            if count == 0 {
                continue;
            }
            let total = owners.entry(base).or_default();
            *total = total
                .checked_add(count)
                .context("saved port population overflow")?;
            population = population
                .checked_add(count)
                .context("saved port population overflow")?;
        }
        ensure!(
            population != 0 && scope.placements.parse::<u128>()? == population,
            "saved port block has a different declaring placement population"
        );
        Ok(owners)
    }

    pub(crate) fn has_scoped_pin_bindings(&self) -> bool {
        self.blocks.values().any(|scope| {
            scope.obligations.iter().any(|entry| {
                port_pools::named_pin(entry.obligation.property, entry.obligation.kind)
            })
        })
    }

    pub(crate) fn has_non_port_scoped(&self) -> bool {
        self.blocks.values().any(|scope| {
            !scope.domains.is_empty()
                || scope.obligations.iter().any(|entry| {
                    !super::super::port_pools::named_pin(
                        entry.obligation.property,
                        entry.obligation.kind,
                    )
                })
        })
    }

    pub(crate) fn has_scoped_hard_port_search(&self) -> bool {
        use super::super::port_pools::hard_pin_clause;

        self.blocks.values().any(|scope| {
            scope.obligations.iter().any(|entry| {
                entry.target_set.is_none()
                    && entry.value_sets.is_empty()
                    && hard_pin_clause(&entry.obligation)
            })
        })
    }

    fn preferred_pin_selector<'a>(&self, term: u32, clause: &'a Clause) -> Option<&'a SetRef> {
        let selector = clause.target_set.as_ref()?;
        port_pools::root_preferred_pin_set(
            self.root_block,
            term,
            clause.obligation.property,
            clause.obligation.kind,
            selector,
        )
        .then_some(selector)
    }

    pub(crate) fn has_root_preferred_pin_selectors(&self) -> bool {
        self.blocks.get(&self.root_block).is_some_and(|scope| {
            scope.obligations.iter().any(|clause| {
                self.preferred_pin_selector(self.root_block, clause)
                    .is_some()
            })
        })
    }

    fn has_only_placed_pool_clauses(&self) -> bool {
        use port_pools::port_mode_clause;

        self.has_scoped_hard_port_search()
            || (self.has_scoped_port_preferences()
                && self.blocks.iter().all(|(&term, scope)| {
                    scope.obligations.iter().all(|entry| {
                        !port_mode_clause(entry.obligation.property, entry.obligation.kind)
                            || ((entry.target_set.is_none()
                                || self.preferred_pin_selector(term, entry).is_some())
                                && entry.value_sets.is_empty())
                    })
                }))
    }

    pub(crate) fn placed_port_constraints(
        &self,
        model: &Model,
        wiring: Option<&port_pools::PoolWiring>,
    ) -> Result<Option<ConstraintSet>> {
        self.placed_port_constraints_for(model, wiring, true)
    }

    pub(crate) fn port_constraints(
        &self,
        model: impl FnOnce() -> Result<Model>,
        wiring: Option<&port_pools::PoolWiring>,
        ranks_modes: bool,
        include_unconstrained: bool,
    ) -> Result<Option<ConstraintSet>> {
        let has_scoped_ports = self.has_root_preferred_pin_selectors()
            || self.blocks.values().any(|scope| {
                scope.obligations.iter().any(|entry| {
                    port_pools::named_pin(entry.obligation.property, entry.obligation.kind)
                        || (ranks_modes
                            && entry.obligation.property == ConstraintProperty::PreferredMode
                            && entry.obligation.kind == ObjectKind::Net)
                })
            });
        if !has_scoped_ports {
            let has_root = include_unconstrained
                || self
                    .root
                    .obligations
                    .iter()
                    .any(|clause| port_pools::named_pin(clause.property, clause.kind));
            return Ok(has_root.then(|| self.root.clone()));
        }
        let model = model()?;
        self.placed_port_constraints_for(&model, wiring, ranks_modes)
    }

    fn placed_port_constraints_for(
        &self,
        model: &Model,
        wiring: Option<&port_pools::PoolWiring>,
        ranks_modes: bool,
    ) -> Result<Option<ConstraintSet>> {
        if self.blocks.is_empty() || !self.is_captured_root(model) {
            return Ok(None);
        }
        let is_port = |entry: &Clause| {
            port_pools::named_pin(entry.obligation.property, entry.obligation.kind)
                || (ranks_modes
                    && entry.obligation.property == ConstraintProperty::PreferredMode
                    && entry.obligation.kind == ObjectKind::Net)
        };
        let placed_pool_clauses = self.has_only_placed_pool_clauses();
        let mut selector_clauses = Vec::new();
        let mut clauses = Vec::new();
        for (&term, scope) in &self.blocks {
            let port_entries: Vec<_> = scope
                .obligations
                .iter()
                .filter(|entry| is_port(entry))
                .collect();
            if port_entries.is_empty() {
                continue;
            }
            if port_entries.iter().any(|entry| {
                !entry.value_sets.is_empty()
                    || (entry.target_set.is_some()
                        && self.preferred_pin_selector(term, entry).is_none())
            }) {
                return Ok(None);
            }
            let inventory = if term == self.root_block && self.has_root_preferred_pin_selectors() {
                ensure!(
                    Self::placed_port_author(model, scope)? == model.root,
                    "saved pin selector has another declaring scope"
                );
                Some(port_pools::saved_pool_pin_inventory(
                    model,
                    wiring.context("saved preferred-port selector lacks its HDL pool wiring")?,
                )?)
            } else {
                None
            };
            for entry in &port_entries {
                if let Some(selector) = self.preferred_pin_selector(term, entry) {
                    let inventory = inventory
                        .as_ref()
                        .context("saved pin selector has no inventory")?;
                    let mut scoped_selector = selector.clone();
                    scoped_selector.scope = model.root.0;
                    for target in port_pools::preferred_pin_members(inventory, &scoped_selector)? {
                        selector_clauses.push(ConstraintObligation {
                            target,
                            ..entry.obligation.clone()
                        });
                    }
                }
            }
            if !port_entries.iter().any(|entry| entry.target_set.is_none()) {
                continue;
            }
            let authors = if (placed_pool_clauses || ranks_modes) && scope.placements != "1" {
                Self::placed_port_authors(model, scope)?
            } else {
                BTreeMap::from([(Self::placed_port_author(model, scope)?, 1)])
            };
            for (term, population) in authors {
                for ordinal in 0..population {
                    let prefix = model
                        .family_path_at(term, ordinal)?
                        .context("saved port block has no placement")?;
                    clauses.extend(
                        port_entries
                            .iter()
                            .filter(|entry| entry.target_set.is_none())
                            .map(|entry| (entry.ordinal, prefix.clone(), entry.obligation.clone())),
                    );
                }
            }
        }
        let root = port_pools::merge_root_pin_preferences(&self.root, selector_clauses)?;
        clauses.sort_by_key(|(ordinal, _, _)| *ordinal);
        port_pools::merge_placed_port_constraints_for(
            &root,
            clauses
                .into_iter()
                .map(|(_, p, clause)| (p, clause))
                .collect(),
            ranks_modes,
        )
    }

    /// Project the complete named ranked constraints using each original
    /// block's one proved placement and the same placement law as source.
    pub(crate) fn effective_ranked_constraints(
        &self,
        stored: &StoredModel,
    ) -> Result<Option<ConstraintSet>> {
        use fabric_verilog::constraints::ScopedClause;

        let model = &stored.model;
        if !self.is_captured_root(model) {
            return Ok(None);
        }
        if self.blocks.is_empty() {
            return Ok(Some(self.root.clone()));
        }
        if let Some((_, rules)) = self.ranked_root_net_sets() {
            return self.named_ranked_selector_constraints(stored, rules);
        }
        let has_selectors = self.has_root_preferred_pin_selectors();
        if has_selectors
            || (self.has_only_placed_pool_clauses()
                && self.blocks.values().any(|scope| scope.placements != "1"))
        {
            let wiring = has_selectors
                .then(|| -> Result<port_pools::PoolWiring> {
                    let value = stored
                        .producer
                        .get(port_pools::FACT)
                        .context("saved preferred-port selector lacks its HDL pool wiring")?;
                    Ok(port_pools::PoolWiring::deserialize(value)?)
                })
                .transpose()?;
            let placed = self.placed_port_constraints(model, wiring.as_ref())?;
            if let Some(constraints) = &placed {
                constraints.validate_source_origins()?;
            }
            return Ok(placed);
        }
        let mut placed = Vec::new();
        let mut authors = BTreeSet::new();
        for scope in self.blocks.values() {
            if !scope.domains.is_empty()
                || scope.obligations.iter().any(|entry| {
                    entry.target_set.is_some()
                        || !entry.value_sets.is_empty()
                        || entry.obligation.kind == ObjectKind::Domain
                })
            {
                return Ok(None);
            }
            let Ok(term) = Self::placed_port_author(model, scope) else {
                return Ok(None);
            };
            if !authors.insert(term) {
                return Ok(None);
            }
            let Some(path) = model.family_path_at(term, 0)? else {
                return Ok(None);
            };
            for entry in &scope.obligations {
                let clause = ScopedClause::named(entry.obligation.clone());
                placed.push((
                    entry.ordinal,
                    crate::constraint_blocks::placed_obligation(&clause, &path)?,
                ));
            }
        }
        placed.sort_by_key(|(ordinal, _)| *ordinal);
        self.effective_constraints_with(placed.into_iter().map(|(_, clause)| clause))
            .map(Some)
    }

    fn named_ranked_selector_constraints(
        &self,
        stored: &StoredModel,
        rules: Vec<(&SetRef, &ConstraintObligation)>,
    ) -> Result<Option<ConstraintSet>> {
        let Some(assessments) = stored
            .producer
            .get("preference_assessments")
            .and_then(|value| value.as_array())
        else {
            return Ok(None);
        };
        // Use the existing named publication only as the materialization
        // bound. The saved selector digest and saved net names establish the
        // authored targets. Rank and cable choices supply no clause data.
        let named = assessments
            .iter()
            .filter(|row| row["property"] == "PreferredMode")
            .filter_map(|row| row["target"].as_str())
            .collect();
        let rebased: Vec<SetRef> = rules
            .iter()
            .map(|(selector, _)| {
                let mut rebased = (*selector).clone();
                rebased.scope = stored.model.root.0;
                rebased
            })
            .collect();
        let Some(targets) =
            super::net_bindings::names_within(stored, rebased.iter().collect(), &named)?
        else {
            return Ok(None);
        };
        let mut coalesced: Vec<ConstraintObligation> = Vec::new();
        let mut by_key: BTreeMap<(String, ObjectKind, ConstraintProperty), Vec<usize>> =
            BTreeMap::new();
        for ((_, rule), targets) in rules.into_iter().zip(targets) {
            for target in targets {
                let key = (target.clone(), rule.kind, rule.property);
                let indices = by_key.entry(key).or_default();
                if let Some(&idx) = indices.iter().find(|&&idx| {
                    let existing = &coalesced[idx];
                    existing.value == rule.value
                        && existing.is_default == rule.is_default
                        && existing.scope == rule.scope
                }) {
                    let existing = &mut coalesced[idx];
                    for origin in &rule.origins {
                        if !existing.origins.contains(origin) {
                            existing.origins.push(origin.clone());
                        }
                    }
                    existing.origins.sort();
                } else {
                    indices.push(coalesced.len());
                    let mut clause = rule.clone();
                    clause.target = target;
                    coalesced.push(clause);
                }
            }
        }
        self.effective_constraints_with(coalesced).map(Some)
    }

    fn effective_constraints_with(
        &self,
        placed: impl IntoIterator<Item = ConstraintObligation>,
    ) -> Result<ConstraintSet> {
        let mut result = self.root.clone();
        result.obligations = crate::constraint_blocks::merge_placed_obligations(
            &self.root,
            std::mem::take(&mut result.obligations),
            placed,
        )?;
        result.validate_source_origins()?;
        Ok(result)
    }

    fn ranked_passive_blocks_with_root(
        &self,
        root: &ConstraintSet,
    ) -> Option<Vec<RankedPassiveBlock<'_>>> {
        use super::super::passive_requirements::is_orthogonal_non_mode_clause;
        let mut clauses = BTreeMap::new();
        for (&author, scope) in &self.blocks {
            let mode_obligations: Vec<_> = scope
                .obligations
                .iter()
                .filter(|clause| !is_orthogonal_non_mode_clause(clause.obligation.property))
                .collect();
            if mode_obligations.is_empty() {
                continue;
            }
            if !scope.domains.is_empty()
                || mode_obligations
                    .iter()
                    .any(|clause| clause.target_set.is_some() || !clause.value_sets.is_empty())
            {
                return None;
            }
            clauses.insert(
                TermKey(author),
                mode_obligations
                    .into_iter()
                    .map(|clause| clause.obligation.clone())
                    .collect(),
            );
        }
        if clauses.is_empty() {
            return None;
        }
        let sets = super::super::passive_requirements::block_constraint_sets(root, clauses)?;
        let blocks = sets
            .into_iter()
            .map(|(author, constraints)| {
                let scope = &self.blocks[&author.0];
                RankedPassiveBlock {
                    author,
                    definition: &scope.definition,
                    placements: &scope.placements,
                    constraints,
                }
            })
            .collect();
        Some(blocks)
    }

    pub(crate) fn has_passive_mode_classes(&self) -> bool {
        !self.passive_mode_scopes.is_empty()
    }

    pub(crate) fn passive_mode_terms(
        &self,
        model: &Model,
        author: TermKey,
    ) -> Result<BTreeSet<TermKey>> {
        let scope = self
            .blocks
            .get(&author.0)
            .context("passive mode declaration is absent")?;
        let bindings = self
            .passive_mode_scopes
            .get(&author.0)
            .context("passive mode declaration has no placing types")?;
        let mut result = BTreeSet::new();
        let mut count = 0u128;
        for binding in bindings {
            let term = TermKey(binding.term);
            ensure!(
                term != model.root
                    && model.terms.get(&term).is_some_and(|entry| {
                        entry.variant_of.is_none() && entry.label == binding.definition
                    })
                    && (self.passive_mode_scopes.len() == 1
                        || binding.definition == scope.definition
                        || super::super::specialize::is_derived_block(
                            &scope.definition,
                            &binding.definition,
                        ))
                    && result.insert(term),
                "saved ranked passive path has a different declaring block"
            );
            count = count
                .checked_add(
                    *model
                        .placement_counts
                        .get(&term)
                        .filter(|&&n| n > 0)
                        .context("passive mode class has no placements")?,
                )
                .context("passive mode scope population overflow")?;
        }
        ensure!(
            count == scope.placements.parse::<u128>()?,
            "saved ranked passive path has a different declaring block population"
        );
        Ok(result)
    }

    pub(crate) fn has_scoped_stock_clauses(&self) -> bool {
        self.blocks.values().any(|scope| {
            scope.obligations.iter().any(|clause| {
                crate::verilog_link_requests::stock_property(clause.obligation.property)
            })
        })
    }

    pub(crate) fn has_scoped_cell_stock_clauses(&self) -> bool {
        self.blocks.values().any(|scope| {
            scope.obligations.iter().any(|clause| {
                crate::verilog_link_requests::stock_property(clause.obligation.property)
                    && clause.obligation.kind == ObjectKind::Cell
            })
        })
    }

    pub(crate) fn has_scoped_net_stock_clauses(&self) -> bool {
        self.blocks.values().any(|scope| {
            scope.obligations.iter().any(|clause| {
                crate::verilog_link_requests::stock_property(clause.obligation.property)
                    && clause.obligation.kind != ObjectKind::Cell
            })
        })
    }

    pub(crate) fn root_block(&self) -> u32 {
        self.root_block
    }

    pub(crate) fn is_captured_root(&self, model: &Model) -> bool {
        if self.root_block == model.root.0 {
            return self.blocks.get(&self.root_block).is_none_or(|scope| {
                model.terms.get(&model.root).is_some_and(|root_term| {
                    root_term.variant_of.is_none()
                        && Self::is_placed_author(&root_term.label, &scope.definition)
                })
            });
        }
        let Some(root_term) = model.terms.get(&model.root) else {
            return false;
        };
        if root_term.variant_of.is_some() {
            return false;
        }
        if let Some(scope) = self.blocks.get(&self.root_block) {
            return Self::is_placed_author(&root_term.label, &scope.definition);
        }
        if self.blocks.iter().any(|(&id, scope)| {
            id != self.root_block && Self::is_placed_author(&root_term.label, &scope.definition)
        }) {
            return false;
        }
        !self.plane_scopes.is_empty()
            || !self.passive_mode_scopes.is_empty()
            || model
                .terms
                .values()
                .any(|t| t.variant_of.is_some() || t.label.contains("@[") || t.label.contains("@#"))
    }

    pub(crate) fn block_scopes(&self) -> impl Iterator<Item = (u32, &str, &str, &[Clause])> {
        self.blocks.iter().map(|(&id, scope)| {
            (
                id,
                scope.definition.as_str(),
                scope.placements.as_str(),
                scope.obligations.as_slice(),
            )
        })
    }

    pub(crate) fn effective_authors(
        model: &Model,
        author: TermKey,
        definition: &str,
        expected_placements: &str,
    ) -> Result<Vec<TermKey>> {
        let expected: u128 = expected_placements.parse()?;
        if expected == 0 {
            return Ok(Vec::new());
        }
        if model
            .terms
            .get(&author)
            .is_some_and(|t| t.variant_of.is_none() && t.label == definition)
        {
            let count: u128 = model
                .terms
                .iter()
                .filter(|(&k, t)| k == author || t.variant_of == Some(author))
                .filter_map(|(k, _)| model.placement_counts.get(k))
                .copied()
                .sum();
            if count == expected {
                return Ok(vec![author]);
            }
        }
        let bases: Vec<TermKey> = model
            .terms
            .iter()
            .filter(|(_, t)| t.variant_of.is_none() && Self::is_placed_author(&t.label, definition))
            .map(|(k, _)| *k)
            .collect();
        let total: u128 = model
            .terms
            .iter()
            .filter(|(k, t)| bases.contains(k) || t.variant_of.is_some_and(|b| bases.contains(&b)))
            .filter_map(|(k, _)| model.placement_counts.get(k))
            .copied()
            .sum();
        ensure!(
            total == expected,
            "captured constraint block {definition} placement count differs ({total} vs {expected})"
        );
        Ok(bases)
    }

    pub(crate) fn validate(&self, sources: &[SourceArtifact]) -> Result<()> {
        ensure!(
            self.root.profile == fabric_verilog::tcl_tool::TCL_PROFILE
                && !self.root.tcl_version.is_empty()
                && self.root.tcl_version != "not_invoked"
                && !self.root.source_documents.is_empty(),
            "constraint evaluation has no captured Tcl identity"
        );
        for digest in self.root.source_documents.values() {
            ensure!(
                sources
                    .iter()
                    .any(|source| source.kind == "constraint" && &source.sha256 == digest),
                "constraint evaluation names an uncaptured source digest"
            );
        }
        let mut root_domains = BTreeSet::new();
        let mut ordinals = BTreeSet::new();
        for (&author, scope) in &self.blocks {
            ensure!(
                !scope.definition.is_empty() && scope.placements.parse::<u128>().is_ok(),
                "constraint evaluation has an invalid declaring block"
            );
            for entry in &scope.obligations {
                let clause = &entry.obligation;
                ensure!(
                    ordinals.insert(entry.ordinal)
                        && match &entry.target_set {
                            Some(set) => {
                                set.kind == clause.kind
                                    && set.marker() == clause.target
                                    && set.scope == author
                            }
                            None => true,
                        }
                        && entry.value_sets.iter().all(|set| set.scope == author),
                    "constraint evaluation has an invalid scoped clause identity"
                );
                self.validate_origins(&clause.origins)?;
                if entry.target_set.is_none()
                    && clause.kind == ObjectKind::Domain
                    && clause.property == ConstraintProperty::ReachabilityTerminals
                {
                    root_domains.insert(clause.target.clone());
                }
            }
            for entry in &scope.domains {
                entry.domain.validate()?;
                self.validate_origins(&entry.domain.origins)?;
            }
        }
        ensure!(
            ordinals.iter().copied().eq(0..ordinals.len()),
            "constraint evaluation has a missing scoped clause ordinal"
        );
        let mut effective = BTreeSet::new();
        for (&author, terms) in &self.plane_scopes {
            ensure!(
                !terms.is_empty()
                    && terms.windows(2).all(|pair| pair[0].term < pair[1].term)
                    && terms
                        .iter()
                        .all(|term| !term.definition.is_empty() && effective.insert(term.term))
                    && self
                        .blocks
                        .get(&author)
                        .is_some_and(|scope| scope.obligations.iter().any(|entry| {
                            plane_members::is_plane_members(
                                entry.obligation.kind,
                                entry.obligation.property,
                            )
                        })),
                "constraint evaluation has an invalid scoped plane binding"
            );
        }
        let mut bound_terms = BTreeSet::new();
        ensure!(
            self.passive_mode_scopes.is_empty()
                || (self.passive_mode_scopes.keys().eq(self
                    .blocks
                    .iter()
                    .filter(|(_, scope)| scope.obligations.iter().any(|entry| {
                        !super::super::passive_requirements::is_orthogonal_non_mode_clause(
                            entry.obligation.property,
                        )
                    }))
                    .map(|(author, _)| author))
                    && self.passive_mode_scopes.values().all(|terms| {
                        !terms.is_empty()
                            && terms.windows(2).all(|pair| pair[0].term < pair[1].term)
                            && terms.iter().all(|binding| {
                                !binding.definition.is_empty() && bound_terms.insert(binding.term)
                            })
                    })),
            "constraint evaluation has an invalid passive-mode scope binding"
        );
        self.root.validate_source_origins_with(&root_domains)?;
        if let Some(indices) = &self.retained_root {
            ensure!(
                indices.windows(2).all(|pair| pair[0] < pair[1])
                    && indices
                        .last()
                        .is_none_or(|&last| last < self.root.obligations.len()),
                "constraint evaluation has invalid retained root references"
            );
        }
        Ok(())
    }

    fn validate_origins(
        &self,
        origins: &[fabric_verilog::constraints::ConstraintOrigin],
    ) -> Result<()> {
        ensure!(
            origins.iter().all(|origin| {
                origin.line != Some(0) && self.root.source_documents.contains_key(&origin.file)
            }),
            "constraint evaluation scope lacks its captured source document"
        );
        Ok(())
    }
}
