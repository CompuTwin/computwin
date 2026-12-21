//! The least placement of a block type by rendered path (RT-ARCH-814 step 6).
//!
//! The flat build sorts constraint clauses and words its errors by the absolute path string of the
//! cell a clause names. A block type is placed many times; the placement whose path sorts first is
//! the one the flat build names first, and its path is the prefix of every absolute path the term
//! track words. The least is found without listing placements: the least placement under a cell is
//! the cell's own rendering, a slash, and the least placement of the cell's type, and strings are
//! compared whole, so the least over the cells of a type is the least of the candidates. The type
//! facts are visited once, from the leaves up.
use super::{BuildCx, LocalCell};
use fabric_model::normalized::TermKey;

/// The rendered path of the placement of `target` that sorts first, below the root: `""` for the
/// root itself, `None` when `target` is not placed below the root.
pub fn least_prefix(cx: &BuildCx<'_>, target: TermKey) -> Option<String> {
    let ids = cx.ids();
    if target == ids.root() {
        return Some(String::new());
    }
    let mut best: Vec<Option<String>> = vec![None; ids.len()];
    best[target.0 as usize] = Some(String::new());
    for level in ids.levels() {
        for &term in level {
            if term == target {
                continue;
            }
            let paths = ids.paths(term);
            let mut least: Option<String> = None;
            for index in 0..ids.block(term).cells.len() {
                let cell = LocalCell(index as u32);
                let Some(rest) = &best[ids.child(term, cell).0 as usize] else {
                    continue;
                };
                let own = paths.render(cell);
                let candidate = if rest.is_empty() {
                    own
                } else {
                    format!("{own}/{rest}")
                };
                if least.as_ref().is_none_or(|l| candidate < *l) {
                    least = Some(candidate);
                }
            }
            best[term.0 as usize] = least;
        }
    }
    best[ids.root().0 as usize].clone()
}

/// The rendered path of the placement of `target` that is first in natural path order
/// (`fabric_model::path_order::compare_paths`: `gx[2]` before `gx[10]`), below the root: `""` for
/// the root itself, `None` when `target` is not placed below the root.
pub fn natural_prefix(cx: &BuildCx<'_>, target: TermKey) -> Option<String> {
    let ids = cx.ids();
    if target == ids.root() {
        return Some(String::new());
    }
    let mut best: Vec<Option<String>> = vec![None; ids.len()];
    best[target.0 as usize] = Some(String::new());
    for level in ids.levels() {
        for &term in level {
            if term == target {
                continue;
            }
            let paths = ids.paths(term);
            let mut least: Option<String> = None;
            for index in 0..ids.block(term).cells.len() {
                let cell = LocalCell(index as u32);
                let Some(rest) = &best[ids.child(term, cell).0 as usize] else {
                    continue;
                };
                let own = paths.render(cell);
                let candidate = if rest.is_empty() {
                    own
                } else {
                    format!("{own}/{rest}")
                };
                if least
                    .as_ref()
                    .is_none_or(|l| fabric_model::path_order::compare_paths(&candidate, l).is_lt())
                {
                    least = Some(candidate);
                }
            }
            best[term.0 as usize] = least;
        }
    }
    best[ids.root().0 as usize].clone()
}

/// `prefix/relative`, with no slash where either side is empty.
pub fn join(prefix: &str, relative: &str) -> String {
    match (prefix.is_empty(), relative.is_empty()) {
        (true, _) => relative.to_owned(),
        (false, true) => prefix.to_owned(),
        (false, false) => format!("{prefix}/{relative}"),
    }
}
