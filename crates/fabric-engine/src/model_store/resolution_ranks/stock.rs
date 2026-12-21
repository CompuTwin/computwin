//! Ordered rank sequences for one fixed installed-stock candidate.

use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StockRanks {
    stock_sequence: Vec<Chunk>,
    root: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "shape", rename_all = "snake_case", deny_unknown_fields)]
enum Chunk {
    Tile { values: Vec<u64>, repeats: usize },
    Join { runs: Vec<(usize, usize)> },
}

#[derive(Default)]
pub(crate) struct Builder {
    chunks: Vec<Chunk>,
    known: HashMap<Chunk, usize>,
}

impl Builder {
    fn intern(&mut self, chunk: Chunk) -> usize {
        *self.known.entry(chunk.clone()).or_insert_with(|| {
            let id = self.chunks.len();
            self.chunks.push(chunk);
            id
        })
    }

    pub(crate) fn tile(&mut self, values: Vec<u64>, repeats: usize) -> usize {
        self.intern(Chunk::Tile { values, repeats })
    }

    pub(crate) fn join(&mut self, children: impl IntoIterator<Item = usize>) -> usize {
        let mut runs = Vec::<(usize, usize)>::new();
        for child in children {
            match runs.last_mut() {
                Some((last, count)) if *last == child => *count += 1,
                _ => runs.push((child, 1)),
            }
        }
        if let [(child, 1)] = runs.as_slice() {
            *child
        } else {
            self.intern(Chunk::Join { runs })
        }
    }

    pub(crate) fn finish(self, root: usize) -> Result<StockRanks> {
        let ranks = StockRanks {
            stock_sequence: self.chunks,
            root,
        };
        ranks.lengths()?;
        Ok(ranks)
    }
}

impl StockRanks {
    fn lengths(&self) -> Result<Vec<usize>> {
        let mut lengths = Vec::<usize>::new();
        for chunk in &self.stock_sequence {
            let len = match chunk {
                Chunk::Tile { values, repeats } => values.len().checked_mul(*repeats),
                Chunk::Join { runs } => {
                    let mut total = 0usize;
                    for &(child, count) in runs {
                        ensure!(count != 0, "empty scoped installed stock rank run");
                        let len = *lengths
                            .get(child)
                            .context("scoped installed stock rank references a later node")?;
                        total = len
                            .checked_mul(count)
                            .and_then(|size| total.checked_add(size))
                            .context("scoped installed stock rank size overflow")?;
                    }
                    Some(total)
                }
            }
            .filter(|&len| len != 0)
            .context("empty or overflowing scoped installed stock ranks")?;
            lengths.push(len);
        }
        ensure!(
            self.root < lengths.len(),
            "missing scoped installed stock rank root"
        );
        Ok(lengths)
    }

    pub(crate) fn expanded_ranks(&self) -> Result<Vec<u64>> {
        self.clone().validate()?.expanded()
    }

    pub(super) fn validate(self) -> Result<Validated> {
        let lengths = self.lengths()?;
        Ok(Validated {
            program: self,
            lengths,
        })
    }
}

pub(super) struct Validated {
    pub(super) program: StockRanks,
    lengths: Vec<usize>,
}

impl Validated {
    pub(super) fn len(&self) -> usize {
        self.lengths[self.program.root]
    }

    pub(super) fn at(&self, mut index: usize) -> u64 {
        let mut node = self.program.root;
        loop {
            match &self.program.stock_sequence[node] {
                Chunk::Tile { values, .. } => return values[index % values.len()],
                Chunk::Join { runs } => {
                    let next = runs.iter().find_map(|&(child, count)| {
                        let len = self.lengths[child];
                        if index < len * count {
                            index %= len;
                            Some(child)
                        } else {
                            index -= len * count;
                            None
                        }
                    });
                    node = next.expect("the rank lies in a validated run");
                }
            }
        }
    }

    pub(super) fn expanded(&self) -> Result<Vec<u64>> {
        let mut output = Vec::new();
        output
            .try_reserve_exact(self.len())
            .context("public installed stock objective ranks cannot fit in memory")?;
        self.append(self.program.root, &mut output);
        Ok(output)
    }

    fn append(&self, node: usize, output: &mut Vec<u64>) {
        match &self.program.stock_sequence[node] {
            Chunk::Tile { values, repeats } => {
                for _ in 0..*repeats {
                    output.extend_from_slice(values);
                }
            }
            Chunk::Join { runs } => {
                for &(child, count) in runs {
                    for _ in 0..count {
                        self.append(child, output);
                    }
                }
            }
        }
    }
}
