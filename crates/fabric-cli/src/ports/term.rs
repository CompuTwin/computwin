//! `ports` on a sealed term model (RT-ARCH-1033): the address is resolved down the cell chain, the
//! part's ports come from the stored graph tables of its term, its children are the cells of the
//! term in cell order, and the candidate parts of a hint are counted and found per term by an
//! automaton over the text typed. The work follows the terms and the depth of the address, never
//! the placements.
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::Result;
use fabric_engine::model_store::StoredModel;
use fabric_engine::scoped_records::ScopedRecords;
use fabric_model::normalized::TermKey;
use serde_json::Value;
use std::sync::Arc;

use super::{modes_of, source_of, PartPorts, PortRow};

/// How many instances `ports` and its hints read from the store; the counter law of RT-ARCH-1033
/// asserts that nothing here lists a placement.
pub(crate) struct TermModel {
    records: ScopedRecords,
    evaluations: std::cell::Cell<u64>,
    ports: BTreeMap<TermKey, Vec<String>>,
    internal_names: BTreeMap<TermKey, Vec<String>>,
    hint_branches: RefCell<BTreeMap<HintScope, std::rc::Rc<Vec<HintBranch>>>>,
}

/// Relative owners from an enclosing term follow the real cells down to their
/// own scope. A scope can have an extra owner that is only a generate path.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct HintScope {
    term: TermKey,
    context: u32,
    inherited: Vec<String>,
}

struct HintBranch {
    name: String,
    candidate: bool,
    child: Option<HintScope>,
}

type HintCounts = BTreeMap<(HintScope, Entry), (u128, u128)>;

/// The hint of a part-not-found error: the candidates up to `limit` in order, and how many parts
/// match in all.
pub(crate) struct Candidates {
    pub first: Vec<String>,
    pub total: u128,
}

#[cfg(test)]
std::thread_local! {
    pub(crate) static MODEL_OPENS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl TermModel {
    pub(crate) fn open(dir: &Path) -> Result<Self> {
        #[cfg(test)]
        MODEL_OPENS.set(MODEL_OPENS.get() + 1);
        let (_, stored) = crate::term_graph::load_model_pair(dir, "ports")?;
        Self::from_shared(Arc::new(stored))
    }

    pub(crate) fn from_shared(stored: Arc<StoredModel>) -> Result<Self> {
        use fabric_engine::term_graph::{folds::TERMINAL_END, Val};
        let mut names = BTreeMap::new();
        let mut internal_names = BTreeMap::<_, Vec<String>>::new();
        for row in stored.graph.packed("tg_name").iter() {
            let kind = row.text("kind")?;
            if !matches!(kind, "pin" | "vertex") {
                continue;
            }
            anyhow::ensure!(
                row.int("n")? == 1 && row.int("outer")? == 1,
                "a {kind} row of tg_name states more than one name"
            );
            let term = TermKey(u32::try_from(row.int("term")?)?);
            let name = row.text("name")?.to_owned();
            if kind == "pin" {
                names.insert((term, row.int("target")?), name);
            } else {
                internal_names.entry(term).or_default().push(name);
            }
        }
        for names in internal_names.values_mut() {
            names.sort();
        }
        let mut ports = BTreeMap::<_, Vec<String>>::new();
        for row in stored.graph.rows("tg_vertex") {
            if let [Val::Int(owner), _, Val::Text(kind), _, Val::Int(pin), _, Val::Int(flags)] =
                row.as_slice()
            {
                if kind == "port" || (kind == "terminal" && flags & TERMINAL_END != 0) {
                    let term = TermKey(u32::try_from(*owner)?);
                    if let Some(name) = names.get(&(term, *pin)) {
                        ports.entry(term).or_default().push(name.clone());
                    }
                }
            }
        }
        Ok(Self {
            records: ScopedRecords::new(stored)?,
            evaluations: std::cell::Cell::new(0),
            ports,
            internal_names,
            hint_branches: RefCell::new(BTreeMap::new()),
        })
    }

    pub(crate) fn records(&self) -> &ScopedRecords {
        &self.records
    }

    fn specification_of(&self, term: TermKey) -> Option<&Value> {
        self.records.stored().term_specification(term)
    }

    /// The ports of `part` and the parts directly inside it, as the flat reader answers them.
    /// The (term, state) counts computed since the last call, and the number of terms of the
    /// model (what the counter law compares them with).
    #[cfg(test)]
    pub(crate) fn take_evaluations(&self) -> u64 {
        self.evaluations.replace(0)
    }

    /// The term of the instance at `part`, when it names one.
    #[cfg(test)]
    pub(crate) fn term_of(&self, part: &str) -> Option<TermKey> {
        let resolved = self.records.placement(part).ok()?;
        (!resolved.chain.is_empty()).then_some(resolved.term)
    }

    fn collect_internal_ports(
        &self,
        term: TermKey,
        part: &str,
        ports: &mut BTreeSet<String>,
    ) -> Result<()> {
        let prefix = if part.is_empty() {
            String::new()
        } else {
            format!("{part}/")
        };
        let Some(names) = self.internal_names.get(&term) else {
            return Ok(());
        };
        // The packed table is in its name key order. Skip names outside this
        // part's subtree before testing for direct children.
        let first = names.partition_point(|name| name.as_str() < prefix.as_str());
        for name in &names[first..] {
            let Some(id) = name.strip_prefix(&prefix) else {
                break;
            };
            if !id.is_empty() && !id.contains('/') {
                ports.insert(id.to_owned());
            }
        }
        Ok(())
    }

    pub(crate) fn ports_of(&self, part: &str) -> Result<PartPorts> {
        let part = part.trim_end_matches('/');
        let mut held = PartPorts {
            ports: Vec::new(),
            children: Vec::new(),
            listed: false,
        };
        if part.is_empty() {
            return Ok(held);
        }
        let (chain, rest) = self.records.chain_of(part);
        let mut ids = BTreeSet::new();
        let mut term = self.records.model().root;
        let mut context = 0;
        let mut relative = part;
        for cell in &chain {
            self.collect_internal_ports(term, relative, &mut ids)?;
            relative = relative
                .strip_prefix(&cell.local)
                .ok_or_else(|| anyhow::anyhow!("resolved cell does not match the requested part"))?
                .strip_prefix('/')
                .unwrap_or("");
            term = cell.term;
            context = cell.context;
        }
        self.collect_internal_ports(term, relative, &mut ids)?;
        let is_instance = rest.is_empty() && !chain.is_empty();
        let specification = if is_instance {
            ids.extend(self.ports.get(&term).into_iter().flatten().cloned());
            self.specification_of(term)
        } else {
            None
        };
        held.listed = specification.is_some();
        for id in ids {
            held.ports.push(PortRow {
                path: format!("{part}/{id}"),
                source: specification.and_then(|spec: &Value| source_of(spec, &id)),
                modes: specification
                    .map(|spec| modes_of(spec, &id))
                    .unwrap_or_default(),
            });
        }
        held.ports
            .sort_by(|a, b| fabric_model::path_order::compare_paths(&a.path, &b.path));
        if is_instance {
            for cell in self.records.children_in(term, context) {
                if !cell.name.contains('/') && self.specification_of(cell.term).is_some() {
                    held.children.push(format!("{part}/{}", cell.name));
                }
            }
            held.children
                .sort_by(|a, b| fabric_model::path_order::compare_paths(a, b));
        }
        Ok(held)
    }

    /// The parts whose path ends with or contains `typed`, those that end with it first, each
    /// group in cell order; when nothing matches the whole text, the last segment alone.
    pub(crate) fn candidates(&self, typed: &str, limit: usize) -> Result<Candidates> {
        let typed = typed.trim_matches('/');
        if typed.is_empty() {
            return Ok(Candidates {
                first: Vec::new(),
                total: 0,
            });
        }
        let found = self.rank(typed, limit)?;
        match typed.rsplit_once('/') {
            Some((_, last)) if found.total == 0 && !last.is_empty() => self.rank(last, limit),
            _ => Ok(found),
        }
    }

    fn hint_branches(&self, scope: &HintScope) -> Result<std::rc::Rc<Vec<HintBranch>>> {
        if let Some(known) = self.hint_branches.borrow().get(scope) {
            return Ok(known.clone());
        }
        let mut branches = BTreeMap::new();
        for cell in self.records.children_in(scope.term, scope.context) {
            let term = cell.term;
            let context = cell.context;
            branches.insert(
                cell.name.clone(),
                HintBranch {
                    name: cell.name.clone(),
                    candidate: self.specification_of(term).is_some()
                        || self.ports.contains_key(&term),
                    child: Some(HintScope {
                        term,
                        context,
                        inherited: Vec::new(),
                    }),
                },
            );
        }
        let internal = self
            .internal_names
            .get(&scope.term)
            .map_or(&[][..], Vec::as_slice);
        let owners: BTreeSet<_> = scope
            .inherited
            .iter()
            .map(String::as_str)
            .chain(
                internal
                    .iter()
                    .filter_map(|path| path.rsplit_once('/').map(|(owner, _)| owner)),
            )
            .filter(|owner| !owner.is_empty())
            .collect();
        let mut virtual_owners = Vec::new();
        for owner in owners {
            // The store resolves compound cell names by the first matching prefix.
            let cell_prefix = owner
                .match_indices('/')
                .map(|(offset, _)| &owner[..offset])
                .chain(std::iter::once(owner))
                .find(|prefix| branches.contains_key(*prefix));
            match cell_prefix {
                Some(prefix) if prefix == owner => {
                    branches.get_mut(prefix).unwrap().candidate = true;
                }
                Some(prefix) => {
                    let child = branches.get_mut(prefix).unwrap().child.as_mut().unwrap();
                    child.inherited.push(owner[prefix.len() + 1..].to_owned());
                }
                None => virtual_owners.push(HintBranch {
                    name: owner.to_owned(),
                    candidate: true,
                    child: None,
                }),
            }
        }
        let mut ordered: Vec<_> = branches.into_values().chain(virtual_owners).collect();
        ordered.sort_by(|a, b| fabric_model::path_order::compare_paths(&a.name, &b.name));
        let ordered = std::rc::Rc::new(ordered);
        self.hint_branches
            .borrow_mut()
            .insert(scope.clone(), ordered.clone());
        Ok(ordered)
    }

    fn rank(&self, needle: &str, limit: usize) -> Result<Candidates> {
        let matcher = Matcher::new(needle.as_bytes());
        let mut memo = BTreeMap::new();
        let root = HintScope {
            term: self.records.model().root,
            context: 0,
            inherited: Vec::new(),
        };
        let (ends, contains) = self.count(&matcher, &mut memo, &root, (0, false))?;
        let mut first = Vec::new();
        for group_ends in [true, false] {
            if first.len() >= limit {
                break;
            }
            self.list(
                &matcher,
                &mut memo,
                &root,
                (0, false),
                "",
                group_ends,
                limit,
                &mut first,
            )?;
        }
        Ok(Candidates {
            first,
            total: contains.max(ends),
        })
    }

    /// (parts that end with the needle, parts that contain it) strictly below one placement of
    /// `term` in `context` (the variant of the placement), entered in automaton state `entry`.
    /// The count of a (term, context, state) is memoized, so the work follows the terms and
    /// their contexts, never the placements.
    fn count(
        &self,
        matcher: &Matcher,
        memo: &mut HintCounts,
        scope: &HintScope,
        entry: Entry,
    ) -> Result<(u128, u128)> {
        let key = (scope.clone(), entry);
        if let Some(known) = memo.get(&key) {
            return Ok(*known);
        }
        let (mut ends, mut contains) = (0u128, 0u128);
        for branch in self.hint_branches(scope)?.iter() {
            let (state, hit) = matcher.feed(entry, branch.name.as_bytes());
            if branch.candidate {
                contains += u128::from(hit);
                ends += u128::from(state == matcher.len());
            }
            if let Some(child) = &branch.child {
                let inside = matcher.feed((state, hit), b"/");
                let (e, c) = self.count(matcher, memo, child, inside)?;
                ends += e;
                contains += c;
            }
        }
        self.evaluations.set(self.evaluations.get() + 1);
        memo.insert(key, (ends, contains));
        Ok((ends, contains))
    }

    /// Append, in natural path order, the parts of the group below the scope
    /// up to the limit. Each branch joins its physical owners and bound cells.
    #[allow(clippy::too_many_arguments)]
    fn list(
        &self,
        matcher: &Matcher,
        memo: &mut HintCounts,
        scope: &HintScope,
        entry: Entry,
        prefix: &str,
        group_ends: bool,
        limit: usize,
        out: &mut Vec<String>,
    ) -> Result<()> {
        for branch in self.hint_branches(scope)?.iter() {
            if out.len() >= limit {
                return Ok(());
            }
            let (state, hit) = matcher.feed(entry, branch.name.as_bytes());
            let path = join(prefix, &branch.name);
            let ending = state == matcher.len();
            if branch.candidate && hit && ending == group_ends {
                out.push(path.clone());
            }
            if let Some(child) = &branch.child {
                let inside = matcher.feed((state, hit), b"/");
                let (e, c) = self.count(matcher, memo, child, inside)?;
                let wanted = if group_ends { e } else { c - e };
                if wanted > 0 {
                    self.list(matcher, memo, child, inside, &path, group_ends, limit, out)?;
                }
            }
        }
        Ok(())
    }
}

fn join(parent: &str, local: &str) -> String {
    if parent.is_empty() {
        local.to_owned()
    } else {
        format!("{parent}/{local}")
    }
}

/// The automaton state after the text so far: the length of the longest suffix that is a prefix
/// of the needle, and whether the needle has occurred anywhere.
type Entry = (usize, bool);

/// The Knuth-Morris-Pratt automaton of a needle.
struct Matcher {
    needle: Vec<u8>,
    fail: Vec<usize>,
}

impl Matcher {
    fn new(needle: &[u8]) -> Self {
        let mut fail = vec![0usize; needle.len() + 1];
        let mut k = 0usize;
        for i in 1..needle.len() {
            while k > 0 && needle[i] != needle[k] {
                k = fail[k];
            }
            if needle[i] == needle[k] {
                k += 1;
            }
            fail[i + 1] = k;
        }
        Self {
            needle: needle.to_vec(),
            fail,
        }
    }

    fn len(&self) -> usize {
        self.needle.len()
    }

    fn feed(&self, (mut state, mut hit): Entry, text: &[u8]) -> Entry {
        for &byte in text {
            while state > 0 && (state == self.needle.len() || self.needle[state] != byte) {
                state = self.fail[state];
            }
            if self.needle[state] == byte {
                state += 1;
            }
            hit |= state == self.needle.len();
        }
        (state, hit)
    }
}
