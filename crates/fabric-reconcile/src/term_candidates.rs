//! The design devices a NetBox device name may be, found in a term model without listing its
//! placements (RT-ARCH-1036).
//!
//! `propose_map` ranks every design device against a NetBox name by three classes (the 0.9 of a
//! normalized path, the 0.6 of a matching last segment, and the likeness of
//! [`crate::netbox_map_proposal::likeness`]) and keeps the best five, ties in natural path order.
//! The pool this module returns holds every device that can be among those five, so ranking the
//! pool gives the flat list.
//!
//! A device is a row of a term placed where the term is placed, so a device path is a chain of
//! cells from the root plus the row's own suffix. The cells that a generate loop makes share a
//! stripped name and a child term (`racks[0]`, `racks[1]`, ...): the chains with the same stripped
//! names are one pattern, whose paths share every token the likeness reads, so within a pattern
//! the score depends only on how many index positions hold a number of the query, and the best
//! placements are found by taking, level by level, the members that hit.
use crate::netbox_map_proposal::{
    hits_of, likeness_ranker, path_tokens, query_numbers, query_tokens, strip_indices,
};
use fabric_model::normalized::{Model, Table, TermKey, REL};
use std::collections::{BTreeMap, BTreeSet};

/// How many devices of each class the ranking can keep.
const KEEP: usize = 5;

/// One cell of a generate family, with the index positions of its name that hit the query.
#[derive(Clone)]
struct Member {
    name: String,
    hits: usize,
}

/// The cells of one term with the same stripped name and child: a level of a pattern.
#[derive(Clone)]
struct Level {
    members: Vec<Member>,
}

/// A device row of a term: the part of the device's path after the placement of the term.
struct Spec {
    term: TermKey,
    suffix: String,
}

fn normalize(value: &str) -> String {
    value
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn last_segment(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn specs(model: &Model) -> (Vec<Spec>, BTreeSet<String>) {
    let mut relative = Vec::new();
    let mut root_devices = BTreeSet::new();
    for (key, row) in &model.rows {
        let field = match key.table {
            Table::Computes | Table::Switches => "path",
            Table::Panels => "id",
            _ => continue,
        };
        let Some(text) = row.get(field).and_then(|v| v.as_str()) else {
            continue;
        };
        if let Some(rest) = text.strip_prefix(REL) {
            relative.push(Spec {
                term: key.term,
                suffix: rest.trim_start_matches('/').to_owned(),
            });
        } else if key.term == model.root {
            // The root owns unprefixed public paths. These records are already
            // explicit and need no placement search.
            root_devices.insert(text.to_owned());
        }
    }
    (relative, root_devices)
}

/// The levels below `term`, grouped by stripped name and child, members in natural order.
fn levels_of(
    model: &Model,
    term: TermKey,
    numbers: &BTreeSet<String>,
) -> Vec<(String, TermKey, Level)> {
    let base = model
        .terms
        .get(&term)
        .and_then(|t| t.variant_of)
        .unwrap_or(term);
    let mut groups: BTreeMap<(String, TermKey), Vec<Member>> = BTreeMap::new();
    for cell in model.cells.get(&base).into_iter().flatten() {
        let (stripped, indices) = strip_indices(&cell.name);
        groups
            .entry((stripped, cell.child))
            .or_default()
            .push(Member {
                name: cell.name.clone(),
                hits: hits_of(&indices, numbers),
            });
    }
    groups
        .into_iter()
        .map(|((stripped, child), mut members)| {
            members.sort_by(|a, b| fabric_model::path_order::compare_paths(&a.name, &b.name));
            (stripped, child, Level { members })
        })
        .collect()
}

/// The first `limit` placements of a pattern in natural order, one member per level (a level
/// may be narrowed to a subset of its members).
fn first_natural(levels: &[Vec<&Member>], limit: usize) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    if levels.iter().any(Vec::is_empty) {
        return out;
    }
    let mut at = vec![0usize; levels.len()];
    loop {
        out.push(
            levels
                .iter()
                .zip(&at)
                .map(|(l, i)| l[*i].name.clone())
                .collect(),
        );
        if out.len() >= limit {
            return out;
        }
        let mut k = levels.len();
        loop {
            if k == 0 {
                return out;
            }
            k -= 1;
            at[k] += 1;
            if at[k] < levels[k].len() {
                break;
            }
            at[k] = 0;
        }
    }
}

/// The best placements by their published, rounded likeness, with natural-order ties.
fn best_by_score(
    levels: &[Level],
    base_hits: usize,
    limit: usize,
    score: impl Fn(usize) -> u32,
) -> Vec<Vec<String>> {
    // Per level, the hit counts its members have, each with the members that have it.
    let classes: Vec<BTreeMap<usize, Vec<&Member>>> = levels
        .iter()
        .map(|level| {
            let mut by: BTreeMap<usize, Vec<&Member>> = BTreeMap::new();
            for member in &level.members {
                by.entry(member.hits).or_default().push(member);
            }
            by
        })
        .collect();
    // Different hit counts can produce the same score. Merge their placements before
    // selecting the natural-order winners, just as the flat ranking does.
    let mut by_score: BTreeMap<u32, Vec<Vec<usize>>> = BTreeMap::new();
    let mut choice = vec![Vec::<usize>::new()];
    for by in &classes {
        let mut next = Vec::new();
        for prefix in &choice {
            for count in by.keys() {
                let mut c = prefix.clone();
                c.push(*count);
                next.push(c);
            }
        }
        choice = next;
    }
    for c in choice {
        by_score
            .entry(score(c.iter().sum::<usize>() + base_hits))
            .or_default()
            .push(c);
    }
    let mut out: Vec<Vec<String>> = Vec::new();
    for choices in by_score.values().rev() {
        let mut level_best: Vec<Vec<String>> = Vec::new();
        for c in choices {
            let narrowed: Vec<Vec<&Member>> = classes
                .iter()
                .zip(c)
                .map(|(by, count)| by[count].clone())
                .collect();
            level_best.extend(first_natural(&narrowed, limit));
        }
        level_best
            .sort_by(|a, b| fabric_model::path_order::compare_paths(&a.join("/"), &b.join("/")));
        for placement in level_best {
            if out.len() >= limit {
                return out;
            }
            out.push(placement);
        }
        if out.len() >= limit {
            return out;
        }
    }
    out
}

fn join(chain: &[String], suffix: &str) -> String {
    let mut path = chain.join("/");
    if !suffix.is_empty() {
        if !path.is_empty() {
            path.push('/');
        }
        path.push_str(suffix);
    }
    path
}

struct Walk<'a> {
    model: &'a Model,
    query: String,
    tokens: BTreeSet<String>,
    numbers: BTreeSet<String>,
    specs: BTreeMap<TermKey, Vec<&'a Spec>>,
    pool: BTreeSet<String>,
}

impl Walk<'_> {
    /// Visit every pattern: the chains of level classes from the root, with the device rows of
    /// the term each ends at.
    fn patterns(&mut self, term: TermKey, chain: &mut Vec<(String, Level)>) {
        let specs: Vec<(String, TermKey)> = self
            .specs
            .get(&term)
            .into_iter()
            .flatten()
            .map(|s| (s.suffix.clone(), s.term))
            .collect();
        for (suffix, _) in specs {
            self.pattern(chain, &suffix);
        }
        for (stripped, child, level) in levels_of(self.model, term, &self.numbers) {
            chain.push((stripped, level));
            self.patterns(child, chain);
            chain.pop();
        }
    }

    fn pattern(&mut self, chain: &[(String, Level)], suffix: &str) {
        let (suffix_stripped, suffix_indices) = strip_indices(suffix);
        let mut stripped: Vec<&str> = chain.iter().map(|(s, _)| s.as_str()).collect();
        if !suffix_stripped.is_empty() {
            stripped.push(&suffix_stripped);
        }
        let stripped_path = stripped.join("/");
        let base_hits = hits_of(&suffix_indices, &self.numbers);
        let levels: Vec<Level> = chain.iter().map(|(_, l)| l.clone()).collect();
        // The 0.6 class: the last segment of the path says the query.
        let inferred: Option<Vec<Vec<&Member>>> = if !suffix.is_empty() {
            (normalize(last_segment(suffix)) == self.query)
                .then(|| levels.iter().map(|l| l.members.iter().collect()).collect())
        } else if let Some(last) = levels.last() {
            let matching: Vec<&Member> = last
                .members
                .iter()
                .filter(|m| normalize(last_segment(&m.name)) == self.query)
                .collect();
            (!matching.is_empty()).then(|| {
                let mut all: Vec<Vec<&Member>> = levels[..levels.len() - 1]
                    .iter()
                    .map(|l| l.members.iter().collect())
                    .collect();
                all.push(matching);
                all
            })
        } else {
            None
        };
        if let Some(narrowed) = inferred {
            for placement in first_natural(&narrowed, KEEP) {
                self.pool.insert(join(&placement, suffix));
            }
        }
        // The likeness class.
        let stripped_tokens = path_tokens(&stripped_path);
        if !self.tokens.is_disjoint(&stripped_tokens) {
            let score = likeness_ranker(&self.tokens, &stripped_tokens);
            for placement in best_by_score(&levels, base_hits, KEEP, score) {
                self.pool.insert(join(&placement, suffix));
            }
        }
    }

    /// The 0.9 class: every device whose normalized path is the query, first `KEEP` in natural
    /// order, found by pruning the walk where the query stops matching.
    fn normalized(
        &mut self,
        term: TermKey,
        acc: &mut String,
        chain: &mut Vec<String>,
        found: &mut Vec<String>,
    ) {
        if found.len() >= KEEP {
            return;
        }
        let specs: Vec<String> = self
            .specs
            .get(&term)
            .into_iter()
            .flatten()
            .map(|s| s.suffix.clone())
            .collect();
        for suffix in specs {
            if format!("{acc}{}", normalize(&suffix)) == self.query && found.len() < KEEP {
                found.push(join(chain, &suffix));
            }
        }
        let base = self
            .model
            .terms
            .get(&term)
            .and_then(|t| t.variant_of)
            .unwrap_or(term);
        let mut cells: Vec<_> = self.model.cells.get(&base).into_iter().flatten().collect();
        cells.sort_by(|a, b| fabric_model::path_order::compare_paths(&a.name, &b.name));
        for cell in cells {
            let before = acc.len();
            acc.push_str(&normalize(&cell.name));
            if self.query.starts_with(acc.as_str()) {
                chain.push(cell.name.clone());
                self.normalized(cell.child, acc, chain, found);
                chain.pop();
            }
            acc.truncate(before);
        }
    }
}

/// The design devices of `model` that a NetBox device called `name` can rank against: a pool that
/// holds every device of the flat top five, found without listing placements.
pub fn device_candidates(model: &Model, name: &str) -> Vec<String> {
    let query = normalize(name);
    if query.is_empty() {
        return Vec::new();
    }
    let tokens = query_tokens(name);
    let (all_specs, root_devices) = specs(model);
    let mut by_term: BTreeMap<TermKey, Vec<&Spec>> = BTreeMap::new();
    for spec in &all_specs {
        by_term.entry(spec.term).or_default().push(spec);
    }
    let mut walk = Walk {
        model,
        query,
        numbers: query_numbers(&tokens),
        tokens,
        specs: by_term,
        pool: root_devices,
    };
    let mut found = Vec::new();
    walk.normalized(model.root, &mut String::new(), &mut Vec::new(), &mut found);
    walk.pool.extend(found);
    walk.patterns(model.root, &mut Vec::new());
    // The pool lists the placements of a variant term (rendered from its contexts): a candidate
    // list is per placement by nature (RT-ARCH-1009 Stage B).
    // A variant term is placed at the paths the model lists; its devices are those placements.
    for spec in &all_specs {
        if model
            .terms
            .get(&spec.term)
            .is_some_and(|t| t.variant_of.is_some())
        {
            let paths = model
                .variant_first_paths(spec.term, usize::MAX)
                .unwrap_or_default();
            for path in paths {
                walk.pool.insert(join(&[path], &spec.suffix));
            }
        }
    }
    walk.pool.into_iter().collect()
}
