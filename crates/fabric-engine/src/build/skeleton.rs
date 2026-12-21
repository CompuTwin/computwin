//! `Skeleton` (RT-ARCH-814 step 4b.6-1c): the hop graph of a design contracted to its hubs, one
//! component per bounded reachability domain, built at the root from [`super::hop_runs::HopRuns`].
//!
//! The flat hop graph is contracted by one rule: a vertex stays when it is a crossbar of three or
//! more ports (a *hub*), a member of a domain (a *terminal*) or has a degree other than two, and a
//! chain of vertices of degree two between two such vertices is one edge. Here the contraction is
//! computed from the closed runs of the term fold, never from the instance list:
//!
//! - an **edge class** is the chains between one pair of hubs with the same hop length and mark:
//!   its lanes, the least and the most weight, the hop length, whether a weight is unstated, and
//!   the least slot of the port each side enters (the flat order key of the hub-side vertex is the
//!   hub's key with that slot);
//! - a **terminal group** is the terminals of one domain behind one anchor hub with one chain
//!   (hops, weight, mark), as sorted position intervals of the domain's member list;
//! - per anchor, the least weight and hop length over its edges, and bitsets over the component's
//!   dense hub index of the neighbours through weight-tight and hop-tight edges;
//! - the unstated figures (component and term) of everything the component reaches.
//!
//! The classes of a term are relative to its sites; the placements of the term shift them to
//! global site ids (a depth-first walk over the placements of the block types that hold any). A
//! chain weighs the forwarding figure of each hub port it leaves plus the figure of its link; its
//! hop length is the strand plus one forwarding edge per hub end.
pub mod interior;
mod member_positions;
mod support;

use member_positions::Positions;
pub use support::HubSupport;

use super::constraints::Whole;
use super::domain_reps::RepClaims;
use super::domains::{ClaimSet, DomainSet, Domains, Members, SourceDomainOrder};
use super::figures::{ForwardingFigures, LinkFigures, Orientation};
use super::flat_order::FlatVertexKey;
use super::hop_runs::{decode, GroupKind, HopRuns, HopRunsOf, Sites};
use super::internal::LocalPin;
use super::paths::{flat_of, PathSigs};
use super::wiring::WireSource;
use super::{BuildCx, Fact};
use anyhow::{ensure, Context, Result};
use fabric_model::identifier_escape::escape;
use fabric_model::latency::{LatencyStep, LatencyStepKind};
use fabric_model::normalized::TermKey;
use rayon::prelude::*;
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, OnceLock};

/// The terminals of one run behind one anchor are not all in the same domains.
#[derive(Debug)]
struct RunSplit(String);

impl std::fmt::Display for RunSplit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for RunSplit {}

type RankedDomain = (usize, usize);

/// One terminal name can occur in many selected domains. A composed domain
/// cannot have a member outside its exact placement prefix.
#[derive(Default)]
struct DomainCandidates<'a> {
    absolute: Vec<RankedDomain>,
    composed: std::collections::BTreeMap<&'a str, Vec<RankedDomain>>,
}

impl<'a> DomainCandidates<'a> {
    fn insert(&mut self, placement: &'a str, rank: RankedDomain) {
        if placement.is_empty() {
            self.absolute.push(rank);
        } else {
            self.composed.entry(placement).or_default().push(rank);
        }
    }

    /// A narrower declaration may select only some devices in this placement.
    fn has_descendant(&self, prefix: &str) -> bool {
        use std::ops::Bound::{Included, Unbounded};
        self.composed
            .range::<str, _>((Included(prefix), Unbounded))
            .next()
            .is_some_and(|(scope, _)| scope.starts_with(prefix))
    }

    fn in_scope<'s>(
        &'s self,
        path: &str,
        selected: &'s mut Vec<RankedDomain>,
    ) -> &'s [RankedDomain] {
        if self.composed.is_empty() {
            return &self.absolute;
        }
        selected.clear();
        selected.extend_from_slice(&self.absolute);
        if self.composed.len() == 1 {
            let (&scope, scoped) = self.composed.iter().next().unwrap();
            if !path
                .strip_prefix(scope)
                .is_some_and(|rest| rest.starts_with('/'))
            {
                return &self.absolute;
            }
            if self.absolute.is_empty() {
                return scoped;
            }
            selected.extend_from_slice(scoped);
        } else {
            for (end, _) in path.match_indices('/') {
                if let Some(scoped) = self.composed.get(&path[..end]) {
                    selected.extend_from_slice(scoped);
                }
            }
        }
        // When nested and absolute declarations can both match, test them
        // in the original bound/domain order.
        selected.sort_unstable();
        selected
    }
}

/// The chains between one pair of hubs with one hop length and mark.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EdgeClass {
    /// Dense hub indices of the component, `lo <= hi`.
    pub lo: u32,
    pub hi: u32,
    pub hops: u32,
    /// Some weight on the chains is unstated.
    pub mark: bool,
    pub lanes: u64,
    /// In half-picoseconds: the least and the most over the lanes.
    pub wmin: u64,
    pub wmax: u64,
    /// The least slot of the port entered at `lo` and at `hi`.
    pub near: (u32, u32),
}

/// The strands a link has: the lane positions of its cable, or for a harness leg the positions of
/// the branch connector it reaches (the flat connection's `positions`); at least one.
pub fn strands_of(cx: &BuildCx<'_>, flat: &super::paths::FlatLink) -> Result<u32> {
    for step in flat.steps.iter().filter(|s| s.cable) {
        let row = cx.get::<super::routes::CableTypes>(step.ty)?;
        if let Some(row) = row.as_ref().as_ref() {
            return Ok(cable_strands(row));
        }
    }
    Ok(1)
}

pub(crate) fn cable_strands(row: &super::routes::CableTypeRow) -> u32 {
    let count = match &row.harness {
        None => u32::from(row.lane_positions),
        Some(harness) => harness
            .template
            .terminals
            .iter()
            .find(|terminal| {
                terminal.role == fabric_model::cable_assembly::AssemblyTerminalRole::Branch
            })
            .map_or(0, |terminal| u32::from(terminal.positions)),
    };
    count.max(1)
}

/// The terminals of one domain behind one anchor with one chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    /// Dense hub index.
    pub anchor: u32,
    pub kind: GroupKind,
    pub hops: u32,
    pub weight: u64,
    pub mark: bool,
    /// The slot of the anchor's port the chain enters, least over the members.
    pub near: u32,
    /// Sorted, disjoint, inclusive position intervals of the domain's member list.
    pub intervals: Vec<(u64, u64)>,
    pub count: u64,
}

impl Group {
    /// The near or far end of a direct link, which uses its near terminal as
    /// a bookkeeping anchor. A port on a forwarding hub can also be one hop.
    pub(crate) fn direct_end(&self) -> Option<usize> {
        match self.kind {
            GroupKind::SelfEnd => Some(0),
            GroupKind::Direct => Some(1),
            GroupKind::Anchored => None,
        }
    }
}

/// The terminals of one group that share one chain figure (`SkeletonOf.chains[chain]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub group: u32,
    pub chain: u32,
    pub intervals: Vec<(u64, u64)>,
    pub count: u64,
}

/// What an anchor knows of its neighbourhood.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Anchor {
    pub hub: u32,
    /// The least weight and hop length over the edge classes at the anchor (`None`: no edge).
    pub wmin: Option<u64>,
    pub hmin: Option<u32>,
    /// Over the dense hub index: the neighbours through an edge of that weight (hop length).
    pub weight_tight: Vec<u64>,
    pub hop_tight: Vec<u64>,
}

/// One bounded domain.
#[derive(Debug, Clone, Default)]
pub struct Component {
    pub domain: usize,
    pub key: String,
    /// Global site IDs, their dense edges, and the shared chain masks.
    support: Arc<HubSupport>,
    pub groups: Vec<Group>,
    /// The groups split by chain figure: what a path class reads (a group is the union of its
    /// parts with the same anchor and weight).
    pub parts: Vec<Part>,
    pub anchors: Vec<Arc<Anchor>>,
    /// The selected members that are ports on a real forwarding anchor.
    pub port_groups: Vec<interior::PortGroup>,
    /// Contracted class runs split at selected member ports, with original strand identities.
    pub split_chains: Vec<interior::SplitChain>,
    /// The unstated figures reached: `(component, term)`.
    pub gaps: BTreeSet<(String, String)>,
    /// Why the domain's members cannot be placed (step 7f: only a domain with no bound, built by
    /// [`SkeletonAll`], is left out this way; the component then holds nothing else).
    pub unsupported: Option<String>,
}

#[cfg(test)]
impl Component {
    pub(crate) fn from_hub_rows(
        hubs: Vec<u32>,
        rows: impl Iterator<Item = (EdgeClass, u64)>,
    ) -> Self {
        Self {
            support: Arc::new(HubSupport::from_rows(hubs, rows)),
            ..Self::default()
        }
    }
}

impl std::ops::Deref for Component {
    type Target = HubSupport;

    fn deref(&self) -> &Self::Target {
        &self.support
    }
}

#[derive(Debug, Default, Clone)]
pub struct SkeletonStats {
    pub components: usize,
    pub hubs: usize,
    pub classes: usize,
    pub lanes: u64,
    pub groups: usize,
    pub intervals: usize,
    pub splits: usize,
    pub terminals: u64,
    pub terminals_outside_domains: u64,
    /// Candidate member lookups on the first terminal of a run and any split fallback.
    pub domain_candidate_checks: u64,
    /// The cabled lanes (strands) of the terminal chains whose terminal is a member of a selected
    /// domain, each counted once however many domains hold it (step 7f's link identity).
    pub terminal_lanes: u128,
    /// Direct strands on the nonmember end of a link in an inferred contract.
    /// The component reader includes them only after proving its single-member links.
    pub inferred_direct_lanes: u128,
    pub direct_links: u64,
    /// The internal links between the chips of composite switches (once for each block type).
    pub internal_links: u64,
    pub irregular_lists: u64,
    pub placements_walked: usize,
    pub links: usize,
    /// Milliseconds since the start at the end of each phase.
    pub phases: Vec<(&'static str, f64)>,
}

#[derive(Debug, Default)]
pub struct SkeletonOf {
    /// Why the design is outside what the skeleton models (no component is built).
    pub unsupported: Option<String>,
    pub components: Vec<Component>,
    /// Inferred member position = device site times this width, plus the index of its pin name.
    pub inferred_pin_names: Vec<String>,
    /// The distinct chain figures, which `Component.edge_chains` and `Part.chain` index.
    pub chains: Vec<Meta>,
    pub stats: SkeletonStats,
}

pub struct Skeleton;

/// A chain's figures: what a link and its hub ends weigh, and the steps it adds to a path
/// (RT-ARCH-814 step 4b.6-1e reads them for the path classes).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Meta {
    pub weight: u64,
    pub hops: u32,
    pub mark: bool,
    /// An unresolved cable mode may change this chain's optic figure.
    pub mode_unproved: bool,
    pub gaps: Vec<(String, String)>,
    /// The steps a path adds walking the chain from its first end (the low hub, or the anchor)
    /// to its second: the cables and panels of the link, then, for a chain between two hubs, the
    /// forwarding device crossed on entering the second hub.
    pub fwd: Vec<fabric_model::latency::LatencyStep>,
    /// The steps walking it from the second end to the first (the link read backwards, then the
    /// device crossed on entering the first hub; for a terminal chain, the way in).
    pub rev: Vec<fabric_model::latency::LatencyStep>,
    /// The device a path starts or ends on at the terminal of a terminal chain.
    pub end: Option<fabric_model::latency::LatencyStep>,
    /// The chain is the internal link between two chips of a composite switch (RT-ARCH-1003). Set
    /// where that chain is made, never read from its figures: the chain of a cable that ends on a
    /// composite port carries the device's unstated figure too.
    pub internal: bool,
}

impl Meta {
    /// Whether the chain is the internal link between two chips of a composite switch: it holds no
    /// cable, so it is no lane of a closed link (step 7f's link identity counts cables only).
    pub fn is_internal_link(&self) -> bool {
        self.internal
    }
}

/// A class under a pair of global sites, before the dense numbering.
#[derive(Clone)]
struct Raw {
    lo: u32,
    hi: u32,
    hops: u8,
    mark: bool,
    lanes: u64,
    wmin: u32,
    wmax: u32,
    near: (u32, u32),
    /// The chains that make it, as a mask over the chain figures (`Metas`).
    mask: u64,
}

impl Raw {
    fn push_link(
        row: &mut Vec<Self>,
        class: super::hop_runs::LocalClass,
        lanes: u64,
        binding: LinkBinding,
        meta: &Meta,
    ) -> Result<()> {
        let weight = u32::try_from(meta.weight)
            .map_err(|_| anyhow::anyhow!("a chain weighs more than 2^32 half-picoseconds"))?;
        let edge = Self {
            lo: class.lo,
            hi: class.hi,
            hops: meta.hops as u8,
            mark: meta.mark,
            lanes: lanes
                .checked_mul(u64::from(binding.strands))
                .context("physical lane count exceeds u64")?,
            wmin: weight,
            wmax: weight,
            near: binding.slots,
            mask: 1u64 << binding.bit,
        };
        if !row.last_mut().is_some_and(|last| last.merge(&edge)) {
            row.push(edge);
        }
        Ok(())
    }

    fn edge(&self, lo: u32, hi: u32) -> EdgeClass {
        EdgeClass {
            lo,
            hi,
            hops: u32::from(self.hops),
            mark: self.mark,
            lanes: self.lanes,
            wmin: u64::from(self.wmin),
            wmax: u64::from(self.wmax),
            near: self.near,
        }
    }

    fn merge(&mut self, other: &Self) -> bool {
        if (self.lo, self.hi, self.hops, self.mark) != (other.lo, other.hi, other.hops, other.mark)
        {
            return false;
        }
        self.lanes += other.lanes;
        self.wmin = self.wmin.min(other.wmin);
        self.wmax = self.wmax.max(other.wmax);
        self.near = (self.near.0.min(other.near.0), self.near.1.min(other.near.1));
        self.mask |= other.mask;
        true
    }
}

fn merge_classes(classes: &mut Vec<Raw>) {
    classes.par_sort_unstable_by_key(|r| (r.lo, r.hi, r.hops, r.mark));
    classes.dedup_by(|next, previous| previous.merge(next));
}

/// The terminals of one anchor behind one chain and one terminal name, relative to a block type.
struct MergedGroup {
    anchor: u32,
    kind: GroupKind,
    hops: u32,
    weight: u64,
    mark: bool,
    near: u32,
    /// The escaped terminal id of the terminal end.
    name: String,
    strands: u32,
    /// The chain figure of the group (its index in `Metas`).
    bit: usize,
    /// The terminal is a NIC port of a computer (the members of the domain the tool infers).
    nic: bool,
    positions: member_positions::RelativePositions,
    runs: Vec<(u32, u32)>,
}

/// One group's positions in one selected domain, returned as part of a placement's result.
struct PlacementPositionEntry {
    group: usize,
    domain: usize,
    intervals: Positions,
}

/// Position work and counters for one placement. Keeping only the final domain intervals here
/// avoids retaining a `Hits` map for every group until all placements have finished.
#[derive(Default)]
struct PlacementPositions {
    entries: Vec<PlacementPositionEntry>,
    terminals: u64,
    outside: u64,
    candidate_checks: u64,
    terminal_lanes: u128,
    inferred_direct_lanes: u128,
}

impl PlacementPositions {
    fn add_group(
        &mut self,
        group_index: usize,
        group: &MergedGroup,
        count: u64,
        outside: u64,
        candidate_checks: u64,
        domains: impl IntoIterator<Item = (usize, Positions)>,
        inferred: bool,
    ) {
        self.candidate_checks += candidate_checks;
        self.terminals += count;
        self.outside += outside;
        if count > 0 {
            let strands = u128::from(group.strands);
            self.terminal_lanes += u128::from(count - outside) * strands;
            if inferred && group.kind == GroupKind::Direct {
                self.inferred_direct_lanes += u128::from(outside) * strands;
            }
        }
        self.entries
            .extend(
                domains
                    .into_iter()
                    .map(|(domain, intervals)| PlacementPositionEntry {
                        group: group_index,
                        domain,
                        intervals,
                    }),
            );
    }
}

/// What a chain joins.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Chain {
    /// Two hubs.
    HubHub = 0,
    /// A hub and a terminal.
    Terminal = 1,
    /// Two devices with no crossbar, read from the near one to the far terminal (one hop).
    Direct = 2,
    /// The near device of such a cable as a terminal at no hop.
    SelfEnd = 3,
}

/// A physical link binds its ports and lane count to a shared chain figure.
#[derive(Clone, Copy)]
struct LinkBinding {
    bit: usize,
    /// The slot of the anchor's (first end's) port, and of the second end's when it is a hub.
    slots: (u32, u32),
    /// The strands the link has: the lane positions of its cables.
    strands: u32,
}

/// The chain figures met, each with a bit.
#[derive(Default)]
struct Metas {
    by_key: HashMap<(u32, u8), LinkBinding>,
    list: Vec<Meta>,
}

impl Metas {
    fn figure(&mut self, meta: Meta) -> Result<usize> {
        if let Some(index) = self.list.iter().position(|old| old == &meta) {
            return Ok(index);
        }
        let index = self.list.len();
        ensure!(
            index < 64,
            "more than 64 distinct chain figures between hubs"
        );
        self.list.push(meta);
        Ok(index)
    }
}

/// The sorted blocks of a declaration, prepared once: the own terminals by exact text and the
/// included scopes by prefix, each with the members before it (`ClaimSet::position`).
/// A cheap multiplicative hasher for the lookups that only ask "is this path here": the maps it
/// keys are never iterated, so the hash does not reach an output.
#[derive(Default, Clone, Copy)]
struct PathHasher(u64);

impl std::hash::Hasher for PathHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        let mut h = self.0;
        let mut chunks = bytes.chunks_exact(8);
        for c in &mut chunks {
            h = (h.rotate_left(5) ^ u64::from_le_bytes(c.try_into().expect("eight bytes")))
                .wrapping_mul(0x517c_c1b7_2722_0a95);
        }
        for &b in chunks.remainder() {
            h = (h.rotate_left(5) ^ u64::from(b)).wrapping_mul(0x517c_c1b7_2722_0a95);
        }
        self.0 = h;
    }
}

type PathMap<V> = HashMap<String, V, std::hash::BuildHasherDefault<PathHasher>>;

struct Prepared {
    own: PathMap<u128>,
    /// An own terminal has a `/` in its text: only then can one match a path that has a `/` left.
    own_nested: bool,
    /// The included scopes by their key (relative path and `/`): the first of the sorted blocks
    /// when two have the same key, as the sorted list would give.
    includes: PathMap<(u128, usize)>,
}

struct PosIndex<'a> {
    set: &'a ClaimSet,
    prepared: Vec<OnceLock<Prepared>>,
}

impl<'a> PosIndex<'a> {
    fn new(set: &'a ClaimSet) -> Self {
        Self {
            set,
            prepared: (0..set.decls.len()).map(|_| OnceLock::new()).collect(),
        }
    }

    fn prepared(&self, decl: usize) -> &Prepared {
        self.prepared[decl].get_or_init(|| {
            let d = &self.set.decls[decl];
            let mut blocks: Vec<(String, u128, Option<usize>)> = Vec::new();
            for own in d.own.paths() {
                blocks.push((own, 1, None));
            }
            for (relative, child) in &d.includes {
                blocks.push((
                    format!("{relative}/"),
                    self.set.decls[*child].len,
                    Some(*child),
                ));
            }
            blocks.sort_by(|a, b| super::domains::block_order(&a.0, &b.0));
            let mut prepared = Prepared {
                own: PathMap::default(),
                own_nested: false,
                includes: PathMap::default(),
            };
            let mut before = 0u128;
            for (key, size, child) in blocks {
                match child {
                    None => {
                        prepared.own_nested |= key.contains('/');
                        prepared.own.insert(key, before);
                    }
                    Some(child) => {
                        prepared.includes.entry(key).or_insert((before, child));
                    }
                }
                before += size;
            }
            prepared
        })
    }

    fn position(&self, domain: usize, path: &str) -> Result<Option<u128>> {
        match &self.set.domains[domain].members {
            Members::Listed(_) | Members::Scoped { .. } => self.set.position(domain, path),
            Members::Composed { decl, prefix } => {
                let relative = if prefix.is_empty() {
                    path
                } else {
                    match path
                        .strip_prefix(prefix.as_str())
                        .and_then(|r| r.strip_prefix('/'))
                    {
                        Some(r) => r,
                        None => return Ok(None),
                    }
                };
                self.position_in(*decl, relative)
            }
        }
    }

    fn position_in(&self, decl: usize, path: &str) -> Result<Option<u128>> {
        self.position_in_from(decl, path, 0)
    }

    /// Where the devices of one parent block stand: the devices of a run share the text of their
    /// parent's path, so the declarations that text leads through are resolved once. `prefix` is
    /// the parent's path with its trailing `/` (or empty). `None` when the declaration walk
    /// cannot be shared (a listed domain, an interleaved declaration, a path outside the scope):
    /// the caller then looks each path up in full, which also gives the refusals.
    fn resolve_parent(&self, domain: usize, prefix: &str) -> Option<Parent> {
        let (mut cur, skip) = match &self.set.domains[domain].members {
            Members::Listed(_) | Members::Scoped { .. } => return None,
            Members::Composed {
                decl,
                prefix: scope,
            } => {
                if scope.is_empty() {
                    (*decl, 0)
                } else {
                    let rest = prefix.strip_prefix(scope.as_str())?;
                    rest.strip_prefix('/')?;
                    (*decl, scope.len() + 1)
                }
            }
        };
        let relative = prefix.get(skip..)?;
        let (mut before, mut at) = (0u128, 0usize);
        let mut all_tested = true;
        loop {
            if self.set.decls[cur].interleaved {
                return None;
            }
            let prepared = self.prepared(cur);
            // An own terminal can only match a path with no `/` left, and a device's has one.
            if prepared.own_nested {
                all_tested = false;
                break;
            }
            let rest = &relative[at..];
            let Some((end, (b, child))) = rest
                .match_indices('/')
                .find_map(|(i, _)| Some((i + 1, prepared.includes.get(&rest[..i + 1])?)))
            else {
                break;
            };
            before += b;
            at += end;
            cur = *child;
        }
        Some(Parent {
            decl: cur,
            before,
            skip: skip + at,
            tested: if all_tested {
                prefix.len() - (skip + at)
            } else {
                0
            },
        })
    }

    /// The position of a device whose parent is `parent` (`resolve_parent` of its path's prefix).
    fn position_under(&self, parent: &Parent, path: &str) -> Result<Option<u128>> {
        Ok(self
            .position_in_from(parent.decl, &path[parent.skip..], parent.tested)?
            .map(|p| parent.before + p))
    }

    /// `position_in`, knowing that no key of the declaration is a prefix of the path that ends at
    /// a `/` before index `tested`.
    fn position_in_from(&self, decl: usize, path: &str, tested: usize) -> Result<Option<u128>> {
        let d = &self.set.decls[decl];
        if d.interleaved {
            return super::domains::position_in(&self.set.decls, decl, path);
        }
        let prepared = self.prepared(decl);
        if prepared.own_nested || !path.contains('/') {
            if let Some(before) = prepared.own.get(path) {
                return Ok(Some(*before));
            }
        }
        // The first block in sorted order whose key is a prefix of the path: the keys end in `/`
        // and sort after their own prefixes, so it is the shortest one, found by trying the
        // prefixes that end at a `/` from the shortest.
        if prepared.includes.is_empty() {
            return Ok(None);
        }
        for (at, _) in path[tested..].match_indices('/') {
            let (head, rest) = path.split_at(tested + at + 1);
            if let Some((before, child)) = prepared.includes.get(head) {
                return Ok(self.position_in(*child, rest)?.map(|p| before + p));
            }
        }
        Ok(None)
    }
}

/// The declaration a parent block's devices are looked up in, and what leads there.
struct Parent {
    decl: usize,
    /// The members before the included scope the walk ended in.
    before: u128,
    /// Where, in a device's path, the text relative to `decl` starts.
    skip: usize,
    /// How much of that text is the parent's, whose prefixes no key of `decl` matches.
    tested: usize,
}

/// The paths of devices by site number, without a lookup that locks: the sites of every block
/// type and the rendered name of every cell.
pub(super) struct Renderer {
    root: TermKey,
    sites: Vec<Arc<super::hop_runs::SitesOf>>,
    names: Vec<Arc<[Arc<str>]>>,
    children: Vec<Vec<TermKey>>,
}

impl Fact for Renderer {
    type Key = Whole;
    type Value = Self;
    const NAME: &'static str = "SitePaths";

    fn compute(cx: &BuildCx<'_>, _: Whole) -> Result<Self> {
        let ids = cx.ids();
        let mut sites = Vec::with_capacity(ids.len());
        let mut names = Vec::with_capacity(ids.len());
        let mut children = Vec::with_capacity(ids.len());
        for term in ids.keys() {
            sites.push(cx.get::<Sites>(term)?);
            let cells = ids.block(term).cells.len();
            names.push(super::constraints::ordered_cell_names(cx, term)?);
            children.push(
                (0..cells)
                    .map(|c| ids.child(term, super::ids::LocalCell(c as u32)))
                    .collect(),
            );
        }
        Ok(Self {
            root: ids.root(),
            sites,
            names,
            children,
        })
    }
}

impl Renderer {
    /// The path of the device at global site `site`, then `/name` when there is a terminal name.
    pub(super) fn path(&self, site: u64, name: Option<&str>) -> String {
        self.path_from(self.root, site, name)
    }

    fn path_from(&self, mut at: TermKey, mut site: u64, name: Option<&str>) -> String {
        let mut out = String::new();
        loop {
            let sites = &self.sites[at.0 as usize];
            if sites.order.is_empty() {
                break;
            }
            let i = sites.order.partition_point(|(first, _)| *first <= site);
            let (first, cell) = sites.order[i - 1];
            if !out.is_empty() {
                out.push('/');
            }
            out.push_str(&self.names[at.0 as usize][cell as usize]);
            site -= first;
            at = self.children[at.0 as usize][cell as usize];
        }
        if let Some(name) = name {
            if !out.is_empty() {
                out.push('/');
            }
            out.push_str(name);
        }
        out
    }
}

impl Renderer {
    /// The path of the terminal `name` of each device at the global sites `lo..=hi`, in order. The
    /// devices of one parent block share the text up to their own cell, so that part is built once.
    /// `f` gets the path, the length of the parent's part of it (with its trailing `/`, or 0) and
    /// whether this is the first device of a parent block.
    fn run(
        &self,
        lo: u64,
        hi: u64,
        name: &str,
        mut f: impl FnMut(&str, usize, bool) -> Result<()>,
    ) -> Result<()> {
        let mut site = lo;
        let mut buf = String::new();
        while site <= hi {
            let (mut at, mut rel, mut start) = (self.root, site, 0u64);
            let mut prefix = String::new();
            loop {
                let sites = &self.sites[at.0 as usize];
                let i = sites.order.partition_point(|(first, _)| *first <= rel);
                let (first, cell) = sites.order[i - 1];
                let child = self.children[at.0 as usize][cell as usize];
                if self.sites[child.0 as usize].order.is_empty() {
                    break;
                }
                if !prefix.is_empty() {
                    prefix.push('/');
                }
                prefix.push_str(&self.names[at.0 as usize][cell as usize]);
                rel -= first;
                start += first;
                at = child;
            }
            let parent = &self.sites[at.0 as usize];
            let end = start + parent.count;
            buf.clear();
            buf.push_str(&prefix);
            if !buf.is_empty() {
                buf.push('/');
            }
            let plen = buf.len();
            let mut fresh = true;
            while site <= hi && site < end {
                let local = site - start;
                let i = parent.order.partition_point(|(first, _)| *first <= local);
                let (_, cell) = parent.order[i - 1];
                let child = self.children[at.0 as usize][cell as usize];
                if !self.sites[child.0 as usize].order.is_empty() {
                    // The next site belongs to a nested parent. Resolve its prefix in the outer loop.
                    break;
                }
                buf.truncate(plen);
                buf.push_str(&self.names[at.0 as usize][cell as usize]);
                buf.push('/');
                buf.push_str(name);
                f(&buf, plen, fresh)?;
                fresh = false;
                site += 1;
            }
        }
        Ok(())
    }
}

/// The path of the device at global site `site`.
pub fn site_path(cx: &BuildCx<'_>, site: u64) -> Result<String> {
    let chain = decode(cx, cx.ids().root(), site)?;
    Ok(super::constraints::render_chain(cx.ids(), &chain))
}

impl Fact for Skeleton {
    type Key = Whole;
    type Value = SkeletonOf;
    const NAME: &'static str = "Skeleton";

    fn compute(cx: &BuildCx<'_>, _: Whole) -> Result<SkeletonOf> {
        let domains = cx.get::<RepClaims>(Whole)?;
        build(cx, SkeletonDomains::Claims(&domains), false, None)
    }
}

/// A component's ordered hub-to-hub edges before they are copied into the skeleton.
pub struct ComponentEdges<'a> {
    pub key: &'a str,
    pub hubs: &'a [u32],
    classes: &'a [Raw],
    edge_ids: &'a [u32],
    shared: Option<&'a support::HubSupport>,
}

impl ComponentEdges<'_> {
    /// The edge and its chain-figure mask, in the order used by the materialized component.
    pub fn rows(&self) -> impl ExactSizeIterator<Item = (EdgeClass, u64)> + '_ {
        match self.shared {
            Some(support) => rayon::iter::Either::Left(
                support
                    .edges
                    .iter()
                    .cloned()
                    .zip(support.edge_chains.iter().copied()),
            ),
            None => rayon::iter::Either::Right(edge_rows(self.hubs, self.classes, self.edge_ids)),
        }
    }
}

fn edge_rows<'a>(
    hubs: &'a [u32],
    classes: &'a [Raw],
    edge_ids: &'a [u32],
) -> impl ExactSizeIterator<Item = (EdgeClass, u64)> + 'a {
    let dense = |site| hubs.binary_search(&site).expect("a reached hub") as u32;
    edge_ids.iter().map(move |&id| {
        let c = &classes[id as usize];
        (c.edge(dense(c.lo), dense(c.hi)), c.mask)
    })
}

struct EdgeObserver<'a> {
    check_count: &'a (dyn Fn(usize) -> Result<()> + Sync),
    visit: &'a (dyn Fn(ComponentEdges<'_>) -> Result<()> + Sync),
}

impl Skeleton {
    /// Read the same representative-domain edges as the fact without retaining component graphs
    /// or building the final terminal groups and tight-neighbor tables.
    /// Components are visited in parallel and errors are returned in domain order. The returned
    /// optional reason indicates a design that the skeleton cannot model.
    pub fn visit_component_edges(
        cx: &BuildCx<'_>,
        check_count: impl Fn(usize) -> Result<()> + Sync,
        visit: impl Fn(ComponentEdges<'_>) -> Result<()> + Sync,
    ) -> Result<Option<String>> {
        let domains = cx.get::<RepClaims>(Whole)?;
        let observer = EdgeObserver {
            check_count: &check_count,
            visit: &visit,
        };
        Ok(build(
            cx,
            SkeletonDomains::Claims(&domains),
            false,
            Some(&observer),
        )?
        .unsupported)
    }
}

/// The skeleton of every declared domain (RT-ARCH-814 step 7f): the same builder as [`Skeleton`]
/// with all actual domain instances. Its graph consumers use the complete domain indexes and
/// count actual lanes. The weighted representative skeleton can be shared when it represents
/// every domain with weight one and every domain has a bound.
pub struct SkeletonAll;

impl Fact for SkeletonAll {
    type Key = Whole;
    type Value = Arc<SkeletonOf>;
    const NAME: &'static str = "SkeletonAll";

    fn compute(cx: &BuildCx<'_>, _: Whole) -> Result<Arc<SkeletonOf>> {
        // A previous bound reader may already have proved every
        // occurrence unweighted. Share that complete skeleton when ready.
        if let Some(representatives) = cx.computed::<RepClaims>(Whole) {
            if !representatives.is_empty()
                && representatives
                    .domain_weights
                    .iter()
                    .all(|weight| *weight == 1)
                && selected(representatives, true) == selected(representatives, false)
            {
                if let Ok(shared) = cx.get::<Skeleton>(Whole) {
                    return Ok(shared);
                }
            }
        }
        let set = cx.get::<Domains>(Whole)?;
        if !set.classes.iter().any(|class| class.count > 1) {
            if let Ok(representatives) = cx.get::<RepClaims>(Whole) {
                if representatives
                    .domain_weights
                    .iter()
                    .all(|weight| *weight == 1)
                {
                    if !representatives.is_empty()
                        && selected(&representatives, true) == selected(&representatives, false)
                    {
                        if let Ok(shared) = cx.get::<Skeleton>(Whole) {
                            return Ok(shared);
                        }
                    }
                    return Ok(Arc::new(build(
                        cx,
                        SkeletonDomains::Claims(&representatives),
                        true,
                        None,
                    )?));
                }
            }
        }
        if set.is_empty() {
            return Ok(Arc::new(build(
                cx,
                SkeletonDomains::Claims(&ClaimSet::default()),
                true,
                None,
            )?));
        }
        let order = SourceDomainOrder::new(&set, cx);
        Ok(Arc::new(build(
            cx,
            SkeletonDomains::Classes { set: &set, order },
            true,
            None,
        )?))
    }
}

/// The domains a skeleton is built for: those with a bound, or all of them.
fn selected(domains: &ClaimSet, all: bool) -> Vec<usize> {
    if all {
        return (0..domains.domains.len()).collect();
    }
    domains
        .bounds
        .iter()
        .filter_map(|b| domains.domains.iter().position(|d| d.key == b.scope))
        .collect()
}

struct ClosedCopies {
    owner: TermKey,
    first_site: u64,
    sites: u64,
    copies: u64,
}

/// One bounded declaration covers every copy of the same closed owner. Its ancestors
/// contain only copies of their one child type and close no routes or terminal groups.
/// The representative keeps its original global site numbers and absolute member names.
fn closed_copies(
    cx: &BuildCx<'_>,
    domains: &ClaimSet,
    runs: &[Arc<HopRunsOf>],
) -> Result<Option<ClosedCopies>> {
    let ([domain], [bound], [context]) = (
        domains.domains.as_slice(),
        domains.bounds.as_slice(),
        domains.bound_contexts.as_slice(),
    ) else {
        return Ok(None);
    };
    let Members::Composed { decl, prefix } = &domain.members else {
        return Ok(None);
    };
    let owner = domains.decls[*decl].term;
    let count = domains.bound_weight(0);
    if count <= 1
        || count != domains.domain_weight(0)
        || domain.key != bound.scope
        || context.owner != owner
        || context.representative >= count
        || super::placement_runs::count(&context.runs) != count
        || runs[owner.0 as usize]
            .exposed
            .iter()
            .any(|net| !net.is_empty())
    {
        return Ok(None);
    }
    let ids = cx.ids();
    let chain = super::placement_runs::chain_at(&context.runs, context.representative);
    let mut term = ids.root();
    let (mut first_site, mut copies) = (0u64, 1u128);
    for (parent, cell) in &chain {
        let [child] = ids.distinct_children(term) else {
            return Ok(None);
        };
        let local = &runs[term.0 as usize];
        if *parent != term
            || cx.kind(term)?.is_some()
            || !local.class_runs.is_empty()
            || !local.terminal_runs.is_empty()
            || local.direct != 0
        {
            return Ok(None);
        }
        first_site += cx.get::<Sites>(term)?.offset[cell.index()];
        copies *= ids.block(term).cells.len() as u128;
        term = *child;
    }
    if term != owner || count != copies || super::constraints::render_chain(ids, &chain) != *prefix
    {
        return Ok(None);
    }
    let sites = cx.get::<Sites>(owner)?.count;
    if sites == 0 {
        return Ok(None);
    }
    Ok(Some(ClosedCopies {
        owner,
        first_site,
        sites,
        copies: u64::try_from(copies)?,
    }))
}

enum SkeletonDomains<'a, 'b> {
    Claims(&'a ClaimSet),
    Classes {
        set: &'a DomainSet,
        order: SourceDomainOrder<'a, 'b>,
    },
}

fn build(
    cx: &BuildCx<'_>,
    domains: SkeletonDomains<'_, '_>,
    all: bool,
    observer: Option<&EdgeObserver<'_>>,
) -> Result<SkeletonOf> {
    {
        let clock = std::time::Instant::now();
        let claims = match &domains {
            SkeletonDomains::Claims(claims) => Some(*claims),
            SkeletonDomains::Classes { .. } => None,
        };
        let ids = cx.ids();
        let table = cx.get::<PathSigs>(Whole)?;
        let mut out = SkeletonOf::default();
        let mut runs_of = Vec::with_capacity(ids.len());
        for term in ids.keys() {
            let r = cx.get::<HopRuns>(term)?;
            if let Some(why) = &r.unsupported {
                out.unsupported = Some(why.clone());
                return Ok(out);
            }
            out.stats.irregular_lists += r.stats.irregular_lists;
            runs_of.push(r);
        }
        let order = cx.get::<FlatVertexKey>(Whole)?;
        let classifier = super::path_classes::Classifier::new(cx)?;
        let links = LinkFigures::new(&classifier);
        let fwd = ForwardingFigures::new(&classifier);
        let total_sites = cx.get::<Sites>(ids.root())?.count;
        ensure!(
            total_sites <= u64::from(u32::MAX),
            "the design holds more devices than the skeleton numbers"
        );
        let scope = if all {
            None
        } else {
            closed_copies(
                cx,
                claims.expect("representative closure uses claims"),
                &runs_of,
            )?
        };
        let start_term = scope.as_ref().map_or(ids.root(), |copies| copies.owner);
        let first_site = scope.as_ref().map_or(0, |copies| copies.first_site);
        let site_count = scope.as_ref().map_or(total_sites, |copies| copies.sites);
        let copies = scope.as_ref().map_or(1, |copies| copies.copies);
        let site_index = |site: u32| (u64::from(site) - first_site) as usize;

        // The figures of a link: as a hub-to-hub chain and as a terminal chain.
        let mut metas = Metas::default();
        let internal_meta =
            |metas: &mut Metas, l: &super::composite_steps::ChipLink| -> Result<LinkBinding> {
                let bit = metas.figure(Meta {
                    weight: l.weight,
                    hops: super::hop_runs::INTERNAL_LINK_HOPS,
                    mark: !l.gaps.is_empty(),
                    mode_unproved: false,
                    gaps: l.gaps.clone(),
                    fwd: l.fwd.clone(),
                    rev: l.rev.clone(),
                    end: None,
                    internal: true,
                })?;
                Ok(LinkBinding {
                    bit,
                    slots: (0, 0),
                    strands: 1,
                })
            };
        let chain_figure = |flat: &super::paths::FlatLink,
                            fsig: &super::figures::LinkFigSig,
                            kind: Chain,
                            mode_unproved: bool|
         -> Result<Meta> {
            let direct = matches!(kind, Chain::Direct | Chain::SelfEnd);
            let hub_hub = kind == Chain::HubHub;
            let figure = links.figure(fsig, Orientation::AsStored)?;
            let mut weight = if kind == Chain::SelfEnd {
                0
            } else {
                figure.lower
            };
            let mut gaps: Vec<(String, String)> = figure
                .gaps
                .iter()
                .map(|g| (g.component.clone(), g.term.to_owned()))
                .collect();
            // A port of a composite switch reaches its chip through an internal edge, not a
            // forwarding edge: no device is crossed there, and the edge's latency is unstated.
            let composite_a = !direct && super::hop_runs::composite_of(cx, flat.a.0)?.is_some();
            if composite_a {
                gaps.push((
                    super::composite_steps::INTERNAL_GAP.0.to_owned(),
                    super::composite_steps::INTERNAL_GAP.1.to_owned(),
                ));
            } else if !direct {
                let f = fwd.figure_with_mode(flat.a, Some(&fsig.from.1));
                weight += f.lower;
                gaps.extend(
                    f.gaps
                        .iter()
                        .map(|g| (g.component.clone(), g.term.to_owned())),
                );
            }
            if kind == Chain::SelfEnd {
                gaps.clear();
            }
            let mut hops = match kind {
                Chain::Direct => 1,
                Chain::SelfEnd => 0,
                _ => 2,
            };
            let composite_b = hub_hub && super::hop_runs::composite_of(cx, flat.b.0)?.is_some();
            if hub_hub {
                if composite_b {
                    gaps.push((
                        super::composite_steps::INTERNAL_GAP.0.to_owned(),
                        super::composite_steps::INTERNAL_GAP.1.to_owned(),
                    ));
                } else {
                    let f = fwd.figure_with_mode(flat.b, Some(&fsig.to.1));
                    weight += f.lower;
                    gaps.extend(
                        f.gaps
                            .iter()
                            .map(|g| (g.component.clone(), g.term.to_owned())),
                    );
                }
                hops = 3;
            }
            gaps.sort();
            gaps.dedup();
            // The steps the chain adds to a path (`Describe::steps`): the link's cables and
            // panels in the order walked, and a forwarding device each time a hub is entered.
            let spec_id = |end: (TermKey, u32)| -> String {
                classifier
                    .spec(end.0)
                    .map_or(crate::verilog_optical::UNBOUND, |s| s.id.as_str())
                    .to_owned()
            };
            let device = |end: (TermKey, u32)| LatencyStep {
                kind: LatencyStepKind::Device,
                specification: spec_id(end),
            };
            let mut fwd = if kind == Chain::SelfEnd {
                Vec::new()
            } else {
                figure.steps.clone()
            };
            let mut rev: Vec<LatencyStep> = fwd.iter().rev().cloned().collect();
            if composite_a {
                rev.push(super::composite_steps::internal_step());
                fwd.insert(0, super::composite_steps::internal_step());
            } else if !direct {
                rev.push(device(flat.a));
            }
            let end = if kind == Chain::SelfEnd {
                Some(LatencyStep {
                    kind: LatencyStepKind::End,
                    specification: spec_id(flat.a),
                })
            } else if hub_hub {
                if composite_b {
                    fwd.push(super::composite_steps::internal_step());
                    rev.insert(0, super::composite_steps::internal_step());
                } else {
                    fwd.push(device(flat.b));
                }
                None
            } else {
                Some(LatencyStep {
                    kind: LatencyStepKind::End,
                    specification: spec_id(flat.b),
                })
            };
            Ok(Meta {
                weight,
                hops,
                mark: !gaps.is_empty(),
                mode_unproved,
                gaps,
                fwd,
                rev,
                end,
                internal: false,
            })
        };
        let mut bits_by_signature = HashMap::new();
        let mut meta = |metas: &mut Metas, link: u32, kind: Chain| -> Result<LinkBinding> {
            if let Some(binding) = metas.by_key.get(&(link, kind as u8)) {
                return Ok(*binding);
            }
            let sig = table.link_sig(link);
            let flat = flat_of(&table, &sig);
            let fsig = links.resolved_sig(&flat);
            let mode_unproved = fsig.is_none() && kind != Chain::SelfEnd;
            // The hop skeleton can still represent the chain when only its latency is unproved.
            let fsig = fsig.unwrap_or_else(|| links.sig(&flat, None));
            let slot = |end: (TermKey, u32)| -> Result<u32> {
                let name = escape(&cx.terminal_id(end.0, LocalPin(end.1))?);
                order
                    .device(end.0)
                    .and_then(|d| d.slots.get(&name).copied())
                    .ok_or_else(|| anyhow::anyhow!("{name} is no port of its device"))
            };
            // The zero-hop terminal shares the anchor of a direct link without traversing it.
            // Its partner carries the physical strands, just as a terminal chain from a hub does.
            let strands = if kind == Chain::SelfEnd {
                0
            } else {
                strands_of(cx, &flat)?
            };
            let direct = matches!(kind, Chain::Direct | Chain::SelfEnd);
            let first = if direct { 0 } else { slot(flat.a)? };
            let second = if kind == Chain::HubHub {
                slot(flat.b)?
            } else {
                0
            };
            // Port numbers and lane counts belong to individual bindings. The ordered
            // optical steps, resolved endpoint modes and device types determine the walk.
            let key = (flat.a.0, flat.b.0, kind as u8, mode_unproved, fsig);
            let bit = match bits_by_signature.entry(key) {
                std::collections::hash_map::Entry::Occupied(entry) => *entry.get(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    let bit =
                        metas.figure(chain_figure(&flat, &entry.key().4, kind, mode_unproved)?)?;
                    *entry.insert(bit)
                }
            };
            let binding = LinkBinding {
                bit,
                slots: (first, second),
                strands,
            };
            metas.by_key.insert((link, kind as u8), binding);
            Ok(binding)
        };

        out.stats
            .phases
            .push(("placements", clock.elapsed().as_secs_f64() * 1e3));
        // The placements of the block types that hold classes or groups, depth first.
        let mut relevant = vec![false; ids.len()];
        for level in ids.levels() {
            for term in level {
                let r = &runs_of[term.0 as usize];
                let mut any =
                    !r.class_runs.is_empty() || !r.terminal_runs.is_empty() || r.direct > 0;
                if !any {
                    for c in 0..ids.block(*term).cells.len() {
                        if relevant[ids.child(*term, super::ids::LocalCell(c as u32)).0 as usize] {
                            any = true;
                            break;
                        }
                    }
                }
                relevant[term.0 as usize] = any;
            }
        }
        // Interior-port checks use this same placement order.
        let mut placed: Vec<(u32, u32)> = Vec::new();
        struct FirstPlacement<'a> {
            links: super::hop_runs::Projection<'a, Raw, support::LocalRows>,
            lanes: u64,
        }
        let mut groups_by_term: Vec<Vec<MergedGroup>> = ids.keys().map(|_| Vec::new()).collect();
        let mut classes: Vec<Raw> = Vec::new();
        let mut regions = Vec::new();
        let mut locals: HashMap<u32, FirstPlacement<'_>> = HashMap::new();
        let mut placements = Vec::new();
        let mut stack = vec![(start_term, first_site)];
        while let Some((term, base)) = stack.pop() {
            out.stats.placements_walked += 1;
            let r = &runs_of[term.0 as usize];
            out.stats.direct_links += r.direct;
            let base_site = base as u32;
            let first = match locals.entry(term.0) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    let links = r.project(
                        |c, row| -> Result<()> {
                            if c.link == super::hop_runs::INTERNAL_LINK {
                                let steps = super::composite_steps::composite_steps(cx, term)?
                                    .context(
                                    "an internal link closes in a term that is no composite switch",
                                )?;
                                let links = steps.links_between(c.lo, c.hi);
                                ensure!(
                                    links.len() as u64 == c.lanes,
                                    "the internal class has different physical links"
                                );
                                for link in links {
                                    let binding = internal_meta(&mut metas, link)?;
                                    Raw::push_link(row, c, 1, binding, &metas.list[binding.bit])?;
                                }
                                out.stats.internal_links += links.len() as u64;
                            } else {
                                let binding = meta(&mut metas, c.link, Chain::HubHub)?;
                                Raw::push_link(row, c, c.lanes, binding, &metas.list[binding.bit])?;
                            }
                            Ok(())
                        },
                        support::LocalRows::new,
                    )?;
                    let lanes_here = links.rows.iter().map(|r| r.lanes).sum::<u64>()
                        + links
                            .regions
                            .iter()
                            .map(|(_, shape)| shape.lanes)
                            .sum::<u64>();
                    let mut merged: HashMap<
                        (u32, u32, u64, bool, String, usize, bool, u8),
                        MergedGroup,
                    > = HashMap::new();
                    for g in r.groups() {
                        let kind = match g.kind {
                            GroupKind::Anchored => Chain::Terminal,
                            GroupKind::Direct => Chain::Direct,
                            GroupKind::SelfEnd => Chain::SelfEnd,
                        };
                        let binding = meta(&mut metas, g.link, kind)?;
                        let bit = binding.bit;
                        let m = &metas.list[bit];
                        let sig = table.link_sig(g.link);
                        let end = table
                            .half_sig(if kind == Chain::SelfEnd { sig.a } else { sig.b })
                            .end;
                        let name = escape(&cx.terminal_id(end.0, LocalPin(end.1))?);
                        let nic = cx.kind(end.0)?
                            == Some(fabric_verilog::specification::ComponentKind::Computer)
                            && order.device(end.0).is_some_and(|d| d.nvlink_ports == 0);
                        let near_slot = if matches!(kind, Chain::SelfEnd | Chain::Direct) {
                            table.half_sig(sig.a).end.1
                        } else {
                            binding.slots.0
                        };
                        let entry = merged
                            .entry((
                                g.anchor,
                                m.hops,
                                m.weight,
                                m.mark,
                                name.clone(),
                                bit,
                                nic,
                                g.kind as u8,
                            ))
                            .or_insert_with(|| MergedGroup {
                                anchor: g.anchor,
                                kind: g.kind,
                                hops: m.hops,
                                weight: m.weight,
                                mark: m.mark,
                                near: near_slot,
                                name,
                                strands: binding.strands,
                                bit,
                                nic,
                                positions: Default::default(),
                                runs: Vec::new(),
                            });
                        entry.near = entry.near.min(near_slot);
                        entry.runs.extend_from_slice(&g.runs);
                    }
                    let mut groups: Vec<MergedGroup> = merged.into_values().collect();
                    for g in groups.iter_mut() {
                        g.runs.sort_unstable();
                        let mut joined: Vec<(u32, u32)> = Vec::new();
                        for (lo, hi) in g.runs.drain(..) {
                            match joined.last_mut() {
                                Some(last) if lo <= last.1 + 1 => last.1 = last.1.max(hi),
                                _ => joined.push((lo, hi)),
                            }
                        }
                        g.runs = joined;
                    }
                    groups.sort_by(|a, b| {
                        (
                            a.anchor, a.hops, a.weight, a.mark, &a.name, a.bit, a.nic, a.kind,
                        )
                            .cmp(&(
                                b.anchor, b.hops, b.weight, b.mark, &b.name, b.bit, b.nic, b.kind,
                            ))
                    });
                    groups_by_term[term.0 as usize] = groups;
                    entry.insert(FirstPlacement {
                        links,
                        lanes: lanes_here,
                    })
                }
            };
            classes.extend(first.links.rows.iter().map(|r| Raw {
                lo: base_site + r.lo,
                hi: base_site + r.hi,
                ..r.clone()
            }));
            regions.extend(first.links.regions_at(base_site));
            out.stats.lanes += first.lanes;
            placed.push((term.0, base_site));
            if !groups_by_term[term.0 as usize].is_empty() {
                placements.push(member_positions::Placement::new(cx, term, base)?);
            }
            let sites = cx.get::<Sites>(term)?;
            for c in 0..ids.block(term).cells.len() {
                let child = ids.child(term, super::ids::LocalCell(c as u32));
                if relevant[child.0 as usize] {
                    stack.push((child, base + sites.offset[c]));
                }
            }
        }
        drop(locals);
        out.stats.links = metas.by_key.len();
        out.stats.lanes *= copies;
        out.stats.direct_links *= copies;

        out.stats
            .phases
            .push(("walk", clock.elapsed().as_secs_f64() * 1e3));
        let shared = support::place_regions(&mut classes, &regions);
        drop(regions);
        merge_classes(&mut classes);
        classes.shrink_to_fit();
        out.stats.classes =
            (classes.len() + shared.iter().map(|s| s.edges.len()).sum::<usize>()) * copies as usize;

        out.stats
            .phases
            .push(("merge", clock.elapsed().as_secs_f64() * 1e3));
        // The hubs, densely.
        let mut hub_of = vec![u32::MAX; site_count as usize];
        let mut hub_sites: Vec<u32> = Vec::new();
        for s in classes
            .iter()
            .flat_map(|r| [r.lo, r.hi])
            .chain(shared.iter().flat_map(|r| r.hubs.iter().copied()))
        {
            if hub_of[site_index(s)] == u32::MAX {
                hub_of[site_index(s)] = 0;
                hub_sites.push(s);
            }
        }
        for placement in &placements {
            for group in placement.groups(&groups_by_term) {
                let anchor = placement.base + group.anchor;
                if hub_of[site_index(anchor)] == u32::MAX {
                    hub_of[site_index(anchor)] = 0;
                    hub_sites.push(anchor);
                }
            }
        }
        hub_sites.sort_unstable();
        for (i, s) in hub_sites.iter().enumerate() {
            hub_of[site_index(*s)] = i as u32;
        }
        let hubs = hub_sites.len();
        out.stats.hubs = hubs * copies as usize;
        out.stats
            .phases
            .push(("hubs", clock.elapsed().as_secs_f64() * 1e3));
        // The bounded domains and the members behind each anchor.
        let mut bounded = claims.map_or_else(Vec::new, |claims| selected(claims, all));
        // A design that declares no domain: the one domain the tool infers (the NIC ports of the
        // computers some cable reaches) is built as a pseudo domain after the declared ones.
        let inferred = all && claims.is_some_and(ClaimSet::is_empty);
        let pseudo = claims.map_or(usize::MAX, |claims| claims.domains.len());
        if inferred {
            bounded.push(pseudo);
        }
        let index = claims.map(PosIndex::new);
        let renderer = cx.get::<Renderer>(Whole)?;
        // The bounded domains each terminal name can be a member of: a member's last path segment
        // is its terminal's name, so a domain none of whose members has that name cannot hold it.
        let mut by_name: HashMap<&str, DomainCandidates<'_>> = HashMap::new();
        let mut declaration_names = HashMap::new();
        if let Some(claims) = claims {
            for (rank, &domain) in bounded.iter().enumerate().filter(|(_, d)| **d < pseudo) {
                match &claims.domains[domain].members {
                    Members::Listed(list) => {
                        let names: std::collections::HashSet<_> = list
                            .iter()
                            .map(|member| member.rsplit('/').next().unwrap_or(member))
                            .collect();
                        for name in names {
                            by_name.entry(name).or_default().insert("", (rank, domain));
                        }
                    }
                    Members::Composed { decl, prefix } | Members::Scoped { decl, prefix, .. } => {
                        let names = declaration_names.entry(*decl).or_insert_with(|| {
                            let mut names = std::collections::HashSet::new();
                            let mut todo = vec![*decl];
                            let mut seen = std::collections::HashSet::new();
                            while let Some(at) = todo.pop() {
                                if !seen.insert(at) {
                                    continue;
                                }
                                let decl = &claims.decls[at];
                                for (tail, _) in decl.own.boxes() {
                                    names.insert(tail.rsplit('/').next().unwrap_or(tail));
                                }
                                todo.extend(decl.includes.iter().map(|(_, c)| *c));
                            }
                            names
                        });
                        for &name in names.iter() {
                            by_name
                                .entry(name)
                                .or_default()
                                .insert(prefix, (rank, domain));
                        }
                    }
                }
            }
        }
        let name_ids: HashMap<&str, u64> = if inferred {
            let mut names: Vec<&str> = groups_by_term
                .iter()
                .flat_map(|groups| groups.iter().map(|group| group.name.as_str()))
                .collect();
            names.sort_unstable();
            names.dedup();
            out.inferred_pin_names = names.iter().map(|name| (*name).to_owned()).collect();
            names
                .into_iter()
                .enumerate()
                .map(|(i, name)| (name, i as u64))
                .collect()
        } else {
            HashMap::new()
        };
        // Per placement: domain positions and the counters accumulated while its groups are read.
        type GroupId = (usize, usize);
        let found: Vec<Result<PlacementPositions>> = placements
            .par_iter()
            .map(|placement| -> Result<PlacementPositions> {
                let groups = placement.groups(&groups_by_term);
                let mut found = PlacementPositions::default();
                for (gi, g) in groups.iter().enumerate() {
                    let name = g.name.as_str();
                    let mut per: HashMap<usize, Vec<u64>> = HashMap::new();
                    let (mut total, mut outside) = (0u64, 0u64);
                    let mut candidate_checks = 0u64;
                    let candidates = by_name.get(name);
                    if let (Some(index), Some(candidates)) = (&index, candidates) {
                        if let Some(hits) = g.positions.in_placement(
                            g,
                            gi,
                            placement,
                            candidates,
                            index,
                            &renderer,
                            observer.is_none(),
                            &mut candidate_checks,
                        )? {
                            found.add_group(
                                gi,
                                g,
                                hits.count,
                                hits.outside,
                                candidate_checks,
                                hits.domains,
                                inferred,
                            );
                            continue;
                        }
                    }
                    let base = placement.base;
                    let mut probe = Vec::new();
                    let mut ranks = HashMap::new();
                    for (lo, hi) in &g.runs {
                        if inferred && g.nic {
                            // The inferred domain has no member list: a member's position is its device
                            // and its terminal name, which is unique and, along a run, regular.
                            total += u64::from(hi - lo) + 1;
                            let (stride, at) = (name_ids.len() as u64, name_ids[name]);
                            per.entry(pseudo).or_default().extend(
                                (*lo..=*hi).map(|site| u64::from(base + site) * stride + at),
                            );
                            continue;
                        }
                        if let SkeletonDomains::Classes { set, order, .. } = &domains {
                            renderer.run(
                                u64::from(base + lo),
                                u64::from(base + hi),
                                name,
                                |path, _, _| {
                                    let held = set.locate(cx, path)?;
                                    candidate_checks += set.classes.len() as u64;
                                    total += 1;
                                    outside += u64::from(held.is_empty());
                                    for hit in held {
                                        let domain = match ranks.entry((hit.class, hit.instance)) {
                                            std::collections::hash_map::Entry::Occupied(known) => {
                                                *known.get()
                                            }
                                            std::collections::hash_map::Entry::Vacant(entry) => {
                                                *entry.insert(order.rank(hit.class, hit.instance)?)
                                            }
                                        };
                                        per.entry(domain)
                                            .or_default()
                                            .push(u64::try_from(hit.position)?);
                                    }
                                    Ok(())
                                },
                            )?;
                            continue;
                        }
                        let index = index.as_ref().expect("the claim path has its ordinal index");
                        // The domains that hold the first terminal of the run hold all of it.
                        let first = renderer.path(u64::from(base + lo), Some(name));
                        let mut here: Vec<usize> = Vec::new();
                        if let Some(candidates) = candidates {
                            let matches = candidates.in_scope(&first, &mut probe);
                            candidate_checks += matches.len() as u64;
                            for &(_, domain) in matches {
                                if index.position(domain, &first)?.is_some() {
                                    here.push(domain);
                                }
                            }
                        }
                        let len = u64::from(hi - lo) + 1;
                        total += len;
                        // A run whose terminals are not all in the same domains (a skeleton of every
                        // declared domain meets them; a bounded domain claims a whole run) is read one
                        // terminal at a time.
                        let mut hits: Vec<(usize, u64)> = Vec::new();
                        let mut slow = false;
                        if here.is_empty() {
                            if all && hi > lo && candidates.is_some() {
                                slow = true;
                            } else {
                                outside += len;
                                continue;
                            }
                        } else {
                            let mut parents: Vec<Option<Parent>> = Vec::new();
                            let fast = renderer.run(
                                u64::from(base + lo),
                                u64::from(base + hi),
                                name,
                                |path, plen, fresh| {
                                    if fresh {
                                        parents.clear();
                                        parents.extend(
                                            here.iter()
                                                .map(|d| index.resolve_parent(*d, &path[..plen])),
                                        );
                                    }
                                    for (i, d) in here.iter().enumerate() {
                                        let found = match &parents[i] {
                                            Some(parent) => index.position_under(parent, path)?,
                                            None => index.position(*d, path)?,
                                        };
                                        let Some(p) = found else {
                                            return Err(anyhow::Error::new(RunSplit(format!(
                                                "{path} is behind the same anchor as {first} but not in the domain {}",
                                                claims.expect("the claim path has keys").domains[*d].key
                                            ))));
                                        };
                                        hits.push((*d, p as u64));
                                    }
                                    Ok(())
                                },
                            );
                            match fast {
                                Ok(()) => {}
                                // A run whose terminals fall in different domains (pods that share an anchor, each
                                // with a domain of its own) is read one terminal at a time (RT-ARCH-1043).
                                Err(e) if e.is::<RunSplit>() => slow = true,
                                Err(e) => return Err(e),
                            }
                        }
                        if slow {
                            let candidates = candidates.expect("a split needs candidate domains");
                            hits.clear();
                            let mut inside = 0u64;
                            renderer.run(
                                u64::from(base + lo),
                                u64::from(base + hi),
                                name,
                                |path, _, _| {
                                    let mut any = false;
                                    let matches = candidates.in_scope(path, &mut probe);
                                    candidate_checks += matches.len() as u64;
                                    for &(_, domain) in matches {
                                        if let Some(p) = index.position(domain, path)? {
                                            hits.push((domain, p as u64));
                                            any = true;
                                        }
                                    }
                                    inside += u64::from(any);
                                    Ok(())
                                },
                            )?;
                            outside += len - inside;
                        }
                        for (domain, position) in hits {
                            // The edge view needs domain membership at this anchor. Position lists
                            // are consumed by the full component's terminal groups.
                            let positions = per.entry(domain).or_default();
                            if observer.is_none() {
                                positions.push(position);
                            }
                        }
                    }
                    found.add_group(
                        gi,
                        g,
                        total,
                        outside,
                        candidate_checks,
                        per.into_iter().map(|(domain, values)| {
                            (domain, Positions::Absolute(member_positions::from_positions(values)))
                        }),
                        inferred,
                    );
                }
                Ok(found)
            })
            .collect();

        out.stats
            .phases
            .push(("positions", clock.elapsed().as_secs_f64() * 1e3));
        let mut by_domain: HashMap<usize, Vec<(GroupId, Positions)>> = HashMap::new();
        for (pi, placement_found) in found.into_iter().enumerate() {
            let placement_found = placement_found?;
            out.stats.domain_candidate_checks += placement_found.candidate_checks;
            out.stats.terminals += placement_found.terminals;
            out.stats.terminals_outside_domains += placement_found.outside;
            out.stats.terminal_lanes += placement_found.terminal_lanes;
            out.stats.inferred_direct_lanes += placement_found.inferred_direct_lanes;
            for entry in placement_found.entries {
                by_domain
                    .entry(entry.domain)
                    .or_default()
                    .push(((pi, entry.group), entry.intervals));
            }
        }
        // Only the representative contributes members and lanes to the selected domain.
        // The other identical copies contribute their terminals to the outside count.
        out.stats.terminals_outside_domains += out.stats.terminals * (copies - 1);
        out.stats.terminals *= copies;

        out.stats
            .phases
            .push(("collect", clock.elapsed().as_secs_f64() * 1e3));
        // The components are built one per domain, side by side: each reads the shared classes
        // and its own positions, which it takes out of `by_domain` and frees.
        let dense_hub = |site| hub_of[site_index(site)] as usize;
        let supports = support::Supports::new(
            &hub_sites,
            classes.len(),
            |edge| {
                let raw = &classes[edge];
                (dense_hub(raw.lo), dense_hub(raw.hi))
            },
            by_domain.values().flatten().map(|((pi, gi), _)| {
                let placement = &placements[*pi];
                dense_hub(placement.base + placement.groups(&groups_by_term)[*gi].anchor)
            }),
            &shared,
        );
        let metas_list = metas.list;
        let by_domain: HashMap<usize, std::sync::Mutex<Vec<(GroupId, Positions)>>> = by_domain
            .into_iter()
            .map(|(d, list)| (d, std::sync::Mutex::new(list)))
            .collect();
        if let Some(observer) = observer {
            (observer.check_count)(bounded.len())?;
        }
        let work: Vec<_> = match &domains {
            SkeletonDomains::Claims(claims) => bounded
                .into_iter()
                .map(|domain| {
                    let key = if domain == pseudo {
                        "inferred".to_owned()
                    } else {
                        claims.domains[domain].key.clone()
                    };
                    (domain, key)
                })
                .collect(),
            SkeletonDomains::Classes { order, .. } => order
                .ordered()
                .enumerate()
                .map(|(domain, (_, _, key))| (domain, key))
                .collect(),
        };
        let built: Vec<Result<Option<(Component, usize, usize)>>> = work
            .into_par_iter()
            .map(|(domain, key)| {
                let (mut interval_count, mut split_count) = (0usize, 0usize);
                let d = &domain;
                let mut component = Component {
                    domain,
                    key,
                    ..Default::default()
                };
                // Groups, merged by anchor and chain; the parts keep the chain figure too.
                type Key = (u32, u32, u64, bool, GroupKind);
                let mut nears: std::collections::BTreeMap<Key, u32> = Default::default();
                let mut split: std::collections::BTreeMap<(Key, usize), Vec<Positions>> =
                    Default::default();
                let mut anchors_global: BTreeSet<u32> = BTreeSet::new();
                let mut gaps: BTreeSet<(String, String)> = BTreeSet::new();
                // The domain's positions are consumed: they are not held to the end of the build.
                let positions_of = by_domain
                    .get(d)
                    .map(|list| {
                        std::mem::take(&mut *list.lock().unwrap_or_else(|e| e.into_inner()))
                    })
                    .unwrap_or_default();
                for (group_id, positions) in positions_of {
                    let placement = &placements[group_id.0];
                    let g = &placement.groups(&groups_by_term)[group_id.1];
                    let anchor = placement.base + g.anchor;
                    anchors_global.insert(anchor);
                    if observer.is_some() {
                        continue;
                    }
                    let key = (anchor, g.hops, g.weight, g.mark, g.kind);
                    let near = nears.entry(key).or_insert(g.near);
                    *near = (*near).min(g.near);
                    split.entry((key, g.bit)).or_default().push(positions);
                    gaps.extend(metas_list[g.bit].gaps.iter().cloned());
                }
                let reach = supports.for_anchors(anchors_global.iter().map(|&s| dense_hub(s)));
                if let Some(observer) = observer {
                    let shared =
                        (!reach.regions.is_empty()).then(|| supports.materialize(&reach, &classes));
                    (observer.visit)(ComponentEdges {
                        key: &component.key,
                        hubs: &reach.hubs,
                        classes: &classes,
                        edge_ids: &reach.edge_ids,
                        shared: shared.as_deref(),
                    })?;
                    return Ok(None);
                }
                component.support = supports.materialize(&reach, &classes);
                let support = &component.support;
                let dense = |site: u32| -> u32 {
                    support.hubs.binary_search(&site).expect("a reached hub") as u32
                };
                // Parts of one group are consecutive in (anchor, chain) order.
                let mut unions = member_positions::PartUnions::default();
                let mut parts = split.into_iter().peekable();
                for (key, near) in nears {
                    let group = component.groups.len() as u32;
                    let first = component.parts.len();
                    while let Some(((_, chain), positions)) =
                        parts.next_if(|((owner, _), _)| *owner == key)
                    {
                        let intervals = unions.member_ranges(positions);
                        component.parts.push(Part {
                            group,
                            chain: chain as u32,
                            count: member_positions::count(&intervals),
                            intervals,
                        });
                    }
                    let intervals = match &component.parts[first..] {
                        [part] => part.intervals.clone(),
                        parts => member_positions::union(
                            parts
                                .iter()
                                .flat_map(|part| part.intervals.iter().copied())
                                .collect(),
                        ),
                    };
                    interval_count += intervals.len();
                    split_count += intervals.len().saturating_sub(1);
                    let (anchor, hops, weight, mark, kind) = key;
                    component.groups.push(Group {
                        anchor: dense(anchor),
                        kind,
                        hops,
                        weight,
                        mark,
                        near,
                        count: member_positions::count(&intervals),
                        intervals,
                    });
                }
                component.anchors = anchors_global
                    .iter()
                    .map(|&site| support.anchor(dense(site)))
                    .collect();
                for (bit, m) in metas_list.iter().enumerate() {
                    if support.mask >> bit & 1 == 1 {
                        gaps.extend(m.gaps.iter().cloned());
                    }
                }
                component.gaps = gaps;
                Ok(Some((component, interval_count, split_count)))
            })
            .collect();
        for result in built {
            if let Some((component, intervals, splits)) = result? {
                out.stats.intervals += intervals;
                out.stats.splits += splits;
                out.components.push(component);
            }
        }
        out.stats
            .phases
            .push(("components", clock.elapsed().as_secs_f64() * 1e3));
        if observer.is_none() {
            // Publish the same physical interior projections when proved.
            if let Ok(refined) =
                interior::refine(cx, &domains, &runs_of, &placed, &renderer, &out.components)
            {
                for (component, projection) in out.components.iter_mut().zip(refined) {
                    component.port_groups = projection.groups;
                    component.split_chains = projection.chains;
                }
            }
        }
        out.stats.components = out.components.len();
        out.chains = metas_list;
        out.stats.groups = out.components.iter().map(|c| c.groups.len()).sum();
        let _ = TermKey(0);
        Ok(out)
    }
}

#[cfg(test)]
mod renderer_tests {
    use super::super::hop_runs::SitesOf;
    use super::*;

    #[test]
    fn terminal_run_preserves_each_devices_real_parent() {
        let leaf = TermKey(2);
        let renderer = Renderer {
            root: TermKey(0),
            sites: vec![
                Arc::new(SitesOf {
                    count: 4,
                    offset: vec![0, 1, 3],
                    order: vec![(0, 0), (1, 1), (3, 2)],
                }),
                Arc::new(SitesOf {
                    count: 2,
                    offset: vec![0, 1],
                    order: vec![(0, 0), (1, 1)],
                }),
                Arc::new(SitesOf {
                    count: 1,
                    ..Default::default()
                }),
            ],
            names: vec![
                vec!["first".into(), "nested".into(), "last".into()].into(),
                vec!["a".into(), "b".into()].into(),
                Vec::new().into(),
            ],
            children: vec![vec![leaf, TermKey(1), leaf], vec![leaf, leaf], vec![]],
        };
        let mut actual = Vec::new();
        renderer
            .run(0, 3, "pin", |path, prefix, fresh| {
                actual.push((path.to_owned(), path[..prefix].to_owned(), fresh));
                Ok(())
            })
            .unwrap();
        let expected: Vec<_> = ["", "nested/", "nested/", ""]
            .iter()
            .enumerate()
            .map(|(site, &prefix)| {
                (
                    renderer.path(site as u64, Some("pin")),
                    prefix.to_owned(),
                    site != 2,
                )
            })
            .collect();
        assert_eq!(actual, expected);
    }
}
