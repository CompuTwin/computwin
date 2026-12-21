//! Flat expansion of module-scoped constraints (RT-ARCH-814 step 4b.3a).
//!
//! The evaluator runs each `current_block` body once per term of the block tree and returns clauses
//! relative to the block ([`Evaluated`]). This repeats every relative clause over the placements of
//! its term, in flat instance order, into the ordinary [`ConstraintSet`] every flat consumer reads:
//!
//! - a target and the paths in a value get the placement path as prefix (the block itself is the
//!   placement path), and the clause records its authoring placement as `scope`;
//! - a domain created in a block is named `<placement path>:<local name>`. A domain that another
//!   domain includes is a piece: it only contributes members, has no name of its own and no
//!   reachability obligation. A domain that nothing includes is a claim, listing the union of the
//!   pins of its own terminals and of every domain it includes;
//! - a domain is owned by the deepest scope that holds all its terminals: a block-declared claim
//!   whose terminals all lie in one child scope is an error naming that block;
//! - two clauses on one target and singleton property must agree in value (and, for a position, in
//!   scope): equal ones merge their origins, unequal ones are a hard conflict naming both origins.
use anyhow::{anyhow, bail, ensure, Context, Result};
use fabric_verilog::{
    block_tree::BlockTree,
    constraint_diagnostics::{source_reference, ConstraintFailure, ConstraintFailureClass},
    constraints::{
        metadata, ConflictingRequirements, ConstraintObligation, ConstraintProperty, ConstraintSet,
        ConstraintValue, Evaluated, ObjectKind, ScopedClause, ScopedDomain,
    },
    elaborate::Instance,
    identity::HierarchyPath,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// `<placement>/<relative>`; the block itself (empty relative path) is the placement.
fn join(placement: &str, relative: &str) -> String {
    match (placement.is_empty(), relative.is_empty()) {
        (true, _) => relative.to_owned(),
        (false, true) => placement.to_owned(),
        (false, false) => format!("{placement}/{relative}"),
    }
}

/// The flat name of a domain of a block placed at `placement`.
fn domain_name(placement: &str, local: &str) -> String {
    format!("{placement}:{local}")
}

/// Split `<relative cell path>:<name>` at its last `:` (a local name never holds one).
fn split_reference(reference: &str) -> Result<(&str, &str)> {
    let at = reference
        .rfind(':')
        .with_context(|| format!("domain reference {reference} has no scope"))?;
    Ok((&reference[..at], &reference[at + 1..]))
}

struct Expander<'a> {
    tree: &'a BlockTree,
    names: Vec<&'a str>,
    index: HashMap<&'a str, u32>,
    /// Rendered relative cell path to child term, per term, built when first needed.
    cells: HashMap<u32, HashMap<String, u32>>,
    declared: HashMap<(u32, &'a str), &'a ScopedDomain>,
    /// Own terminals of a domain: the pins of its `RT_REACHABILITY_TERMINALS` clause.
    own_pins: HashMap<(u32, &'a str), &'a [String]>,
    /// Flattened terminals relative to the declaring block, per domain.
    members: HashMap<(u32, &'a str), Vec<String>>,
}

impl<'a> Expander<'a> {
    fn cell_map(&mut self, term: u32) -> &HashMap<String, u32> {
        let tree = self.tree;
        let names = &self.names;
        let index = &self.index;
        self.cells.entry(term).or_insert_with(|| {
            tree.types[names[term as usize]]
                .cells
                .iter()
                .map(|cell| {
                    (
                        HierarchyPath(cell.segments.clone()).canonical(),
                        index[cell.module_type.as_str()],
                    )
                })
                .collect()
        })
    }

    /// The first own cell that matches `path` at a `/` boundary, then the whole path as one cell:
    /// the rule of `build::constraints::resolve` and of the evaluator's walk. Returns the child term
    /// and the rest of the path after the cell (empty when the path is the cell).
    fn enter<'p>(&mut self, term: u32, path: &'p str) -> Option<(u32, &'p str)> {
        let map = self.cell_map(term);
        for (at, _) in path.match_indices('/') {
            if let Some(&child) = map.get(&path[..at]) {
                return Some((child, &path[at + 1..]));
            }
        }
        map.get(path).map(|&child| (child, ""))
    }

    /// The term a chain of own cells reaches.
    fn term_of(&mut self, mut term: u32, mut path: &str) -> Option<u32> {
        while !path.is_empty() {
            let (child, rest) = self.enter(term, path)?;
            term = child;
            path = rest;
        }
        Some(term)
    }

    /// The child cell, if any, whose scope holds a terminal at `path` below `term`: the first own
    /// cell that has cells of its own and under which `path` goes deeper than a port of that cell.
    fn child_scope(&mut self, term: u32, path: &str) -> Option<String> {
        let (child, at) = {
            let map = self.cell_map(term);
            path.match_indices('/')
                .find_map(|(at, _)| map.get(&path[..at]).map(|&child| (child, at)))?
        };
        // A port of the cell is a terminal of this block; a path that enters one of the cell's own
        // cells is inside the cell's scope.
        self.enter(child, &path[at + 1..])
            .map(|_| path[..at].to_owned())
    }

    /// The terminals of a domain relative to its block: its own pins and, through each included
    /// domain of a scope below, that domain's terminals under the child's relative path.
    fn members_of(&mut self, term: u32, name: &'a str, depth: usize) -> Result<Vec<String>> {
        if let Some(done) = self.members.get(&(term, name)) {
            return Ok(done.clone());
        }
        ensure!(depth <= 256, "network domain inclusion is too deep");
        let domain = self
            .declared
            .get(&(term, name))
            .copied()
            .with_context(|| format!("undeclared network domain {name}"))?;
        let mut all: BTreeSet<String> = self
            .own_pins
            .get(&(term, name))
            .map(|pins| pins.iter().cloned().collect())
            .unwrap_or_default();
        for reference in &domain.includes {
            let (relative, local) = split_reference(reference)?;
            let child = self.term_of(term, relative).with_context(|| {
                format!(
                    "domain {name} includes {reference}, whose scope {relative} is not a cell below it"
                )
            })?;
            ensure!(
                self.declared.contains_key(&(child, local)),
                "domain {name} includes undeclared domain {reference}"
            );
            for member in self.members_of(child, local, depth + 1)? {
                all.insert(join(relative, &member));
            }
        }
        let all: Vec<String> = all.into_iter().collect();
        self.members.insert((term, name), all.clone());
        Ok(all)
    }
}

fn value_text(value: &ConstraintValue) -> String {
    match value {
        ConstraintValue::Unsigned(v) => v.to_string(),
        ConstraintValue::PositionMm { coordinates } => {
            format!(
                "{{{} {} {}}}",
                coordinates[0], coordinates[1], coordinates[2]
            )
        }
        ConstraintValue::RotationUdeg { rotation_udeg } => {
            fabric_model::internal_topology::format_micro_degrees(*rotation_udeg)
        }
        ConstraintValue::OrientationAxes { x_axis, y_axis } => format!(
            "x {} y {}",
            crate::placement_frame::describe_vector(x_axis),
            crate::placement_frame::describe_vector(y_axis)
        ),
        ConstraintValue::Text(v) => v.clone(),
        ConstraintValue::CellReferences { cells } => cells.join(" "),
        ConstraintValue::PinReferences { pins } => format!("{} pins", pins.len()),
        other => format!("{other:?}"),
    }
}

/// Prefix the path portion of an explicitly typed member with its placing block.
pub(crate) fn placed_plane_member(placement: &str, element: &str) -> Result<String> {
    let (kind, path) = element
        .split_once(':')
        .context("malformed scoped plane element reference")?;
    Ok(format!("{kind}:{}", join(placement, path)))
}

/// Resolve a named scoped obligation at one physical placement.
pub(crate) fn placed_obligation(
    obligation: &ScopedClause,
    placement: &str,
) -> Result<ConstraintObligation> {
    let value = match &obligation.value {
        ConstraintValue::CellReferences { cells } => ConstraintValue::CellReferences {
            cells: cells
                .iter()
                .map(|cell| {
                    ensure!(
                        !(cell.is_empty() && placement.is_empty()),
                        "the top block has no cell path to reference"
                    );
                    Ok(join(placement, cell))
                })
                .collect::<Result<_>>()?,
        },
        ConstraintValue::PinReferences { pins } => ConstraintValue::PinReferences {
            pins: pins.iter().map(|pin| join(placement, pin)).collect(),
        },
        ConstraintValue::Alternatives(elements)
            if obligation.kind == ObjectKind::Plane
                && obligation.property == ConstraintProperty::PlaneElements =>
        {
            ConstraintValue::Alternatives(
                elements
                    .iter()
                    .map(|element| placed_plane_member(placement, element))
                    .collect::<Result<_>>()?,
            )
        }
        other => other.clone(),
    };
    let target = obligation.path()?;
    Ok(ConstraintObligation {
        target: if obligation.kind == ObjectKind::Plane
            && obligation.property == ConstraintProperty::PlaneElements
        {
            target.to_owned()
        } else {
            join(placement, target)
        },
        kind: obligation.kind,
        property: obligation.property,
        value,
        origins: obligation.origins.clone(),
        is_default: obligation.is_default,
        scope: Some(placement.to_owned()),
    })
}

pub(crate) fn conflict(
    constraints: &ConstraintSet,
    kept: &ConstraintObligation,
    other: &ConstraintObligation,
) -> anyhow::Error {
    let describe = |clause: &ConstraintObligation| {
        let scope = clause
            .scope
            .as_deref()
            .map_or_else(|| "root".to_owned(), |scope| format!("block {scope}"));
        format!(
            "{} from {} ({scope})",
            value_text(&clause.value),
            clause.source_description()
        )
    };
    let mut failure = ConstraintFailure::message(
        ConstraintFailureClass::ConflictingRequirements,
        format!(
            "conflicting {} on {}: {} versus {}",
            kept.property.name(),
            kept.target,
            describe(kept),
            describe(other)
        ),
    )
    .with_obligations([kept, other], constraints);
    failure.diagnostics[0].source_refs = kept
        .origins
        .iter()
        .chain(&other.origins)
        .filter_map(|origin| source_reference(origin, &constraints.source_documents))
        .collect();
    anyhow::Error::new(ConflictingRequirements(failure))
}

/// Repeat the clauses and domains written in `current_block` bodies over the placements of their
/// terms and fold them into the root constraint set.
pub fn expand(
    evaluated: Evaluated,
    tree: &BlockTree,
    instances: &[Instance],
) -> Result<ConstraintSet> {
    let Evaluated {
        mut root,
        scoped,
        scoped_domains,
        ..
    } = evaluated;
    let names: Vec<&str> = tree.types.keys().map(String::as_str).collect();
    let term_of_type: HashMap<&str, u32> = names
        .iter()
        .enumerate()
        .map(|(i, name)| (*name, i as u32))
        .collect();
    let top = term_of_type[tree.top.as_str()];

    // Placements, in flat instance order, of the terms that carry scoped clauses or domains.
    let needed: BTreeSet<u32> = scoped
        .iter()
        .map(|clause| clause.term)
        .chain(scoped_domains.iter().map(|domain| domain.term))
        .collect();
    let mut placements: HashMap<u32, Vec<String>> = HashMap::new();
    if needed.contains(&top) {
        placements.entry(top).or_default().push(String::new());
    }
    for instance in instances {
        if let Some(&term) = term_of_type.get(instance.module_type.as_str()) {
            if needed.contains(&term) {
                placements
                    .entry(term)
                    .or_default()
                    .push(instance.path.canonical());
            }
        }
    }
    let placed = |term: u32| placements.get(&term).map_or(&[][..], Vec::as_slice);

    let mut expander = Expander {
        tree,
        index: term_of_type.clone(),
        names,
        cells: HashMap::new(),
        declared: scoped_domains
            .iter()
            .map(|domain| ((domain.term, domain.domain.name.as_str()), domain))
            .collect(),
        own_pins: HashMap::new(),
        members: HashMap::new(),
    };
    ensure!(
        expander.declared.len() == scoped_domains.len(),
        "duplicate scoped network domain"
    );
    for clause in &scoped {
        let obligation = &clause.obligation;
        if obligation.kind != ObjectKind::Domain {
            continue;
        }
        let target = obligation.path()?;
        let key = (clause.term, target);
        ensure!(
            expander.declared.contains_key(&key),
            "clause on undeclared network domain {target}"
        );
        if obligation.property == ConstraintProperty::ReachabilityTerminals {
            let ConstraintValue::PinReferences { pins } = &obligation.value else {
                bail!("RT_REACHABILITY_TERMINALS requires pins");
            };
            expander.own_pins.insert(key, pins);
        }
    }

    // Which flat domain includes which: a domain is included by at most one, across every enclosing
    // scope. An included domain is a piece, not a claim.
    let mut included_by: HashMap<String, String> = HashMap::new();
    for domain in &scoped_domains {
        for reference in &domain.includes {
            let (relative, local) = split_reference(reference)?;
            for placement in placed(domain.term) {
                let child = domain_name(&join(placement, relative), local);
                let includer = domain_name(placement, &domain.domain.name);
                if let Some(previous) = included_by.insert(child.clone(), includer.clone()) {
                    ensure!(
                        previous == includer,
                        "network domain {child} is included by both {previous} and {includer}; a domain is included by at most one domain"
                    );
                }
            }
        }
    }

    // Claims: the domains nothing includes, each with the union of its terminals.
    for domain in &scoped_domains {
        let mut claimed = false;
        for placement in placed(domain.term) {
            let flat = domain_name(placement, &domain.domain.name);
            if included_by.contains_key(&flat) {
                continue;
            }
            claimed = true;
            ensure!(
                root.domains.get(&flat).is_none(),
                "duplicate network domain declaration {flat}"
            );
            root.domains.insert(
                flat.clone(),
                fabric_verilog::constraint_domains::NetworkDomain {
                    name: flat.clone(),
                    origins: domain.domain.origins.clone(),
                },
            );
        }
        if claimed {
            check_ownership(&mut expander, domain)?;
        }
    }

    let mut expanded: Vec<ConstraintObligation> = Vec::new();
    for clause in &scoped {
        let obligation = &clause.obligation;
        // The flat expansion lists placements and has no set form: a clause on a set is an error
        // naming the property.
        let target = obligation.path()?;
        for placement in placed(clause.term) {
            if obligation.kind == ObjectKind::Domain {
                let flat = domain_name(placement, target);
                let included = included_by.get(&flat);
                if obligation.property == ConstraintProperty::ReachabilityTerminals {
                    if included.is_some() {
                        continue;
                    }
                    let members = expander.members_of(clause.term, target, 0)?;
                    expanded.push(ConstraintObligation {
                        target: flat,
                        kind: ObjectKind::Domain,
                        property: obligation.property,
                        value: ConstraintValue::PinReferences {
                            pins: members.iter().map(|pin| join(placement, pin)).collect(),
                        },
                        origins: obligation.origins.clone(),
                        is_default: obligation.is_default,
                        scope: Some(placement.clone()),
                    });
                    continue;
                }
                if let Some(includer) = included {
                    bail!(
                        "{}: {} on {flat}: a domain included by {includer} is a piece of that domain and carries no requirement of its own",
                        obligation.origins.first().map_or_else(String::new, ToString::to_string),
                        obligation.property.name()
                    );
                }
                expanded.push(ConstraintObligation {
                    target: flat,
                    scope: Some(placement.clone()),
                    ..obligation.as_obligation()?
                });
                continue;
            }
            expanded.push(placed_obligation(obligation, placement)?);
        }
    }

    let kept = std::mem::take(&mut root.obligations);
    root.obligations = merge_placed_obligations(&root, kept, expanded)?;
    root.validate_source_origins()
        .map_err(|error| anyhow!("{error}"))?;
    Ok(root)
}

/// Merge clauses on resolved targets. An explicit singleton must agree with the
/// previous value; cumulative properties keep all their clauses in source order.
pub(crate) fn merge_placed_obligations(
    constraints: &ConstraintSet,
    mut kept: Vec<ConstraintObligation>,
    placed: impl IntoIterator<Item = ConstraintObligation>,
) -> Result<Vec<ConstraintObligation>> {
    let mut at: BTreeMap<(String, ObjectKind, ConstraintProperty), usize> = kept
        .iter()
        .enumerate()
        .map(|(i, o)| ((o.target.clone(), o.kind, o.property), i))
        .collect();
    for clause in placed {
        let key = (clause.target.clone(), clause.kind, clause.property);
        let singleton =
            metadata(clause.property).2 && clause.property != ConstraintProperty::PlaneElements;
        match at.get(&key) {
            Some(&index) if singleton && !clause.is_default => {
                let previous = &mut kept[index];
                // The scope only means something to a position or a turn, which are relative to it; every other
                // value is absolute once expanded, so equal values agree whatever wrote them.
                let same_scope = previous.scope == clause.scope
                    || !crate::verilog_placement::is_frame_property(clause.property);
                if previous.value == clause.value && same_scope {
                    for origin in clause.origins {
                        if !previous.origins.contains(&origin) {
                            previous.origins.push(origin);
                        }
                    }
                } else {
                    return Err(conflict(constraints, previous, &clause));
                }
            }
            _ => {
                at.insert(key, kept.len());
                kept.push(clause);
            }
        }
    }
    for clause in &mut kept {
        clause.origins.sort();
    }
    kept.sort_by(|a, b| (&a.target, a.kind, a.property).cmp(&(&b.target, b.kind, b.property)));
    Ok(kept)
}

/// Decision 15: a block-declared domain is owned by the deepest scope that holds all its terminals.
/// When every terminal lies below one child cell, the domain belongs in that child's block.
fn check_ownership<'a>(expander: &mut Expander<'a>, domain: &'a ScopedDomain) -> Result<()> {
    let name = domain.domain.name.as_str();
    let terminals = expander.members_of(domain.term, name, 0)?;
    let mut only: Option<String> = None;
    for terminal in &terminals {
        match expander.child_scope(domain.term, terminal) {
            None => return Ok(()),
            Some(child) => match &only {
                None => only = Some(child),
                Some(seen) if *seen == child => {}
                Some(_) => return Ok(()),
            },
        }
    }
    let Some(child) = only else {
        return Ok(());
    };
    let child_term = expander
        .term_of(domain.term, &child)
        .context("child scope names no cell")?;
    let origin = domain
        .domain
        .origins
        .first()
        .map_or_else(String::new, ToString::to_string);
    bail!(
        "{origin}: network domain {name} is declared in block {} but all its terminals lie in its child {child}; the deepest scope that holds all of them owns a domain, so declare it in the {} block",
        expander.names[domain.term as usize],
        expander.names[child_term as usize]
    )
}
