use super::{role, BuildCx, Fact, InternalPart, InternalReach, LocalCell, TermKey};
use anyhow::{Context, Result};
use fabric_verilog::identity::{HierarchyPath, PathSegment};
use std::{collections::HashSet, sync::Arc};

/// The parts of one universe in depth-first cell order. A branch holds its local
/// placement and refers to the same descendants at every use of their term.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PartTable(Arc<PartShape>);

/// One numbered part's coordinates in a particular term.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartLocation {
    pub cells: Vec<LocalCell>,
    pub segments: Vec<PathSegment>,
    pub parent: Option<InternalPart>,
    pub placement: bool,
}

#[derive(Debug, PartialEq, Eq, Default)]
struct PartShape {
    branches: Vec<Branch>,
    internal: bool,
}

#[derive(Debug, PartialEq, Eq)]
struct Branch {
    cell: LocalCell,
    term: TermKey,
    segments: Vec<PathSegment>,
    component: bool,
    placement: bool,
    children: Option<Arc<PartShape>>,
    end: usize,
}

impl PartShape {
    fn len(&self) -> usize {
        self.branches.last().map_or(0, |branch| branch.end)
    }

    fn build(cx: &BuildCx<'_>, term: TermKey, descend: bool) -> Result<Self> {
        let ids = cx.ids();
        let mut shape = Self::default();
        let mut end = 0usize;
        for index in 0..ids.block(term).cells.len() {
            let cell = LocalCell(index as u32);
            let child = ids.child(term, cell);
            let (component, below) = role(cx, child)?;
            let internal = *cx.get::<InternalReach>(child)?;
            let children = if descend && below {
                Some(cx.get::<PartChildren>(child)?)
            } else {
                None
            };
            let below = children.as_ref().map_or(0, |shape| shape.len());
            let span = usize::from(component) + below;
            if span == 0 {
                continue;
            }
            end = end.checked_add(span).context("too many internal parts")?;
            shape.internal |=
                (component && internal) || children.as_ref().is_some_and(|shape| shape.internal);
            shape.branches.push(Branch {
                cell,
                term: child,
                segments: ids.paths(term).segments(cell).to_vec(),
                component,
                placement: !ids.block(child).cells.is_empty(),
                children,
                end,
            });
        }
        Ok(shape)
    }

    fn start(&self, branch: usize) -> usize {
        branch.checked_sub(1).map_or(0, |i| self.branches[i].end)
    }
}

struct PartChildren;

impl Fact for PartChildren {
    type Key = TermKey;
    type Value = PartShape;
    const NAME: &'static str = "PartChildren";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<Self::Value> {
        PartShape::build(cx, term, true)
    }
}

impl PartTable {
    pub(super) fn for_term(cx: &BuildCx<'_>, term: TermKey, descend: bool) -> Result<Self> {
        Ok(Self(if descend {
            cx.get::<PartChildren>(term)?
        } else {
            Arc::new(PartShape::build(cx, term, false)?)
        }))
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.branches.is_empty()
    }

    pub(super) fn has_internal(&self) -> bool {
        self.0.internal
    }

    /// Number of stored branches, counting each shared child table once.
    pub fn retained_branches(&self) -> usize {
        fn count(shape: &PartShape, seen: &mut HashSet<*const PartShape>) -> usize {
            if !seen.insert(shape) {
                return 0;
            }
            shape.branches.len()
                + shape
                    .branches
                    .iter()
                    .filter_map(|branch| branch.children.as_deref())
                    .map(|child| count(child, seen))
                    .sum::<usize>()
        }
        count(&self.0, &mut HashSet::new())
    }

    /// Spells parts in the table's original order, borrowing the shared child shapes.
    pub(super) fn visit_paths(&self, mut visit: impl FnMut(&[PathSegment])) {
        fn walk(
            shape: &PartShape,
            path: &mut Vec<PathSegment>,
            visit: &mut impl FnMut(&[PathSegment]),
        ) {
            let depth = path.len();
            for branch in &shape.branches {
                path.extend_from_slice(&branch.segments);
                if branch.component {
                    visit(path);
                }
                if let Some(children) = &branch.children {
                    walk(children, path, visit);
                }
                path.truncate(depth);
            }
        }
        walk(&self.0, &mut Vec::new(), &mut visit);
    }

    pub(super) fn leaves(&self) -> impl Iterator<Item = (LocalCell, TermKey, usize)> + '_ {
        self.0
            .branches
            .iter()
            .enumerate()
            .filter_map(|(i, branch)| {
                (branch.component && !branch.placement)
                    .then(|| (branch.cell, branch.term, self.0.start(i)))
            })
    }

    pub(super) fn leaf_part(&self, cell: LocalCell) -> Result<InternalPart> {
        let i = self
            .0
            .branches
            .binary_search_by_key(&cell, |branch| branch.cell)
            .ok()
            .filter(|&i| {
                let branch = &self.0.branches[i];
                branch.component && !branch.placement
            })
            .context("a leaf owner is not a part of its term")?;
        Ok(InternalPart(self.0.start(i).try_into()?))
    }

    fn select(
        &self,
        part: InternalPart,
        mut visit: impl FnMut(&Branch),
    ) -> Option<(TermKey, Option<InternalPart>, bool)> {
        let mut shape = self.0.as_ref();
        let mut relative = part.0 as usize;
        let mut offset = 0usize;
        let mut parent = None;
        loop {
            let i = shape
                .branches
                .partition_point(|branch| branch.end <= relative);
            let branch = shape.branches.get(i)?;
            visit(branch);
            let start = shape.start(i);
            relative -= start;
            offset += start;
            if branch.component {
                if relative == 0 {
                    return Some((branch.term, parent, branch.placement));
                }
                parent = Some(InternalPart(offset.try_into().ok()?));
                relative -= 1;
                offset += 1;
            }
            shape = branch.children.as_deref()?;
        }
    }

    pub fn location(&self, part: InternalPart) -> Option<PartLocation> {
        let mut cells = Vec::new();
        let mut segments = Vec::new();
        let (_, parent, placement) = self.select(part, |branch| {
            cells.push(branch.cell);
            segments.extend_from_slice(&branch.segments);
        })?;
        Some(PartLocation {
            cells,
            segments,
            parent,
            placement,
        })
    }

    /// The canonical spelling of a part below the term.
    pub fn render(&self, part: InternalPart) -> String {
        let mut segments = Vec::new();
        self.select(part, |branch| segments.extend_from_slice(&branch.segments))
            .expect("internal part in its table");
        HierarchyPath(segments).canonical()
    }

    pub(super) fn owner(&self, part: InternalPart) -> TermKey {
        self.select(part, |_| {})
            .expect("internal part in its table")
            .0
    }
}
