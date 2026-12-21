//! The checks that read a part type and its children only (RT-ARCH-814 step 4b.7-1, class B).
//!
//! The flat lowering runs them while it walks the instances in order, once per module type (or per
//! pair of types) at its first instance, so a rejection names that instance:
//!
//! - `verilog_lanes::validate` and `verilog_breakouts::validate` read one bound specification, the
//!   path of its first instance and the nearest enclosing computer or switch of that instance (the
//!   owner a chip's lane face belongs on);
//! - `verilog_containment::validate` reads the specification of a part and of the part that
//!   contains it, the nearest ancestor that carries a specification (an HDL scope carries none).
//!
//! The term track walks the *types*: [`first_instances`] visits each state `(type, nearest
//! specified ancestor type)` once, in the order of the flat instance list, and records at each
//! first encounter of a type or of a pair the chain of cells that leads to it. No placement is
//! listed: a type placed a million times is visited once. The checks then run in that order with
//! the flat functions and the flat words.
//!
//! The order against the other checks is the flat one: the specifications are bound and these two
//! checks run first, before the constraints and every check of the wiring (`lower_with_budget` runs
//! them in its first loop, and the containment right after the prelude).
use super::ids::Chain;
use super::parts::{bound_of, Bound};
use super::BuildCx;
use anyhow::{Context, Result};
use fabric_model::normalized::TermKey;
use fabric_verilog::identity::{HierarchyPath, PathSegment};
use std::collections::HashSet;

/// The first instance of a type that carries a specification, in the order of the flat instance
/// list: the chain of cells from the root, and the nearest enclosing computer or switch.
pub struct FirstType {
    pub term: TermKey,
    pub chain: Chain,
    pub path: String,
    pub exporter: Option<String>,
}

/// The first instance of a pair (the container, the part), with the nearest specified ancestor.
pub struct FirstPair {
    pub parent: TermKey,
    pub child: TermKey,
    pub path: String,
    pub parent_path: String,
}

/// What the walk of the types finds, in flat order.
#[derive(Default)]
pub struct FirstInstances {
    pub types: Vec<FirstType>,
    pub pairs: Vec<FirstPair>,
}

fn render(cx: &BuildCx<'_>, chain: &[(TermKey, super::LocalCell)]) -> String {
    let ids = cx.ids();
    let mut segments: Vec<PathSegment> = Vec::new();
    for (term, cell) in chain {
        segments.extend(ids.paths(*term).segments(*cell).iter().cloned());
    }
    HierarchyPath(segments).canonical()
}

/// Walk the types of the design in the order of the flat instance list.
pub fn first_instances(cx: &BuildCx<'_>) -> Result<FirstInstances> {
    struct Walk<'a, 'b> {
        cx: &'a BuildCx<'b>,
        visited: HashSet<(TermKey, Option<TermKey>)>,
        typed: HashSet<TermKey>,
        paired: HashSet<(TermKey, TermKey)>,
        out: FirstInstances,
    }
    impl Walk<'_, '_> {
        /// `container`: the nearest specified ancestor of the cells of `term`, as its type and
        /// the length of the chain that names it.
        fn go(
            &mut self,
            term: TermKey,
            container: Option<(TermKey, usize)>,
            chain: &mut Chain,
        ) -> Result<()> {
            let ids = self.cx.ids();
            for (index, cell) in ids.block(term).cells.iter().enumerate() {
                let local = super::LocalCell(index as u32);
                let child = ids.child(term, local);
                chain.push((term, local));
                let specified = cell.specification.is_some();
                if specified {
                    if self.typed.insert(child) {
                        let exporter = (0..chain.len() - 1).rev().find_map(|depth| {
                            let (parent, cell) = chain[depth];
                            let above = self.cx.ids().child(parent, cell);
                            let bound = self.cx.get::<Bound>(above).ok()?;
                            bound_of(&bound)
                                .is_some_and(|b| b.specification.kind.is_device())
                                .then(|| render(self.cx, &chain[..=depth]))
                        });
                        self.out.types.push(FirstType {
                            term: child,
                            chain: chain.clone(),
                            path: render(self.cx, chain),
                            exporter,
                        });
                    }
                    if let Some((parent, depth)) = container {
                        if self.paired.insert((parent, child)) {
                            self.out.pairs.push(FirstPair {
                                parent,
                                child,
                                path: render(self.cx, chain),
                                parent_path: render(self.cx, &chain[..depth]),
                            });
                        }
                    }
                }
                let below = if specified {
                    Some((child, chain.len()))
                } else {
                    container
                };
                if self.visited.insert((child, below.map(|(ty, _)| ty))) {
                    self.go(child, below, chain)?;
                }
                chain.pop();
            }
            Ok(())
        }
    }
    let mut walk = Walk {
        cx,
        visited: HashSet::new(),
        typed: HashSet::new(),
        paired: HashSet::new(),
        out: FirstInstances::default(),
    };
    let root = cx.ids().root();
    walk.visited.insert((root, None));
    walk.go(root, None, &mut Vec::new())?;
    Ok(walk.out)
}

/// Bind and validate the specification of every type at its first instance, in flat order: the
/// lanes and the breakouts (`lower_with_budget`'s first loop).
pub fn validate_specifications(cx: &BuildCx<'_>, first: &FirstInstances) -> Result<()> {
    let catalog = cx.registry().connector_catalog()?;
    for found in &first.types {
        let bound = cx.get::<Bound>(found.term)?;
        let bound = bound_of(&bound).context("a part type carries no specification")?;
        crate::verilog_lanes::validate(
            &catalog,
            &found.path,
            &bound.specification,
            found.exporter.as_deref(),
        )?;
        crate::verilog_breakouts::validate(&catalog, &found.path, bound)?;
    }
    Ok(())
}

/// Check physical containment of every pair of a part and its container at its first instance, in
/// flat order (`verilog_containment::validate`).
pub fn validate_containment(cx: &BuildCx<'_>, first: &FirstInstances) -> Result<()> {
    for pair in &first.pairs {
        let parent = cx.get::<Bound>(pair.parent)?;
        let child = cx.get::<Bound>(pair.child)?;
        let (Some(parent), Some(child)) = (bound_of(&parent), bound_of(&child)) else {
            continue;
        };
        parent
            .specification
            .validate_child(&child.specification)
            .with_context(|| {
                format!(
                    "physical containment of {} under {}",
                    pair.path, pair.parent_path
                )
            })?;
    }
    Ok(())
}

/// The checks of this module, in flat order.
pub fn check(cx: &BuildCx<'_>) -> Result<()> {
    let first = first_instances(cx)?;
    validate_specifications(cx, &first)?;
    validate_containment(cx, &first)
}
