//! Visit selected device placements in authored order, stopping when the caller has its report.
use super::*;

pub(super) struct RankedPlacements {
    root: usize,
    selected: BTreeSet<usize>,
    children: BTreeMap<usize, Vec<(usize, usize, u64)>>,
}

impl RankedPlacements {
    pub(super) fn new(graph: &LocalGraphs, selected: BTreeSet<usize>) -> Result<Self> {
        let mut placements = Self {
            root: graph.root,
            selected,
            children: BTreeMap::new(),
        };
        placements.index(graph, graph.root)?;
        Ok(placements)
    }

    fn index(&mut self, graph: &LocalGraphs, term: usize) -> Result<bool> {
        if let Some(children) = self.children.get(&term) {
            return Ok(self.selected.contains(&term) || !children.is_empty());
        }
        let mut children = Vec::new();
        for i in graph
            .authored_cell_order(term)
            .context("cannot establish authored cell order for ranked vertices")?
        {
            let child = graph.cell_child[term][i];
            if self.index(graph, child)? {
                let (slot, ordinal) = graph.cell_at[term][i];
                children.push((child, slot, ordinal));
            }
        }
        let found = self.selected.contains(&term) || !children.is_empty();
        self.children.insert(term, children);
        Ok(found)
    }

    pub(super) fn visit(
        &self,
        mut report: impl FnMut(usize, &PlacementPath) -> Result<bool>,
    ) -> Result<()> {
        self.visit_under(self.root, &mut Vec::new(), &mut report)?;
        Ok(())
    }

    fn visit_under(
        &self,
        term: usize,
        path: &mut PlacementPath,
        report: &mut impl FnMut(usize, &PlacementPath) -> Result<bool>,
    ) -> Result<bool> {
        if self.selected.contains(&term) && !report(term, path)? {
            return Ok(false);
        }
        for &(child, slot, ordinal) in &self.children[&term] {
            path.push((slot, ordinal));
            let more = self.visit_under(child, path, report)?;
            path.pop();
            if !more {
                return Ok(false);
            }
        }
        Ok(true)
    }
}
