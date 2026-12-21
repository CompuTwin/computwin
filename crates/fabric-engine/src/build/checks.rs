//! Checks as folds (RT-ARCH-814 step 4b.4): the NVLink coverage check composed over the block tree.
//!
//! A required NVLink boundary port is a coverage obligation: some link must end on it. For a term
//! `T`, [`Coverage::open`] lists the required ports below `T` that no link owned at or below `T`
//! occupies:
//!
//! ```text
//! open(T) = ( required_own(T) + sum over cells c of T of lift_c(open(child(c))) ) - occupied(T)
//! ```
//!
//! A link is owned by the deepest block that holds both its ends (composition proof, correction
//! 2), so `occupied(T)` is the ports the links owned by `T` end on, each named as an own port or as
//! `(cell, index into the child's open list)`. [`compose`] is that one pure function and
//! [`NvlinkCoverage`] calls it per term. The design passes when `open(root)` is empty. This stage
//! owns logical links only; physical cables (stage 4b.5) are added to the same `occupied` input,
//! so until then a design whose obligations need cables is `Open`, awaiting them, and
//! [`require_complete`] refuses it: a check with obligations that is not composed is an error,
//! never a skip.
//!
//! The fact is keyed by term, not by `internal` class: a row's racks are no part the `internal`
//! aspect reads, so two terms of one class can hold different racks and different open lists.
use super::internal::{LogicalLinks, NvlinkPorts};
use super::{BuildCx, Fact, LocalCell};
use anyhow::{bail, Result};
use fabric_model::normalized::{TermKey, REL};
use std::collections::{BTreeMap, HashMap, HashSet};

/// An own required port: its number in the term's list of required ports.
pub type Port = u32;

/// One open obligation of a term: an own port, or the `index`th open obligation of the child in
/// `cell` (one level deep: a term never copies what its children hold).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Obligation {
    Own(Port),
    Child { cell: LocalCell, index: u32 },
}

/// What a term leaves open.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Coverage {
    pub open: Vec<Obligation>,
}

/// Everything a term could leave open before its own links discharge any of it: its own ports,
/// then each child's open obligations in cell order.
pub fn unresolved(own: &[Port], children: &[(LocalCell, &Coverage)]) -> Vec<Obligation> {
    let mut own: Vec<Port> = own.to_vec();
    own.sort_unstable();
    own.dedup();
    let mut kids: Vec<(LocalCell, &Coverage)> = children.to_vec();
    kids.sort_by_key(|(cell, _)| *cell);
    let mut all: Vec<Obligation> = own.into_iter().map(Obligation::Own).collect();
    for (cell, coverage) in kids {
        all.extend((0..coverage.open.len() as u32).map(|index| Obligation::Child { cell, index }));
    }
    all
}

/// The composition: what remains open at a term from its own required ports, its children's open
/// obligations and the obligations its own links occupy. Pure, and independent of the order the
/// children are listed in.
pub fn compose(
    own: &[Port],
    children: &[(LocalCell, &Coverage)],
    occupied: &[Obligation],
) -> Coverage {
    let occupied: HashSet<Obligation> = occupied.iter().copied().collect();
    Coverage {
        open: unresolved(own, children)
            .into_iter()
            .filter(|obligation| !occupied.contains(obligation))
            .collect(),
    }
}

/// `NvlinkCoverage`: `open(T)` of a term, from its own required ports (the class's `NvlinkPorts`),
/// its children's coverage and the logical links its rack owns (the class's `LogicalLinks`).
pub struct NvlinkCoverage;

/// The name of an open obligation below `term`, relative to it (the [`REL`] marker, then the path
/// of the port), rendered through the path tables and the owners' own lists.
fn name_of(cx: &BuildCx<'_>, term: TermKey, obligation: Obligation) -> Result<String> {
    match obligation {
        Obligation::Own(port) => {
            let ports = cx.get::<NvlinkPorts>(cx.internal_class(term))?;
            ports
                .required
                .get(port as usize)
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("an own required port names a missing entry"))
        }
        Obligation::Child { cell, index } => {
            let ids = cx.ids();
            let child = ids.child(term, cell);
            let below = cx.get::<NvlinkCoverage>(child)?;
            let inner = name_of(
                cx,
                child,
                *below
                    .open
                    .get(index as usize)
                    .ok_or_else(|| anyhow::anyhow!("an open obligation names a missing entry"))?,
            )?;
            let head = ids.paths(term).render(cell);
            // The child's own spelling is relative to the child; below the term it follows the
            // cell's path.
            Ok(match inner.strip_prefix(REL) {
                Some(rest) => format!("{REL}/{head}{rest}"),
                None => inner,
            })
        }
    }
}

impl Fact for NvlinkCoverage {
    type Key = TermKey;
    type Value = Coverage;
    const NAME: &'static str = "NvlinkCoverage";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<Coverage> {
        let ids = cx.ids();
        let class = cx.internal_class(term);
        let ports = cx.get::<NvlinkPorts>(class)?;
        let links = cx.get::<LogicalLinks>(class)?;
        let own: Vec<Port> = (0..ports.required.len() as Port).collect();
        // Only cells with open obligations contribute: a leaf has none.
        let mut kids = Vec::new();
        for index in 0..ids.block(term).cells.len() {
            let cell = LocalCell(index as u32);
            let child = ids.child(term, cell);
            if ids.block(child).cells.is_empty() {
                continue;
            }
            let coverage = cx.get::<NvlinkCoverage>(child)?;
            if !coverage.open.is_empty() {
                kids.push((cell, coverage));
            }
        }
        let children: Vec<(LocalCell, &Coverage)> = kids.iter().map(|(c, v)| (*c, &**v)).collect();
        if links.is_empty() {
            return Ok(compose(&own, &children, &[]));
        }
        // Name every candidate once, then find the ends of the term's links among them.
        let candidates = unresolved(&own, &children);
        let mut by_name: HashMap<String, Obligation> = HashMap::with_capacity(candidates.len());
        for obligation in candidates {
            by_name.insert(name_of(cx, term, obligation)?, obligation);
        }
        let mut occupied = Vec::new();
        for link in links.iter() {
            for end in ["from_port", "to_port"] {
                let Some(port) = link[end].as_str() else {
                    bail!("a logical link holds no {end}");
                };
                if let Some(obligation) = by_name.get(port) {
                    occupied.push(*obligation);
                }
            }
        }
        Ok(compose(&own, &children, &occupied))
    }
}

// ---------------------------------------------------------------------------------------------
// State

/// Where one check stands after a build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckState {
    /// The design has nothing to check: complete.
    NoObligations,
    /// Every obligation (counted as the flat model counts them, by placement) is discharged.
    Discharged { obligations: u64 },
    /// Obligations remain: the first by path, the total, and what would discharge them.
    Open {
        open: Vec<String>,
        total: u64,
        obligations: u64,
        awaiting: Option<&'static str>,
    },
}

/// The checks the term track composes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TermChecks {
    pub nvlink_coverage: CheckState,
}

/// What the physical cables would discharge, until they are an input.
pub const AWAITING_CABLES: &str = "4b.5: physical links are not composed yet";

/// Every port `open(root)` holds, rendered below the root (the flat spelling), sorted. For a check
/// that needs the whole list, not the eight a state names.
pub fn open_ports(cx: &BuildCx<'_>) -> Result<Vec<String>> {
    let root = cx.ids().root();
    let coverage = cx.get::<NvlinkCoverage>(root)?;
    let mut out = Vec::with_capacity(coverage.open.len());
    for obligation in &coverage.open {
        let name = name_of(cx, root, *obligation)?;
        out.push(match name.strip_prefix(REL) {
            Some(rest) => rest.trim_start_matches('/').to_owned(),
            None => name,
        });
    }
    out.sort();
    Ok(out)
}

/// The required ports of every term as the flat model spells them: each term's own list at each of
/// its placements. Lists placements, so it is for designs within the expansion budget.
pub fn expanded_required(cx: &BuildCx<'_>) -> Result<Vec<String>> {
    let ids = cx.ids();
    let mut out = Vec::new();
    for term in ids.keys() {
        let ports = cx.get::<NvlinkPorts>(cx.internal_class(term))?;
        if ports.required.is_empty() {
            continue;
        }
        for chain in cx.get::<super::constraints::PlacementsOf>(term)?.iter() {
            let prefix = super::constraints::render_chain(ids, chain);
            for port in &ports.required {
                let rest = port
                    .strip_prefix(REL)
                    .map_or(port.as_str(), |r| r.trim_start_matches('/'));
                out.push(if prefix.is_empty() {
                    rest.to_owned()
                } else {
                    format!("{prefix}/{rest}")
                });
            }
        }
    }
    out.sort();
    Ok(out)
}

/// How many open ports a state lists.
const LISTED: usize = 8;

/// A check with obligations that is not composed is an error, never a skip: whatever `awaiting`
/// says, an open check refuses the design and names the check.
pub fn require_complete(checks: &TermChecks) -> Result<()> {
    match &checks.nvlink_coverage {
        CheckState::NoObligations | CheckState::Discharged { .. } => Ok(()),
        CheckState::Open {
            open,
            total,
            obligations,
            awaiting,
        } => {
            bail!(
            "nvlink coverage is open: {total} of {obligations} required NVLink ports have no link \
             ({}{}){}",
            open.join(", "),
            if (open.len() as u64) < *total { ", ..." } else { "" },
            awaiting.map_or(String::new(), |a| format!("; awaiting {a}"))
        )
        }
    }
}

/// The checks of a design: `open(root)` from the fold, the obligations by placement count.
pub fn term_checks(cx: &BuildCx<'_>) -> Result<TermChecks> {
    let ids = cx.ids();
    let mut obligations: u128 = 0;
    for term in ids.keys() {
        let ports = cx.get::<NvlinkPorts>(cx.internal_class(term))?;
        obligations += ports.required.len() as u128 * ids.block(term).placements;
    }
    let obligations = u64::try_from(obligations)?;
    let root = ids.root();
    let coverage = cx.get::<NvlinkCoverage>(root)?;
    let nvlink_coverage = if obligations == 0 {
        CheckState::NoObligations
    } else if coverage.open.is_empty() {
        CheckState::Discharged { obligations }
    } else {
        let mut names = BTreeMap::new();
        for obligation in &coverage.open {
            names.insert(name_of(cx, root, *obligation)?, ());
        }
        let open = names
            .into_keys()
            .map(|name| {
                name.strip_prefix(REL)
                    .map_or(name.clone(), |r| r.trim_start_matches('/').to_owned())
            })
            .take(LISTED)
            .collect();
        CheckState::Open {
            open,
            total: coverage.open.len() as u64,
            obligations,
            awaiting: Some(AWAITING_CABLES),
        }
    };
    Ok(TermChecks { nvlink_coverage })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tree of terms for the algebra: own ports, children by cell, and the occupied ports named
    /// by their leaf identity (the cells down to the port).
    #[derive(Clone, Debug)]
    struct Node {
        own: Vec<Port>,
        kids: Vec<(u32, Node)>,
        occupied: Vec<(Vec<u32>, Port)>,
    }

    fn leaf(own: &[Port]) -> Node {
        Node {
            own: own.to_vec(),
            kids: Vec::new(),
            occupied: Vec::new(),
        }
    }

    type Leaf = (Vec<u32>, Port);

    /// The leaf an obligation of `node` stands for.
    fn identity(node: &Node, coverage: &Coverage, obligation: Obligation) -> Leaf {
        match obligation {
            Obligation::Own(port) => (Vec::new(), port),
            Obligation::Child { cell, index } => {
                let (_, child) = node.kids.iter().find(|(c, _)| *c == cell.0).unwrap();
                let below = open(child);
                let _ = coverage;
                let (mut path, port) = identity(child, &below, below.open[index as usize]);
                path.insert(0, cell.0);
                (path, port)
            }
        }
    }

    fn open(node: &Node) -> Coverage {
        let covers: Vec<(LocalCell, Coverage)> = node
            .kids
            .iter()
            .map(|(c, n)| (LocalCell(*c), open(n)))
            .collect();
        let children: Vec<(LocalCell, &Coverage)> = covers.iter().map(|(c, v)| (*c, v)).collect();
        let candidates = unresolved(&node.own, &children);
        let occupied: Vec<Obligation> = candidates
            .iter()
            .copied()
            .filter(|o| {
                let id = identity_in(node, &children, *o);
                node.occupied.contains(&id)
            })
            .collect();
        compose(&node.own, &children, &occupied)
    }

    /// The leaf of an obligation among `children` (their coverage given).
    fn identity_in(node: &Node, children: &[(LocalCell, &Coverage)], o: Obligation) -> Leaf {
        match o {
            Obligation::Own(port) => (Vec::new(), port),
            Obligation::Child { cell, index } => {
                let (_, child) = node.kids.iter().find(|(c, _)| *c == cell.0).unwrap();
                let below = children.iter().find(|(c, _)| *c == cell).unwrap().1;
                let (mut path, port) = identity(child, below, below.open[index as usize]);
                path.insert(0, cell.0);
                (path, port)
            }
        }
    }

    fn leaves(node: &Node) -> std::collections::BTreeSet<Leaf> {
        let coverage = open(node);
        coverage
            .open
            .iter()
            .map(|o| identity(node, &coverage, *o))
            .collect()
    }

    fn sample() -> Node {
        Node {
            own: vec![0],
            kids: vec![
                (
                    0,
                    Node {
                        own: vec![0, 1],
                        kids: vec![(5, leaf(&[0, 1, 2]))],
                        occupied: vec![(vec![5], 1)],
                    },
                ),
                (1, leaf(&[0, 1])),
                (3, leaf(&[7])),
            ],
            occupied: vec![(vec![1], 0), (vec![0], 0)],
        }
    }

    #[test]
    fn the_order_the_children_are_listed_in_does_not_matter() {
        let a = Coverage {
            open: vec![Obligation::Own(0), Obligation::Own(2)],
        };
        let b = Coverage {
            open: vec![Obligation::Own(1)],
        };
        let one = compose(&[3, 1], &[(LocalCell(2), &a), (LocalCell(7), &b)], &[]);
        let two = compose(&[1, 3], &[(LocalCell(7), &b), (LocalCell(2), &a)], &[]);
        assert_eq!(one, two);
        assert_eq!(one.open.len(), 5);
    }

    #[test]
    fn a_link_discharges_exactly_its_two_ends() {
        let node = leaf(&[0, 1, 2, 3]);
        let none = compose(&node.own, &[], &[]);
        let linked = compose(&node.own, &[], &[Obligation::Own(1), Obligation::Own(3)]);
        assert_eq!(none.open.len(), 4);
        assert_eq!(linked.open, vec![Obligation::Own(0), Obligation::Own(2)]);
    }

    #[test]
    fn wrapping_cells_in_an_intermediate_term_that_owns_no_link_changes_nothing() {
        let flat = sample();
        let before = leaves(&flat);
        // Wrap cells 1 and 3 in a new term at cell 9: the leaf identities gain one path step.
        let mut wrapped = flat.clone();
        let moved: Vec<(u32, Node)> = wrapped
            .kids
            .iter()
            .filter(|(c, _)| *c == 1 || *c == 3)
            .cloned()
            .collect();
        wrapped.kids.retain(|(c, _)| *c != 1 && *c != 3);
        wrapped.kids.push((
            9,
            Node {
                own: Vec::new(),
                kids: moved,
                occupied: Vec::new(),
            },
        ));
        wrapped.occupied = vec![(vec![9, 1], 0), (vec![0], 0)];
        let after = leaves(&wrapped);
        let strip = |set: &std::collections::BTreeSet<Leaf>| {
            set.iter()
                .map(|(path, port)| {
                    let mut path = path.clone();
                    if path.first() == Some(&9) {
                        path.remove(0);
                    }
                    (path, *port)
                })
                .collect::<std::collections::BTreeSet<_>>()
        };
        assert_eq!(before, strip(&after));
    }

    #[test]
    fn moving_a_links_ownership_up_one_level_changes_nothing_at_or_above_the_new_owner() {
        // The link on two ports of cell 0 is owned by cell 0 ...
        let low = sample();
        // ... or by the parent, which then names the same ports through (cell 0, index).
        let mut high = sample();
        high.kids[0].1.occupied.clear();
        high.occupied.push((vec![0, 5], 1));
        assert_eq!(leaves(&low), leaves(&high));
        // Below the new owner the ports are open again: the child alone differs.
        assert_ne!(open(&low.kids[0].1), open(&high.kids[0].1));
    }

    #[test]
    fn an_obligation_nothing_occupies_stays_open_to_the_root() {
        let open_leaves = leaves(&sample());
        assert!(open_leaves.contains(&(vec![3], 7)));
        assert!(!open_leaves.contains(&(vec![1], 0)));
    }
}
