//! Place each selected net at the first enclosing term where its wire closes.
//! Keep membership in the original local child coordinates when several
//! paths from one alias owner converge before that closure.

use super::{LocalCell, RelSet, SNode, SetArena, WireGroup};
use crate::build::{internal::LocalNet, wiring::WireSource};
use anyhow::Result;
use fabric_model::normalized::{join, TermKey};
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub(crate) type NetPoint = (LocalNet, u64);

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct NetAlias {
    term: TermKey,
    name: String,
    owner_cell: Option<(TermKey, LocalCell)>,
}

type NamedPaths = BTreeMap<NetAlias, String>;

struct Members {
    digest: String,
    first: String,
    names: Option<NamedPaths>,
}

struct Selection {
    tails: BTreeSet<String>,
    children: BTreeMap<LocalCell, Vec<String>>,
    first: Option<String>,
    names: Option<NamedPaths>,
}

impl Selection {
    fn new() -> Self {
        Self {
            tails: BTreeSet::new(),
            children: BTreeMap::new(),
            first: None,
            names: Some(BTreeMap::new()),
        }
    }

    fn first_of(&mut self, name: String) {
        if self.first.as_ref().is_none_or(|before| name < *before) {
            self.first = Some(name);
        }
    }

    fn own(&mut self, term: TermKey, tail: &str) {
        self.tails.insert(tail.to_owned());
        self.first_of(tail.to_owned());
        if let Some(names) = &mut self.names {
            names.insert(
                NetAlias {
                    term,
                    name: tail.to_owned(),
                    owner_cell: None,
                },
                tail.to_owned(),
            );
        }
    }

    fn below(&mut self, term: TermKey, cell: LocalCell, name: &str, members: &Members) {
        self.children
            .entry(cell)
            .or_default()
            .push(members.digest.clone());
        self.first_of(join(name, &members.first));
        if let Some(known) = &mut self.names {
            let unique = members.names.as_ref().is_some_and(|next| {
                next.iter().all(|(alias, tail)| {
                    let mut alias = alias.clone();
                    alias.owner_cell.get_or_insert((term, cell));
                    known.insert(alias, join(name, tail)).is_none()
                })
            });
            if !unique {
                self.names = None;
            }
        }
    }

    fn finish(
        self,
        term: TermKey,
        arena: &mut SetArena,
        unions: &mut HashMap<Vec<String>, String>,
    ) -> Members {
        let edges = self
            .children
            .into_iter()
            .map(|(cell, digests)| (cell, union(arena, digests, unions)))
            .collect();
        let digest = arena
            .intern(SNode {
                term,
                own: false,
                edges,
                tails: self.tails.into_iter().collect(),
            })
            .expect("a selected wire has members");
        Members {
            digest,
            first: self.first.expect("a selected wire has a first member"),
            names: self.names,
        }
    }
}

fn union(
    arena: &mut SetArena,
    mut digests: Vec<String>,
    memo: &mut HashMap<Vec<String>, String>,
) -> String {
    digests.sort_unstable();
    digests.dedup();
    if let [digest] = digests.as_slice() {
        return digest.clone();
    }
    if let Some(digest) = memo.get(&digests) {
        return digest.clone();
    }
    let mut tails = BTreeSet::new();
    let mut children = BTreeMap::<LocalCell, Vec<String>>::new();
    let term = arena.node(&digests[0]).term;
    for digest in &digests {
        let node = arena.node(digest);
        debug_assert_eq!(node.term, term);
        tails.extend(node.tails.iter().cloned());
        for (cell, below) in &node.edges {
            children.entry(*cell).or_default().push(below.clone());
        }
    }
    let edges = children
        .into_iter()
        .map(|(cell, below)| (cell, union(arena, below, memo)))
        .collect();
    let digest = arena
        .intern(SNode {
            term,
            own: false,
            edges,
            tails: tails.into_iter().collect(),
        })
        .expect("a union of selected wire members is nonempty");
    memo.insert(digests, digest.clone());
    digest
}

#[derive(Default)]
struct Located {
    closed: Option<String>,
    open: BTreeMap<NetPoint, Members>,
}

/// Memoized for one source and selector arena. A repeated term shares the
/// local alias membership for its wire instead of extending placed paths.
#[derive(Default)]
pub(crate) struct NetExports {
    nodes: HashMap<String, Located>,
    unions: HashMap<Vec<String>, String>,
}

impl NetExports {
    pub(crate) fn relocate(
        &mut self,
        arena: &mut SetArena,
        source: &impl WireSource,
        set: &RelSet,
        net_of: &mut impl FnMut(TermKey, &str) -> Result<Option<NetPoint>>,
    ) -> Result<Option<RelSet>> {
        if !self.visit(arena, source, &set.digest, net_of)? {
            return Ok(None);
        }
        let located = &self.nodes[&set.digest];
        if !located.open.is_empty() {
            return Ok(None);
        }
        Ok(located
            .closed
            .as_ref()
            .filter(|digest| arena.count(digest) == arena.count(&set.digest))
            .map(|digest| RelSet {
                kind: set.kind,
                digest: digest.clone(),
            }))
    }

    fn visit(
        &mut self,
        arena: &mut SetArena,
        source: &impl WireSource,
        digest: &str,
        net_of: &mut impl FnMut(TermKey, &str) -> Result<Option<NetPoint>>,
    ) -> Result<bool> {
        if self.nodes.contains_key(digest) {
            return Ok(true);
        }
        let node = arena.node(digest).clone();
        let term = node.term;
        let mut tails = BTreeSet::new();
        let mut open = BTreeMap::<_, Selection>::new();
        let mut closing = BTreeMap::<_, Selection>::new();
        let mut groups = Vec::new();
        let mut edges = Vec::with_capacity(node.edges.len());
        for tail in &node.tails {
            if term != source.root() {
                let Some((net, offset)) = net_of(term, tail)? else {
                    return Ok(false);
                };
                if source.named_net_has_exit(term, net, offset)? {
                    open.entry((net, offset))
                        .or_insert_with(Selection::new)
                        .own(term, tail);
                    continue;
                }
            }
            tails.insert(tail.clone());
        }
        for (cell, child) in &node.edges {
            if !self.visit(arena, source, child, net_of)? {
                return Ok(false);
            }
            let child = &self.nodes[child];
            if let Some(selected) = &child.closed {
                edges.push((*cell, selected.clone()));
            }
            if child.open.is_empty() {
                continue;
            }
            let name = source.render_cell(term, *cell);
            for (&(net, offset), members) in &child.open {
                if let Some((net, offset)) = source.named_net_above(term, *cell, net, offset)? {
                    if term != source.root() && source.named_net_has_exit(term, net, offset)? {
                        open.entry((net, offset))
                            .or_insert_with(Selection::new)
                            .below(term, *cell, &name, members);
                        continue;
                    }
                    if members.names.is_none() {
                        closing
                            .entry((net, offset))
                            .or_insert_with(Selection::new)
                            .below(term, *cell, &name, members);
                        continue;
                    }
                }
                // Keep literal paths for wire memberships that remain
                // expressible at this immediate closure.
                let mut detached = Selection::new();
                detached.below(term, *cell, &name, members);
                if !close(
                    detached,
                    term,
                    arena,
                    &mut self.unions,
                    &mut tails,
                    &mut groups,
                ) {
                    return Ok(false);
                }
            }
        }
        for (_, local) in closing {
            if !close(
                local,
                term,
                arena,
                &mut self.unions,
                &mut tails,
                &mut groups,
            ) {
                return Ok(false);
            }
        }
        let open = open
            .into_iter()
            .map(|(point, group)| (point, group.finish(term, arena, &mut self.unions)))
            .collect();
        let closed = arena.intern_wire_closures(
            SNode {
                term,
                own: node.own,
                edges,
                tails: tails.into_iter().collect(),
            },
            groups,
        );
        self.nodes
            .insert(digest.to_owned(), Located { closed, open });
        Ok(true)
    }
}

fn close(
    selected: Selection,
    term: TermKey,
    arena: &mut SetArena,
    unions: &mut HashMap<Vec<String>, String>,
    tails: &mut BTreeSet<String>,
    groups: &mut Vec<WireGroup>,
) -> bool {
    if let Some(names) = selected.names {
        names.into_values().all(|name| tails.insert(name))
    } else {
        let members = selected.finish(term, arena, unions);
        groups.push(WireGroup {
            members: members.digest,
            first: members.first,
        });
        true
    }
}
