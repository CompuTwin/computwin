use super::{role, BuildCx, TermKey, UniverseCells};
use crate::build::constraints::{CellIndex, CellIndexOf};
use anyhow::Result;
use std::{collections::HashMap, sync::Arc};

/// Logical link ownership compares placed prefixes in the universe's traversal.
/// Read the child indices by term and follow only prefixes of the requested path.
pub(super) struct PlacementPrefixes<'a, 'b> {
    cx: &'a BuildCx<'b>,
    names: HashMap<TermKey, Arc<CellIndexOf>>,
    pub probes: usize,
}

impl<'a, 'b> PlacementPrefixes<'a, 'b> {
    pub(super) fn new(cx: &'a BuildCx<'b>) -> Self {
        Self {
            cx,
            names: HashMap::new(),
            probes: 0,
        }
    }

    pub(super) fn deepest<'p>(
        &mut self,
        term: TermKey,
        root: &str,
        path: &'p str,
        selection: UniverseCells<'_>,
        shallow: bool,
    ) -> Result<Option<&'p str>> {
        if path == root {
            return Ok(Some(path));
        }
        let Some(rest) = path
            .strip_prefix(root)
            .and_then(|rest| rest.strip_prefix('/'))
        else {
            return Ok(None);
        };
        let relative = self.longest(term, rest, selection, shallow)?;
        let end = relative.map_or(root.len(), |length| root.len() + 1 + length);
        Ok(Some(&path[..end]))
    }

    fn longest(
        &mut self,
        term: TermKey,
        path: &str,
        selection: UniverseCells<'_>,
        shallow: bool,
    ) -> Result<Option<usize>> {
        let cx = self.cx;
        let ids = cx.ids();
        let names = match self.names.get(&term) {
            Some(names) => Arc::clone(names),
            None => {
                let names = cx.get::<CellIndex>(term)?;
                self.names.insert(term, Arc::clone(&names));
                names
            }
        };
        let mut longest = None;
        // Generated labels can contain slashes. More than one local cell may
        // match a prefix. Each actual descendant is reached by a visited branch.
        let cuts = std::iter::once(path.len()).chain(path.rmatch_indices('/').map(|(end, _)| end));
        for end in cuts {
            {
                self.probes += 1;
            }
            let Some(cell) = names.cell_named(&path[..end]) else {
                continue;
            };
            if selection.omits(cell) {
                continue;
            }
            let child = ids.child(term, cell);
            if ids.block(child).cells.is_empty() {
                continue;
            }
            let mut length = end;
            if end < path.len() && !shallow && role(cx, child)?.1 {
                if let Some(inner) =
                    self.longest(child, &path[end + 1..], UniverseCells::All, false)?
                {
                    length += 1 + inner;
                }
            }
            if length == path.len() {
                return Ok(Some(length));
            }
            longest = longest.max(Some(length));
        }
        Ok(longest)
    }
}
