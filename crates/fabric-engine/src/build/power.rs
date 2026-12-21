//! The power network on the term track (RT-ARCH-814 step 4b.5d-1).
//!
//! The flat `power_network` names every part with a power terminal and, per terminal, what it
//! exports, whether it faces the edge of the design and (for a conductor) the terminal it meets.
//! The facts a part type states are a function of the term ([`PowerPart`], one `PowerParts` row);
//! the wiring crosses terms (a cord in a rack meets a supply outside it), so it is derived by
//! expansion, like the route tables: [`expand_power`] walks the placements of the terms that have
//! a row and resolves each terminal on its net with the code the route law uses.
//!
//! The expansion lists placements, so it is the oracle's tool and a full-size one only where the
//! design has power parts (none of the 2GW specifications has a power mode).
use super::internal::LocalPin;
use super::parts::{bound_of, Bound};
use super::wiring::{canonical, net_ends, render_chain, Pinned, Structure, WireSource};
use super::{BuildCx, Fact, LocalCell};
use crate::verilog_internal::Endpoint;
use anyhow::{bail, Context, Result};
use fabric_model::conductors::{PowerNetwork, PowerPart as PowerPartRow, TerminalRef};
use fabric_model::normalized::TermKey;
use fabric_verilog::specification::ComponentKind;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

/// `PowerPart`: the power facts of a part type, as the flat `power_facts` states them per
/// component, with every terminal's wiring unset. `None` for a type with no power terminal. The
/// flat words name the placement path; here it is the term's first placement.
pub struct PowerPart;

impl Fact for PowerPart {
    type Key = TermKey;
    type Value = Option<PowerPartRow>;
    const NAME: &'static str = "PowerPart";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<Self::Value> {
        let own = cx.get::<Bound>(term)?;
        let Some(bound) = bound_of(&own) else {
            return Ok(None);
        };
        match crate::verilog_power_flow::power_part("", bound) {
            Ok(part) => Ok(part),
            // Name the placement in the words, as the flat lowering does.
            Err(_) => {
                let at = first_path(cx, term).unwrap_or_default();
                crate::verilog_power_flow::power_part(&at, bound)
            }
        }
    }
}

/// The path of the first placement of `term` in cell order (for words only).
pub(super) fn first_path(cx: &BuildCx<'_>, term: TermKey) -> Option<String> {
    fn go(cx: &BuildCx<'_>, at: TermKey, target: TermKey, chain: &mut Vec<String>) -> bool {
        let ids = cx.ids();
        for index in 0..ids.block(at).cells.len() {
            let cell = LocalCell(index as u32);
            let child = ids.child(at, cell);
            chain.push(ids.paths(at).render(cell));
            if child == target || go(cx, child, target, chain) {
                return true;
            }
            chain.pop();
        }
        false
    }
    let mut chain = Vec::new();
    go(cx, cx.ids().root(), term, &mut chain).then(|| chain.join("/"))
}

/// What the expansion reads of a design: the block structure and nets (`WireSource`), the
/// terminal counts of a part type and its power part. Two sources answer it: the
/// [`BuildCx`] facts and the rows of a term-track model (`build::routes::ModelSource`).
pub trait PartSource: WireSource {
    fn terminal_count(&self, term: TermKey) -> Result<usize>;
    fn power_part(&self, term: TermKey) -> Result<Option<Arc<PowerPartRow>>>;
}

impl PartSource for BuildCx<'_> {
    fn terminal_count(&self, term: TermKey) -> Result<usize> {
        let own = self.get::<Bound>(term)?;
        Ok(bound_of(&own).map_or(0, |b| b.specification.terminals.len()))
    }
    fn power_part(&self, term: TermKey) -> Result<Option<Arc<PowerPartRow>>> {
        Ok(self.get::<PowerPart>(term)?.as_ref().clone().map(Arc::new))
    }
}

fn internal_kind(kind: ComponentKind) -> bool {
    crate::verilog_internal::kind(kind, false).is_some()
}

/// The absolute path and id of a terminal.
fn endpoint<S: PartSource + ?Sized>(src: &S, end: &Pinned) -> Result<Endpoint> {
    let root = src.root();
    let part = src.term_at(root, &end.chain);
    Ok((
        render_chain(src, root, &end.chain),
        src.terminal_id(part, end.pin)?,
    ))
}

/// The canonical terminals of internal parts with no enclosing part. Remember which
/// children expose a terminal per transparent term, then follow only those children
/// on subsequent placements. Each terminal keeps its actual enclosing path.
pub fn boundary_leaves<S: PartSource + ?Sized>(src: &S) -> Result<BTreeSet<Endpoint>> {
    let mut walk = BoundaryWalk {
        src,
        exposed_children: HashMap::new(),
        chain: Vec::new(),
        leaves: BTreeSet::new(),
    };
    walk.scope(src.root())?;
    Ok(walk.leaves)
}

struct BoundaryWalk<'a, S: ?Sized> {
    src: &'a S,
    exposed_children: HashMap<TermKey, Arc<[LocalCell]>>,
    chain: Vec<LocalCell>,
    leaves: BTreeSet<Endpoint>,
}

impl<S: PartSource + ?Sized> BoundaryWalk<'_, S> {
    fn scope(&mut self, term: TermKey) -> Result<bool> {
        if let Some(children) = self.exposed_children.get(&term).cloned() {
            for &cell in children.iter() {
                self.visit(term, cell)?;
            }
            return Ok(!children.is_empty());
        }
        let mut children = Vec::new();
        for index in 0..self.src.cell_count(term) {
            let cell = LocalCell(index as u32);
            if self.visit(term, cell)? {
                children.push(cell);
            }
        }
        let exposed = !children.is_empty();
        self.exposed_children.insert(term, children.into());
        Ok(exposed)
    }

    fn visit(&mut self, parent: TermKey, cell: LocalCell) -> Result<bool> {
        let child = self.src.child(parent, cell);
        self.chain.push(cell);
        let exposed = match self.src.kind(child)? {
            None => self.scope(child)?,
            Some(kind) if internal_kind(kind) => {
                let count = self.src.terminal_count(child)?;
                for pin in 0..count {
                    let leaf = canonical(
                        self.src,
                        self.src.root(),
                        &Pinned {
                            chain: self.chain.clone(),
                            pin: LocalPin(pin as u32),
                        },
                    )?;
                    self.leaves.insert(endpoint(self.src, &leaf)?);
                }
                count > 0
            }
            Some(_) => false,
        };
        self.chain.pop();
        Ok(exposed)
    }
}

/// `BoundaryLeaves`: the flat `boundary_terminals` of the design, as absolute (part path, terminal
/// id) pairs, computed once (RT-ARCH-814 4b.5d; 4b.5d-2 reads it too). Empty where a part encloses
/// everything, as it does under the 2GW's datacenter.
pub struct BoundaryLeaves;

impl Fact for BoundaryLeaves {
    type Key = super::constraints::Whole;
    type Value = BTreeSet<Endpoint>;
    const NAME: &'static str = "BoundaryLeaves";

    fn compute(cx: &BuildCx<'_>, _: super::constraints::Whole) -> Result<Self::Value> {
        boundary_leaves(cx)
    }
}

/// Validate each part where its incident power nets have a distinct wiring context.
/// A boundary flag changes load checks, but does not participate in network consistency.
pub(super) fn validate_part_contexts(
    cx: &BuildCx<'_>,
    model: &fabric_model::normalized::Model,
) -> Result<()> {
    let src = super::routes::ModelSource::new(model, cx);
    let parents = super::board::Parents::of(&src);
    let mut first_error: Option<(String, String)> = None;
    for parent in cx.ids().keys() {
        for index in 0..src.cell_count(parent) {
            let cell = LocalCell(index as u32);
            let child = src.child(parent, cell);
            let Some(base) = src.power_part(child)? else {
                continue;
            };
            let mut nets = Vec::new();
            if base.conductor {
                let pins = src.pins(parent)?;
                for i in 0..src.terminal_count(child)? {
                    let pin = LocalPin(i as u32);
                    if base.terminals.contains_key(&src.terminal_id(child, pin)?) {
                        nets.extend(pins.net_of_pin(cell, pin));
                    }
                }
            }
            for mut chain in super::contexts::contexts(&src, &parents, parent, &nets)? {
                chain.push(cell);
                let path = render_chain(&src, src.root(), &chain);
                let effective = model.variant_term_at(&path).unwrap_or(child);
                let part = src.power_part(effective)?.unwrap_or_else(|| base.clone());
                let (_, placed) = placed_power_part(&src, child, &chain, &part, None)?;
                let mut targets = HashMap::new();
                for terminal in placed.terminals.values() {
                    for target in terminal.exports.iter().chain(&terminal.meets) {
                        if targets.contains_key(target) {
                            continue;
                        }
                        let Some(end) = super::root_checks::find_chain(cx, &target.part)? else {
                            continue;
                        };
                        let Some(&(owner, leaf)) = end.last() else {
                            continue;
                        };
                        let term = model
                            .variant_term_at(&target.part)
                            .unwrap_or_else(|| src.child(owner, leaf));
                        if let Some(peer) = src.power_part(term)? {
                            if peer.terminals.contains_key(&target.terminal) {
                                targets.insert(target.clone(), peer.conductor);
                            }
                        }
                    }
                }
                if let Err(words) = placed.validate_at(&path, |target| targets.get(target).copied())
                {
                    if first_error.as_ref().is_none_or(|(first, _)| &path < first) {
                        first_error = Some((path, words));
                    }
                }
            }
        }
    }
    if let Some((_, error)) = first_error {
        bail!(error);
    }
    Ok(())
}

pub(super) fn placed_power_part<S: PartSource + ?Sized>(
    src: &S,
    term: TermKey,
    chain: &[LocalCell],
    part: &PowerPartRow,
    boundary: Option<&BTreeSet<Endpoint>>,
) -> Result<(String, PowerPartRow)> {
    let root = src.root();
    let path = render_chain(src, root, chain);
    let exports = src.exports(term)?;
    let mut placed = part.clone();
    let mut pin_of: HashMap<String, usize> = HashMap::new();
    for pin in 0..src.terminal_count(term)? {
        pin_of.insert(src.terminal_id(term, LocalPin(pin as u32))?, pin);
    }
    for (id, terminal) in &mut placed.terminals {
        let pin = *pin_of
            .get(id)
            .with_context(|| format!("power terminal {path}/{id} is no terminal"))?;
        let own = Pinned {
            chain: chain.to_vec(),
            pin: LocalPin(pin as u32),
        };
        if let Some((below, target)) = exports.get(&(pin as u32)) {
            let target_term = src.term_at(term, below);
            // Resolve the physical terminal before projecting the power edge.
            // Missing or invalid pins are structural errors. A real pin of a
            // signal conductor contributes no power edge.
            let target = src.terminal_id(target_term, *target)?;
            if src
                .power_part(target_term)?
                .is_some_and(|part| part.terminals.contains_key(&target))
            {
                let relative = render_chain(src, term, below);
                terminal.exports = Some(TerminalRef::new(format!("{path}/{relative}"), target));
            }
        }
        if let Some(boundary) = boundary {
            let leaf = canonical(src, root, &own)?;
            terminal.boundary = boundary.contains(&endpoint(src, &leaf)?);
        }
        if !part.conductor {
            continue;
        }
        let Some(ends) = net_ends(src, root, &own)? else {
            bail!("power terminal {path}/{id} has no net");
        };
        let peers: Vec<_> = ends
            .iter()
            .filter(|e| {
                e.leaf.chain != chain
                    && !matches!(
                        e.kind,
                        ComponentKind::Cable
                            | ComponentKind::InternalLink
                            | ComponentKind::ServiceLink
                    )
            })
            .collect();
        if let [peer] = peers[..] {
            let (part_path, terminal_id) = endpoint(src, &peer.leaf)?;
            terminal.meets = Some(TerminalRef::new(part_path, terminal_id));
        }
    }
    Ok((path, placed))
}

/// The flat `power_network` derived from the power parts of the terms and the wiring: every
/// placement of a term that has a part, in path order; per terminal what it exports, whether it
/// faces the edge, and for a conductor's terminal the one real terminal it meets.
pub fn expand_power<S: PartSource + ?Sized>(src: &S) -> Result<PowerNetwork> {
    let root = src.root();
    let boundary = boundary_leaves(src)?;
    let mut has: HashMap<TermKey, bool> = HashMap::new();
    fn holds<S: PartSource + ?Sized>(
        src: &S,
        term: TermKey,
        has: &mut HashMap<TermKey, bool>,
    ) -> Result<bool> {
        if let Some(known) = has.get(&term) {
            return Ok(*known);
        }
        let mut found = src.power_part(term)?.is_some();
        for index in 0..src.cell_count(term) {
            if found {
                break;
            }
            found = holds(src, src.child(term, LocalCell(index as u32)), has)?;
        }
        has.insert(term, found);
        Ok(found)
    }
    struct Walk<'a, S: PartSource + ?Sized> {
        src: &'a S,
        boundary: &'a BTreeSet<Endpoint>,
        network: PowerNetwork,
    }
    impl<S: PartSource + ?Sized> Walk<'_, S> {
        fn place(&mut self, term: TermKey, chain: &[LocalCell], part: &PowerPartRow) -> Result<()> {
            let (path, placed) =
                placed_power_part(self.src, term, chain, part, Some(self.boundary))?;
            self.network.parts.insert(path, placed);
            Ok(())
        }

        fn walk(
            &mut self,
            term: TermKey,
            chain: &mut Vec<LocalCell>,
            has: &mut HashMap<TermKey, bool>,
        ) -> Result<()> {
            for index in 0..self.src.cell_count(term) {
                let cell = LocalCell(index as u32);
                let child = self.src.child(term, cell);
                if !holds(self.src, child, has)? {
                    continue;
                }
                chain.push(cell);
                if let Some(part) = self.src.power_part(child)? {
                    self.place(child, chain, &part)?;
                }
                self.walk(child, chain, has)?;
                chain.pop();
            }
            Ok(())
        }
    }
    let mut walk = Walk {
        src,
        boundary: &boundary,
        network: PowerNetwork::default(),
    };
    walk.walk(root, &mut Vec::new(), &mut has)?;
    // A conductor that meets a terminal with no power mode is not wired to the network, and a
    // wrapper whose export carries no power is no export of power (the flat rule).
    let mut network = walk.network;
    let known: BTreeSet<TerminalRef> = network
        .terminals()
        .map(|(reference, _)| reference)
        .collect();
    for part in network.parts.values_mut() {
        for terminal in part.terminals.values_mut() {
            if terminal
                .meets
                .as_ref()
                .is_some_and(|target| !known.contains(target))
            {
                terminal.meets = None;
            }
        }
    }
    network.validate().map_err(anyhow::Error::msg)?;
    Ok(network)
}

/// One group of members of a power budget: the placements of one part type under one parent
/// context, counted, never listed (RT-ARCH-1019). `first` is the path of the first placement in
/// depth-first term order, the one every message names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberGroup {
    pub first: String,
    pub count: u128,
    pub power_milliwatts: u64,
    pub basis: fabric_model::power::PowerBasis,
}

/// The sum of a budget's members: `count x power` per group in checked u128, so an overflow is an
/// error naming the group (never a saturation), and the one basis the groups declare (a mix is an
/// error naming the first group of the second basis, the flat words of `reassess`).
pub fn fold_members(
    scope: &str,
    groups: &[MemberGroup],
) -> Result<(fabric_model::power::PowerBasis, u128)> {
    let mut basis = None;
    let mut used = 0_u128;
    for group in groups {
        match basis {
            Some(previous) if previous != group.basis => bail!(
                "mixed configured/rated power bases in budget {scope} at {}",
                group.first
            ),
            _ => basis = Some(group.basis),
        }
        used = u128::from(group.power_milliwatts)
            .checked_mul(group.count)
            .and_then(|product| used.checked_add(product))
            .with_context(|| format!("power budget arithmetic overflow at {}", group.first))?;
    }
    Ok((basis.context("missing power basis")?, used))
}

#[cfg(test)]
mod fold_tests {
    use super::*;
    use fabric_model::power::PowerBasis::{Configured, Rated};

    fn group(
        first: &str,
        count: u128,
        power: u64,
        basis: fabric_model::power::PowerBasis,
    ) -> MemberGroup {
        MemberGroup {
            first: first.into(),
            count,
            power_milliwatts: power,
            basis,
        }
    }

    #[test]
    fn the_fold_equals_the_per_member_sum() {
        let groups = [
            group("a/racks[0]/unit", 181, 1_100_000_000, Configured),
            group("b/x", 3, 7, Configured),
        ];
        let flat: u128 = (0..181).map(|_| 1_100_000_000_u128).sum::<u128>() + 3 * 7;
        assert_eq!(fold_members("s", &groups).unwrap(), (Configured, flat));
    }

    #[test]
    fn an_overflow_is_an_error_naming_the_group_never_a_saturation() {
        let groups = [
            group("a", 1, 5, Configured),
            group("big/unit", u128::MAX, 2, Configured),
        ];
        let error = format!("{:#}", fold_members("s", &groups).unwrap_err());
        assert!(
            error.contains("overflow") && error.contains("big/unit"),
            "{error}"
        );
    }

    #[test]
    fn a_mixed_basis_names_the_first_group_of_the_second() {
        let groups = [group("a", 1, 5, Configured), group("b", 2, 5, Rated)];
        let error = format!("{:#}", fold_members("s", &groups).unwrap_err());
        assert!(error.contains("mixed") && error.contains("at b"), "{error}");
    }

    #[test]
    fn no_member_is_no_basis() {
        assert!(fold_members("s", &[]).is_err());
    }
}
