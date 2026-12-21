//! Scoped path resolution over the normalized model without full expansion.
use super::*;

/// Where a path ends in the cells of the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    /// Each cell on the way, outermost first, with the term whose body holds it (a variant term
    /// where the path passes a variant placement).
    pub chain: Vec<(TermKey, LocalCell)>,
    /// The term of the last cell (the root term for the empty path), a variant where one applies.
    pub term: TermKey,
    /// The context of the last cell's placement among the contexts of its base term.
    pub context: u32,
    /// What is left after the last cell: a terminal id or a row-local key. Empty for an instance.
    pub rest: String,
}

pub(super) fn join_path(parent: &str, local: &str) -> String {
    if parent.is_empty() {
        local.to_owned()
    } else {
        format!("{parent}/{local}")
    }
}

pub(super) struct BaseCellMap {
    by_name: HashMap<String, (u32, TermKey)>,
    max_segments: usize,
}

pub(crate) struct ModelResolver<'a> {
    model: &'a Model,
    variants: HashMap<(TermKey, u32), TermKey>,
    base_cells: HashMap<TermKey, BaseCellMap>,
}

impl<'a> ModelResolver<'a> {
    pub(crate) fn new(model: &'a Model) -> Self {
        Self {
            model,
            variants: model
                .variant_contexts
                .iter()
                .flat_map(|(&term, contexts)| {
                    let base = model.terms[&term].variant_of.unwrap_or(term);
                    contexts.iter().map(move |&context| ((base, context), term))
                })
                .collect(),
            base_cells: HashMap::new(),
        }
    }

    pub(super) fn base_of(&self, mut term: TermKey) -> TermKey {
        while let Some(orig) = self.model.terms.get(&term).and_then(|t| t.variant_of) {
            term = orig;
        }
        term
    }

    pub(crate) fn resolve(&mut self, path: &str) -> Result<Resolved> {
        let segments: Vec<&str> = if path.is_empty() {
            Vec::new()
        } else {
            path.split('/').collect()
        };
        let mut term = self.model.root;
        let mut context = 0u32;
        let mut chain = Vec::new();
        let mut at = 0;
        'walk: while at < segments.len() {
            let base = self.base_of(term);
            let cell_map = self.base_cells.entry(base).or_insert_with(|| {
                let mut by_name = HashMap::new();
                let mut max_segments = 0usize;
                if let Some(cells) = self.model.cells.get(&base) {
                    by_name.reserve(cells.len());
                    for (idx, cell) in cells.iter().enumerate() {
                        let segs = cell.name.split('/').count();
                        if segs > max_segments {
                            max_segments = segs;
                        }
                        by_name.insert(cell.name.clone(), (idx as u32, cell.child));
                    }
                }
                BaseCellMap {
                    by_name,
                    max_segments,
                }
            });
            let mut name = String::new();
            for k in 1..=cell_map.max_segments.min(segments.len() - at) {
                if k > 1 {
                    name.push('/');
                }
                name.push_str(segments[at + k - 1]);
                if let Some(&(idx, child_base)) = cell_map.by_name.get(&name) {
                    chain.push((term, LocalCell(idx)));
                    context = self
                        .model
                        .child_context(base, context, idx, child_base)
                        .unwrap_or(0);
                    term = self
                        .variants
                        .get(&(child_base, context))
                        .copied()
                        .unwrap_or(child_base);
                    at += k;
                    continue 'walk;
                }
            }
            break;
        }
        Ok(Resolved {
            chain,
            term,
            context,
            rest: segments[at..].join("/"),
        })
    }

    pub(crate) fn resolve_instance(&mut self, path: &str) -> Result<Resolved> {
        let resolved = self.resolve(path)?;
        if resolved.rest.is_empty() {
            return Ok(resolved);
        }
        let segment = resolved.rest.split('/').next().unwrap_or_default();
        let label = self
            .model
            .terms
            .get(&resolved.term)
            .map_or("", |t| t.label.as_str());
        bail!("no instance at {path}: {segment} is not a cell of {label}")
    }
}
