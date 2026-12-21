//! Variants of a term by context (RT-ARCH-1009): the one form every slice uses.
//!
//! A term placed many times is one term. Where its placements differ in the facts that reach them
//! (a clause on some racks of a row and not on others), the term has one *context* per distinct
//! fact list, and a context is a variant. A variant is never a list of placements:
//!
//! - its key is `(term, ordinal, facts)`: `ordinal` is the rank among the term's contexts by first
//!   placement (depth first, cell order), `facts` is the canonical digest of the sorted fact list
//!   (see [`facts_digest`]), so the same script gives the same key at any size;
//! - its placements are the [`ContextEdge`]s: for a parent term, one parent context and a run of
//!   the parent's cell ordinals that instantiate this term and share this context. The placements
//!   of the variant are, edge by edge, the placements of that parent context times the cells of the
//!   run. [`VariantTable::placement`] renders the n-th one as a chain by counting, and
//!   [`VariantTable::count`] adds them up. Nothing here lists placements.
use anyhow::{ensure, Result};
use sha2::{Digest, Sha256};

/// A run `start..end` of the own-cell ordinals of a parent term.
#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord, Hash)]
pub struct CellRun {
    pub start: u32,
    pub end: u32,
}

impl CellRun {
    pub fn len(&self) -> u32 {
        self.end - self.start
    }
    pub fn is_empty(&self) -> bool {
        self.end <= self.start
    }
}

/// The cells of a parent term (any order, repeats ignored) as sorted runs of consecutive ordinals.
pub fn runs_of(mut cells: Vec<u32>) -> Vec<CellRun> {
    cells.sort_unstable();
    cells.dedup();
    let mut runs: Vec<CellRun> = Vec::new();
    for c in cells {
        match runs.last_mut() {
            Some(run) if run.end == c => run.end += 1,
            _ => runs.push(CellRun {
                start: c,
                end: c + 1,
            }),
        }
    }
    runs
}

/// Where the placements of a variant come from: the placements of context `parent_context` of
/// `parent_term`, each with every cell of `cells`.
#[derive(Clone, PartialEq, Eq, Debug, PartialOrd, Ord, Hash)]
pub struct ContextEdge {
    pub parent_term: u32,
    pub parent_context: u32,
    pub cells: CellRun,
}

/// The key of a variant.
#[derive(Clone, PartialEq, Eq, Debug, PartialOrd, Ord, Hash)]
pub struct VariantKey {
    pub term: u32,
    /// Rank among the term's contexts by first placement, canonical: ordinals are assigned in the
    /// depth-first term order of each variant's `first` placement (cells in cell order), by
    /// [`assign_ordinals`]. The same design gives the same ordinals and keys whatever the order of
    /// the clauses that made the contexts.
    pub ordinal: u32,
    /// [`facts_digest`] of the context's sorted fact list; empty facts give the digest of nothing.
    pub facts: String,
}

impl VariantKey {
    /// `<term name>@<ordinal>`.
    pub fn name(&self, term_name: &str) -> String {
        format!("{term_name}@{}", self.ordinal)
    }
}

/// The canonical digest of a context's facts: each fact is its canonical text (property, target,
/// value, with a set target written as the canonical structure of the set, never an id), the
/// texts are sorted, and the digest is the SHA-256 of their lines. Two scripts that differ only in
/// the order of their clauses give one digest.
pub fn facts_digest<S: AsRef<str>>(facts: &[S]) -> String {
    let mut texts: Vec<&str> = facts.iter().map(|f| f.as_ref()).collect();
    texts.sort_unstable();
    let mut h = Sha256::new();
    for t in texts {
        h.update(t.as_bytes());
        h.update(b"\n");
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// One variant (context) of a term.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Variant {
    pub key: VariantKey,
    /// How many placements of the term it stands for.
    pub weight: u128,
    /// The first placement in depth-first term order, as the cell ordinal taken at each level from
    /// the root. This is the only depth-first promise of a variant ([`VariantTable::placement`] is
    /// edge-major).
    pub first: Vec<u32>,
    /// The canonical fact texts of the context, sorted, stored beside the digest so a reader can
    /// show what the variant carries. `key.facts` is `facts_digest` of exactly these.
    pub fact_texts: Vec<String>,
    /// Where its placements come from; empty for the root term's only variant.
    pub edges: Vec<ContextEdge>,
}

/// Put the contexts of one term in canonical order (depth-first order of `first`), set each key's
/// ordinal, and return `old index -> new ordinal` so the edges of child terms can be remapped.
pub fn assign_ordinals(variants: &mut Vec<Variant>) -> Vec<u32> {
    let mut order: Vec<usize> = (0..variants.len()).collect();
    order.sort_by(|a, b| variants[*a].first.cmp(&variants[*b].first));
    let mut map = vec![0u32; variants.len()];
    let mut sorted = Vec::with_capacity(variants.len());
    for (new, old) in order.into_iter().enumerate() {
        map[old] = new as u32;
        let mut v = variants[old].clone();
        v.key.ordinal = new as u32;
        sorted.push(v);
    }
    *variants = sorted;
    map
}

impl Variant {
    /// A variant of `term` from its fact texts (any order); the ordinal is set by [`assign_ordinals`].
    pub fn new(
        term: u32,
        mut fact_texts: Vec<String>,
        weight: u128,
        first: Vec<u32>,
        edges: Vec<ContextEdge>,
    ) -> Self {
        fact_texts.sort_unstable();
        Variant {
            key: VariantKey {
                term,
                ordinal: 0,
                facts: facts_digest(&fact_texts),
            },
            weight,
            first,
            fact_texts,
            edges,
        }
    }
}

/// The variants of every term: `terms[t]` is in ordinal order.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct VariantTable {
    pub terms: Vec<Vec<Variant>>,
}

/// Merge streams of chains that are each sorted and share no chain into one sorted stream.
pub fn merge_chains<'a>(
    streams: Vec<Box<dyn Iterator<Item = Vec<u32>> + 'a>>,
) -> Box<dyn Iterator<Item = Vec<u32>> + 'a> {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;
    let mut streams = streams;
    let mut heap: BinaryHeap<Reverse<(Vec<u32>, usize)>> = BinaryHeap::new();
    for (i, stream) in streams.iter_mut().enumerate() {
        if let Some(chain) = stream.next() {
            heap.push(Reverse((chain, i)));
        }
    }
    Box::new(std::iter::from_fn(move || {
        let Reverse((chain, i)) = heap.pop()?;
        if let Some(next) = streams[i].next() {
            heap.push(Reverse((next, i)));
        }
        Some(chain)
    }))
}

impl VariantTable {
    fn variant(&self, term: u32, ordinal: u32) -> Result<&Variant> {
        self.terms
            .get(term as usize)
            .and_then(|v| v.get(ordinal as usize))
            .ok_or_else(|| anyhow::anyhow!("no variant {ordinal} of term {term}"))
    }

    /// The placements of a variant, by its edges (the root's only variant counts 1).
    pub fn count(&self, term: u32, ordinal: u32) -> Result<u128> {
        let v = self.variant(term, ordinal)?;
        if v.edges.is_empty() {
            return Ok(1);
        }
        let mut total = 0u128;
        for e in &v.edges {
            total += self.count(e.parent_term, e.parent_context)? * u128::from(e.cells.len());
        }
        Ok(total)
    }

    /// Whether `chain` is a placement of context `ordinal` of `term`: the chain minus its last cell
    /// is a placement of the parent context of an edge that holds the last cell.
    pub fn is_chain(&self, term: u32, ordinal: u32, chain: &[u32]) -> bool {
        let Ok(v) = self.variant(term, ordinal) else {
            return false;
        };
        if v.edges.is_empty() {
            return chain.is_empty();
        }
        let Some((&last, parent)) = chain.split_last() else {
            return false;
        };
        v.edges.iter().any(|e| {
            e.cells.start <= last
                && last < e.cells.end
                && self.is_chain(e.parent_term, e.parent_context, parent)
        })
    }

    /// How many placements of context `ordinal` of `term` start with `prefix`, by counting.
    pub fn prefix_count(&self, term: u32, ordinal: u32, prefix: &[u32]) -> Result<u128> {
        if prefix.is_empty() {
            return self.count(term, ordinal);
        }
        let v = self.variant(term, ordinal)?;
        let (&last, parent) = prefix.split_last().expect("a non-empty prefix");
        let mut total = 0u128;
        for e in &v.edges {
            // A parent placement that starts with the prefix (any cell of the run follows it), or
            // the parent placement that is the prefix less its last cell with that cell.
            total += self.prefix_count(e.parent_term, e.parent_context, prefix)?
                * u128::from(e.cells.len());
            if e.cells.start <= last
                && last < e.cells.end
                && self.is_chain(e.parent_term, e.parent_context, parent)
            {
                total += 1;
            }
        }
        Ok(total)
    }

    /// The placements of the union of the contexts `contexts` of `term` that start with `prefix`.
    fn union_prefix_count(&self, term: u32, contexts: &[u32], prefix: &[u32]) -> Result<u128> {
        let mut total = 0u128;
        for &c in contexts {
            total += self.prefix_count(term, c, prefix)?;
        }
        Ok(total)
    }

    /// Whether `chain` is a placement of one of `contexts` of `term`.
    pub fn is_union_chain(&self, term: u32, contexts: &[u32], chain: &[u32]) -> bool {
        contexts.iter().any(|&c| self.is_chain(term, c, chain))
    }

    /// The rank of `chain` (a placement of one of `contexts`) among the placements of the union of
    /// the contexts in chain order: the placements that are a prefix of it, and, at each level, the
    /// ones under the smaller cells. The cost is the depth times the cell ordinal, never the count.
    pub fn rank_in_union(&self, term: u32, contexts: &[u32], chain: &[u32]) -> Result<u128> {
        let mut rank = 0u128;
        for (k, &cell) in chain.iter().enumerate() {
            if self.is_union_chain(term, contexts, &chain[..k]) {
                rank += 1;
            }
            let mut at = chain[..k].to_vec();
            at.push(0);
            for x in 0..cell {
                at[k] = x;
                rank += self.union_prefix_count(term, contexts, &at)?;
            }
        }
        Ok(rank)
    }

    /// The placement of the union of `contexts` of `term` with rank `n` in chain order, or `None`
    /// past the end. `cells_below(prefix)` gives the cells of the term the prefix reaches (from the
    /// root), the candidates of the next level.
    pub fn unrank_in_union(
        &self,
        term: u32,
        contexts: &[u32],
        mut n: u128,
        cells_below: &dyn Fn(&[u32]) -> Option<u32>,
    ) -> Result<Option<Vec<u32>>> {
        let mut at: Vec<u32> = Vec::new();
        loop {
            if self.is_union_chain(term, contexts, &at) {
                if n == 0 {
                    return Ok(Some(at));
                }
                n -= 1;
            }
            let Some(cells) = cells_below(&at) else {
                return Ok(None);
            };
            at.push(0);
            let depth = at.len() - 1;
            let mut found = false;
            for x in 0..cells {
                at[depth] = x;
                let c = self.union_prefix_count(term, contexts, &at)?;
                if n < c {
                    found = true;
                    break;
                }
                n -= c;
            }
            if !found {
                return Ok(None);
            }
        }
    }

    /// Every variant's stored weight equals its count by edges, and the weights of a term sum to its
    /// placement count `placements[term]`.
    pub fn check(&self, placements: &[u128]) -> Result<()> {
        for (t, variants) in self.terms.iter().enumerate() {
            let mut sum = 0u128;
            for (o, v) in variants.iter().enumerate() {
                ensure!(
                    v.key.term == t as u32 && v.key.ordinal == o as u32,
                    "variant {o} of term {t} carries the key of another"
                );
                let counted = self.count(t as u32, o as u32)?;
                ensure!(
                    counted == v.weight,
                    "variant {} counts {counted} placements by its edges but weighs {}",
                    v.key.name(&t.to_string()),
                    v.weight
                );
                sum += v.weight;
            }
            ensure!(
                placements.get(t).is_none_or(|p| *p == sum),
                "the variants of term {t} stand for {sum} placements but it is placed {} times",
                placements[t]
            );
        }
        Ok(())
    }

    /// The placements of a context as chains of cell ordinals, in depth-first order, produced
    /// lazily: the first `k` cost `k` steps of the depth, never the count. A context is a merge of
    /// its edges, each edge the placements of a parent context times a run of cells.
    pub fn chains<'a>(
        &'a self,
        term: u32,
        ordinal: u32,
    ) -> Box<dyn Iterator<Item = Vec<u32>> + 'a> {
        let Ok(v) = self.variant(term, ordinal) else {
            return Box::new(std::iter::empty());
        };
        if v.edges.is_empty() {
            return Box::new(std::iter::once(Vec::new()));
        }
        let streams = v
            .edges
            .iter()
            .map(|e| {
                let cells = e.cells;
                Box::new(
                    self.chains(e.parent_term, e.parent_context)
                        .flat_map(move |parent| {
                            (cells.start..cells.end).map(move |cell| {
                                let mut chain = parent.clone();
                                chain.push(cell);
                                chain
                            })
                        }),
                ) as Box<dyn Iterator<Item = Vec<u32>> + 'a>
            })
            .collect();
        merge_chains(streams)
    }

    /// The `n`th placement of a variant in EDGE-MAJOR order (edge by edge, then the placements of the
    /// parent context, then the cells of the run), which is not depth-first term order; use
    /// `Variant::first` for the depth-first first placement. As the cell ordinal taken at each level from the
    /// root. Counting only; the cost is the depth.
    pub fn placement(&self, term: u32, ordinal: u32, mut n: u128) -> Result<Vec<u32>> {
        let v = self.variant(term, ordinal)?;
        if v.edges.is_empty() {
            ensure!(n == 0, "the root term has one placement");
            return Ok(Vec::new());
        }
        for e in &v.edges {
            let parents = self.count(e.parent_term, e.parent_context)?;
            let here = parents * u128::from(e.cells.len());
            if n < here {
                let width = u128::from(e.cells.len());
                let mut chain = self.placement(e.parent_term, e.parent_context, n / width)?;
                chain.push(e.cells.start + (n % width) as u32);
                return Ok(chain);
            }
            n -= here;
        }
        anyhow::bail!("placement {n} is past the end of the variant")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(term: u32, ordinal: u32) -> VariantKey {
        VariantKey {
            term,
            ordinal,
            facts: facts_digest::<&str>(&[]),
        }
    }

    #[test]
    fn runs_merge_consecutive_cells() {
        assert_eq!(
            runs_of(vec![5, 1, 2, 3, 3, 9]),
            vec![
                CellRun { start: 1, end: 4 },
                CellRun { start: 5, end: 6 },
                CellRun { start: 9, end: 10 }
            ]
        );
    }

    #[test]
    fn digest_ignores_clause_order() {
        assert_eq!(facts_digest(&["b", "a"]), facts_digest(&["a", "b"]));
        assert_ne!(facts_digest(&["a"]), facts_digest(&["a", "b"]));
    }

    /// Law (main, 2026-11-22): the ordinals and keys of a term's contexts do not depend on the order
    /// the contexts were found in or on the order of the clauses (a permuted script).
    #[test]
    fn ordinals_are_canonical_whatever_the_clause_order() {
        let make = |order: &[usize]| {
            let ctx = [
                (
                    vec!["rack RT_ROW a".to_string(), "rack RT_RACK_U 3".to_string()],
                    vec![0u32, 4],
                ),
                (vec![], vec![0, 0]),
                (vec!["rack RT_ROW b".to_string()], vec![1, 2]),
            ];
            let mut variants: Vec<Variant> = order
                .iter()
                .map(|i| {
                    let mut texts = ctx[*i].0.clone();
                    if order[0] == 2 {
                        texts.reverse();
                    }
                    Variant::new(2, texts, 1, ctx[*i].1.clone(), vec![])
                })
                .collect();
            assign_ordinals(&mut variants);
            variants
                .iter()
                .map(|v| (v.key.clone(), v.fact_texts.clone()))
                .collect::<Vec<_>>()
        };
        let a = make(&[0, 1, 2]);
        assert_eq!(a, make(&[2, 1, 0]));
        assert_eq!(a, make(&[1, 2, 0]));
        // Depth-first order of first placements: [0,0] < [0,4] < [1,2].
        assert_eq!(a[0].1, Vec::<String>::new());
        assert_eq!(a[1].0.ordinal, 1);
        assert_eq!(a[1].1[0], "rack RT_RACK_U 3");
    }

    /// term 0 (root, one context) -> term 1 with 10 cells, of which cells 0..4 reach term 2's
    /// context 0 and cells 4..10 its context 1; term 1 has one context; term 2 is placed 10 times.
    #[test]
    fn placements_are_counted_and_rendered_without_listing() {
        let table = VariantTable {
            terms: vec![
                vec![Variant {
                    key: key(0, 0),
                    weight: 1,
                    first: vec![],
                    fact_texts: vec![],
                    edges: vec![],
                }],
                vec![Variant {
                    key: key(1, 0),
                    weight: 3,
                    first: vec![0],
                    fact_texts: vec![],
                    edges: vec![ContextEdge {
                        parent_term: 0,
                        parent_context: 0,
                        cells: CellRun { start: 0, end: 3 },
                    }],
                }],
                vec![
                    Variant {
                        key: key(2, 0),
                        weight: 12,
                        first: vec![0, 0],
                        fact_texts: vec![],
                        edges: vec![ContextEdge {
                            parent_term: 1,
                            parent_context: 0,
                            cells: CellRun { start: 0, end: 4 },
                        }],
                    },
                    Variant {
                        key: key(2, 1),
                        weight: 18,
                        first: vec![0, 4],
                        fact_texts: vec![],
                        edges: vec![ContextEdge {
                            parent_term: 1,
                            parent_context: 0,
                            cells: CellRun { start: 4, end: 10 },
                        }],
                    },
                ],
            ],
        };
        table.check(&[1, 3, 30]).unwrap();
        assert_eq!(table.count(2, 1).unwrap(), 18);
        // Every placement of term 2 is rendered by exactly one variant.
        let mut seen = std::collections::BTreeSet::new();
        for o in 0..2 {
            for n in 0..table.count(2, o).unwrap() {
                assert!(seen.insert(table.placement(2, o, n).unwrap()));
            }
        }
        assert_eq!(seen.len(), 30);
        assert_eq!(table.placement(2, 1, 0).unwrap(), vec![0, 4]);
        assert!(table.placement(2, 1, 18).is_err());
    }

    /// The placements of a context come in depth-first order and lazily: the first three of a
    /// context of 10^9 placements cost three steps, and a small context lists what `placement`
    /// counts.
    #[test]
    fn chains_are_sorted_lazy_and_equal_the_counted_placements() {
        let edge = |parent_term, parent_context, start, end| ContextEdge {
            parent_term,
            parent_context,
            cells: CellRun { start, end },
        };
        let v = |term: u32, edges: Vec<ContextEdge>, weight: u128| {
            Variant::new(term, vec![], weight, vec![], edges)
        };
        let table = VariantTable {
            terms: vec![
                vec![v(0, vec![], 1)],
                vec![v(1, vec![edge(0, 0, 0, 1_000_000)], 1_000_000)],
                vec![v(
                    2,
                    vec![edge(1, 0, 2, 4), edge(1, 0, 7, 9), edge(0, 0, 5, 6)],
                    4_000_000 + 1,
                )],
            ],
        };
        let first: Vec<Vec<u32>> = table.chains(2, 0).take(3).collect();
        assert_eq!(first, vec![vec![0, 2], vec![0, 3], vec![0, 7]]);
        // The merge across edges is sorted by chain.
        let some: Vec<Vec<u32>> = table.chains(2, 0).take(10).collect();
        assert!(some.windows(2).all(|w| w[0] < w[1]));
        let small = VariantTable {
            terms: vec![
                vec![v(0, vec![], 1)],
                vec![v(1, vec![edge(0, 0, 0, 3)], 3)],
                vec![v(2, vec![edge(1, 0, 1, 3), edge(0, 0, 0, 1)], 7)],
            ],
        };
        let mut counted: Vec<Vec<u32>> = (0..small.count(2, 0).unwrap())
            .map(|n| small.placement(2, 0, n).unwrap())
            .collect();
        counted.sort();
        assert_eq!(small.chains(2, 0).collect::<Vec<_>>(), counted);
    }

    /// Rank and unrank by counting: over placements of different depths (one a prefix of others) the
    /// rank of each chain is its index in the sorted listing, and unranking is the inverse.
    #[test]
    fn rank_and_unrank_are_the_index_in_chain_order() {
        let edge = |parent_term, parent_context, start, end| ContextEdge {
            parent_term,
            parent_context,
            cells: CellRun { start, end },
        };
        let v = |term: u32, edges: Vec<ContextEdge>, weight: u128| {
            Variant::new(term, vec![], weight, vec![], edges)
        };
        let table = VariantTable {
            terms: vec![
                vec![v(0, vec![], 1)],
                vec![v(1, vec![edge(0, 0, 0, 3)], 3)],
                vec![
                    v(2, vec![edge(1, 0, 1, 3), edge(0, 0, 0, 1)], 7),
                    v(2, vec![edge(1, 0, 0, 1)], 3),
                ],
            ],
        };
        let cells = |p: &[u32]| match p.len() {
            0 | 1 => Some(3),
            _ => Some(0),
        };
        for contexts in [vec![0u32], vec![1], vec![0, 1]] {
            let mut all: Vec<Vec<u32>> =
                contexts.iter().flat_map(|c| table.chains(2, *c)).collect();
            all.sort();
            for (index, chain) in all.iter().enumerate() {
                assert!(table.is_union_chain(2, &contexts, chain));
                assert_eq!(
                    table.rank_in_union(2, &contexts, chain).unwrap(),
                    index as u128
                );
                assert_eq!(
                    table
                        .unrank_in_union(2, &contexts, index as u128, &cells)
                        .unwrap()
                        .as_ref(),
                    Some(chain)
                );
            }
            assert_eq!(
                table
                    .unrank_in_union(2, &contexts, all.len() as u128, &cells)
                    .unwrap(),
                None
            );
        }
    }
}
