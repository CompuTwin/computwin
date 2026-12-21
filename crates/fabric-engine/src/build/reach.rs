//! `Reach` (RT-ARCH-814 step 4b.5b-2): what the nets of a term reach inside it, and the per-net
//! checks of the flat cable loop that follow from it.
//!
//! The flat lowering checks a net from the list of its attachments: how many ends a cable lane
//! has, whether a leaf is a port of a device, whether two terminals of parts meet bare, whether a
//! cable end mates lane `i` of one whole face. The term track cannot list attachments (a net of
//! the 2GW crosses halls), so each term folds the nets it owns. [`Reach`] is a fact per block type:
//! for each net class of the term, over the ranges of its offsets that leave the term through a
//! port (the stubs of [`PinsOf`]), the ends inside it, as [`Item`]s over pieces of offsets, each
//! piece holding what is behind every net of the range at once. The pieces are built from the
//! part ends of the term and the pieces of its children (the same fact, shifted and prefixed by
//! the cell), so a type is folded once however often it is placed. The ranges that do not leave the
//! term are the nets that close here: they are checked from their pieces in the term and
//! dropped (at the root every range closes).
//!
//! An item is an end the flat lowering would count: a leaf terminal (one per canonical terminal: a
//! terminal that exports another is an alias and counts nothing, the terminal it exports counts
//! once) or a cable terminal. A leaf inside a device is an end of the device only when a terminal
//! of the device exports it: such leaves wait (`pending`) for the device term, which resolves them
//! against its own exports, so what a cable meets is the face the device exports, as in
//! `Pins::attached`.
//!
//! Words are the flat ones, through the shared message functions of `verilog` and
//! `verilog_cable_rows`.
use super::internal::End;
use super::routes::{CableTypes, Faces};
use super::wiring::{ends_a_cable, render_chain, Structure, WireSource};
use super::{BuildCx, Fact, LocalCell};
use crate::verilog_internal::{mode_is_admitted, mode_key, ModeKey};
use anyhow::{bail, Result};
use fabric_model::normalized::TermKey;
use fabric_verilog::{identity::escape, specification::ComponentKind};
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

/// Whether a terminal of a part type is a power terminal.
fn is_power(cx: &BuildCx<'_>, ty: TermKey, pin: u32) -> Result<bool> {
    Ok(cx
        .get::<TermModes>(ty)?
        .as_ref()
        .as_ref()
        .is_some_and(|m| m.power.get(pin as usize).copied().unwrap_or(false)))
}

/// A part terminal: the cells from the term that holds the net down to the part, the type of the
/// part and the terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub chain: Vec<LocalCell>,
    pub ty: TermKey,
    pub pin: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Role {
    /// A leaf terminal of a part that is no cable.
    Leaf,
    /// A terminal of a cable.
    Cable { harness: bool },
    /// A terminal of an internal link: it occupies the terminal it meets (a required terminal
    /// is met by it) and counts for nothing in the cable checks or in `counts_at`.
    Link,
}

/// One end on a net.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub role: Role,
    pub kind: ComponentKind,
    /// The terminal itself: for a leaf, the canonical terminal.
    pub leaf: Part,
    /// The terminal a cable names as the end: the exporting device's, else the leaf's own where a
    /// cable may end on it. `None`: no explicit external device port.
    pub outer: Option<Part>,
    /// The leaf waits for the device that encloses it to say whether it exports it.
    pub pending: bool,
    /// The terminals advance with the offset (a run), else the item stands for one offset.
    pub step: bool,
    /// The modes every terminal that exports this leaf declares (the leaf may not exceed them).
    pub limits: Vec<Arc<BTreeSet<ModeKey>>>,
    /// A required terminal (some terminal on its export chain is on a required interface) that
    /// is no power terminal: it must be met by a cable end or a link end, or face the edge.
    pub open_required: bool,
}

/// What is behind every net of `lo..hi` of a class at once; the terminals of the items are those of
/// offset `lo`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    pub lo: u64,
    pub hi: u64,
    pub items: Vec<Item>,
}

/// `BelowDevice`: per term, whether some placement sits below a computer or a switch, and whether
/// some placement sits below none (top down over the block types).
pub struct BelowDevice;

impl Fact for BelowDevice {
    type Key = super::constraints::Whole;
    type Value = Vec<(bool, bool)>;
    const NAME: &'static str = "BelowDevice";

    fn compute(cx: &BuildCx<'_>, _: super::constraints::Whole) -> Result<Self::Value> {
        let ids = cx.ids();
        let mut out = vec![(false, false); ids.len()];
        out[ids.root().0 as usize].1 = true;
        let mut order: Vec<_> = ids.keys().collect();
        order.sort_by_key(|term| std::cmp::Reverse(ids.block(*term).height));
        for term in order {
            let device = cx
                .kind(term)?
                .is_some_and(|device_kind| device_kind.is_device());
            let here = out[term.0 as usize];
            for index in 0..ids.block(term).cells.len() {
                let child = ids.child(term, LocalCell(index as u32)).0 as usize;
                out[child].0 |= device || here.0;
                out[child].1 |= !device && here.1;
            }
        }
        Ok(out)
    }
}

/// Sorted disjoint ranges from any ranges.
pub(super) fn merged(mut ranges: Vec<(u64, u64)>) -> Vec<(u64, u64)> {
    ranges.sort_unstable();
    let mut out: Vec<(u64, u64)> = Vec::with_capacity(ranges.len());
    for (lo, hi) in ranges {
        match out.last_mut() {
            Some(last) if lo <= last.1 => last.1 = last.1.max(hi),
            _ => out.push((lo, hi)),
        }
    }
    out
}

/// What a part type declares about its modes: for each terminal the set of its modes, and, for a
/// cable, every mode of the cable.
pub struct TermModesOf {
    pub transparent: bool,
    pub all: BTreeSet<ModeKey>,
    pub per_pin: Vec<BTreeSet<ModeKey>>,
    /// Per terminal: on a required interface.
    pub required: Vec<bool>,
    /// Per terminal: a power terminal (a conductor meets it; no other endpoint is required).
    pub power: Vec<bool>,
}

impl TermModesOf {
    /// The terminal is required and no power terminal.
    pub fn open_required(&self, pin: u32) -> bool {
        self.required.get(pin as usize).copied().unwrap_or(false)
            && !self.power.get(pin as usize).copied().unwrap_or(false)
    }
}

/// `TermModes`: the modes of the terminals of a part type, as the keys the flat lowering compares.
pub struct TermModes;

impl Fact for TermModes {
    type Key = TermKey;
    type Value = Option<Arc<TermModesOf>>;
    const NAME: &'static str = "TermModes";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<Self::Value> {
        let bound = cx.get::<super::parts::Bound>(term)?;
        let Some(bound) = super::parts::bound_of(&bound) else {
            return Ok(None);
        };
        let per_pin = bound
            .specification
            .terminals
            .iter()
            .map(|t| {
                t.modes
                    .iter()
                    .filter_map(|id| bound.modes.get(id).map(mode_key))
                    .collect()
            })
            .collect();
        let required_ids: BTreeSet<&str> = bound
            .specification
            .interfaces
            .values()
            .filter(|i| i.required)
            .flat_map(|i| i.binding.terminals().iter().map(String::as_str))
            .collect();
        let required = bound
            .specification
            .terminals
            .iter()
            .map(|t| required_ids.contains(t.id.as_str()))
            .collect();
        let part = cx.get::<super::power::PowerPart>(term)?;
        let power = bound
            .specification
            .terminals
            .iter()
            .map(|t| {
                part.as_ref()
                    .as_ref()
                    .is_some_and(|p| p.terminals.contains_key(&t.id))
            })
            .collect();
        Ok(Some(Arc::new(TermModesOf {
            required,
            power,
            transparent: crate::verilog_internal::transparent_panel(bound),
            all: bound.modes.values().map(mode_key).collect(),
            per_pin,
        })))
    }
}

// ---------------------------------------------------------------------------------------------
// Runs

/// What one end looks like over a run of nets: the group it belongs to repeats with `period` bits
/// (one lane group of a cable, one run of a device's pins), and the terminal at the run's first bit
/// is `pin` advanced by `phase` bits into the group (period 1: the terminal is the same on every
/// net of the run).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Member {
    pub role: Role,
    pub kind: ComponentKind,
    /// The terminal at the start of the group: the canonical leaf, or the cable terminal.
    pub ty: TermKey,
    pub pin: u32,
    /// The terminal a cable names as the end (`None`: no explicit external device port), at the
    /// start of the group.
    pub outer: Option<(TermKey, u32)>,
    /// The leaf waits for the device that encloses it to say whether it exports it.
    pub pending: bool,
    pub period: u32,
    pub phase: u32,
    /// The modes every terminal that exports this leaf declares.
    pub limits: Vec<Arc<BTreeSet<ModeKey>>>,
    /// See [`Item::open_required`].
    pub open_required: bool,
}

impl std::hash::Hash for Member {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.role.hash(state);
        std::mem::discriminant(&self.kind).hash(state);
        self.ty.hash(state);
        self.pin.hash(state);
        self.outer.hash(state);
        self.pending.hash(state);
        self.period.hash(state);
        self.phase.hash(state);
        self.limits.hash(state);
        self.open_required.hash(state);
    }
}

impl Member {
    /// The terminal at `bit` bits into the run.
    fn pin_at(&self, bit: u64) -> u32 {
        self.pin + ((u64::from(self.phase) + bit) % u64::from(self.period)) as u32
    }
    fn outer_at(&self, bit: u64) -> Option<(TermKey, u32)> {
        self.outer.map(|(ty, pin)| {
            (
                ty,
                pin + ((u64::from(self.phase) + bit) % u64::from(self.period)) as u32,
            )
        })
    }
    /// The same member `by` bits further into the run.
    fn advanced(&self, by: u64) -> Member {
        let mut m = self.clone();
        m.phase = ((u64::from(self.phase) + by) % u64::from(self.period)) as u32;
        m
    }
}

/// A range of nets of a class and the interned members behind every one of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Run {
    pub lo: u64,
    pub hi: u64,
    pub sig: u32,
}

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

/// What a check read in one term: counted for the report.
#[derive(Debug, Default, Clone, Copy)]
pub struct TermStats {
    pub exposed_runs: usize,
    pub sub_ranges: usize,
    pub tuples: usize,
    pub memo_hits: usize,
    pub materialized_bits: usize,
    /// Required terminals (that are no power terminal) on the nets that close in the term: one per
    /// net of a closed range, counted by run.
    pub required_closed: usize,
}

struct SigTable {
    by_members: HashMap<Arc<Vec<Member>>, u32>,
    list: Vec<(Arc<Vec<Member>>, u64)>,
}

/// The signatures of a build, interned once, and the verdicts memoized by the tuple of signatures
/// a check read (`Runs` is the fact that holds them).
pub struct Interner {
    sigs: std::sync::Mutex<SigTable>,
    verdicts: std::sync::Mutex<HashMap<(Vec<(u32, u64, u32)>, u64), Verdict>>,
    /// The first required terminal no cable end or link end meets, by term: refused after every
    /// cable check of the build, as the flat lowering checks required terminals after its cable
    /// loop (`require_met`).
    open: std::sync::Mutex<std::collections::BTreeMap<u32, String>>,
    stats: std::sync::Mutex<std::collections::BTreeMap<u32, TermStats>>,
    /// The closed net ranges, by term, that join a plain cable end to a terminal that is no
    /// fabric port (a cord on a UPS, a USB cable on a host): the flat lowering lists such a
    /// terminal among the terminal ends of the topology (RT-ARCH-959). Recorded where the net
    /// closes, once per term, from the verdict of its signature tuple: no placement is walked.
    end_ranges: std::sync::Mutex<std::collections::BTreeMap<u32, Vec<EndRange>>>,
}

/// What a verdict says: the first fault, and the bits of the checked span where a plain cable
/// end meets a terminal that is no fabric port.
type Verdict = (Option<Fail>, Arc<Vec<u64>>);

/// A closed range of one net class of a term that holds terminal ends: the range `a..b` of the
/// class named by `origin`, and the bits of its first `span` offsets that hold one (the pattern
/// repeats every `span` bits).
#[derive(Debug, Clone)]
pub(super) struct EndRange {
    origin: Origin,
    a: u64,
    b: u64,
    span: u64,
    bits: Arc<Vec<u64>>,
}

impl Interner {
    fn sig(&self, mut members: Vec<Member>) -> u32 {
        members.sort();
        let mut table = self.sigs.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(id) = table.by_members.get(&members) {
            return *id;
        }
        let lcm = members.iter().fold(1u64, |l, m| {
            let p = u64::from(m.period);
            l / gcd(l, p) * p
        });
        let members = Arc::new(members);
        let id = table.list.len() as u32;
        table.list.push((Arc::clone(&members), lcm));
        table.by_members.insert(members, id);
        id
    }
    fn get(&self, id: u32) -> (Arc<Vec<Member>>, u64) {
        let table = self.sigs.lock().unwrap_or_else(|e| e.into_inner());
        let (members, lcm) = &table.list[id as usize];
        (Arc::clone(members), *lcm)
    }
    /// The same signature `shift` bits further into its run.
    fn rephased(&self, id: u32, shift: u64) -> u32 {
        let (members, lcm) = self.get(id);
        if shift % lcm == 0 {
            return id;
        }
        self.sig(members.iter().map(|m| m.advanced(shift)).collect())
    }
    /// What each term did, by term.
    pub fn stats(&self) -> Vec<(TermKey, TermStats)> {
        self.stats
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|(k, v)| (TermKey(*k), *v))
            .collect()
    }
    /// Whether some cable end that closed in a term meets a terminal that is no fabric port.
    pub fn has_terminal_end(&self) -> bool {
        !self
            .end_ranges
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_empty()
    }
    /// Distinct signatures interned so far.
    pub fn signatures(&self) -> usize {
        self.sigs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .list
            .len()
    }
}

/// `Runs`: the interner of a build.
pub struct Runs;

impl Fact for Runs {
    type Key = super::constraints::Whole;
    type Value = Interner;
    const NAME: &'static str = "Runs";

    fn compute(_: &BuildCx<'_>, _: super::constraints::Whole) -> Result<Interner> {
        Ok(Interner {
            sigs: std::sync::Mutex::new(SigTable {
                by_members: HashMap::new(),
                list: Vec::new(),
            }),
            verdicts: std::sync::Mutex::new(HashMap::new()),
            open: std::sync::Mutex::new(std::collections::BTreeMap::new()),
            stats: std::sync::Mutex::new(std::collections::BTreeMap::new()),
            end_ranges: std::sync::Mutex::new(std::collections::BTreeMap::new()),
        })
    }
}

/// What a check can find wrong with a net, in the order the flat lowering reports them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fail {
    Count,
    NoPort,
    Duplicate,
    Lane,
    Whole,
    Mode,
    Span,
    Bare,
    /// A required terminal no cable end or link end meets (and that may face the edge).
    Open,
}

/// The facts a verdict reads about part types, kept for the term being folded.
struct Env<'a> {
    cx: &'a BuildCx<'a>,
    types: HashMap<TermKey, Option<Arc<TypeFacts>>>,
    faces: HashMap<TermKey, Arc<Vec<(String, super::routes::FaceRow)>>>,
    modes: HashMap<TermKey, Option<Arc<TermModesOf>>>,
    breakouts: HashMap<TermKey, bool>,
}

/// A cable type as the checks read it: the end, lane and lane count of each terminal.
struct TypeFacts {
    lane_of: HashMap<u32, (usize, usize, usize)>,
}

impl<'a> Env<'a> {
    fn new(cx: &'a BuildCx<'a>) -> Self {
        Self {
            cx,
            types: HashMap::new(),
            faces: HashMap::new(),
            modes: HashMap::new(),
            breakouts: HashMap::new(),
        }
    }
    /// Whether the part type is a computer or switch with port breakouts (RT-ARCH-1013): a cable
    /// end that meets one of its terminals is a use the occupancy check reads.
    fn has_breakouts(&mut self, ty: TermKey) -> Result<bool> {
        if let Some(b) = self.breakouts.get(&ty) {
            return Ok(*b);
        }
        let b = device_breakouts(self.cx, ty)?;
        self.breakouts.insert(ty, b);
        Ok(b)
    }
    fn cable(&mut self, ty: TermKey) -> Result<Option<Arc<TypeFacts>>> {
        if let Some(t) = self.types.get(&ty) {
            return Ok(t.clone());
        }
        let facts = self.cx.get::<CableTypes>(ty)?.as_ref().as_ref().map(|row| {
            let mut lane_of = HashMap::new();
            for (e, end) in row.ends.iter().enumerate() {
                for (l, pin) in end.pins.iter().enumerate() {
                    lane_of.insert(*pin, (e, l, end.pins.len()));
                }
            }
            Arc::new(TypeFacts { lane_of })
        });
        self.types.insert(ty, facts.clone());
        Ok(facts)
    }
    fn faces(&mut self, ty: TermKey) -> Result<Arc<Vec<(String, super::routes::FaceRow)>>> {
        if let Some(f) = self.faces.get(&ty) {
            return Ok(Arc::clone(f));
        }
        let f = self.cx.get::<Faces>(ty)?;
        self.faces.insert(ty, Arc::clone(&f));
        Ok(f)
    }
    fn modes(&mut self, ty: TermKey) -> Result<Option<Arc<TermModesOf>>> {
        if let Some(m) = self.modes.get(&ty) {
            return Ok(m.clone());
        }
        let m = self.cx.get::<TermModes>(ty)?.as_ref().clone();
        self.modes.insert(ty, m.clone());
        Ok(m)
    }
}

/// One signature of a net range, read from `shift` bits into its run, and the cable it is a
/// terminal of (the terminals of one cable that meet one net are one cable).
#[derive(Clone)]
struct Side {
    sig: u32,
    shift: u64,
    own: u32,
    /// The cell of the cable this is a terminal of (`u32::MAX`: none).
    cell: u32,
}

/// The verdict of the checks over `span` bits of a net range whose ends are `parts`: the first
/// thing wrong, in the flat order, or `None`. It depends on nothing but the signatures and the
/// alignment of each, so equal tuples share one verdict.
fn evaluate(env: &mut Env<'_>, interner: &Interner, parts: &[Side], span: u64) -> Result<Verdict> {
    struct V {
        role: Role,
        ty: TermKey,
        pin: u32,
        outer: Option<(TermKey, u32)>,
        own: u32,
        limits: Vec<Arc<BTreeSet<ModeKey>>>,
        open_required: bool,
    }
    let sigs: Vec<Arc<Vec<Member>>> = parts.iter().map(|p| interner.get(p.sig).0).collect();
    let mut compatible: HashMap<u32, BTreeSet<ModeKey>> = HashMap::new();
    let mut bare = false;
    let mut open = false;
    let mut end_bits: Vec<u64> = Vec::new();
    let none = |fail| Ok((Some(fail), Arc::new(Vec::new())));
    for j in 0..span {
        let mut end_here = false;
        let mut items: Vec<V> = Vec::new();
        for (pi, part) in parts.iter().enumerate() {
            for (mi, m) in sigs[pi].iter().enumerate() {
                let at = part.shift + j;
                items.push(V {
                    role: m.role,
                    ty: m.ty,
                    pin: m.pin_at(at),
                    outer: m.outer_at(at),
                    own: if part.own == u32::MAX {
                        1_000_000 + (pi * 64 + mi) as u32
                    } else {
                        part.own
                    },
                    limits: m.limits.clone(),
                    open_required: m.open_required,
                });
            }
        }
        let leaves = items.iter().filter(|i| i.role == Role::Leaf).count();
        let met = items
            .iter()
            .any(|i| matches!(i.role, Role::Cable { .. } | Role::Link));
        open |= !met && items.iter().any(|i| i.open_required);
        if !items.iter().any(|i| matches!(i.role, Role::Cable { .. })) {
            bare |= leaves >= 2;
            continue;
        }
        for c in items
            .iter()
            .filter(|i| matches!(i.role, Role::Cable { .. }))
        {
            let Role::Cable { harness } = c.role else {
                continue;
            };
            let others: Vec<&V> = items
                .iter()
                .filter(|o| {
                    o.role != Role::Link
                        && !(matches!(o.role, Role::Cable { .. }) && o.own == c.own)
                })
                .collect();
            let n = others.len();
            if (!harness && n != 1) || (harness && n > 1) {
                return none(Fail::Count);
            }
            let [peer] = others.as_slice() else {
                continue;
            };
            let Some((outer_ty, outer_pin)) = (match (peer.role, peer.outer) {
                (Role::Leaf, Some(outer)) => Some(outer),
                _ => None,
            }) else {
                return none(Fail::NoPort);
            };
            let mates = items
                .iter()
                .filter(|o| matches!(o.role, Role::Cable { .. }) && o.own == c.own)
                .count();
            if mates > 1 {
                return none(Fail::Duplicate);
            }
            // A use of a breakout terminal (RT-ARCH-1013), harness leg or plain cable.
            if harness || env.has_breakouts(outer_ty)? {
                end_here = true;
            }
            // The modes of the cable that both its terminal and the leaf it mates admit.
            if let (Some(own), Some(theirs)) = (env.modes(c.ty)?, env.modes(peer.ty)?) {
                let entry = compatible.entry(c.own).or_insert_with(|| own.all.clone());
                if let (Some(mine), Some(there)) = (
                    own.per_pin.get(c.pin as usize),
                    theirs.per_pin.get(peer.pin as usize),
                ) {
                    entry.retain(|mode| {
                        mode_is_admitted(mode, mine, own.transparent)
                            && mode_is_admitted(mode, there, theirs.transparent)
                            && peer
                                .limits
                                .iter()
                                .all(|allowed| mode_is_admitted(mode, allowed, theirs.transparent))
                    });
                }
            }
            if harness {
                continue;
            }
            // Lane `l` of a cable end mates lane `l` of one whole face.
            let Some(cable) = env.cable(c.ty)? else {
                continue;
            };
            let Some((_, lane, lanes)) = cable.lane_of.get(&c.pin).copied() else {
                continue;
            };
            let faces = env.faces(outer_ty)?;
            let Some((_, row)) = faces.get(outer_pin as usize) else {
                continue;
            };
            if !row.fabric_port {
                end_here = true;
            }
            match &row.face {
                Some(_) => {
                    if row.lanes != Some(lanes as u32) || row.lane != Some(lane as u32) {
                        return none(Fail::Lane);
                    }
                }
                None => {
                    if lanes != 1 {
                        return none(Fail::Whole);
                    }
                }
            }
        }
        if end_here {
            end_bits.push(j);
        }
    }
    if compatible.values().any(|set| set.is_empty()) {
        return none(Fail::Mode);
    }
    // A cable end is whole where it meets a face: a range that cuts a lane group of a plain cable
    // (the face on the other side ends inside it) spans several faces.
    for (pi, part) in parts.iter().enumerate() {
        for m in sigs[pi].iter() {
            let Role::Cable { harness: false } = m.role else {
                continue;
            };
            let Some(cable) = env.cable(m.ty)? else {
                continue;
            };
            let Some((_, _, lanes)) = cable.lane_of.get(&m.pin).copied() else {
                continue;
            };
            let start = (u64::from(m.phase) + part.shift) % u64::from(m.period);
            if u64::from(m.period) == lanes as u64
                && lanes > 1
                && (start != 0 || (start + span) % u64::from(m.period) != 0)
            {
                return none(Fail::Span);
            }
        }
    }
    let fail = if bare {
        Some(Fail::Bare)
    } else if open {
        Some(Fail::Open)
    } else {
        None
    };
    Ok((fail, Arc::new(end_bits)))
}

// ---------------------------------------------------------------------------------------------
// Building the runs of a term

#[derive(Clone, Copy)]
struct Entry {
    run: Run,
    /// The cell of a cable whose own terminal this entry is (its terminals on one net are one).
    own: u32,
}

/// An alias terminal's modes, to apply to the leaf it exports on the net at `offset`.
struct AliasLimit {
    ty: TermKey,
    pin: u32,
    modes: Arc<BTreeSet<ModeKey>>,
    /// The alias terminal is required and the leaf it exports is no power terminal.
    open_required: bool,
}

/// The terminal at the end of the export chain of `pin` of the part type `term`: the type of the
/// part it ends on and its terminal.
pub(crate) fn canonical_below(
    cx: &dyn WireSource,
    term: TermKey,
    pin: u32,
) -> Result<(TermKey, u32)> {
    let (mut at, mut pin) = (term, pin);
    for _ in 0..256 {
        let exports = cx.exports(at)?;
        match exports.get(&pin) {
            Some((below, target)) => {
                for cell in below {
                    at = cx.child(at, *cell);
                }
                pin = target.0;
            }
            None => return Ok((at, pin)),
        }
    }
    bail!("cyclic physical export")
}

/// The range of the entries `active` a sub-range covers, as the parts a check reads.
fn parts_of(entries: &[Entry], active: &[usize], a: u64) -> Vec<Side> {
    let mut seen: Vec<u32> = Vec::new();
    active
        .iter()
        .map(|i| {
            let e = &entries[*i];
            // Cable terminals of one cell on one net share an identity, numbered by first use.
            let own = if e.own == u32::MAX {
                u32::MAX
            } else {
                match seen.iter().position(|o| *o == e.own) {
                    Some(p) => p as u32,
                    None => {
                        seen.push(e.own);
                        (seen.len() - 1) as u32
                    }
                }
            };
            Side {
                sig: e.run.sig,
                shift: a - e.run.lo,
                own,
                cell: e.own,
            }
        })
        .collect()
}

fn lcm_of(interner: &Interner, parts: &[Side]) -> u64 {
    parts.iter().fold(1u64, |l, p| {
        let m = interner.get(p.sig).1;
        l / gcd(l, m) * m
    })
}

/// Where the nets of a sub-range are, for the words of an error.
#[derive(Debug, Clone, Copy)]
enum Origin {
    Class(u32),
    Child(LocalCell, u32),
}

/// The ends of the net at `offset`, with the cells that lead to them: the slow path that words an
/// error.
fn slow_items(cx: &BuildCx<'_>, term: TermKey, origin: Origin, offset: u64) -> Result<Vec<Item>> {
    use super::wiring::{attached, Pinned};
    let (prefix, owner, class) = match origin {
        Origin::Class(class) => (Vec::new(), term, class),
        Origin::Child(cell, class) => (vec![cell], cx.child(term, cell), class),
    };
    let all: Vec<Pinned> =
        super::wiring::resolve_net_in(cx, owner, super::internal::LocalNet(class), offset)?
            .into_iter()
            .map(|(chain, pin)| {
                let mut full = prefix.clone();
                full.extend(chain);
                Pinned { chain: full, pin }
            })
            .collect();
    // The terminals that met on each leaf, for its `required` flag.
    let mut required: HashMap<Pinned, bool> = HashMap::new();
    for end in &all {
        let part = cx.term_at(term, &end.chain);
        let on = match cx.get::<TermModes>(part)?.as_ref() {
            Some(modes) => modes
                .required
                .get(end.pin.0 as usize)
                .copied()
                .unwrap_or(false),
            None => false,
        };
        *required
            .entry(super::wiring::canonical(cx, term, end)?)
            .or_default() |= on;
    }
    let mut out = Vec::new();
    for end in attached(cx, term, all)? {
        if end.kind == ComponentKind::ServiceLink {
            continue;
        }
        let ty = cx.term_at(term, &end.leaf.chain);
        let part = |p: &Pinned| Part {
            chain: p.chain.clone(),
            ty: cx.term_at(term, &p.chain),
            pin: p.pin.0,
        };
        let leaf = Part {
            chain: end.leaf.chain.clone(),
            ty,
            pin: end.leaf.pin.0,
        };
        let role = if end.kind == ComponentKind::InternalLink {
            Role::Link
        } else if end.kind == ComponentKind::Cable {
            let harness = cx
                .get::<CableTypes>(ty)?
                .as_ref()
                .as_ref()
                .is_some_and(|row| row.harness.is_some());
            Role::Cable { harness }
        } else {
            Role::Leaf
        };
        out.push(Item {
            role,
            kind: end.kind,
            leaf,
            outer: end.outer.as_ref().map(part),
            pending: false,
            step: false,
            limits: Vec::new(),
            open_required: role == Role::Leaf
                && required.get(&end.leaf).copied().unwrap_or(false)
                && !is_power(cx, ty, end.leaf.pin.0)?,
        });
    }
    Ok(out)
}

/// The error of a failed verdict, worded from the net at the first offending offset.
fn explain(
    cx: &BuildCx<'_>,
    term: TermKey,
    origin: Origin,
    offset: u64,
    fail: Fail,
) -> anyhow::Error {
    let words = || -> Result<anyhow::Error> {
        let items = slow_items(cx, term, origin, offset)?;
        match fail {
            Fail::Mode | Fail::Span => {
                let cable = items
                    .iter()
                    .find(|i| matches!(i.role, Role::Cable { .. }))
                    .ok_or_else(|| anyhow::anyhow!("no cable on the net"))?;
                let Role::Cable { harness } = cable.role else {
                    unreachable!()
                };
                let path =
                    super::wiring::from_root(cx, term, render_chain(cx, term, &cable.leaf.chain));
                Ok(anyhow::anyhow!(
                    "{}",
                    if fail == Fail::Mode {
                        crate::verilog_cable_rows::no_compatible_mode_message(&path, harness)
                    } else {
                        crate::verilog_cable_rows::spans_faces_message(&path)
                    }
                ))
            }
            _ => {
                let piece = Piece {
                    lo: 0,
                    hi: 1,
                    items,
                };
                match Closing::default().check(cx, term, &piece) {
                    Err(e) => Ok(e),
                    Ok(()) => Ok(anyhow::anyhow!(
                        "net check {fail:?} failed at offset {offset} of {} and its words could not be rebuilt",
                        cx.ids().name(term)
                    )),
                }
            }
        }
    };
    match words() {
        Ok(e) | Err(e) => e,
    }
}

/// Members of the entries over `a..b`, one bit at a time, with the alias limits and the device's
/// own terminals applied (the nets where a device settles what it exports, and where a wrapper
/// limits a leaf: type-sized, so done a bit at a time), then joined into runs again where every
/// member advances by one.
#[allow(clippy::too_many_arguments)]
fn materialize(
    cx: &BuildCx<'_>,
    interner: &Interner,
    entries: &[Entry],
    active: &[usize],
    a: u64,
    b: u64,
    class: u32,
    aliases: &HashMap<u64, Vec<AliasLimit>>,
    device: Option<(TermKey, &HashMap<(u32, u64), Vec<(u32, (TermKey, u32))>>)>,
) -> Result<Vec<(u64, u64, Vec<(Vec<Member>, u32)>)>> {
    // The members of each entry at one bit.
    let at = |x: u64| -> Result<Vec<(Vec<Member>, u32)>> {
        let mut out = Vec::with_capacity(active.len());
        for i in active {
            let e = &entries[*i];
            let (members, _) = interner.get(e.run.sig);
            let mut list = Vec::with_capacity(members.len());
            for m in members.iter() {
                let bit = x - e.run.lo;
                let mut m = Member {
                    pin: m.pin_at(bit),
                    outer: m.outer_at(bit),
                    period: 1,
                    phase: 0,
                    ..m.clone()
                };
                if let Some(limits) = aliases.get(&x) {
                    for alias in limits {
                        if m.role == Role::Leaf && m.ty == alias.ty && m.pin == alias.pin {
                            m.limits.push(Arc::clone(&alias.modes));
                            m.open_required |= alias.open_required;
                        }
                    }
                }
                if m.pending {
                    if let Some((device_ty, own)) = device {
                        m.pending = false;
                        m.outer = own
                            .get(&(class, x))
                            .and_then(|pins| {
                                pins.iter().find(|(_, target)| *target == (m.ty, m.pin))
                            })
                            .map(|(pin, _)| (device_ty, *pin));
                        if let Some((_, pin)) = m.outer {
                            if let Some(modes) = cx.get::<TermModes>(device_ty)?.as_ref() {
                                if let Some(set) = modes.per_pin.get(pin as usize) {
                                    m.limits.push(Arc::new(set.clone()));
                                }
                                if modes.required.get(pin as usize).copied().unwrap_or(false)
                                    && !is_power(cx, m.ty, m.pin)?
                                {
                                    m.open_required = true;
                                }
                            }
                        }
                    }
                }
                list.push(m);
            }
            out.push((list, e.own));
        }
        Ok(out)
    };
    // Join consecutive bits where every member advances by 0 or by 1 in the same way.
    let mut out: Vec<(u64, u64, Vec<(Vec<Member>, u32)>)> = Vec::new();
    let mut x = a;
    while x < b {
        let first = at(x)?;
        let mut len = 1u64;
        let mut deltas: Option<Vec<Vec<u32>>> = None;
        while x + len < b {
            let next = at(x + len)?;
            let step = |before: &Vec<(Vec<Member>, u32)>,
                        after: &Vec<(Vec<Member>, u32)>|
             -> Option<Vec<Vec<u32>>> {
                if before.len() != after.len() {
                    return None;
                }
                let mut d = Vec::new();
                for ((bl, bo), (al, ao)) in before.iter().zip(after) {
                    if bo != ao || bl.len() != al.len() {
                        return None;
                    }
                    let mut row = Vec::new();
                    for (p, q) in bl.iter().zip(al) {
                        let by = q.pin.checked_sub(p.pin)?;
                        let outer_by = match (p.outer, q.outer) {
                            (Some((t1, o1)), Some((t2, o2))) if t1 == t2 => o2.checked_sub(o1)?,
                            (None, None) => by,
                            _ => return None,
                        };
                        if by > 1 || outer_by != by {
                            return None;
                        }
                        let mut same = Member {
                            pin: p.pin,
                            outer: p.outer,
                            ..q.clone()
                        };
                        same.limits = q.limits.clone();
                        if (
                            same.role,
                            same.kind,
                            same.ty,
                            same.pending,
                            same.open_required,
                        ) != (p.role, p.kind, p.ty, p.pending, p.open_required)
                            || same.limits != p.limits
                        {
                            return None;
                        }
                        row.push(by);
                    }
                    d.push(row);
                }
                Some(d)
            };
            let last = at(x + len - 1)?;
            let Some(d) = step(&last, &next) else {
                break;
            };
            match &deltas {
                None => deltas = Some(d),
                Some(prev) if *prev == d => {}
                Some(_) => break,
            }
            len += 1;
        }
        let deltas = deltas.unwrap_or_else(|| {
            first
                .iter()
                .map(|(l, _)| l.iter().map(|_| 0).collect())
                .collect()
        });
        let group: Vec<(Vec<Member>, u32)> = first
            .into_iter()
            .zip(&deltas)
            .map(|((list, own), by)| {
                (
                    list.into_iter()
                        .zip(by)
                        .map(|(mut m, by)| {
                            if *by == 1 && len > 1 {
                                m.period = len as u32;
                            }
                            m
                        })
                        .collect(),
                    own,
                )
            })
            .collect();
        out.push((x, x + len, group));
        x += len;
    }
    Ok(out)
}

/// The entries of the ends of one net class of `term`: the part ends and the runs of the children
/// that reach it. Consecutive ends that are the same group repeated are one run.
#[allow(clippy::too_many_arguments)]
fn part_entries(
    cx: &BuildCx<'_>,
    interner: &Interner,
    aliases: &mut HashMap<u64, Vec<AliasLimit>>,
    term: TermKey,
    cell: LocalCell,
    pin: u32,
    offset: u64,
    len: u64,
    inside: bool,
    out: &mut Vec<Entry>,
) -> Result<()> {
    let child = cx.child(term, cell);
    let Some(kind) = cx.kind(child)? else {
        return Ok(());
    };
    if kind == ComponentKind::ServiceLink {
        return Ok(());
    }
    let member =
        |role: Role, pin: u32, outer: bool, pending: bool, period: u32, open_required: bool| {
            Member {
                role,
                kind,
                ty: child,
                pin,
                outer: outer.then_some((child, pin)),
                pending,
                period,
                phase: 0,
                limits: Vec::new(),
                open_required,
            }
        };
    if kind == ComponentKind::InternalLink {
        // An internal link occupies the terminals it ends on.
        let sig = interner.sig(vec![member(
            Role::Link,
            pin,
            false,
            false,
            len as u32,
            false,
        )]);
        out.push(Entry {
            run: Run {
                lo: offset,
                hi: offset + len,
                sig,
            },
            own: u32::MAX,
        });
        return Ok(());
    }
    if kind == ComponentKind::Cable {
        let harness = cx
            .get::<CableTypes>(child)?
            .as_ref()
            .as_ref()
            .is_some_and(|row| row.harness.is_some());
        let sig = interner.sig(vec![member(
            Role::Cable { harness },
            pin,
            false,
            false,
            len as u32,
            false,
        )]);
        out.push(Entry {
            run: Run {
                lo: offset,
                hi: offset + len,
                sig,
            },
            own: cell.0,
        });
        return Ok(());
    }
    // A terminal that exports another is an alias: the terminal it exports is the end.
    let exports = cx.exports(child)?;
    let modes_of_child = cx.get::<TermModes>(child)?;
    let open_at = |pin: u32| {
        modes_of_child
            .as_ref()
            .as_ref()
            .is_some_and(|m| m.open_required(pin))
    };
    let (outer_self, pending) = if kind.is_device() {
        (true, false)
    } else if ends_a_cable(kind) || kind == ComponentKind::Panel {
        if inside {
            (false, true)
        } else {
            (true, false)
        }
    } else {
        (false, false)
    };
    let mut i = 0;
    while i < len {
        if exports.contains_key(&(pin + i as u32)) {
            let source = pin + i as u32;
            let (ty, leaf) = canonical_below(cx, child, source)?;
            if let Some(modes) = cx.get::<TermModes>(child)?.as_ref() {
                if let Some(set) = modes.per_pin.get(source as usize) {
                    let required = modes
                        .required
                        .get(source as usize)
                        .copied()
                        .unwrap_or(false)
                        && !is_power(cx, ty, leaf)?;
                    aliases.entry(offset + i).or_default().push(AliasLimit {
                        ty,
                        pin: leaf,
                        modes: Arc::new(set.clone()),
                        open_required: required,
                    });
                }
            }
            i += 1;
            continue;
        }
        let start = i;
        let flag = open_at(pin + start as u32);
        while i < len && !exports.contains_key(&(pin + i as u32)) && open_at(pin + i as u32) == flag
        {
            i += 1;
        }
        let first = pin + start as u32;
        let sig = interner.sig(vec![member(
            Role::Leaf,
            first,
            outer_self,
            pending,
            (i - start) as u32,
            flag,
        )]);
        out.push(Entry {
            run: Run {
                lo: offset + start,
                hi: offset + i,
                sig,
            },
            own: u32::MAX,
        });
    }
    Ok(())
}

/// Sorted disjoint ranges from any ranges.
fn merged_ranges(ranges: Vec<(u64, u64)>) -> Vec<(u64, u64)> {
    merged(ranges)
}

/// The nets of every class of the term that leave it through a port: the runs over them, by
/// class. The nets that close in the term are checked here.
pub struct Reach;

impl Fact for Reach {
    type Key = TermKey;
    type Value = Vec<Vec<Run>>;
    const NAME: &'static str = "Reach";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<Self::Value> {
        let interner = cx.get::<Runs>(super::constraints::Whole)?;
        let pins = cx.pins(term)?;
        let below = cx.get::<BelowDevice>(super::constraints::Whole)?;
        let (some_below, some_free) = below[term.0 as usize];
        let device = cx
            .kind(term)?
            .is_some_and(|device_kind| device_kind.is_device());
        let inside = device || (some_below && !some_free);
        let root = term == cx.root();
        let mut stats = TermStats::default();
        interner
            .end_ranges
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&term.0);
        let mut exposed: Vec<Vec<(u64, u64)>> = vec![Vec::new(); pins.nets.len()];
        if !root {
            for stub in &pins.stubs {
                exposed[stub.net.0 as usize].push((stub.net_offset, stub.net_offset + stub.len));
            }
        }
        // A device's own terminals: where they sit on its nets, and the terminal each exports.
        let own_bits: HashMap<(u32, u64), Vec<(u32, (TermKey, u32))>> = if device {
            let mut map: HashMap<(u32, u64), Vec<(u32, (TermKey, u32))>> = HashMap::new();
            for (class, offset, pin) in super::internal::own_terminal_bits(cx, term)? {
                if cx.exports(term)?.contains_key(&pin) {
                    map.entry((class, offset))
                        .or_default()
                        .push((pin, canonical_below(cx, term, pin)?));
                }
            }
            map
        } else {
            HashMap::new()
        };
        let mut env = Env::new(cx);
        let mut bare = false;
        let mut seen: HashMap<(u32, usize), (TermKey, String)> = HashMap::new();
        let mut out: Vec<Vec<Run>> = Vec::with_capacity(pins.nets.len());
        // The ranges of each child's classes this term attaches (cell, child class).
        let mut attached: HashMap<(LocalCell, u32), Vec<(u64, u64)>> = HashMap::new();
        for (class, net) in pins.nets.iter().enumerate() {
            let mut entries: Vec<Entry> = Vec::new();
            let mut aliases: HashMap<u64, Vec<AliasLimit>> = HashMap::new();
            for e in &net.ends {
                match e.end {
                    End::Part { cell, pin } => part_entries(
                        cx,
                        &interner,
                        &mut aliases,
                        term,
                        cell,
                        pin.0,
                        e.offset,
                        e.len,
                        inside,
                        &mut entries,
                    )?,
                    End::Stub {
                        cell,
                        class: child_class,
                        offset,
                    } => {
                        let child = cx.child(term, cell);
                        attached
                            .entry((cell, child_class.0))
                            .or_default()
                            .push((offset, offset + e.len));
                        let reach = cx.get::<Reach>(child)?;
                        let Some(runs) = reach.get(child_class.0 as usize) else {
                            continue;
                        };
                        let start = runs.partition_point(|r| r.hi <= offset);
                        for r in &runs[start..] {
                            if r.lo >= offset + e.len {
                                break;
                            }
                            let (a, b) = (r.lo.max(offset), r.hi.min(offset + e.len));
                            let sig = interner.rephased(r.sig, a - r.lo);
                            entries.push(Entry {
                                run: Run {
                                    lo: e.offset + (a - offset),
                                    hi: e.offset + (b - offset),
                                    sig,
                                },
                                own: u32::MAX,
                            });
                        }
                    }
                }
            }
            let ranges = merged_ranges(std::mem::take(&mut exposed[class]));
            let mut kept: Vec<Run> = Vec::new();
            fold_class(
                cx,
                &interner,
                &mut env,
                term,
                class as u32,
                Origin::Class(class as u32),
                entries,
                &aliases,
                device.then_some((term, &own_bits)),
                &ranges,
                &mut kept,
                &mut stats,
                &mut bare,
                &mut seen,
            )?;
            coalesce(&interner, &mut kept);
            stats.exposed_runs += kept.len();
            out.push(kept);
        }
        // What a child exposes and this term attaches to no net of its own ends here: it is a net
        // of its own, closed.
        for index in 0..cx.ids().block(term).cells.len() {
            let cell = LocalCell(index as u32);
            let child = cx.child(term, cell);
            let reach = cx.get::<Reach>(child)?;
            for (class, runs) in reach.iter().enumerate() {
                if runs.is_empty() {
                    continue;
                }
                let used =
                    merged_ranges(attached.remove(&(cell, class as u32)).unwrap_or_default());
                let mut entries = Vec::new();
                for r in runs {
                    let mut at = r.lo;
                    let mut gaps: Vec<(u64, u64)> = Vec::new();
                    for (lo, hi) in &used {
                        if *hi <= at || *lo >= r.hi {
                            continue;
                        }
                        if *lo > at {
                            gaps.push((at, *lo));
                        }
                        at = (*hi).min(r.hi);
                    }
                    if at < r.hi {
                        gaps.push((at, r.hi));
                    }
                    for (a, b) in gaps {
                        entries.push(Entry {
                            run: Run {
                                lo: a,
                                hi: b,
                                sig: interner.rephased(r.sig, a - r.lo),
                            },
                            own: u32::MAX,
                        });
                    }
                }
                if entries.is_empty() {
                    continue;
                }
                let mut none = Vec::new();
                fold_class(
                    cx,
                    &interner,
                    &mut env,
                    term,
                    class as u32,
                    Origin::Child(cell, class as u32),
                    entries,
                    &HashMap::new(),
                    None,
                    &[],
                    &mut none,
                    &mut stats,
                    &mut bare,
                    &mut seen,
                )?;
            }
        }
        interner
            .stats
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(term.0, stats);
        if bare {
            bail!("{}", crate::verilog::BARE_NET_MESSAGE);
        }
        Ok(out)
    }
}

/// How many leaf terminals and how many cable terminals the net at `offset` of `class` reaches
/// inside the term whose `Reach` is `reached` (links are no ends).
pub fn counts_at(
    cx: &BuildCx<'_>,
    reached: &[Vec<Run>],
    class: usize,
    offset: u64,
) -> Result<(usize, usize)> {
    let Some(runs) = reached.get(class) else {
        return Ok((0, 0));
    };
    let index = runs.partition_point(|r| r.hi <= offset);
    let Some(run) = runs.get(index).filter(|r| r.lo <= offset) else {
        return Ok((0, 0));
    };
    let interner = cx.get::<Runs>(super::constraints::Whole)?;
    let (members, _) = interner.get(run.sig);
    let leaves = members.iter().filter(|m| m.role == Role::Leaf).count();
    let links = members.iter().filter(|m| m.role == Role::Link).count();
    Ok((leaves, members.len() - leaves - links))
}

/// Merge the runs that continue each other (the same signature, every member whole in the first).
fn coalesce(interner: &Interner, runs: &mut Vec<Run>) {
    runs.sort_by_key(|r| r.lo);
    let mut out: Vec<Run> = Vec::with_capacity(runs.len());
    for r in runs.drain(..) {
        if let Some(last) = out.last_mut() {
            if last.hi == r.lo && last.sig == r.sig {
                let (members, _) = interner.get(r.sig);
                if members
                    .iter()
                    .all(|m| (last.hi - last.lo) % u64::from(m.period) == 0)
                {
                    last.hi = r.hi;
                    continue;
                }
            }
        }
        out.push(r);
    }
    *runs = out;
}

/// Sweep the entries of one class into sub-ranges (each with its own set of entries), check the
/// ones that close here and keep, as runs, the ones that leave through a port.
#[allow(clippy::too_many_arguments)]
fn fold_class(
    cx: &BuildCx<'_>,
    interner: &Interner,
    env: &mut Env<'_>,
    term: TermKey,
    class: u32,
    origin: Origin,
    mut entries: Vec<Entry>,
    aliases: &HashMap<u64, Vec<AliasLimit>>,
    device: Option<(TermKey, &HashMap<(u32, u64), Vec<(u32, (TermKey, u32))>>)>,
    exposed: &[(u64, u64)],
    kept: &mut Vec<Run>,
    stats: &mut TermStats,
    bare: &mut bool,
    seen: &mut HashMap<(u32, usize), (TermKey, String)>,
) -> Result<()> {
    entries.sort_by_key(|e| e.run.lo);
    let mut bounds: Vec<u64> = entries.iter().flat_map(|e| [e.run.lo, e.run.hi]).collect();
    for (lo, hi) in exposed {
        bounds.extend([*lo, *hi]);
    }
    for offset in aliases.keys() {
        bounds.extend([*offset, offset + 1]);
    }
    bounds.sort_unstable();
    bounds.dedup();
    let (mut next, mut active): (usize, Vec<usize>) = (0, Vec::new());
    for window in bounds.windows(2) {
        let (a, b) = (window[0], window[1]);
        active.retain(|i| entries[*i].run.hi > a);
        while next < entries.len() && entries[next].run.lo <= a {
            if entries[next].run.hi > a {
                active.push(next);
            }
            next += 1;
        }
        if active.is_empty() {
            continue;
        }
        stats.sub_ranges += 1;
        let leaves = exposed.iter().any(|(lo, hi)| *lo <= a && b <= *hi);
        // Per-bit runs where a device settles what it exports or a wrapper limits a leaf.
        let single = b == a + 1 && aliases.contains_key(&a);
        if device.is_some() || single {
            for (ga, gb, group) in materialize(
                cx, interner, &entries, &active, a, b, class, aliases, device,
            )? {
                stats.materialized_bits += (gb - ga) as usize;
                let sigs: Vec<(u32, u32)> = group
                    .iter()
                    .map(|(members, own)| (interner.sig(members.clone()), *own))
                    .collect();
                let parts: Vec<Side> = {
                    let mut seen: Vec<u32> = Vec::new();
                    sigs.iter()
                        .map(|(sig, own)| {
                            let raw = *own;
                            let own = if *own == u32::MAX {
                                u32::MAX
                            } else {
                                match seen.iter().position(|o| o == own) {
                                    Some(p) => p as u32,
                                    None => {
                                        seen.push(*own);
                                        (seen.len() - 1) as u32
                                    }
                                }
                            };
                            Side {
                                sig: *sig,
                                shift: 0,
                                own,
                                cell: raw,
                            }
                        })
                        .collect()
                };
                finish_range(
                    cx, interner, env, term, origin, ga, gb, parts, leaves, kept, stats, bare, seen,
                )?;
            }
        } else {
            let parts = parts_of(&entries, &active, a);
            finish_range(
                cx, interner, env, term, origin, a, b, parts, leaves, kept, stats, bare, seen,
            )?;
        }
    }
    Ok(())
}

/// The faces a cable end whose lanes sit on several net ranges meets: every lane of an end meets
/// one face (a face is told apart by its part type and id here; the instance is not known).
fn check_fragments(
    env: &mut Env<'_>,
    interner: &Interner,
    seen: &mut HashMap<(u32, usize), (TermKey, String)>,
    parts: &[Side],
    a: u64,
    b: u64,
) -> Result<bool> {
    for part in parts {
        if part.cell == u32::MAX {
            continue;
        }
        let members = interner.get(part.sig).0;
        for m in members.iter() {
            let Role::Cable { harness: false } = m.role else {
                continue;
            };
            let Some(cable) = env.cable(m.ty)? else {
                continue;
            };
            let Some((end, _, lanes)) = cable.lane_of.get(&m.pin).copied() else {
                continue;
            };
            if (m.period as usize) >= lanes {
                continue;
            }
            for j in 0..(b - a).min(64) {
                let at = part.shift + j;
                let mut peer = None;
                for other in parts {
                    for o in interner.get(other.sig).0.iter() {
                        if o.role == Role::Leaf {
                            peer = o.outer_at(other.shift + j);
                        }
                    }
                }
                let Some((ty, pin)) = peer else {
                    continue;
                };
                let faces = env.faces(ty)?;
                let Some((terminal, row)) = faces.get(pin as usize) else {
                    continue;
                };
                let id = row.face.clone().unwrap_or_else(|| terminal.clone());
                let _ = at;
                match seen.get(&(part.cell, end)) {
                    Some(first) if *first != (ty, id.clone()) => return Ok(true),
                    Some(_) => {}
                    None => {
                        seen.insert((part.cell, end), (ty, id));
                    }
                }
            }
        }
    }
    Ok(false)
}

/// One sub-range: kept as a run when it leaves the term, else checked.
#[allow(clippy::too_many_arguments)]
fn finish_range(
    cx: &BuildCx<'_>,
    interner: &Interner,
    env: &mut Env<'_>,
    term: TermKey,
    origin: Origin,
    a: u64,
    b: u64,
    parts: Vec<Side>,
    leaves: bool,
    kept: &mut Vec<Run>,
    stats: &mut TermStats,
    bare: &mut bool,
    seen: &mut HashMap<(u32, usize), (TermKey, String)>,
) -> Result<()> {
    if leaves {
        let sig = if let [only] = parts.as_slice() {
            interner.rephased(only.sig, only.shift)
        } else {
            let mut members = Vec::new();
            for p in &parts {
                members.extend(interner.get(p.sig).0.iter().map(|m| m.advanced(p.shift)));
            }
            interner.sig(members)
        };
        kept.push(Run { lo: a, hi: b, sig });
        return Ok(());
    }
    for p in &parts {
        let members = interner.get(p.sig).0;
        stats.required_closed += members
            .iter()
            .filter(|m| m.role == Role::Leaf && m.open_required)
            .count()
            * (b - a) as usize;
    }
    let lcm = lcm_of(interner, &parts);
    let span = (b - a).min(lcm.max(1));
    let class_offset = a;
    let key = (
        parts
            .iter()
            .map(|p| (p.sig, p.shift % interner.get(p.sig).1, p.own))
            .collect::<Vec<_>>(),
        span,
    );
    let cached = interner
        .verdicts
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&key)
        .cloned();
    let verdict = match cached {
        Some(v) => {
            stats.memo_hits += 1;
            v
        }
        None => {
            let v = evaluate(env, interner, &parts, span)?;
            stats.tuples += 1;
            interner
                .verdicts
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(key, v.clone());
            v
        }
    };
    let (verdict, end_bits) = verdict;
    match verdict {
        None => {
            if check_fragments(env, interner, seen, &parts, a, b)? {
                return Err(explain(cx, term, origin, class_offset, Fail::Span));
            }
            if !end_bits.is_empty() {
                interner
                    .end_ranges
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .entry(term.0)
                    .or_default()
                    .push(EndRange {
                        origin,
                        a,
                        b,
                        span,
                        bits: end_bits,
                    });
            }
            Ok(())
        }
        Some(Fail::Bare) => {
            *bare = true;
            Ok(())
        }
        Some(Fail::Open) => {
            if let Err(error) = open_check(cx, term, origin, class_offset, span) {
                interner
                    .open
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .entry(term.0)
                    .or_insert_with(|| format!("{error:#}"));
            }
            Ok(())
        }
        Some(fail) => Err(explain(cx, term, origin, class_offset, fail)),
    }
}

/// The terminal ends of the nets that close in each term (RT-ARCH-985): per term, the terminal
/// ends as (cells from the term down to the part that carries the terminal, terminal id). Each is
/// found once per part type, from the ranges [`finish_range`] recorded where the net closes; no
/// placement is listed. Call after every `Reach` is computed.
pub(super) fn closed_terminal_ends(
    cx: &BuildCx<'_>,
    interner: &Interner,
) -> Result<Vec<(TermKey, Vec<(Vec<LocalCell>, String)>)>> {
    let recorded: Vec<(u32, Vec<EndRange>)> = interner
        .end_ranges
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .map(|(term, ranges)| (*term, ranges.clone()))
        .collect();
    let mut out = Vec::new();
    for (term, ranges) in recorded {
        let term = TermKey(term);
        let mut ends: Vec<(Vec<LocalCell>, String)> = Vec::new();
        let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
        for range in ranges {
            let mut base = range.a;
            while base < range.b {
                for bit in range.bits.iter() {
                    let offset = base + bit;
                    if offset >= range.b {
                        break;
                    }
                    let items = slow_items(cx, term, range.origin, offset)?;
                    if !items.iter().any(|i| matches!(i.role, Role::Cable { .. })) {
                        continue;
                    }
                    for item in items.iter().filter(|i| i.role == Role::Leaf) {
                        let Some(outer) = &item.outer else {
                            continue;
                        };
                        let faces = cx.get::<Faces>(outer.ty)?;
                        let Some((id, row)) = faces.get(outer.pin as usize) else {
                            continue;
                        };
                        if row.fabric_port {
                            continue;
                        }
                        if seen.insert((render_chain(cx, term, &outer.chain), id.clone())) {
                            ends.push((outer.chain.clone(), id.clone()));
                        }
                    }
                }
                base += range.span.max(1);
            }
        }
        out.push((term, ends));
    }
    Ok(out)
}

/// Whether the part type is a computer or switch with port breakouts (RT-ARCH-1013).
fn device_breakouts(cx: &BuildCx<'_>, ty: TermKey) -> Result<bool> {
    let bound = cx.get::<super::parts::Bound>(ty)?;
    Ok(super::parts::bound_of(&bound).is_some_and(|b| {
        !b.specification.breakouts.is_empty()
            && matches!(
                b.specification.kind,
                ComponentKind::Computer | ComponentKind::Switch
            )
    }))
}

/// One use of a terminal of a part with port breakouts: a cable end that meets it where a net
/// closes (RT-ARCH-1013).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BreakoutUse {
    /// The cells from the closing term down to the part.
    pub cells: Vec<LocalCell>,
    /// The terminal id of the part.
    pub terminal: String,
    /// The type of the cable whose end meets it.
    pub cable: TermKey,
    /// The cable mode when the connected device terminals uniquely determine it.
    pub mode: Option<String>,
}

/// The uses of breakout terminals by the nets that close in each term (RT-ARCH-1013): found once
/// per closing type from the ranges [`finish_range`] recorded, the way
/// [`closed_terminal_ends`] finds the terminal ends; no placement is listed. Call after every
/// `Reach` is computed.
pub(super) fn closed_breakout_uses(
    cx: &BuildCx<'_>,
    interner: &Interner,
) -> Result<Vec<(TermKey, Vec<BreakoutUse>)>> {
    let recorded: Vec<(u32, Vec<EndRange>)> = interner
        .end_ranges
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .map(|(term, ranges)| (*term, ranges.clone()))
        .collect();
    let mut out = Vec::new();
    let mut modes = None;
    for (term, ranges) in recorded {
        let term = TermKey(term);
        let mut uses: Vec<BreakoutUse> = Vec::new();
        let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
        for range in ranges {
            let mut base = range.a;
            while base < range.b {
                for bit in range.bits.iter() {
                    let offset = base + bit;
                    if offset >= range.b {
                        break;
                    }
                    let items = slow_items(cx, term, range.origin, offset)?;
                    let Some(cable) = items.iter().find(|i| matches!(i.role, Role::Cable { .. }))
                    else {
                        continue;
                    };
                    for item in items.iter().filter(|i| i.role == Role::Leaf) {
                        let Some(outer) = &item.outer else {
                            continue;
                        };
                        if !device_breakouts(cx, outer.ty)? {
                            continue;
                        }
                        let faces = cx.get::<Faces>(outer.ty)?;
                        let Some((id, _)) = faces.get(outer.pin as usize) else {
                            continue;
                        };
                        if seen.insert((render_chain(cx, term, &outer.chain), id.clone())) {
                            uses.push(BreakoutUse {
                                cells: outer.chain.clone(),
                                terminal: id.clone(),
                                cable: cable.leaf.ty,
                                mode: if items.len() == 2 {
                                    super::occupancy::peer_mode(
                                        cx,
                                        term,
                                        item,
                                        &cable.leaf,
                                        &mut modes,
                                    )?
                                } else {
                                    None
                                },
                            });
                        }
                    }
                }
                base += range.span.max(1);
            }
        }
        if !uses.is_empty() {
            out.push((term, uses));
        }
    }
    Ok(out)
}

/// One lane of a harness cable that meets a part where a net closes (RT-ARCH-1013).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HarnessLane {
    /// The cells from the closing term down to the harness cable.
    pub cable: Vec<LocalCell>,
    /// The terminal of the harness type this lane is.
    pub pin: u32,
    /// The terminal the lane names as its end (the exporting device's), and the leaf behind it:
    /// the cells from the closing term, the part type and the terminal.
    pub outer: (Vec<LocalCell>, TermKey, u32),
    pub leaf: (Vec<LocalCell>, TermKey, u32),
}

/// The lanes of harness cables that meet a leaf where a net closes, by closing term (RT-ARCH-1013):
/// found once per closing type, nothing listed. Call after every `Reach` is computed.
pub(super) fn closed_harness_lanes(
    cx: &BuildCx<'_>,
    interner: &Interner,
) -> Result<Vec<(TermKey, Vec<HarnessLane>)>> {
    let recorded: Vec<(u32, Vec<EndRange>)> = interner
        .end_ranges
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .map(|(term, ranges)| (*term, ranges.clone()))
        .collect();
    let mut out = Vec::new();
    for (term, ranges) in recorded {
        let term = TermKey(term);
        let mut lanes: Vec<HarnessLane> = Vec::new();
        let mut seen: BTreeSet<(Vec<LocalCell>, u32)> = BTreeSet::new();
        for range in ranges {
            let mut base = range.a;
            while base < range.b {
                for bit in range.bits.iter() {
                    let offset = base + bit;
                    if offset >= range.b {
                        break;
                    }
                    let items = slow_items(cx, term, range.origin, offset)?;
                    let Some(cable) = items
                        .iter()
                        .find(|i| i.role == Role::Cable { harness: true })
                    else {
                        continue;
                    };
                    for item in items.iter().filter(|i| i.role == Role::Leaf) {
                        let Some(outer) = &item.outer else {
                            continue;
                        };
                        if seen.insert((cable.leaf.chain.clone(), cable.leaf.pin)) {
                            lanes.push(HarnessLane {
                                cable: cable.leaf.chain.clone(),
                                pin: cable.leaf.pin,
                                outer: (outer.chain.clone(), outer.ty, outer.pin),
                                leaf: (item.leaf.chain.clone(), item.leaf.ty, item.leaf.pin),
                            });
                        }
                    }
                }
                base += range.span.max(1);
            }
        }
        if !lanes.is_empty() {
            out.push((term, lanes));
        }
    }
    Ok(out)
}

/// The required terminals that nothing meets: the first of the first term (in block order) that has
/// one is refused with the flat words, after every cable check of the build (the flat required
/// check follows its cable loop). Call after every `Reach` is computed.
pub fn require_met(cx: &BuildCx<'_>) -> Result<()> {
    let interner = cx.get::<Runs>(super::constraints::Whole)?;
    let open = interner.open.lock().unwrap_or_else(|e| e.into_inner());
    match open.values().next() {
        Some(message) => bail!("{message}"),
        None => Ok(()),
    }
}

/// `AllFree`: per term, whether every placement sits where no part encloses it (the root chain of
/// spec-less modules, and the parts on it): the nets that close in such a module that is no part
/// itself may end on a required terminal that faces the edge of the design (top down over the
/// block types).
pub struct AllFree;

impl Fact for AllFree {
    type Key = super::constraints::Whole;
    type Value = Vec<bool>;
    const NAME: &'static str = "AllFree";

    fn compute(cx: &BuildCx<'_>, _: super::constraints::Whole) -> Result<Self::Value> {
        let ids = cx.ids();
        let mut out: Vec<Option<bool>> = vec![None; ids.len()];
        out[ids.root().0 as usize] = Some(true);
        let mut order: Vec<_> = ids.keys().collect();
        order.sort_by_key(|term| std::cmp::Reverse(ids.block(*term).height));
        for term in order {
            let free = cx.kind(term)?.is_none() && out[term.0 as usize].unwrap_or(false);
            for index in 0..ids.block(term).cells.len() {
                let child = ids.child(term, LocalCell(index as u32)).0 as usize;
                out[child] = Some(out[child].map_or(free, |before| before && free));
            }
        }
        Ok(out.into_iter().map(|free| free.unwrap_or(false)).collect())
    }
}

/// The cells and terminal a terminal of a part type ends at, following its exports.
fn canonical_chain(cx: &BuildCx<'_>, term: TermKey, pin: u32) -> Result<(Vec<LocalCell>, u32)> {
    let (mut at, mut pin, mut chain) = (term, pin, Vec::new());
    for _ in 0..256 {
        let exports = cx.exports(at)?;
        match exports.get(&pin) {
            Some((below, target)) => {
                for cell in below {
                    at = cx.child(at, *cell);
                    chain.push(*cell);
                }
                pin = target.0;
            }
            None => return Ok((chain, pin)),
        }
    }
    bail!("cyclic physical export")
}

/// Whether a required leaf faces the edge of the design (the flat `boundary_terminals`): the
/// first part on the chain from the closing term, which no part encloses, is of an internal kind
/// and one of its terminals ends at the leaf.
fn on_boundary(cx: &BuildCx<'_>, term: TermKey, leaf: &Part) -> Result<bool> {
    let all_free = cx.get::<AllFree>(super::constraints::Whole)?;
    // The nets that close inside a part have that part above them.
    if !all_free[term.0 as usize] || cx.kind(term)?.is_some() {
        return Ok(false);
    }
    let terms = super::wiring::terms_along(cx, term, &leaf.chain);
    let Some(depth) = terms[1..]
        .iter()
        .position(|t| cx.kind(*t).ok().flatten().is_some())
    else {
        return Ok(false);
    };
    let part = terms[depth + 1];
    if !cx
        .kind(part)?
        .is_some_and(|kind| crate::verilog_internal::kind(kind, false).is_some())
    {
        return Ok(false);
    }
    let rest = &leaf.chain[depth + 1..];
    let count = match cx.get::<TermModes>(part)?.as_ref() {
        Some(modes) => modes.required.len(),
        None => 0,
    };
    for pin in 0..count as u32 {
        let (chain, end) = canonical_chain(cx, part, pin)?;
        if end == leaf.pin && chain == rest {
            return Ok(true);
        }
    }
    Ok(false)
}

/// A verdict that a required terminal is unmet on a net of `a..a+span` of the term: refused with
/// the flat words unless the terminal faces the edge of the design. The first net in the flat
/// order is not known here: the least offset names the first terminal of the range.
fn open_check(cx: &BuildCx<'_>, term: TermKey, origin: Origin, a: u64, span: u64) -> Result<()> {
    for offset in a..a + span {
        let items = slow_items(cx, term, origin, offset)?;
        if items
            .iter()
            .any(|i| matches!(i.role, Role::Cable { .. } | Role::Link))
        {
            continue;
        }
        for item in items
            .iter()
            .filter(|i| i.role == Role::Leaf && i.open_required)
        {
            if on_boundary(cx, term, &item.leaf)? {
                continue;
            }
            let id = cx.terminal_id(item.leaf.ty, super::internal::LocalPin(item.leaf.pin))?;
            // The flat words name the path from the top: the first placement of the term, then
            // the leaf below it.
            let below = render_chain(cx, term, &item.leaf.chain);
            let first = super::placement_runs::first_placement(cx, term)
                .map(|chain| super::constraints::render_chain(cx.ids(), &chain));
            let owner = match first {
                Some(placement) if !placement.is_empty() => format!("{placement}/{below}"),
                _ => below,
            };
            bail!("{}", crate::verilog::required_endpoint_message(&owner, &id));
        }
    }
    Ok(())
}

/// What the checks of one term remember across its pieces.
#[derive(Default)]
struct Closing {
    /// The first bare device-interface net: reported after the cable errors, as in the flat order.
    bare: Option<String>,
    /// The face each cable end mates: (cable cells, end) to (part cells, face).
    faces: HashMap<(Vec<LocalCell>, usize), (Vec<LocalCell>, String)>,
    /// The modes of each cable (by its cells) that every terminal it mates so far admits.
    modes: HashMap<Vec<LocalCell>, CableModes>,
    types: HashMap<TermKey, Option<Arc<super::routes::CableTypeRow>>>,
    faces_of: HashMap<TermKey, Arc<Vec<(String, super::routes::FaceRow)>>>,
    term_modes: HashMap<TermKey, Option<Arc<TermModesOf>>>,
}

struct CableModes {
    compatible: BTreeSet<ModeKey>,
}

impl Closing {
    /// The checks of the nets of one piece, which close in `term`.
    fn check(&mut self, cx: &BuildCx<'_>, term: TermKey, piece: &Piece) -> Result<()> {
        let leaves = piece.items.iter().filter(|i| i.role == Role::Leaf).count();
        let cables: Vec<&Item> = piece
            .items
            .iter()
            .filter(|i| matches!(i.role, Role::Cable { .. }))
            .collect();
        if cables.is_empty() {
            if leaves >= 2 && self.bare.is_none() {
                self.bare = Some(String::new());
            }
            return Ok(());
        }
        let len = piece.hi - piece.lo;
        for item in cables {
            let Role::Cable { harness } = item.role else {
                continue;
            };
            let cable_of =
                || super::wiring::from_root(cx, term, render_chain(cx, term, &item.leaf.chain));
            // The ends a cable's own terminals do not see: every terminal of the cable itself.
            let own = |o: &Item| {
                matches!(o.role, Role::Cable { .. })
                    && o.leaf.ty == item.leaf.ty
                    && o.leaf.chain == item.leaf.chain
            };
            let others: Vec<&Item> = piece
                .items
                .iter()
                .filter(|o| !own(o) && o.role != Role::Link)
                .collect();
            let mates = piece.items.iter().filter(|o| own(o)).count();
            let wanted_one = !harness;
            let n = others.len();
            let terminal = |part: &Part, k: u64, step: bool| -> Result<String> {
                cx.terminal_id(
                    part.ty,
                    super::internal::LocalPin(part.pin + if step { k as u32 } else { 0 }),
                )
            };
            for k in 0..if item.step { len } else { 1 } {
                if (wanted_one && n != 1) || (!wanted_one && n > 1) {
                    let id = terminal(&item.leaf, k, item.step)?;
                    let cable = cable_of();
                    let subject = if harness {
                        format!("cable harness {cable}/{}", escape(&id))
                    } else {
                        format!("cable {cable}/{id}")
                    };
                    let mut message = crate::verilog::endpoint_count_message(
                        &subject,
                        if harness { "at most" } else { "exactly" },
                        n,
                    );
                    if !harness && n > 1 {
                        message += &shared_suffix(cx, term, &others, k)?;
                    }
                    bail!("{message}");
                }
                let [peer] = others.as_slice() else {
                    continue;
                };
                // A peer that is another cable, or a leaf no device exports, is no port.
                let outer = match (&peer.role, &peer.outer) {
                    (Role::Leaf, Some(outer)) => outer,
                    _ => {
                        let owner = super::wiring::from_root(
                            cx,
                            term,
                            render_chain(cx, term, &peer.leaf.chain),
                        );
                        bail!(
                            "{}",
                            crate::verilog::no_external_port_message(&cable_of(), &owner, harness)
                        );
                    }
                };
                // Two ends of one cable on the net of one terminal mate it twice.
                if mates > 1 {
                    let owner = super::wiring::from_root(
                        cx,
                        term,
                        render_chain(cx, term, &peer.leaf.chain),
                    );
                    let id = terminal(&peer.leaf, k, peer.step)?;
                    bail!("{}", crate::verilog::duplicate_port_message(&owner, &id));
                }
                self.admit(cx, item, k, peer)?;
                if harness {
                    continue;
                }
                self.face(cx, term, item, k, outer, peer, &cable_of)?;
            }
        }
        Ok(())
    }

    fn modes_of(&mut self, cx: &BuildCx<'_>, ty: TermKey) -> Result<Option<Arc<TermModesOf>>> {
        if let Some(m) = self.term_modes.get(&ty) {
            return Ok(m.clone());
        }
        let m = cx.get::<TermModes>(ty)?.as_ref().clone();
        self.term_modes.insert(ty, m.clone());
        Ok(m)
    }

    /// Keep the modes of the cable that both the terminal of the cable and the leaf it mates admit.
    fn admit(&mut self, cx: &BuildCx<'_>, cable: &Item, k: u64, peer: &Item) -> Result<()> {
        let own = self.modes_of(cx, cable.leaf.ty)?;
        let theirs = self.modes_of(cx, peer.leaf.ty)?;
        let (Some(own), Some(theirs)) = (own, theirs) else {
            return Ok(());
        };
        let entry = self
            .modes
            .entry(cable.leaf.chain.clone())
            .or_insert_with(|| CableModes {
                compatible: own.all.clone(),
            });
        let mine = own.per_pin.get((cable.leaf.pin + k as u32) as usize);
        let at = peer.leaf.pin + if peer.step { k as u32 } else { 0 };
        let there = theirs.per_pin.get(at as usize);
        let (Some(mine), Some(there)) = (mine, there) else {
            return Ok(());
        };
        entry.compatible.retain(|mode| {
            mode_is_admitted(mode, mine, own.transparent)
                && mode_is_admitted(mode, there, theirs.transparent)
                && peer
                    .limits
                    .iter()
                    .all(|allowed| mode_is_admitted(mode, allowed, theirs.transparent))
        });
        Ok(())
    }

    /// Lane `l` of a cable end mates lane `l` of one whole face, and an end spans one face.
    #[allow(clippy::too_many_arguments)]
    fn face(
        &mut self,
        cx: &BuildCx<'_>,
        term: TermKey,
        cable: &Item,
        k: u64,
        outer: &Part,
        peer: &Item,
        path: &dyn Fn() -> String,
    ) -> Result<()> {
        let ty = match self.types.get(&cable.leaf.ty) {
            Some(ty) => ty.clone(),
            None => {
                let ty = cx.get::<CableTypes>(cable.leaf.ty)?.as_ref().clone();
                self.types.insert(cable.leaf.ty, ty.clone());
                ty
            }
        };
        let Some(ty) = ty else {
            return Ok(());
        };
        let pin = cable.leaf.pin + k as u32;
        let Some((end, lane)) = ty
            .ends
            .iter()
            .enumerate()
            .find_map(|(e, end)| end.pins.iter().position(|p| *p == pin).map(|l| (e, l)))
        else {
            return Ok(());
        };
        let lanes = ty.ends[end].pins.len();
        let faces = match self.faces_of.get(&outer.ty) {
            Some(f) => Arc::clone(f),
            None => {
                let f = cx.get::<Faces>(outer.ty)?;
                self.faces_of.insert(outer.ty, Arc::clone(&f));
                f
            }
        };
        let at = outer.pin + if peer.step { k as u32 } else { 0 };
        let Some((terminal, row)) = faces.get(at as usize) else {
            return Ok(());
        };
        let owner = || super::wiring::from_root(cx, term, render_chain(cx, term, &outer.chain));
        let face = match &row.face {
            Some(id) => {
                if row.lanes != Some(lanes as u32) || row.lane != Some(lane as u32) {
                    bail!(
                        "{}",
                        crate::verilog_cable_rows::lane_face_message(
                            &path(),
                            lane,
                            &owner(),
                            terminal
                        )
                    );
                }
                id.clone()
            }
            None => {
                if lanes != 1 {
                    bail!(
                        "{}",
                        crate::verilog_cable_rows::whole_face_message(&path(), &owner(), terminal)
                    );
                }
                terminal.clone()
            }
        };
        let seen = self
            .faces
            .entry((cable.leaf.chain.clone(), end))
            .or_insert_with(|| (outer.chain.clone(), face.clone()));
        if *seen != (outer.chain.clone(), face) {
            bail!(
                "{}",
                crate::verilog_cable_rows::spans_faces_message(&path())
            );
        }
        Ok(())
    }
}

/// What a cable end with several endpoints adds to its error: every other end on the net, and the
/// remedy when the shared port is a device's only port.
fn shared_suffix(cx: &BuildCx<'_>, term: TermKey, others: &[&Item], k: u64) -> Result<String> {
    let mut ends = Vec::new();
    let mut single = None;
    for other in others {
        let part = match (&other.role, &other.outer) {
            (Role::Leaf, Some(outer)) => outer,
            _ => &other.leaf,
        };
        let shifted = if other.step { k as u32 } else { 0 };
        let id = cx.terminal_id(part.ty, super::internal::LocalPin(part.pin + shifted))?;
        let owner = super::wiring::from_root(cx, term, render_chain(cx, term, &part.chain));
        match (&other.role, &other.outer) {
            (Role::Leaf, Some(_)) => {
                ends.push(format!("{owner}/{}", escape(&id)));
                if single.is_none()
                    && cx
                        .kind(part.ty)?
                        .is_some_and(|device_kind| device_kind.is_device())
                {
                    let faces = cx.get::<Faces>(part.ty)?;
                    if faces.iter().filter(|(_, f)| f.fabric_port).count() == 1 {
                        single = Some(owner.clone());
                    }
                }
            }
            _ => ends.push(format!("{owner}/{id}")),
        }
    }
    Ok(crate::verilog::shared_port_suffix(&ends, single.as_deref()))
}
