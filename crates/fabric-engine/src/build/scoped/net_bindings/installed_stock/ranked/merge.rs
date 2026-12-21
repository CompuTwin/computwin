//! Merge coinciding subtrees of separately closed wires by their local path.

use super::{Bounds, Entry, Projection, RankFold, StockRanks, Wire};
use crate::build::{wiring::WireSource, LocalCell};
use anyhow::{ensure, Result};
use fabric_model::normalized::TermKey;
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Input {
    Closures(String),
    Bound { members: String, tile: usize },
}

#[derive(Default)]
struct Level {
    tails: BTreeMap<String, usize>,
    children: BTreeMap<LocalCell, Vec<Input>>,
}

impl Level {
    fn add_tail(&mut self, alias: &str, tile: usize) -> Result<()> {
        ensure!(
            self.tails.insert(alias.to_owned(), tile).is_none(),
            "scoped stock preference alias {alias} belongs to more than one closed wire"
        );
        Ok(())
    }
}

impl RankFold<'_> {
    pub(super) fn merge<S, N, B>(
        mut self,
        projection: &mut Projection<'_, S, N, B>,
        digest: &str,
    ) -> Result<Option<StockRanks>>
    where
        S: WireSource,
        N: FnMut(TermKey, &str) -> Result<Option<Wire>>,
        B: FnMut(TermKey) -> Result<String>,
    {
        let inputs = vec![Input::Closures(digest.to_owned())];
        let Some(entry) = self.merge_node(projection, inputs, &mut HashMap::new())? else {
            return Ok(None);
        };
        self.program.finish(entry.sequence).map(Some)
    }

    fn merge_node<S, N, B>(
        &mut self,
        projection: &mut Projection<'_, S, N, B>,
        mut inputs: Vec<Input>,
        memo: &mut HashMap<Vec<Input>, Entry>,
    ) -> Result<Option<Entry>>
    where
        S: WireSource,
        N: FnMut(TermKey, &str) -> Result<Option<Wire>>,
        B: FnMut(TermKey) -> Result<String>,
    {
        inputs.sort_unstable();
        if let Some(entry) = memo.get(&inputs) {
            return Ok(Some(entry.clone()));
        }
        let term = inputs.first().map(|input| match input {
            Input::Closures(digest) => self.arena.node(digest).term,
            Input::Bound { members, .. } => self.arena.node(members).term,
        });
        let Some(term) = term else { return Ok(None) };
        let mut level = Level::default();
        for input in &inputs {
            if !self.add_input(projection, term, input, &mut level)? {
                return Ok(None);
            }
        }
        let mut entries = level
            .tails
            .into_iter()
            .map(|(alias, sequence)| Entry {
                bounds: Bounds::one(&alias),
                sequence,
            })
            .collect::<Vec<_>>();
        for (cell, child_inputs) in level.children {
            let Some(entry) = self.merge_node(projection, child_inputs, memo)? else {
                return Ok(None);
            };
            entries.push(Entry {
                bounds: entry
                    .bounds
                    .under(&projection.source.render_cell(term, cell)),
                sequence: entry.sequence,
            });
        }
        let Some(entry) = self.join_ordered(entries)? else {
            return Ok(None);
        };
        memo.insert(inputs, entry.clone());
        Ok(Some(entry))
    }

    fn add_input<S, N, B>(
        &mut self,
        projection: &mut Projection<'_, S, N, B>,
        term: TermKey,
        input: &Input,
        level: &mut Level,
    ) -> Result<bool>
    where
        S: WireSource,
        N: FnMut(TermKey, &str) -> Result<Option<Wire>>,
        B: FnMut(TermKey) -> Result<String>,
    {
        match input {
            Input::Bound { members, tile } => {
                let node = self.arena.node(members);
                ensure!(
                    node.term == term,
                    "scoped stock alias crosses its owning term"
                );
                for alias in &node.tails {
                    level.add_tail(alias, *tile)?;
                }
                for &(cell, ref members) in &node.edges {
                    level.children.entry(cell).or_default().push(Input::Bound {
                        members: members.clone(),
                        tile: *tile,
                    });
                }
            }
            Input::Closures(digest) => {
                let node = self.arena.node(digest);
                ensure!(
                    node.term == term,
                    "scoped stock closure crosses its owning term"
                );
                for alias in &node.tails {
                    let stock = projection.stock_at(term, alias)?;
                    let Some(tile) = self.tile(&stock, 1)? else {
                        return Ok(false);
                    };
                    level.add_tail(alias, tile)?;
                }
                for &(cell, ref child) in &node.edges {
                    level
                        .children
                        .entry(cell)
                        .or_default()
                        .push(Input::Closures(child.clone()));
                }
                for group in self.arena.wire_groups(digest) {
                    let stock = projection.stock_at(term, &group.first)?;
                    let Some(tile) = self.tile(&stock, 1)? else {
                        return Ok(false);
                    };
                    self.add_input(
                        projection,
                        term,
                        &Input::Bound {
                            members: group.members.clone(),
                            tile,
                        },
                        level,
                    )?;
                }
            }
        }
        Ok(true)
    }
}
