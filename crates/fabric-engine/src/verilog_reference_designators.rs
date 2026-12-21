//! Reference designators (RT-ARCH-799, design choice 6): the identifier printed on a board for
//! one part instance, authored as the Tcl property `RT_REFERENCE_DESIGNATOR`.
//!
//! A designator is an ordinary property of a part instance. It is carried in the persisted
//! constraint obligations like every other property, so the as-built comparison reads it from
//! there. Its one rule is uniqueness: two parts of one board cannot print the same designator.
//! A part belongs to its nearest enclosing board; a part with no board above it belongs to the
//! design itself.
use anyhow::{bail, ensure, Result};
use std::collections::BTreeMap;

/// The designators seen so far, by scope and spelling, with the instance that holds each.
#[derive(Default)]
pub(crate) struct Designators {
    seen: BTreeMap<(Option<String>, String), String>,
}

/// A designator is one token of ASCII letters, digits, `_`, `-` and `.`: it is matched against
/// names in a routed netlist, so whitespace and quoting characters have no place in it.
fn well_formed(designator: &str) -> bool {
    !designator.is_empty()
        && designator
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

impl Designators {
    /// Record `designator` for the part `target`, or say which part already holds it.
    pub(crate) fn record(
        &mut self,
        target: &str,
        designator: &str,
        components: &crate::verilog::BoundComponents,
        hierarchy: &crate::verilog_placement_lookup::PlacementLookup,
    ) -> Result<()> {
        ensure!(
            components.contains_key(target),
            "reference designator {designator} names {target}, which is not a part instance \
             bound to a specification"
        );
        ensure!(
            well_formed(designator),
            "reference designator {designator:?} on {target} must be one token of letters, \
             digits, '_', '-' and '.'"
        );
        let instance = hierarchy
            .target(target)
            .ok_or_else(|| anyhow::anyhow!("{target} is missing from the authored hierarchy"))?;
        let board = hierarchy
            .nearest_ancestor(&instance.path, |ancestor| {
                components
                    .get(&ancestor.path.canonical())
                    .is_some_and(|bound| bound.specification.kind.scopes_designators())
            })
            .map(|board| board.path.canonical());
        let scope = match &board {
            Some(board) => format!("board {board}"),
            None => "the design".to_owned(),
        };
        match self
            .seen
            .insert((board, designator.to_owned()), target.to_owned())
        {
            Some(other) if other != target => bail!(
                "reference designator {designator} is used by both {other} and {target} in {scope}"
            ),
            _ => Ok(()),
        }
    }
}
