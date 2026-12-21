//! The authored portion of the flat hop capture for named network domains.
use super::{with_pin_binding, ClassBody, Domains};
use crate::build::{
    constraints::{self, Whole},
    BuildCx, Chain,
};
use crate::term_graph::TermGraphs;
use crate::verilog_hops::{relevant, TerminalBindingEvidence};
use anyhow::{ensure, Context, Result};
use fabric_model::normalized::TermKey;
use fabric_verilog::{
    constraints::{ConstraintObligation, ConstraintOrigin, ConstraintValue, Evaluated, ObjectKind},
    identity::HierarchyPath,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub(crate) const FACT: &str = "named_hop_capture";

/// An included domain, named relative to the including declaration's placement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Include {
    pub scope: HierarchyPath,
    pub term: u32,
    pub domain: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Declaration {
    pub origins: Vec<ConstraintOrigin>,
    pub own_pins: BTreeMap<String, TerminalBindingEvidence>,
    pub includes: Vec<Include>,
    /// Ordered relative clauses. A reachability clause takes the union of `own_pins` and the
    /// members of `includes`, in selector order. Included declarations carry their own origins.
    pub clauses: Vec<ConstraintObligation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Claim {
    Scoped {
        domain: String,
        first_target: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        placement_prefix: Option<String>,
        /// Each entry is a parent term and a half-open range of its local cells.
        runs: Vec<[u32; 3]>,
        instances: String,
        /// A root clause singles out one placement. These effective clauses have absolute
        /// targets and scopes. A reachability clause takes that instance's declared members.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effective: Option<Vec<ConstraintObligation>>,
    },
    Absolute {
        domain: String,
        origins: Vec<ConstraintOrigin>,
        pins: BTreeMap<String, TerminalBindingEvidence>,
        clauses: Vec<ConstraintObligation>,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capture {
    pub declarations: BTreeMap<String, Declaration>,
    pub claims: Vec<Claim>,
}

pub(super) fn typed_path(cx: &BuildCx<'_>, chain: &Chain) -> HierarchyPath {
    HierarchyPath(
        chain
            .iter()
            .flat_map(|&(term, cell)| &cx.ids().block(term).cells[cell.index()].segments)
            .cloned()
            .collect(),
    )
}

pub(crate) fn pin_binding(
    cx: &BuildCx<'_>,
    term: TermKey,
    pin: &str,
) -> Result<TerminalBindingEvidence> {
    with_pin_binding(
        cx,
        term,
        pin,
        |chain, _, interface, terminal, position, hdl_index| TerminalBindingEvidence {
            owner: typed_path(cx, chain),
            interface: interface.to_owned(),
            position,
            hdl_index,
            terminal: terminal.to_owned(),
        },
    )
}

fn declared_clause(
    clause: &ConstraintObligation,
    target: &str,
    scope: &str,
) -> ConstraintObligation {
    let mut clause = clause.clone();
    clause.target = target.to_owned();
    clause.scope = Some(scope.to_owned());
    if let ConstraintValue::PinReferences { pins } = &mut clause.value {
        pins.clear();
    }
    clause
}

/// The flat named membership union for a single declaration. Used at build only when an
/// absolute membership clause on this instance has to agree with the block declaration.
fn member_selectors(
    captures: &BTreeMap<TermKey, Capture>,
    term: TermKey,
    name: &str,
    prefix: &str,
    pins: &mut Vec<String>,
) -> Result<()> {
    let decl = captures
        .get(&term)
        .and_then(|capture| capture.declarations.get(name))
        .with_context(|| format!("missing captured domain {name} on term {}", term.0))?;
    pins.extend(decl.own_pins.keys().map(|pin| super::join(prefix, pin)));
    for include in &decl.includes {
        member_selectors(
            captures,
            TermKey(include.term),
            &include.domain,
            &super::join(prefix, &include.scope.canonical()),
            pins,
        )?;
    }
    Ok(())
}

pub(crate) fn write(cx: &BuildCx<'_>, evaluated: &Evaluated, graph: &mut TermGraphs) -> Result<()> {
    let root = &evaluated.root;
    if evaluated.scoped_domains.is_empty() && root.domains.is_empty() {
        return Ok(());
    }
    let set = cx.get::<Domains>(Whole)?;
    let root_term = cx.ids().root();
    let mut captures = BTreeMap::<TermKey, Capture>::new();
    let origins: BTreeMap<_, _> = evaluated
        .scoped_domains
        .iter()
        .map(|domain| {
            (
                (TermKey(domain.term), domain.domain.name.as_str()),
                domain.domain.origins.as_slice(),
            )
        })
        .collect();
    let capture_key = |decl: &super::Decl| -> String {
        match &decl.placement_prefix {
            Some(prefix) => format!("{prefix}:{}", decl.name),
            None => decl.name.clone(),
        }
    };
    for decl in &set.decls[..set.named] {
        let name = decl.name.as_str();
        let decl_key = capture_key(decl);
        let (orig_term, authored_pins, raw_includes) =
            if let Some((orig, prefix_inside)) = &decl.lifted_from {
                let orig_decl = &set.decls[*orig];
                let pins: Vec<String> = orig_decl
                    .authored_pins(cx, evaluated)?
                    .into_iter()
                    .map(|pin| super::join(prefix_inside, &pin))
                    .collect();
                let prefix_chain =
                    super::super::constraints::resolve_from(cx, decl.term, prefix_inside)?
                        .map(|r| r.chain)
                        .unwrap_or_default();
                let includes: Vec<(usize, Chain)> = orig_decl
                    .authored_includes
                    .iter()
                    .zip(&orig_decl.authored_chains)
                    .map(|((_, child), child_chain)| {
                        let mut full = prefix_chain.clone();
                        full.extend_from_slice(child_chain);
                        (*child, full)
                    })
                    .collect();
                (orig_decl.term, pins, includes)
            } else {
                let pins = decl.authored_pins(cx, evaluated)?;
                let includes: Vec<(usize, Chain)> = decl
                    .authored_includes
                    .iter()
                    .zip(&decl.authored_chains)
                    .map(|((_, child), chain)| (*child, chain.clone()))
                    .collect();
                (decl.term, pins, includes)
            };
        let key = (orig_term, name);
        let mut bindings = BTreeMap::new();
        for pin in authored_pins {
            let binding = pin_binding(cx, decl.term, &pin)?;
            bindings.insert(pin, binding);
        }
        let includes = raw_includes
            .into_iter()
            .map(|(child, chain)| Include {
                scope: typed_path(cx, &chain),
                term: set.decls[child].term.0,
                domain: set.decls[child].name.clone(),
            })
            .collect();
        let relative = decl
            .clauses
            .iter()
            .filter(|clause| relevant(clause.property))
            .map(|clause| declared_clause(clause, name, ""));
        let clauses =
            crate::constraint_blocks::merge_placed_obligations(root, Vec::new(), relative)?;
        let declaration = Declaration {
            origins: origins
                .get(&key)
                .context("missing named domain origins")?
                .to_vec(),
            own_pins: bindings,
            includes,
            clauses,
        };
        captures
            .entry(decl.term)
            .or_default()
            .declarations
            .insert(decl_key, declaration);
    }
    for (index, class) in set
        .classes
        .iter()
        .enumerate()
        .filter(|(_, class)| class.kind == ObjectKind::Domain)
    {
        let (term, claim) = match &class.body {
            ClassBody::Decl(id) => {
                let decl = &set.decls[*id];
                let effective = if class.root_clauses == 0 {
                    None
                } else {
                    ensure!(
                        class.count == 1,
                        "absolute named domain clauses cover several placements"
                    );
                    let scope = constraints::render_chain(cx.ids(), &class.first);
                    let absolute = class.bound.clauses[..class.root_clauses].to_vec();
                    let mut pins = Vec::new();
                    for clause in &absolute {
                        if let ConstraintValue::PinReferences { pins: authored } = &clause.value {
                            ensure!(
                                authored.len() as u128 == set.len(index),
                                "conflicting reachability membership"
                            );
                            if pins.is_empty() {
                                member_selectors(
                                    &captures,
                                    decl.term,
                                    &capture_key(decl),
                                    &scope,
                                    &mut pins,
                                )?;
                                pins.sort();
                                pins.dedup();
                            }
                        }
                    }
                    let declared = decl
                        .clauses
                        .iter()
                        .filter(|clause| relevant(clause.property))
                        .map(|clause| {
                            let mut clause = declared_clause(clause, &class.first_target, &scope);
                            if let ConstraintValue::PinReferences { pins: value } =
                                &mut clause.value
                            {
                                value.clone_from(&pins);
                            }
                            clause
                        });
                    let mut clauses = crate::constraint_blocks::merge_placed_obligations(
                        root, absolute, declared,
                    )?;
                    for clause in &mut clauses {
                        if let ConstraintValue::PinReferences { pins } = &mut clause.value {
                            pins.clear();
                        }
                    }
                    Some(clauses)
                };
                (
                    decl.term,
                    Claim::Scoped {
                        domain: capture_key(decl),
                        first_target: class.first_target.clone(),
                        placement_prefix: decl.placement_prefix.clone(),
                        runs: class
                            .context
                            .iter()
                            .map(|hop| [hop.parent.0, hop.run.start, hop.run.end])
                            .collect(),
                        instances: class.count.to_string(),
                        effective,
                    },
                )
            }
            ClassBody::Listed(_) => {
                let domain = class.first_target.clone();
                let origins = root
                    .domains
                    .get(&domain)
                    .context("missing root domain declaration")?
                    .origins
                    .clone();
                let mut pins = BTreeMap::new();
                for clause in &class.bound.clauses {
                    if let ConstraintValue::PinReferences { pins: selectors } = &clause.value {
                        for pin in selectors {
                            pins.insert(pin.clone(), pin_binding(cx, root_term, pin)?);
                        }
                    }
                }
                let clauses = crate::constraint_blocks::merge_placed_obligations(
                    root,
                    class.bound.clauses.clone(),
                    [],
                )?;
                (
                    root_term,
                    Claim::Absolute {
                        domain,
                        origins,
                        pins,
                        clauses,
                    },
                )
            }
        };
        captures.entry(term).or_default().claims.push(claim);
    }
    for (term, capture) in captures {
        let json = serde_json::to_string(&serde_json::to_value(capture)?)?;
        graph.set_term_fact(i64::from(term.0), FACT, json);
    }
    Ok(())
}
