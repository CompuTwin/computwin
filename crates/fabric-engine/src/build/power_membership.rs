//! Exact budget membership beside the grouped power assessment.
mod scoped;
use crate::model_store::StoredModel;
use anyhow::{ensure, Context, Result};
use fabric_model::normalized::{Model, TermKey};
use fabric_model::power::{PowerBudgetAssessment, PowerBudgetDisclosure, PowerMemberAssessment};
use fabric_verilog::specification::{Scalar, Unit};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub const FACT: &str = "power_budget_membership";
pub const POLICY_FACT: &str = "power_budget_authored_caps";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AuthoredPolicy {
    pub declaring_term: u32,
    pub caps_milliwatts: Vec<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Membership {
    pub scopes: BTreeMap<String, Scope>,
    pub nodes: BTreeMap<String, Node>,
    /// Persisted separately so old membership facts retain the same encoding.
    #[serde(skip)]
    pub policies: BTreeMap<String, AuthoredPolicy>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Scope {
    /// Absolute cell ordinals of the first placement, as named by the assessment.
    pub chain: Vec<u32>,
    /// Explicit authored paths below the scope. Set selectors use the DAG below instead.
    pub explicit: Vec<Vec<u32>>,
    pub sets: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Node {
    pub term: u32,
    pub member: bool,
    /// Half-open own-cell ranges sharing a child node.
    pub runs: Vec<([u32; 2], String)>,
}

impl Membership {
    pub fn record_set(&mut self, arena: &super::set_nodes::SetArena, key: &str) {
        if self.nodes.contains_key(key) {
            return;
        }
        let view = arena.view(key);
        let runs: Vec<_> = view
            .runs
            .into_iter()
            .map(|(run, child)| ([run.start, run.end], child))
            .collect();
        for (_, child) in &runs {
            self.record_set(arena, child);
        }
        self.nodes.insert(
            key.to_owned(),
            Node {
                term: view.term.0,
                member: view.own,
                runs,
            },
        );
    }
}

struct ReadSelection<'a> {
    model: &'a Model,
    selection: &'a Membership,
    limit: usize,
    paths: BTreeMap<Vec<u32>, TermKey>,
}

impl ReadSelection<'_> {
    fn insert(&mut self, path: &[u32], term: TermKey) -> Result<()> {
        ensure!(
            self.paths.len() < self.limit,
            "stored power-budget selection exceeds its member count"
        );
        ensure!(
            self.paths.insert(path.to_vec(), term).is_none(),
            "duplicate stored power-budget member"
        );
        Ok(())
    }

    fn visit(&mut self, node: &str, term: TermKey, path: &mut Vec<u32>) -> Result<()> {
        let node = self
            .selection
            .nodes
            .get(node)
            .context("missing stored power-budget set node")?;
        ensure!(
            node.term == term.0,
            "stored power-budget set has the wrong child term"
        );
        ensure!(path.len() <= 256, "stored power-budget set is too deep");
        if node.member {
            ensure!(
                node.runs.is_empty(),
                "overlapping stored power-budget members"
            );
            return self.insert(path, term);
        }
        ensure!(!node.runs.is_empty(), "empty stored power-budget set node");
        let cells = self.model.cells_of(term);
        let mut previous = 0;
        for ([start, end], child) in &node.runs {
            ensure!(
                *start >= previous && start < end && (*end as usize) <= cells.len(),
                "invalid stored power-budget cell run"
            );
            previous = *end;
            for ordinal in *start..*end {
                path.push(ordinal);
                self.visit(child, cells[ordinal as usize].child, path)?;
                path.pop();
            }
        }
        Ok(())
    }
}

fn selection(stored: &StoredModel) -> Result<Membership> {
    let fact = stored
        .producer
        .get(FACT)
        .context("exact power-budget membership was not stored in this model")?;
    Ok(serde_json::from_value(fact.clone())?)
}

fn assessments(stored: &StoredModel) -> Result<Vec<PowerBudgetAssessment>> {
    Ok(serde_json::from_value(
        stored
            .producer
            .get("power_budgets")
            .context("missing stored power budgets")?
            .get("assessments")
            .context("missing stored power assessments")?
            .clone(),
    )?)
}

/// The archived authoring capture declares budgets below a placing term.
pub fn has_scoped_budgets(stored: &StoredModel) -> bool {
    super::scoped::evaluation_capture::Capture::has_scoped_power(stored)
}

/// Re-derive root budgets and captured block-local budget families. Each
/// member's specification supplies its draw, and the normalized hierarchy
/// determines where each author's budget applies.
pub fn checked_explicit_budgets(
    stored: &StoredModel,
) -> Result<Option<Vec<PowerBudgetDisclosure>>> {
    let Some(families) = scoped::read(stored)? else {
        return Ok(None);
    };
    let policy = stored.producer.get(POLICY_FACT);
    if policy.is_none() && !stored.producer.contains_key("power_budgets") {
        ensure!(families.is_empty(), "missing stored scoped power budgets");
        return Ok(Some(Vec::new()));
    }
    let Some(policy) = policy else {
        return Ok(None);
    };
    let policy: BTreeMap<String, AuthoredPolicy> = serde_json::from_value(policy.clone())?;
    let selection = selection(stored)?;
    let budgets = assessments(stored)?;
    let scopes: BTreeSet<_> = budgets.iter().map(|budget| budget.scope.as_str()).collect();
    ensure!(
        !budgets.is_empty()
            && scopes.len() == budgets.len()
            && scopes.iter().copied().eq(policy.keys().map(String::as_str))
            && scopes
                .iter()
                .copied()
                .eq(selection.scopes.keys().map(String::as_str))
            && families.keys().all(|name| scopes.contains(name.as_str())),
        "stored power-budget scopes differ from their authored policy"
    );

    let mut checked = Vec::with_capacity(budgets.len());
    let mut complete = true;
    for budget in &budgets {
        let scope = &selection.scopes[&budget.scope];
        let authored = &policy[&budget.scope];
        if let Some(family) = families.get(&budget.scope) {
            family.verify(&budget.scope, authored, scope, budget)?;
            exact_members(
                stored,
                &selection,
                scope,
                budget.clone(),
                scope.explicit.len(),
            )?;
            checked.push(PowerBudgetDisclosure::assess(budget)?);
            continue;
        }
        if authored.declaring_term != stored.model.root.0 || budget.placements != 1 {
            complete = false;
            continue;
        }
        let cap = authored
            .caps_milliwatts
            .iter()
            .copied()
            .min()
            .context("missing authored power-budget cap clause")?;
        ensure!(
            cap == budget.effective_cap_milliwatts,
            "stored power budget {} disagrees with its authored cap",
            budget.scope
        );
        let proved = if scope.sets.is_empty() {
            exact_members(
                stored,
                &selection,
                scope,
                budget.clone(),
                scope.explicit.len(),
            )?
        } else {
            let Some(proved) =
                super::power_budgets::saved_sets::check(stored, &selection, scope, budget.clone())?
            else {
                complete = false;
                continue;
            };
            proved
        };
        checked.push(PowerBudgetDisclosure::assess(&proved)?);
    }
    if !complete {
        if let Some(capture) = super::scoped::evaluation_capture::Capture::read(stored)? {
            super::constraint_validation::verify_power_budgets(stored, Some(&capture))?;
            return Ok(Some(
                budgets
                    .iter()
                    .map(PowerBudgetDisclosure::assess)
                    .collect::<Result<Vec<_>>>()?,
            ));
        }
        return Ok(None);
    }
    Ok(Some(checked))
}

/// Read one named budget at its reported scope, within the explicit member limit. Does not
/// expand the model, even when the seal has no GraphIR. Membership is diagnostic producer
/// evidence, with exact identities and values checked against the stored model and assessment.
pub fn exact_budget(
    stored: &StoredModel,
    scope: &str,
    limit: usize,
) -> Result<PowerBudgetAssessment> {
    let selection = selection(stored)?;
    let model = &stored.model;
    let chain = model
        .chain_of_path(scope)
        .with_context(|| format!("no stored exact power budget at {scope}"))?;
    let families = scoped::read(stored)?;
    let mut matched = families
        .iter()
        .flat_map(|set| set.iter())
        .filter(|(_, family)| family.contains(model, &chain));
    let family = matched.next();
    ensure!(
        matched.next().is_none(),
        "ambiguous saved power budget at {scope}"
    );
    let representative = family.map_or(scope, |(name, _)| name.as_str());
    let address = selection
        .scopes
        .get(representative)
        .with_context(|| format!("no stored exact power budget at {scope}"))?;
    let mut budgets = assessments(stored)?
        .into_iter()
        .filter(|budget| budget.scope == representative);
    let mut budget = budgets
        .next()
        .context("missing assessment for stored budget scope")?;
    ensure!(
        budgets.next().is_none(),
        "duplicate assessment for stored budget scope"
    );
    if let Some((name, family)) = family {
        let policies: BTreeMap<String, AuthoredPolicy> = serde_json::from_value(
            stored
                .producer
                .get(POLICY_FACT)
                .context("missing stored scoped power-budget policy")?
                .clone(),
        )?;
        let policy = policies
            .get(name)
            .context("missing saved scoped budget policy")?;
        family.verify(name, policy, address, &budget)?;
        let mut address = address.clone();
        address.chain = chain;
        budget.placements = 1;
        for member in &mut budget.members {
            let local = member
                .cell
                .strip_prefix(representative)
                .and_then(|path| path.strip_prefix('/'))
                .context("stored power-budget member lies outside its representative scope")?;
            member.cell = format!("{scope}/{local}");
        }
        budget.scope = scope.to_owned();
        return exact_members(stored, &selection, &address, budget, limit);
    }
    exact_members(stored, &selection, address, budget, limit)
}

fn exact_members(
    stored: &StoredModel,
    selection: &Membership,
    address: &Scope,
    mut budget: PowerBudgetAssessment,
    limit: usize,
) -> Result<PowerBudgetAssessment> {
    let scope = budget.scope.as_str();
    let count = member_count(&budget);
    ensure!(
        count != 0 && count <= limit as u128,
        "power budget {scope} has {count} members, limit {limit}"
    );
    let model = &stored.model;
    let paths = member_paths(model, selection, address, scope, count as usize)?;
    let mut bindings = HashMap::new();
    let mut members = Vec::new();
    let mut actual = BTreeMap::new();
    let mut used = 0u128;
    for (relative, term) in paths {
        let mut chain = address.chain.clone();
        chain.extend(relative);
        let cell = model.chain_path(&chain)?;
        let binding = stored
            .bindings
            .terms
            .get(&term)
            .context("missing binding of stored power-budget member")?;
        let bound = match bindings.entry(binding) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(crate::verilog_persistence::bound_from_tables(
                    &stored.bindings.specifications,
                    &stored.bindings.bindings,
                    binding,
                )?)
            }
        };
        ensure!(
            bound.specification.facts.power_basis == Some(budget.basis),
            "stored power-budget member basis differs"
        );
        let power = bound
            .facts
            .get("power")
            .filter(|power| power.unit == Unit::Milliwatts)
            .and_then(|power| power.value)
            .context("missing milliwatt fact of stored power-budget member")?;
        let declared = bound
            .specification
            .facts
            .power
            .as_ref()
            .filter(|quantity| quantity.unit == Unit::Milliwatts)
            .context("missing declared milliwatt fact of stored power-budget member")?;
        ensure!(
            match &declared.value {
                Scalar::Literal { literal } => *literal == power,
                Scalar::Parameter { .. } => true,
                Scalar::Unknown { .. } => false,
            },
            "stored power-budget member contradicts its declared power"
        );
        let specification = bound.specification.id.clone();
        *actual.entry((specification.clone(), power)).or_insert(0u64) += 1;
        used += u128::from(power);
        members.push(PowerMemberAssessment {
            cell,
            specification,
            count: 1,
            power_milliwatts: power,
        });
    }
    let expected: BTreeMap<_, _> = budget
        .members
        .iter()
        .map(|member| {
            (
                (member.specification.clone(), member.power_milliwatts),
                member.count,
            )
        })
        .collect();
    let identities: BTreeSet<_> = members
        .iter()
        .map(|member| (&member.cell, &member.specification, member.power_milliwatts))
        .collect();
    ensure!(
        actual == expected
            && expected.len() == budget.members.len()
            && budget.members.iter().all(|member| identities.contains(&(
                &member.cell,
                &member.specification,
                member.power_milliwatts
            )))
            && used == u128::from(budget.used_milliwatts)
            && budget.used_milliwatts <= budget.effective_cap_milliwatts,
        "stored power-budget members disagree with the grouped assessment"
    );
    members.sort_by(|a, b| fabric_model::path_order::compare_paths(&a.cell, &b.cell));
    budget.members = members;
    Ok(budget)
}

fn member_count(budget: &PowerBudgetAssessment) -> u128 {
    budget
        .members
        .iter()
        .map(|member| u128::from(member.count))
        .sum()
}

fn member_paths(
    model: &Model,
    selection: &Membership,
    address: &Scope,
    scope: &str,
    count: usize,
) -> Result<BTreeMap<Vec<u32>, TermKey>> {
    ensure!(
        model.chain_path(&address.chain)? == scope,
        "stored power-budget scope path differs from its address"
    );
    let down = |mut term, chain: &[u32]| -> Result<TermKey> {
        for &cell in chain {
            term = model
                .cells_of(term)
                .get(cell as usize)
                .context("missing stored power-budget cell")?
                .child;
        }
        Ok(term)
    };
    let term = down(model.root, &address.chain)?;
    let mut reader = ReadSelection {
        model,
        selection,
        limit: count,
        paths: BTreeMap::new(),
    };
    for path in &address.explicit {
        reader.insert(path, down(term, path)?)?;
    }
    for set in &address.sets {
        reader.visit(set, term, &mut Vec::new())?;
    }
    ensure!(
        reader.paths.len() == count,
        "stored power-budget membership count differs from its assessment"
    );

    let mut paths = reader.paths.keys().peekable();
    while let Some(path) = paths.next() {
        ensure!(
            !path.is_empty() && !paths.peek().is_some_and(|next| next.starts_with(path)),
            "overlapping stored power-budget members"
        );
    }
    Ok(reader.paths)
}
