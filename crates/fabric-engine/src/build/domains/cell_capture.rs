//! Authored hop clauses and pin bindings on cells. Named domains and wiring rules have separate
//! source contexts, and never contribute selectors to these records.
use super::named_capture::{pin_binding, typed_path};
use super::{at_placement, join, ClassBody, Domains};
use crate::build::{constraints::Whole, BuildCx};
use crate::term_graph::TermGraphs;
use crate::verilog_hops::{relevant, TerminalBindingEvidence};
use anyhow::{ensure, Context, Result};
use fabric_model::normalized::TermKey;
use fabric_verilog::{
    constraints::{ConstraintObligation, ConstraintValue, Evaluated, ObjectKind},
    identity::HierarchyPath,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const FACT: &str = "cell_hop_capture";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scope {
    pub cell: HierarchyPath,
    pub pins: BTreeMap<String, TerminalBindingEvidence>,
    pub clauses: Vec<ConstraintObligation>,
}

/// A root clause can single out a placement. The accepted merge has already ordered the
/// absolute clauses and their origins. Membership reuses the template unless it was authored
/// separately on that absolute cell.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Effective {
    pub clauses: Vec<ConstraintObligation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pins: Option<BTreeMap<String, TerminalBindingEvidence>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Class {
    Scoped {
        /// The cell as named in the declaring term, shared by every run box of this declaration.
        declaration: String,
        first_placement: HierarchyPath,
        /// Parent term, first local cell, and exclusive end of each run.
        runs: Vec<[u32; 3]>,
        instances: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effective: Option<Effective>,
    },
    Absolute {
        scope: Scope,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capture {
    pub declarations: BTreeMap<String, Scope>,
    pub classes: Vec<Class>,
}

impl Capture {
    /// Recover the native scope, bindings, and ordered effective clauses of one representative.
    /// This only reads the selected class and its declaring term's relative template.
    pub fn first_scope(&self, index: usize) -> Result<Option<Scope>> {
        let Some(class) = self.classes.get(index) else {
            return Ok(None);
        };
        match class {
            Class::Absolute { scope } => Ok(Some(scope.clone())),
            Class::Scoped {
                declaration,
                first_placement,
                effective,
                ..
            } => {
                let authored = self
                    .declarations
                    .get(declaration)
                    .context("cell hop class has no declaration")?;
                let placement = first_placement.canonical();
                let cell = first_placement.joined(&authored.cell.0);
                let mut scope = Scope {
                    cell,
                    pins: BTreeMap::new(),
                    clauses: Vec::new(),
                };
                if let Some(pins) = effective.as_ref().and_then(|value| value.pins.as_ref()) {
                    scope.pins.clone_from(pins);
                } else {
                    scope.pins = authored
                        .pins
                        .iter()
                        .map(|(selector, binding)| {
                            let mut binding = binding.clone();
                            binding.owner = first_placement.joined(&binding.owner.0);
                            (join(&placement, selector), binding)
                        })
                        .collect();
                }
                scope.clauses = match effective {
                    Some(value) => value.clauses.clone(),
                    None => {
                        let cell = scope.cell.canonical();
                        authored
                            .clauses
                            .iter()
                            .map(|clause| at_placement(clause, &cell, &placement))
                            .collect()
                    }
                };
                Ok(Some(scope))
            }
        }
    }
}

fn selectors(clauses: &[ConstraintObligation]) -> BTreeSet<&str> {
    clauses
        .iter()
        .filter_map(|clause| match &clause.value {
            ConstraintValue::PinReferences { pins } => Some(pins),
            _ => None,
        })
        .flatten()
        .map(String::as_str)
        .collect()
}

fn bindings(
    cx: &BuildCx<'_>,
    term: TermKey,
    selectors: BTreeSet<&str>,
) -> Result<BTreeMap<String, TerminalBindingEvidence>> {
    selectors
        .into_iter()
        .map(|pin| Ok((pin.to_owned(), pin_binding(cx, term, pin)?)))
        .collect()
}

pub(crate) fn write(
    cx: &BuildCx<'_>,
    constraints: &Evaluated,
    graph: &mut TermGraphs,
) -> Result<()> {
    let root = &constraints.root;
    let has_scope = |kind, property| kind == ObjectKind::Cell && relevant(property);
    if !root
        .obligations
        .iter()
        .any(|clause| has_scope(clause.kind, clause.property))
        && !constraints
            .scoped
            .iter()
            .any(|clause| has_scope(clause.obligation.kind, clause.obligation.property))
    {
        return Ok(());
    }
    let root_term = cx.ids().root();
    let domains = cx.get::<Domains>(Whole)?;
    let mut captures = BTreeMap::<TermKey, Capture>::new();
    for class in domains
        .classes
        .iter()
        .filter(|class| class.kind == ObjectKind::Cell)
    {
        match &class.body {
            ClassBody::Listed(_) => {
                let clauses = crate::constraint_blocks::merge_placed_obligations(
                    root,
                    class.bound.clauses.clone(),
                    [],
                )?;
                let scope = Scope {
                    cell: typed_path(cx, &class.rank_tail),
                    pins: bindings(cx, root_term, selectors(&clauses))?,
                    clauses,
                };
                captures
                    .entry(root_term)
                    .or_default()
                    .classes
                    .push(Class::Absolute { scope });
            }
            ClassBody::Decl(id) => {
                let decl = &domains.decls[*id];
                let capture = captures.entry(decl.term).or_default();
                let template = match capture.declarations.entry(decl.name.clone()) {
                    std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        let clauses = decl
                            .clauses
                            .iter()
                            .filter(|clause| relevant(clause.property))
                            .map(|clause| at_placement(clause, &decl.name, ""));
                        let clauses = crate::constraint_blocks::merge_placed_obligations(
                            root,
                            Vec::new(),
                            clauses,
                        )?;
                        entry.insert(Scope {
                            cell: typed_path(cx, &class.rank_tail),
                            pins: bindings(cx, decl.term, selectors(&clauses))?,
                            clauses,
                        })
                    }
                };
                let first_placement = typed_path(cx, &class.first);
                let effective = if class.root_clauses == 0 {
                    None
                } else {
                    ensure!(
                        class.count == 1,
                        "absolute cell clauses cover several placements"
                    );
                    let placement = first_placement.canonical();
                    let clauses = class.bound.clauses.clone();
                    let members = selectors(&clauses);
                    let expected: BTreeSet<_> = template
                        .pins
                        .keys()
                        .map(|selector| join(&placement, selector))
                        .collect();
                    let pins = if members
                        .iter()
                        .copied()
                        .eq(expected.iter().map(String::as_str))
                    {
                        None
                    } else {
                        Some(bindings(cx, root_term, members)?)
                    };
                    Some(Effective { clauses, pins })
                };
                capture.classes.push(Class::Scoped {
                    declaration: decl.name.clone(),
                    first_placement,
                    runs: class
                        .context
                        .iter()
                        .map(|hop| [hop.parent.0, hop.run.start, hop.run.end])
                        .collect(),
                    instances: class.count.to_string(),
                    effective,
                });
            }
        }
    }
    for (term, capture) in captures {
        let json = serde_json::to_string(&serde_json::to_value(capture)?)?;
        graph.set_term_fact(i64::from(term.0), FACT, json);
    }
    Ok(())
}
