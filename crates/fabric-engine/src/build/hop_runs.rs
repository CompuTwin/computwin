//! `HopRuns` (RT-ARCH-814 step 4b.6-1c): the run-level path fold with the identity of the device
//! each end belongs to.
//!
//! [`super::paths::Paths`] closes links per block type and counts them under an interned link, but
//! it keeps no instance identity: a closed trunk lane says "leaf port to spine port, these steps"
//! and not which leaf or which spine. The hop and latency folds need the graph of the hubs. This
//! fact is the sibling of `Paths` (the same sweep, interner and memo code) that also carries, for
//! every exposed run, an affine locator of the device placement behind each bit, and closes links
//! into hub pairs and terminal chains.
//!
//! **Sites.** A device (a switch or a computer) is a *site*. [`Sites`] numbers the sites of a term
//! densely: the sites of a cell are the sites of its type, and the cells of a term are taken in
//! the natural order of their names (`halls[2]` before `halls[10]`), so that a bus of cells has
//! consecutive sites. The numbering is an identity only; every tie between two vertices is broken
//! by the flat order keys (`flat_order`), never by it. A site is a *hub* when its device has a
//! crossbar of three or more ports ([`Shapes`]).
//!
//! **Locators.** Bit `i` of a run is behind the site `base + adv * ((i + phase) / period) +
//! pat[(i + phase) % period]` ([`Loc`]). A cell lifts the locator of the run it exposes by its
//! own offset, a clip rephases it, and two runs join only when the second continues the first.
//! Nothing is stored per lane unless a list of sites has no such shape (counted in the stats).
//!
//! **Closing.** Where `Paths` counts a closed link, this fact walks the lanes of the closing
//! sub-range with arithmetic only and emits, relative to the term:
//! - a [`LocalClass`]: both ends are hubs, the lanes between one pair of sites under one interned
//!   link (the pair ordered by site, the link read from the lower one);
//! - a [`TermGroup`]: one end is a hub (the anchor) and the other a device with no crossbar (a
//!   terminal): the terminals under one anchor and link, as runs of consecutive sites.
//!
//! A device that is not a plain switch (a modelled device, an NVLink envelope, a crossbar of two
//! ports) or an end that is no device makes the term `unsupported`; the skeleton is then not
//! built for the design.
use super::constraints::Whole;
use super::flat_order::FlatVertexKey;
use super::ids::LocalCell;
use super::internal::{End, LocalNet, LocalPin};
use super::paths::sweep::{net_segments, walk_chain, Edge};
use super::paths::{reversed, PKind, PathSigs, PathTable, StepSig};
use super::wiring::{is_end, Structure, WireSource};
use super::{BuildCx, Fact};
use anyhow::{bail, Result};
use fabric_model::normalized::TermKey;
use fabric_verilog::specification::ComponentKind;
use rayon::slice::ParallelSliceMut;
use std::collections::HashMap;
use std::sync::Arc;

mod packed;
mod regions;
pub use packed::ClassRuns;
use packed::PartPool;

// ---------------------------------------------------------------------------------------------
// Shapes and sites

/// What a block type is as an end of a path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shape {
    /// Not a device: no site.
    NotDevice,
    /// Keep the physical device as the endpoint of a cable path. Pair counts
    /// use this shape for every device and do not project forwarding.
    Device,
    /// A forwarding hub.
    Hub,
    /// A device with no crossbar: its ports are vertices of degree one in the hop graph (a
    /// terminal when a domain names it).
    Terminal,
    /// A device the skeleton does not model; the reason.
    Unsupported(String),
}

/// The shape of a device from what its specification states. With an internal topology view a
/// computer with NVLink ports is an envelope (it has no crossbar, and its NIC ports are plain
/// vertices); without one it has a crossbar over all its ports, but production refuses such a
/// design before any bound (an NVLink terminal needs a chip that owns it, which needs the
/// topology), so `Err` is unreachable from a design that builds. A switch has a crossbar over its
/// ports from two (a hub of two ports is a hub like another); an NVSwitch is an envelope and its
/// ports are plain vertices.
pub fn shape_of(
    kind: ComponentKind,
    ports: u32,
    nvlink_ports: u32,
    nvswitch: bool,
    view: bool,
) -> std::result::Result<Shape, &'static str> {
    if nvswitch {
        // An envelope: its ports are plain vertices and its chips form an island that no NIC
        // domain reaches (a member of a domain behind one is caught where the groups are counted).
        return Ok(Shape::Terminal);
    }
    if kind == ComponentKind::Computer {
        return if nvlink_ports > 0 && !view {
            Err("a computer with NVLink ports has a crossbar over all its ports")
        } else {
            Ok(Shape::Terminal)
        };
    }
    match ports {
        n if n >= 2 => Ok(Shape::Hub),
        _ => Ok(Shape::Terminal),
    }
}

/// `Shapes` (key `Whole`): the shape of every block type, and whether the design has an internal
/// topology (which changes the devices that are envelopes).
pub struct Shapes;

impl Fact for Shapes {
    type Key = Whole;
    type Value = Vec<Shape>;
    const NAME: &'static str = "Shapes";

    fn compute(cx: &BuildCx<'_>, _: Whole) -> Result<Vec<Shape>> {
        let order = cx.get::<FlatVertexKey>(Whole)?;
        // Whether the design has an internal topology view: any block type's universe has one.
        let view = super::internal::has_topology_view(cx)?;
        let mut out = Vec::with_capacity(cx.ids().len());
        for term in cx.ids().keys() {
            let Some(kind) = cx.kind(term)?.filter(|k| k.is_device()) else {
                out.push(Shape::NotDevice);
                continue;
            };
            let Some(info) = order.device(term) else {
                // A device with no ports is the end of no path: it adds nothing to a bound.
                out.push(Shape::Terminal);
                continue;
            };
            let shape = shape_of(kind, info.ports, info.nvlink_ports, info.nvswitch, view)
                .unwrap_or_else(|why| {
                    Shape::Unsupported(format!("{}: {why}", cx.ids().name(term)))
                });
            out.push(shape);
        }
        Ok(out)
    }
}

/// The natural order of two cell names: digit runs compare as numbers.
fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i].is_ascii_digit() && b[j].is_ascii_digit() {
            let (si, sj) = (i, j);
            while i < a.len() && a[i].is_ascii_digit() {
                i += 1;
            }
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            let (x, y) = (
                std::str::from_utf8(&a[si..i])
                    .unwrap_or("")
                    .trim_start_matches('0'),
                std::str::from_utf8(&b[sj..j])
                    .unwrap_or("")
                    .trim_start_matches('0'),
            );
            let ord = x.len().cmp(&y.len()).then_with(|| x.cmp(y));
            if ord != std::cmp::Ordering::Equal {
                return ord;
            }
        } else {
            if a[i] != b[j] {
                return a[i].cmp(&b[j]);
            }
            i += 1;
            j += 1;
        }
    }
    (a.len() - i).cmp(&(b.len() - j))
}

/// The sites of a block type: its count, and where each cell's sites start.
#[derive(Debug, Default)]
pub struct SitesOf {
    pub count: u64,
    /// Per cell, the first site of the cell (cells in the natural order of their names).
    pub offset: Vec<u64>,
    /// `(first site, cell)` of the cells that hold sites, by first site.
    pub order: Vec<(u64, u32)>,
}

/// The link id of the chain an internal link makes between two chips of a composite switch: it has
/// no cable type to read.
pub const INTERNAL_LINK: u32 = u32::MAX;

/// The hop length of the chain between two chips joined by an internal link: chip hub, chip link
/// terminal, link terminal a, link terminal b, chip link terminal, chip hub (RT-ARCH-1003).
pub const INTERNAL_LINK_HOPS: u32 = 6;

/// A switch whose chips forward (RT-ARCH-1003): a switch with two or more network ASICs bound to
/// its ports. Each chip is a hub (a site of the device); a port of the switch is a port of its
/// chip; an internal link between two chips is one chain between their hubs.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Composite {
    /// The chip ids, which are the sites of the device in this order.
    pub chips: Vec<String>,
    /// The site of the chip each exported terminal of the switch is bound to, by terminal id.
    pub port_site: HashMap<String, u32>,
    /// The internal link joining each exported terminal to its chip, relative to the switch.
    pub(super) port_links: HashMap<String, String>,
    /// The two attachment identities for each internal chip link, relative to the switch.
    pub(super) link_attachments: HashMap<(u32, u32), Vec<String>>,
    /// The graph vertices contributed by each chip and its assigned chip links.
    pub(super) site_vertices: Vec<u64>,
    /// The chip pairs joined by an internal link, `lo <= hi`.
    pub links: Vec<(u32, u32)>,
}

impl Composite {
    pub(super) fn chip_site(&self, switch: &str, port: &str) -> Result<u32> {
        self.port_site.get(port).copied().ok_or_else(|| {
            anyhow::anyhow!("port {port} of the composite switch {switch} is bound to no chip")
        })
    }
}

fn unmark(path: &str) -> &str {
    path.trim_start_matches('\u{1}').trim_start_matches('/')
}

/// The chips of a device term, from the internal topology it owns; `None` when it is not a
/// composite switch (fewer than two forwarding chips).
pub fn composite_of(cx: &BuildCx<'_>, term: TermKey) -> Result<Option<Arc<Composite>>> {
    Ok((*cx.get::<CompositeOf>(term)?).clone())
}

/// `CompositeOf` (key: block type).
pub struct CompositeOf;

impl Fact for CompositeOf {
    type Key = TermKey;
    type Value = Option<Arc<Composite>>;
    const NAME: &'static str = "CompositeOf";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<Option<Arc<Composite>>> {
        if cx.kind(term)? != Some(ComponentKind::Switch) {
            return Ok(None);
        }
        use fabric_model::internal_topology::ComponentKind as PhysicalKind;
        let held = cx.get::<super::internal::TermPhysicalTopology>(term)?;
        let Some(owned) = held.as_ref() else {
            return Ok(None);
        };
        let instance = owned.instance();
        // The rule of `FabricDef::composite_switches` (RT-ARCH-1003): two or more forwarding network
        // ASICs, an NVLink chip aside (an NVLink switch's chips forward inside its device: its
        // ports are plain vertices and the device is one site), and one of them bound to a port of
        // the owner.
        if !instance.has_composite_chips() {
            return Ok(None);
        }
        let chips: Vec<String> = instance
            .switch_chips()
            .into_iter()
            .map(str::to_owned)
            .collect();
        let site_of = |component: &str| chips.iter().position(|c| c == component).map(|i| i as u32);
        let mut out = Composite {
            chips: chips.clone(),
            ..Default::default()
        };
        for binding in &instance.bindings {
            let chip = &binding.endpoint.component;
            if let Some(site) = site_of(chip) {
                let port = unmark(&binding.fabric_port_path).to_owned();
                out.port_site.insert(port.clone(), site);
                if let Some(chip_port) = binding.endpoint.port.as_deref() {
                    let chip_port = fabric_model::identifier_escape::escape(chip_port);
                    out.port_links
                        .insert(port, format!("{chip}/net/{chip_port}"));
                }
            }
        }
        // The chip links and their vertices belong to both ends' connected component.
        // Count each once, as part of the lower numbered chip.
        let mut conductor_sites = HashMap::new();
        // An internal link: a component of kind `internal_link` attached to two chips.
        for link in instance
            .topology
            .components
            .iter()
            .filter(|row| row.kind == PhysicalKind::InternalLink)
        {
            let id = link.id.as_str();
            let mut ends = Vec::new();
            for row in &instance.topology.links {
                for (mine, theirs) in [(&row.from, &row.to), (&row.to, &row.from)] {
                    if mine.component == id {
                        if let Some(site) = site_of(&theirs.component) {
                            ends.push((site, row.id.as_str()));
                        }
                    }
                }
            }
            if let [(a, a_attachment), (b, b_attachment)] = ends[..] {
                let pair = (a.min(b), a.max(b));
                out.links.push(pair);
                conductor_sites.insert(id, pair.0);
                out.link_attachments
                    .entry(pair)
                    .or_default()
                    .extend([a_attachment.to_owned(), b_attachment.to_owned()]);
            } else {
                bail!(
                    "the internal link {id} of the composite switch {} joins {} chips, not two",
                    cx.ids().name(term),
                    ends.len()
                );
            }
        }
        out.links.sort_unstable();
        use crate::term_graph::internal::{instance_vertices, step_named};
        out.site_vertices.resize(chips.len(), 0);
        for site in out.port_site.values() {
            out.site_vertices[*site as usize] += 1;
        }
        let ids = cx.ids();
        let owner = unmark(&instance.owner_path);
        let is_device_port = |component: &fabric_model::internal_topology::TopologyComponent,
                              port: &str,
                              _path: &str|
         -> bool {
            let comp_path = fabric_model::internal_graph::component_path(owner, &component.id);
            let mut cur = term;
            let mut rest = comp_path.as_str();
            while !rest.is_empty() {
                let names: Vec<String> = (0..ids.block(cur).cells.len())
                    .map(|i| ids.paths(cur).render(LocalCell(i as u32)))
                    .collect();
                let Some((cell, next_rest)) = step_named(&names, rest) else {
                    return false;
                };
                cur = ids.child(cur, LocalCell(cell as u32));
                rest = next_rest;
            }
            let Ok(faces) = cx.get::<super::routes::Faces>(cur) else {
                return false;
            };
            faces
                .iter()
                .filter(|(id, _)| super::domains::terminal_id_matches(port, id))
                .any(|(_, face)| face.fabric_port)
        };
        for vertex in instance_vertices(instance, &is_device_port)? {
            if let Some(site) = site_of(&vertex.component)
                .or_else(|| conductor_sites.get(vertex.component.as_str()).copied())
            {
                out.site_vertices[site as usize] += 1;
            }
        }
        Ok(Some(Arc::new(out)))
    }
}

/// `Sites` (key: block type).
pub struct Sites;

impl Fact for Sites {
    type Key = TermKey;
    type Value = SitesOf;
    const NAME: &'static str = "Sites";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<SitesOf> {
        if cx
            .kind(term)?
            .is_some_and(|device_kind| device_kind.is_device())
        {
            // A composite switch has a site for each chip.
            let count = composite_of(cx, term)?.map_or(1, |c| c.chips.len() as u64);
            return Ok(SitesOf {
                count,
                ..Default::default()
            });
        }
        SitesOf::of_children(cx, term, |child| Ok(cx.get::<Sites>(child)?.count))
    }
}

impl SitesOf {
    pub(super) fn of_children(
        source: &dyn Structure,
        term: TermKey,
        child_sites: impl Fn(TermKey) -> Result<u64>,
    ) -> Result<Self> {
        let cells = source.cell_count(term);
        let mut names: Vec<(String, u32)> = (0..cells)
            .map(|c| (source.render_cell(term, LocalCell(c as u32)), c as u32))
            .collect();
        names.sort_by(|x, y| natural_cmp(&x.0, &y.0).then(x.1.cmp(&y.1)));
        let mut offset = vec![0u64; cells];
        let mut order = Vec::new();
        let mut at = 0u64;
        for (_, c) in &names {
            let child = source.child(term, LocalCell(*c));
            let n = child_sites(child)?;
            offset[*c as usize] = at;
            if n > 0 {
                order.push((at, *c));
            }
            at = at
                .checked_add(n)
                .ok_or_else(|| anyhow::anyhow!("device site count overflow"))?;
        }
        Ok(SitesOf {
            count: at,
            offset,
            order,
        })
    }
}

/// The chain of cells from `term` to the site numbered `site` (relative to `term`), the cells'
/// terms included: `(term, cell)` pairs, ending at the device.
pub fn decode(cx: &BuildCx<'_>, term: TermKey, site: u64) -> Result<Vec<(TermKey, LocalCell)>> {
    Ok(decode_site(cx, term, site)?.0)
}

/// The device at a site, with the site's offset within that device.
pub(super) fn decode_site(
    cx: &BuildCx<'_>,
    term: TermKey,
    mut site: u64,
) -> Result<(Vec<(TermKey, LocalCell)>, u64)> {
    let mut chain = Vec::new();
    let mut at = term;
    loop {
        let sites = cx.get::<Sites>(at)?;
        if sites.order.is_empty() {
            return Ok((chain, site));
        }
        let i = sites.order.partition_point(|(first, _)| *first <= site);
        let (first, cell) = sites.order[i - 1];
        chain.push((at, LocalCell(cell)));
        site -= first;
        at = cx.ids().child(at, LocalCell(cell));
    }
}

// ---------------------------------------------------------------------------------------------
// Locators

/// Where the bits of a run are: bit `i` is behind the site `base + adv * ((i + phase) / period) +
/// pat[(i + phase) % period]`. `pat` is an interned pattern of offsets within one group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Loc {
    pub base: u64,
    pub adv: u64,
    pub period: u32,
    pub phase: u32,
    pub pat: u32,
}

impl Loc {
    /// One site behind every bit.
    pub fn single(table: &PathTable, base: u64) -> Self {
        Self {
            base,
            adv: 0,
            period: 1,
            phase: 0,
            pat: table.pat(&[0]),
        }
    }

    /// The locator of the run that starts `by` bits in.
    pub fn advance(self, by: u64) -> Self {
        let p = u64::from(self.period);
        let at = u64::from(self.phase) + by;
        Self {
            base: self.base + self.adv * (at / p),
            phase: (at % p) as u32,
            ..self
        }
    }

    /// Whether a run of `len` bits with this locator is continued by a run with locator `next`
    /// (the condition for joining the two into one run).
    pub fn continues(self, len: u64, next: Loc) -> bool {
        self.advance(len) == next
    }

    /// The locator seen from the term above: the cell's sites start at `offset`.
    pub fn lift(self, offset: u64) -> Self {
        Self {
            base: self.base + offset,
            ..self
        }
    }

    /// The site behind the first bit.
    pub fn first(&self, table: &PathTable) -> u64 {
        self.base + u64::from(table.pat_of(self.pat)[self.phase as usize])
    }

    /// The locator of the sites `sites` (one per bit): the smallest period, else the whole list.
    pub fn fit(table: &PathTable, sites: &[u64], irregular: &mut u64) -> Self {
        let n = sites.len();
        let base = sites.iter().copied().min().unwrap_or(0);
        for q in 1..=n / 2 {
            let adv = sites[q].wrapping_sub(sites[0]);
            if sites[q] >= sites[0]
                && (0..n - q).all(|i| sites[i + q].wrapping_sub(sites[i]) == adv)
            {
                let base = sites[..q].iter().copied().min().unwrap_or(0);
                let pat: Vec<u32> = sites[..q].iter().map(|s| (*s - base) as u32).collect();
                return Self {
                    base,
                    adv,
                    period: q as u32,
                    phase: 0,
                    pat: table.pat(&pat),
                };
            }
        }
        if n > 1 {
            *irregular += 1;
        }
        let pat: Vec<u32> = sites.iter().map(|s| (*s - base) as u32).collect();
        Self {
            base,
            adv: 0,
            period: n.max(1) as u32,
            phase: 0,
            pat: table.pat(&pat),
        }
    }
}

/// The sites of the bits of a run in order, one at a time.
pub struct LocIter {
    base: u64,
    adv: u64,
    group: u64,
    at: usize,
    pat: Arc<[u32]>,
}

impl LocIter {
    pub fn new(table: &PathTable, loc: Loc) -> Self {
        Self {
            base: loc.base,
            adv: loc.adv,
            group: 0,
            at: loc.phase as usize,
            pat: table.pat_of(loc.pat),
        }
    }
}

impl Iterator for LocIter {
    type Item = u64;
    fn next(&mut self) -> Option<u64> {
        let site = self.base + self.adv * self.group + u64::from(self.pat[self.at]);
        self.at += 1;
        if self.at == self.pat.len() {
            self.at = 0;
            self.group += 1;
        }
        Some(site)
    }
}

// ---------------------------------------------------------------------------------------------
// The value

/// A range of exposed net bits with a device end behind each and the site of that device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HopRun {
    pub lo: u64,
    pub hi: u64,
    pub kind: PKind,
    /// Of a `Half` run: the sites behind its bits. A bridge has none.
    pub loc: Loc,
}

/// The lanes between two hubs of a term under one interned link: `lo <= hi` are sites relative to
/// the term, the link is read from the end at `lo`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct LocalClass {
    pub lo: u32,
    pub hi: u32,
    pub link: u32,
    pub lanes: u64,
}

/// One stretch of a term's classes in run form: a bundle of classes at one pair of hubs `(lo,
/// hi)` (the links `link + offsets[i]`, each with `lanes` lanes), repeated along `dims`, innermost
/// dimension first. Element `(k_0, k_1, ..)` with `k_i < count_i` is the bundle at
/// `(lo + sum k_i * stride_lo_i, hi + sum k_i * stride_hi_i)` with every link moved by
/// `sum k_i * stride_link_i`; a stride is signed (a ring's closing link steps its high end back).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunPart {
    pub lo: u32,
    pub hi: u32,
    /// The least link of the bundle at the first pair.
    pub link: u32,
    pub lanes: u64,
    /// The links of the bundle at one pair, relative to `link`, ascending; `[0]` for one class.
    pub offsets: Vec<u32>,
    /// `(stride_lo, stride_hi, stride_link, count)`, innermost first; empty for one bundle.
    pub dims: Vec<(i64, i64, i64, u64)>,
}

/// A step of a repeat or of a dimension: `(stride_lo, stride_hi, stride_link)`.
type Step = (i64, i64, i64);
type Dimension = (i64, i64, i64, u64);

#[derive(Clone, Copy)]
struct PartView<'a> {
    origin: (u32, u32, u32),
    lanes: u64,
    offsets: &'a [u32],
    dims: &'a [Dimension],
}

impl<'a> PartView<'a> {
    fn same_shape(self, other: PartView<'_>) -> bool {
        self.lanes == other.lanes && self.offsets == other.offsets && self.dims == other.dims
    }

    fn step_to(self, other: PartView<'_>) -> Step {
        (
            i64::from(other.origin.0) - i64::from(self.origin.0),
            i64::from(other.origin.1) - i64::from(self.origin.1),
            i64::from(other.origin.2) - i64::from(self.origin.2),
        )
    }

    fn expand(self, shift: Step) -> impl Iterator<Item = LocalClass> + 'a {
        let pairs = if self.offsets.is_empty() {
            0
        } else {
            self.dims.iter().map(|d| d.3).product::<u64>()
        };
        (0..pairs).flat_map(move |mut pair| {
            let (mut lo, mut hi, mut link) = (
                i64::from(self.origin.0) + shift.0,
                i64::from(self.origin.1) + shift.1,
                i64::from(self.origin.2) + shift.2,
            );
            for (sl, sh, sk, count) in self.dims {
                let k = (pair % count) as i64;
                pair /= count;
                lo += k * sl;
                hi += k * sh;
                link += k * sk;
            }
            self.offsets.iter().map(move |&offset| LocalClass {
                lo: lo as u32,
                hi: hi as u32,
                link: (link + i64::from(offset)) as u32,
                lanes: self.lanes,
            })
        })
    }
}

impl RunPart {
    pub fn single(c: LocalClass) -> Self {
        Self {
            lo: c.lo,
            hi: c.hi,
            link: c.link,
            lanes: c.lanes,
            offsets: vec![0],
            dims: Vec::new(),
        }
    }

    /// The number of bundles the part stands for.
    pub fn pairs(&self) -> u64 {
        self.dims.iter().map(|d| d.3).product()
    }

    /// The number of classes the part stands for.
    pub fn len(&self) -> u64 {
        self.pairs() * self.offsets.len() as u64
    }

    pub fn is_empty(&self) -> bool {
        false
    }

    /// The classes of the part moved by `shift`, in order.
    fn expand_shifted(&self, shift: Step) -> impl Iterator<Item = LocalClass> + '_ {
        self.view().expand(shift)
    }

    fn view(&self) -> PartView<'_> {
        PartView {
            origin: (self.lo, self.hi, self.link),
            lanes: self.lanes,
            offsets: &self.offsets,
            dims: &self.dims,
        }
    }

    /// Whether `other` is this part with another origin and the same shape.
    fn same_shape(&self, other: &RunPart) -> bool {
        self.view().same_shape(other.view())
    }

    fn step_to(&self, other: &RunPart) -> Step {
        self.view().step_to(other.view())
    }
}

trait CoalescingPart {
    type Shapes;

    fn part<'a>(&'a self, shapes: &'a Self::Shapes) -> PartView<'a>;
    fn shapes_equal(&self, other: &Self, shapes: &Self::Shapes) -> bool {
        self.part(shapes).same_shape(other.part(shapes))
    }
    fn push_dimension(&mut self, dimension: Dimension, shapes: &mut Self::Shapes);
    fn into_part(self, shapes: &Self::Shapes) -> RunPart;
}

impl CoalescingPart for RunPart {
    type Shapes = ();

    fn part<'a>(&'a self, _: &'a ()) -> PartView<'a> {
        self.view()
    }

    fn push_dimension(&mut self, dimension: Dimension, _: &mut ()) {
        self.dims.push(dimension);
    }

    fn into_part(self, _: &()) -> RunPart {
        self
    }
}

/// The classes of a term in run form (RT-ARCH-1007): `parts` (one stretch each, in order) repeated
/// along `repeat`, innermost dimension first. Repetition `(k_0, ..)` moves every part by `sum k_i
/// * stride_i`. The classes in odometer order (the repeat slowest, then the parts in order) are a
/// stretch of the term's classes in the order the lanes closed; the runs of a term hold each class
/// once per lane, so a class may occur in several (`HopRunsOf::classes` sorts and adds them). A loop of equal links is one run
/// however many cells it joins, a nest of loops a run with a dimension per loop, links that the
/// interner numbered in the order the lanes closed an arithmetic progression along a dimension,
/// and a row of the nest that breaks into a few stretches (the edge cells of a row) a run of
/// several parts repeated once per row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassRun {
    pub parts: Vec<RunPart>,
    /// `(stride_lo, stride_hi, stride_link, count)`, innermost first; empty for one repetition.
    pub repeat: Vec<(i64, i64, i64, u64)>,
}

impl ClassRun {
    pub fn single(c: LocalClass) -> Self {
        Self {
            parts: vec![RunPart::single(c)],
            repeat: Vec::new(),
        }
    }

    /// The number of repetitions.
    pub fn repetitions(&self) -> u64 {
        self.repeat.iter().map(|d| d.3).product()
    }

    /// The number of classes the run stands for.
    pub fn len(&self) -> u64 {
        self.repetitions() * self.parts.iter().map(RunPart::len).sum::<u64>()
    }

    pub fn is_empty(&self) -> bool {
        false
    }

    /// The classes, in order. The only place a run becomes its elements: the interim accessor of
    /// the readers that still number every class (RT-ARCH-1007 step (ii) removes them).
    pub fn expand(&self) -> impl Iterator<Item = LocalClass> + '_ {
        (0..self.repetitions()).flat_map(move |mut at| {
            let mut shift = (0i64, 0i64, 0i64);
            for (sl, sh, sk, count) in &self.repeat {
                let k = (at % count) as i64;
                at /= count;
                shift.0 += k * sl;
                shift.1 += k * sh;
                shift.2 += k * sk;
            }
            self.parts
                .iter()
                .flat_map(move |part| part.expand_shifted(shift))
        })
    }
}

/// The longest period of parts (the edge cells of a row of a loop nest) a repeat is looked for.
const MAX_PERIOD: usize = 8;

/// Merge classes sorted by `(lo, hi, link)` into runs: the classes at one pair of hubs with one
/// lane count are a bundle; consecutive bundles of one shape whose ends and links advance by
/// constant steps become one dimension of a part, and runs of equal shape whose starts advance by
/// constant steps the next. Then a period of parts that recurs with one step per period becomes
/// a repeat, and equal runs that recur with one step a further dimension of it. The expansion of
/// the result is the input.
pub fn encode_runs(sorted: impl IntoIterator<Item = LocalClass>) -> Vec<ClassRun> {
    coalesce(sorted.into_iter().map(RunPart::single).collect())
}

/// [`encode_runs`] over stretches already met in some order (the order the lanes closed in): the
/// work is over the stretches, never over the classes they stand for.
pub fn coalesce(met: Vec<RunPart>) -> Vec<ClassRun> {
    let parts = coalesce_parts(met);
    let mut runs = Vec::with_capacity(parts.len());
    coalesce_into(parts, &(), |run| runs.push(run.into_raw()));
    runs
}

enum FinalRun<P = RunPart> {
    Part(P),
    Repeat(ClassRun),
}

impl FinalRun {
    fn into_raw(self) -> ClassRun {
        match self {
            Self::Part(part) => ClassRun {
                parts: vec![part],
                repeat: Vec::new(),
            },
            Self::Repeat(run) => run,
        }
    }
}

fn coalesce_parts(mut parts: Vec<RunPart>) -> Vec<RunPart> {
    // The order of cells in the block differs from their site order. A stable sort puts
    // neighbouring sites together while preserving the order of classes with equal keys.
    // Cache the keys and positions so sorting large terms needs fewer bytes of scratch.
    parts.sort_by_cached_key(|part| (part.lo, part.hi, part.link));

    parts.dedup_by(|part, last| merge_bundle(last, part.view()));
    coalesce_dimensions(parts, &mut ())
}

// Add lanes for a class met again, or bundle compatible links between the same hubs.
fn merge_bundle(last: &mut RunPart, part: PartView<'_>) -> bool {
    let (lo, hi, link) = part.origin;
    if last.dims.as_slice() != part.dims {
        return false;
    }
    if last.offsets.as_slice() == part.offsets && (last.lo, last.hi, last.link) == part.origin {
        last.lanes += part.lanes;
        return true;
    }
    if last.lo == lo
        && last.hi == hi
        && last.lanes == part.lanes
        && part.offsets == [0]
        && link > last.link + last.offsets.last().copied().unwrap_or(0)
    {
        last.offsets.push(link - last.link);
        return true;
    }
    false
}

fn coalesce_dimensions<P: CoalescingPart>(mut parts: Vec<P>, shapes: &mut P::Shapes) -> Vec<P> {
    // Each pass consumes consecutive parts of equal shape and step into one dimension.
    // The kept prefix remains in order, and the unread suffix keeps its original shape.
    for level in 0..=16 {
        let mut kept = 0;
        let mut start = 0;
        while start < parts.len() {
            let a = parts[start].part(shapes);
            let joins = |b: &P| parts[start].shapes_equal(b, shapes);
            let mut end = start + 1;
            if a.dims.len() == level && end < parts.len() && joins(&parts[end]) {
                let one = a.step_to(parts[end].part(shapes));
                end += 1;
                while end < parts.len()
                    && joins(&parts[end])
                    && parts[end - 1].part(shapes).step_to(parts[end].part(shapes)) == one
                {
                    end += 1;
                }
                parts[start].push_dimension((one.0, one.1, one.2, (end - start) as u64), shapes);
            }
            parts.swap(start, kept);
            kept += 1;
            start = end;
        }
        if kept == parts.len() {
            break;
        }
        parts.truncate(kept);
    }
    if parts.len() < parts.capacity() / 2 {
        parts.shrink_to_fit();
    }
    parts
}

/// A period of `p` parts that recurs with one step, at the start of the remaining stretches.
fn repeat_at_start<P: CoalescingPart>(
    parts: &[P],
    shapes: &P::Shapes,
) -> Option<(usize, Dimension)> {
    for p in 2..=MAX_PERIOD.min(parts.len() / 2) {
        if !parts[0].shapes_equal(&parts[p], shapes) {
            continue;
        }
        let step = parts[0].part(shapes).step_to(parts[p].part(shapes));
        let recurs = |from: usize| {
            (0..p).all(|j| {
                let (x, y) = (&parts[from + j], &parts[from + p + j]);
                x.shapes_equal(y, shapes) && x.part(shapes).step_to(y.part(shapes)) == step
            })
        };
        if !recurs(0) {
            continue;
        }
        let mut count = 2;
        while (count + 1) * p <= parts.len() && recurs((count - 1) * p) {
            count += 1;
        }
        return Some((p, (step.0, step.1, step.2, count as u64)));
    }
    None
}

fn coalesce_into<P: CoalescingPart>(
    parts: Vec<P>,
    shapes: &P::Shapes,
    mut emit: impl FnMut(FinalRun<P>),
) {
    let mut parts = parts.into_iter();
    let mut pending = Vec::new();
    while !parts.as_slice().is_empty() {
        if let Some((period, repeat)) = repeat_at_start(parts.as_slice(), shapes) {
            pending.push(ClassRun {
                parts: parts
                    .by_ref()
                    .take(period)
                    .map(|part| part.into_part(shapes))
                    .collect(),
                repeat: vec![repeat],
            });
            parts
                .by_ref()
                .take((repeat.3 as usize - 1) * period)
                .for_each(drop);
            continue;
        }
        // Later repeat merges start at rank one. A single part with no repeat is
        // already final and separates independent stretches of multi-part runs.
        emit_repeats(&mut pending, &mut emit);
        emit(FinalRun::Part(parts.next().unwrap()));
    }
    emit_repeats(&mut pending, &mut emit);
}

fn emit_repeats<P>(pending: &mut Vec<ClassRun>, emit: &mut impl FnMut(FinalRun<P>)) {
    if !pending.is_empty() {
        coalesce_repeats(std::mem::take(pending))
            .into_iter()
            .for_each(|run| emit(FinalRun::Repeat(run)));
    }
}

fn coalesce_repeats(mut runs: Vec<ClassRun>) -> Vec<ClassRun> {
    // Equal runs that recur with one step: a further dimension of the repeat.
    let shape_equal = |a: &ClassRun, b: &ClassRun, level: usize| {
        b.repeat.len() == level
            && a.parts.len() == b.parts.len()
            && a.repeat == b.repeat
            && a.parts.iter().zip(&b.parts).all(|(x, y)| x.same_shape(y))
    };
    let run_step = |a: &ClassRun, b: &ClassRun| -> Option<Step> {
        let one = a.parts[0].step_to(&b.parts[0]);
        a.parts
            .iter()
            .zip(&b.parts)
            .all(|(x, y)| x.step_to(y) == one)
            .then_some(one)
    };
    let mut level = 1usize;
    loop {
        let mut out: Vec<ClassRun> = Vec::with_capacity(runs.len());
        let mut merged_any = false;
        let mut i = 0;
        while i < runs.len() {
            let a = &runs[i];
            let first = (a.repeat.len() == level && i + 1 < runs.len())
                .then(|| {
                    shape_equal(a, &runs[i + 1], level)
                        .then(|| run_step(a, &runs[i + 1]))
                        .flatten()
                })
                .flatten();
            let Some(one) = first else {
                out.push(runs[i].clone());
                i += 1;
                continue;
            };
            let mut count = 2u64;
            while i + (count as usize) < runs.len() {
                let (prev, next) = (&runs[i + count as usize - 1], &runs[i + count as usize]);
                if shape_equal(a, next, level) && run_step(prev, next) == Some(one) {
                    count += 1;
                } else {
                    break;
                }
            }
            let mut run = a.clone();
            run.repeat.push((one.0, one.1, one.2, count));
            out.push(run);
            i += count as usize;
            merged_any = true;
        }
        runs = out;
        if !merged_any {
            break;
        }
        level += 1;
        if level > 16 {
            break;
        }
    }
    runs
}

/// What stands between a group's terminals and its anchor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum GroupKind {
    /// A terminal chain from a hub: the link is read from the anchor.
    Anchored = 0,
    /// The far device of a cable between two devices with no crossbar. The anchor is the near
    /// device (a hub of a component with no crossbar), the link is read from it, one hop.
    Direct = 1,
    /// The near device of such a cable, as a terminal of its own hubless component, at no hop.
    SelfEnd = 2,
}

impl GroupKind {
    pub fn of(kind: u8) -> Self {
        match kind {
            0 => Self::Anchored,
            1 => Self::Direct,
            _ => Self::SelfEnd,
        }
    }
}

/// The terminals under one anchor and one link: the link is read from the anchor, the terminals
/// are runs of consecutive sites.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TermGroup {
    pub anchor: u32,
    pub kind: GroupKind,
    pub link: u32,
    pub runs: Vec<(u32, u32)>,
    pub count: u64,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct HopStats {
    pub exposed_runs: usize,
    pub lanes: u64,
    /// The classes, counted as elements (a run counts all it stands for).
    pub classes: usize,
    /// The class runs the term holds.
    pub class_runs: usize,
    pub groups: usize,
    /// The stretches of terminal and direct lanes the closing of the term met, before they were
    /// merged (RT-ARCH-1045).
    pub terminal_entries: usize,
    pub terminal_runs: usize,
    pub irregular_lists: u64,
    pub direct_links: u64,
}

#[derive(Debug, Default)]
pub struct HopRunsOf {
    pub exposed: Vec<Vec<HopRun>>,
    pub class_runs: ClassRuns,
    /// The terminal and direct lanes in run form: per kind of group, stretches of `(anchor, site,
    /// link)` as `(lo, hi, link)` of a [`ClassRun`] (one lane each). The groups are made from them by
    /// [`HopRunsOf::groups`].
    pub terminal_runs: Vec<(GroupKind, ClassRun)>,
    /// Closed links between two devices with no crossbar (no hub, no anchor).
    pub direct: u64,
    /// Why the term is outside what the skeleton models.
    pub unsupported: Option<String>,
    pub stats: HopStats,
}

/// A definition's projected rows and the site maps of its shared components.
pub(super) struct Projection<'a, T, U> {
    pub rows: Vec<T>,
    pub regions: Vec<(&'a [u32], Arc<U>)>,
}

pub(super) struct PlacedRegion<'a, U> {
    pub base: u32,
    pub sites: &'a [u32],
    pub shape: Arc<U>,
}

impl<U> PlacedRegion<'_, U> {
    pub fn site(&self, rank: u32) -> u32 {
        self.base + self.sites[rank as usize]
    }

    pub fn physical_sites(&self) -> impl Iterator<Item = u32> + '_ {
        self.sites.iter().map(|s| self.base + s)
    }
}

impl<'a, T, U> Projection<'a, T, U> {
    pub fn regions_at(&self, base: u32) -> impl Iterator<Item = PlacedRegion<'a, U>> + '_ {
        self.regions.iter().map(move |(sites, shape)| PlacedRegion {
            base,
            sites,
            shape: Arc::clone(shape),
        })
    }
}

/// A component is independent when its physical sites belong solely to that
/// contribution. Terminal groups may still attach to any of these sites.
pub(super) fn independent_regions<U>(
    regions: &[PlacedRegion<'_, U>],
    occupied: impl Iterator<Item = u32>,
) -> Vec<bool> {
    if regions.is_empty() {
        return Vec::new();
    }
    let mut independent = HashMap::new();
    for site in regions.iter().flat_map(PlacedRegion::physical_sites) {
        independent
            .entry(site)
            .and_modify(|unique| *unique = false)
            .or_insert(true);
    }
    for site in occupied {
        if let Some(unique) = independent.get_mut(&site) {
            *unique = false;
        }
    }
    regions
        .iter()
        .map(|r| r.physical_sites().all(|s| independent[&s]))
        .collect()
}

impl HopRunsOf {
    pub(super) fn project<T, U, E>(
        &self,
        mut visit: impl FnMut(LocalClass, &mut Vec<T>) -> Result<(), E>,
        finish: impl Fn(Vec<T>) -> U,
    ) -> Result<Projection<'_, T, U>, E> {
        let mut rows = Vec::new();
        let regions = if let Some(regions) = self.class_runs.regions() {
            regions.map_regions(visit, finish)?
        } else {
            for class in self.classes() {
                visit(class, &mut rows)?;
            }
            Vec::new()
        };
        Ok(Projection { rows, regions })
    }

    /// Every class of the term, in order, expanded from the runs (the interim accessor of the
    /// readers that still number every class).
    pub fn groups(&self) -> impl Iterator<Item = TermGroup> + '_ {
        SHIM_CALLS.with(|c| c.set(c.get() + 1));
        let lanes: Vec<(u32, u8, u32, u32, u64)> = self
            .terminal_runs
            .iter()
            .flat_map(|(kind, run)| {
                run.expand()
                    .map(move |c| (c.lo, *kind as u8, c.link, c.hi, c.lanes))
            })
            .collect();
        groups_of(lanes).into_iter()
    }

    /// Visit the held inter-hub rows without sorting, merging or retaining raw runs.
    pub(super) fn class_rows(&self) -> impl Iterator<Item = LocalClass> + '_ {
        self.class_runs.expand()
    }

    /// Classes in site and link order, with the lane counts of equal keys added.
    /// A closed span can contain keys beyond the next span's origin. Only these
    /// terms need to sort their expanded rows before combining equal keys.
    pub fn classes(&self) -> impl Iterator<Item = LocalClass> + '_ {
        SHIM_CALLS.with(|c| c.set(c.get() + 1));
        let rows = self.class_runs.expand();
        let sorted = if self.class_runs.sorted {
            rayon::iter::Either::Left(rows)
        } else {
            let mut all: Vec<_> = rows.collect();
            all.sort_unstable();
            rayon::iter::Either::Right(all.into_iter())
        };
        let mut rows = sorted.peekable();
        std::iter::from_fn(move || {
            let mut c = rows.next()?;
            while let Some(equal) = rows.next_if(|r| (r.lo, r.hi, r.link) == (c.lo, c.hi, c.link)) {
                c.lanes += equal.lanes;
            }
            Some(c)
        })
    }
}

/// The groups of terminal lanes `(anchor, kind, link, site, lanes)`: the terminals under one anchor,
/// kind and link, as runs of consecutive sites.
fn groups_of(mut lanes: Vec<(u32, u8, u32, u32, u64)>) -> Vec<TermGroup> {
    lanes.sort_unstable();
    let mut groups: Vec<TermGroup> = Vec::new();
    for (anchor, kind, link, site, count) in lanes {
        let kind = GroupKind::of(kind);
        for _ in 0..count {
            match groups.last_mut() {
                Some(g) if g.anchor == anchor && g.link == link && g.kind == kind => {
                    g.count += 1;
                    let last = g.runs.last_mut().expect("a run");
                    if site == last.1 + 1 {
                        last.1 = site;
                    } else {
                        g.runs.push((site, site));
                    }
                }
                _ => groups.push(TermGroup {
                    anchor,
                    kind,
                    link,
                    runs: vec![(site, site)],
                    count: 1,
                }),
            }
        }
    }
    groups
}

thread_local! {
    static SHIM_CALLS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many times [`HopRunsOf::classes`] has been called on this thread: the zero-call law
/// (RT-ARCH-1007) reads it on the designs whose classes are runs. The shim goes when it is zero
/// for every reader.
pub fn shim_calls() -> u64 {
    SHIM_CALLS.with(std::cell::Cell::get)
}

type Node = (u32, u64);

#[derive(Clone, Copy)]
struct HRun {
    lo: u64,
    hi: u64,
    pat: u32,
    loc: Loc,
}

enum Ent {
    Run(u32, Loc),
    Bit(u32, u64),
    Bridge(Arc<[StepSig]>, Node),
}

/// Find a maximal sequence of translated `Half` runs. The end is returned even if the sequence is
/// not cheap or safe to encode, so callers can copy it once instead of rescanning every suffix.
fn translated_half_group(
    table: &PathTable,
    runs: &[HopRun],
    start: usize,
) -> (usize, Option<HopRun>) {
    let Some(first) = runs.get(start).copied() else {
        return (start, None);
    };
    let PKind::Half(signature) = first.kind else {
        return (start + 1, None);
    };
    let Some(width) = first.hi.checked_sub(first.lo) else {
        return (start + 1, None);
    };
    let first_loc = first.loc;
    let mut end = start + 1;
    let mut previous_hi = first.hi;
    let mut previous_loc = first_loc;
    let mut stride = None;
    while let Some(next) = runs.get(end).copied() {
        let PKind::Half(next_signature) = next.kind else {
            break;
        };
        let next_loc = next.loc;
        if previous_hi != next.lo
            || next.hi.checked_sub(next.lo) != Some(width)
            || next_signature != signature
            || next_loc.adv != first_loc.adv
            || next_loc.period != first_loc.period
            || next_loc.phase != first_loc.phase
            || next_loc.pat != first_loc.pat
        {
            break;
        }
        let Some(base_stride) = next_loc.base.checked_sub(previous_loc.base) else {
            break;
        };
        if stride.is_some_and(|prior| prior != base_stride) {
            break;
        }
        stride = Some(base_stride);
        previous_hi = next.hi;
        previous_loc = next_loc;
        end += 1;
    }

    let group_len = end - start;
    if group_len < 2 {
        return (end, None);
    }

    let signature_period = table.pat_of(signature).len() as u64;
    let second_loc = runs[start + 1].loc;
    let pattern_len = usize::try_from(width).ok();
    let translated = if signature_period > 0
        && width > 0
        && width % signature_period == 0
        && pattern_len.is_some_and(|len| len <= group_len)
        && !first_loc.continues(width, second_loc)
    {
        let period = u32::try_from(width).ok();
        period.and_then(|period| {
            let mut offsets = Vec::with_capacity(pattern_len.expect("checked length"));
            for site in LocIter::new(table, first_loc).take(pattern_len.expect("checked length")) {
                let Ok(offset) = u32::try_from(site.checked_sub(first_loc.base)?) else {
                    return None;
                };
                offsets.push(offset);
            }
            Some(HopRun {
                lo: first.lo,
                hi: previous_hi,
                kind: PKind::Half(signature),
                loc: Loc {
                    base: first_loc.base,
                    adv: stride?,
                    period,
                    phase: 0,
                    pat: table.pat(&offsets),
                },
            })
        })
    } else {
        None
    };
    (end, translated)
}

fn coalesce_translated_half_runs(table: &PathTable, mut runs: Vec<HopRun>) -> Vec<HopRun> {
    let mut read = 0;
    let mut write = 0;
    while read < runs.len() {
        let (end, merged) = translated_half_group(table, &runs, read);
        if let Some(merged) = merged {
            runs[write] = merged;
            write += 1;
        } else {
            let count = end - read;
            if write != read {
                runs.copy_within(read..end, write);
            }
            write += count;
        }
        read = end;
    }
    runs.truncate(write);
    runs
}

/// What closing a lane does, by position in the cycle of the two patterns.
#[derive(Clone, Copy)]
enum Lane {
    /// Two hubs: the link read from the first end and from the second.
    Class {
        fwd: u32,
        rev: u32,
    },
    /// The first end is the anchor, the second a terminal.
    Anchor {
        link: u32,
    },
    /// The second end is the anchor, the first a terminal (the link is read from the anchor).
    AnchorSecond {
        link: u32,
    },
    Direct {
        link: u32,
    },
    /// An end that is no device: a dead end.
    Dangling,
    Unsupported,
}

/// Every lane class closed by this walker has one lane and a singleton link. Its end
/// positions may advance along one signed dimension until the lane orientation changes.
#[derive(Clone, Copy)]
struct ClassOrigin {
    origin: (u32, u32, u32),
    /// In `ClosedClasses`, zero denotes a singleton and other values index its signed dimensions.
    /// After bundling, this indexes the shared shapes used by the coalescer.
    shape: usize,
}

#[derive(Default)]
struct ClosedClasses {
    rows: Vec<ClassOrigin>,
    dimensions: Vec<Dimension>,
    words: regions::Words,
}

impl ClassOrigin {
    fn view<'a>(&self, dimensions: &'a [Dimension]) -> PartView<'a> {
        let dims = self
            .shape
            .checked_sub(1)
            .map_or(&[][..], |i| std::slice::from_ref(&dimensions[i]));
        PartView {
            origin: self.origin,
            lanes: 1,
            offsets: &[0],
            dims,
        }
    }
}

impl ClosedClasses {
    fn unpack_words(&mut self) {
        let words = std::mem::take(&mut self.words);
        self.rows.extend(
            words
                .origins()
                .map(|origin| ClassOrigin { origin, shape: 0 }),
        );
    }

    fn push(&mut self, origin: (u32, u32, u32), dimension: Option<Dimension>) {
        if self.words.len() != 0 {
            self.unpack_words();
        }
        let dimension = dimension.map_or(0, |dimension| {
            self.dimensions.push(dimension);
            self.dimensions.len()
        });
        self.rows.push(ClassOrigin {
            origin,
            shape: dimension,
        });
    }

    fn sorted_bundles(mut self) -> (Vec<ClassOrigin>, PartPool) {
        self.unpack_words();
        if self.dimensions.is_empty() {
            // Equal singleton keys are identical. Their order carries no physical facts.
            self.rows.par_sort_unstable_by_key(|row| row.origin);
        } else {
            // Equal origins may carry different signed spans in encounter order.
            self.rows.sort_by_key(|row| row.origin);
        }
        let mut shapes = PartPool::default();
        let mut bundle = RunPart::single(LocalClass {
            lo: 0,
            hi: 0,
            link: 0,
            lanes: 1,
        });
        let (mut at, mut kept) = (0, 0);
        while at < self.rows.len() {
            let first = self.rows[at];
            at += 1;
            (bundle.lo, bundle.hi, bundle.link) = first.origin;
            bundle.lanes = 1;
            bundle.offsets.truncate(1);
            bundle.dims.clear();
            bundle
                .dims
                .extend_from_slice(first.view(&self.dimensions).dims);
            while let Some(row) = self.rows.get(at) {
                if !merge_bundle(&mut bundle, row.view(&self.dimensions)) {
                    break;
                }
                at += 1;
            }
            // The sorted input slice is consumed once. Reuse its prefix for bundled origins.
            self.rows[kept] = ClassOrigin {
                origin: first.origin,
                shape: shapes.intern(bundle.view()),
            };
            kept += 1;
        }
        self.rows.truncate(kept);
        (coalesce_dimensions(self.rows, &mut shapes), shapes)
    }

    fn into_runs(self) -> ClassRuns {
        if let Some(regions) = self.words.regions() {
            return ClassRuns::from_regions(regions);
        }
        // The bundle and repeat encodings preserve the input sequence. With singleton
        // inputs, sorting their origins therefore sorts every expanded class.
        let sorted = self.dimensions.is_empty();
        let (origins, shapes) = self.sorted_bundles();
        let mut runs = ClassRuns::from_bundles(origins, &shapes);
        runs.sorted = sorted;
        runs
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.rows.len() + self.words.len()
    }

    #[cfg(test)]
    fn views(&self) -> impl Iterator<Item = PartView<'_>> {
        self.rows
            .iter()
            .map(|row| row.view(&self.dimensions))
            .chain(self.words.origins().map(|origin| PartView {
                origin,
                lanes: 1,
                offsets: &[0],
                dims: &[],
            }))
    }

    #[cfg(test)]
    fn materialized_bundles(self) -> Vec<RunPart> {
        let (origins, shapes) = self.sorted_bundles();
        origins
            .into_iter()
            .map(|row| row.into_part(&shapes))
            .collect()
    }
}

struct Acc {
    /// The hub-to-hub classes closed so far, as runs in the order they were met (RT-ARCH-1045):
    /// never one entry per lane.
    parts: ClosedClasses,
    /// `(anchor, kind (`GroupKind`), link, terminal site)`.
    terms: [Vec<RunPart>; 3],
    direct: u64,
    lanes: u64,
    unsupported: Option<String>,
    lane_memo: HashMap<(u32, u32, u64), Arc<Vec<Lane>>>,
}

fn reverse_link(table: &PathTable, id: u32) -> u32 {
    let l = table.link_sig(id);
    table.link(l.b, &reversed(&l.mid), l.a)
}

fn lane_of(
    table: &PathTable,
    shapes: &[Shape],
    x: u32,
    mid: &[StepSig],
    y: u32,
) -> (Lane, Option<String>) {
    let (hx, hy) = (table.half_sig(x), table.half_sig(y));
    let (sx, sy) = (&shapes[hx.end.0 .0 as usize], &shapes[hy.end.0 .0 as usize]);
    let bad = |s: &Shape| match s {
        Shape::Unsupported(why) => Some(why.clone()),
        _ => None,
    };
    if let Some(why) = bad(sx).or_else(|| bad(sy)) {
        return (Lane::Unsupported, Some(why));
    }
    // A part that is no device (a transceiver, a connector cage) ends a chain like a dead end: no
    // device crosses it, so it joins nothing and bounds nothing. (A domain member behind one is
    // caught where the groups are counted against the members.)
    if matches!(sx, Shape::NotDevice) || matches!(sy, Shape::NotDevice) {
        return (Lane::Dangling, None);
    }
    let fwd = table.link(x, mid, y);
    match (sx, sy) {
        (Shape::Hub, Shape::Hub) | (Shape::Device, Shape::Device) => (
            Lane::Class {
                fwd,
                rev: reverse_link(table, fwd),
            },
            None,
        ),
        (Shape::Hub, _) => (Lane::Anchor { link: fwd }, None),
        (_, Shape::Hub) => (
            Lane::AnchorSecond {
                link: reverse_link(table, fwd),
            },
            None,
        ),
        _ => (Lane::Direct { link: fwd }, None),
    }
}

impl Acc {
    /// One terminal lane: the terminal at `site` under the anchor, of group kind `kind`.
    fn terminal(&mut self, kind: u8, anchor: u32, site: u32, link: u32) {
        self.terms[kind as usize].push(RunPart::single(LocalClass {
            lo: anchor,
            hi: site,
            link,
            lanes: 1,
        }));
    }

    /// `count` terminal lanes `(x0 + k * step.0, y0 + k * step.1)`, anchor first.
    fn terminal_lanes(
        &mut self,
        kind: u8,
        link: u32,
        x0: i64,
        y0: i64,
        step: (i64, i64),
        count: u64,
    ) {
        let mut part = RunPart::single(LocalClass {
            lo: x0 as u32,
            hi: y0 as u32,
            link,
            lanes: 1,
        });
        if count > 1 {
            part.dims.push((step.0, step.1, 0, count));
        }
        self.terms[kind as usize].push(part);
    }

    /// `count` lanes of one class kind whose ends are `(x0 + k * step_x, y0 + k * step_y)` for `k <
    /// count`: as many runs as the orientation changes (the lower end first) times one, and never
    /// one entry per lane.
    fn class_lanes(&mut self, fwd: u32, rev: u32, x0: i64, y0: i64, step: (i64, i64), count: u64) {
        self.lanes += count;
        let (sx, sy) = step;
        // `y - x` is affine in k: it is `>= 0` (the first end is the lower) on one side of one
        // `k`.
        let (d0, dd) = (y0 - x0, sy - sx);
        let count_i = count as i64;
        // The first k from which the orientation is not the one at k = 0, clamped to the count.
        let change = if dd == 0 {
            count_i
        } else if d0 >= 0 {
            if dd < 0 {
                (d0 / -dd + 1).min(count_i)
            } else {
                count_i
            }
        } else if dd > 0 {
            ((-d0 + dd - 1) / dd).min(count_i)
        } else {
            count_i
        };
        for (from, to, forward) in [(0, change, d0 >= 0), (change, count_i, d0 < 0)] {
            let n = to - from;
            if n <= 0 {
                continue;
            }
            let (x, y) = (x0 + from * sx, y0 + from * sy);
            let (lo, hi, link, sl, sh) = if forward {
                (x, y, fwd, sx, sy)
            } else {
                (y, x, rev, sy, sx)
            };
            let dimension = (n > 1).then_some((sl, sh, 0, n as u64));
            self.parts.push((lo as u32, hi as u32, link), dimension);
        }
    }

    fn lane(&mut self, lane: Lane, sa: u64, sb: u64) {
        self.lanes += 1;
        match lane {
            Lane::Class { fwd, rev } => {
                let (lo, hi, link) = if sa <= sb {
                    (sa as u32, sb as u32, fwd)
                } else {
                    (sb as u32, sa as u32, rev)
                };
                self.parts.push((lo, hi, link), None);
            }
            Lane::Anchor { link } => self.terminal(0, sa as u32, sb as u32, link),
            Lane::AnchorSecond { link } => self.terminal(0, sb as u32, sa as u32, link),
            Lane::Direct { link } => {
                // Two devices with no crossbar: the first is the anchor of a hubless component,
                // the second a terminal one hop from it, and the first a terminal at no hop.
                self.direct += 1;
                self.terminal(GroupKind::Direct as u8, sa as u32, sb as u32, link);
                self.terminal(GroupKind::SelfEnd as u8, sa as u32, sa as u32, link);
            }
            Lane::Dangling | Lane::Unsupported => {}
        }
    }
}

/// Runs for the ids of consecutive bits: the smallest period of the halves and the locator of the
/// sites.
fn pack(
    table: &PathTable,
    lo: u64,
    ids: &[u32],
    sites: &[u64],
    irregular: &mut u64,
    out: &mut Vec<HopRun>,
) {
    let n = ids.len();
    let mut p = n;
    for q in 1..=n / 2 {
        if (0..n - q).all(|i| ids[i] == ids[i + q]) {
            p = q;
            break;
        }
    }
    out.push(HopRun {
        lo,
        hi: lo + n as u64,
        kind: PKind::Half(table.pat(&ids[..p])),
        loc: Loc::fit(table, sites, irregular),
    });
}

/// `HopRuns`: see the module.
pub struct HopRuns;

impl Fact for HopRuns {
    type Key = TermKey;
    type Value = HopRunsOf;
    const NAME: &'static str = "HopRuns";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<HopRunsOf> {
        let table = cx.get::<PathSigs>(Whole)?;
        let shapes = cx.get::<Shapes>(Whole)?;
        let my_sites = cx.get::<Sites>(term)?;
        let below = cx.get::<super::reach::BelowDevice>(Whole)?;
        let composite = composite_of(cx, term)?;
        HopFold {
            source: cx,
            shapes: &shapes,
            table: &table,
            below: below[term.0 as usize],
            sites: &my_sites,
            composite: composite.as_deref(),
        }
        .compute(term, cx.ids().name(term), |child| {
            Ok(super::wiring::Held::Shared(cx.get::<HopRuns>(child)?))
        })
    }
}

/// Per-definition path closure. Each child supplies the same located runs whether its
/// inputs originated in the elaboration or in a saved physical model.
pub(super) struct HopFold<'a> {
    pub source: &'a dyn super::paths::PathInputs,
    pub shapes: &'a [Shape],
    pub table: &'a PathTable,
    pub below: (bool, bool),
    pub sites: &'a SitesOf,
    pub composite: Option<&'a Composite>,
}

impl HopFold<'_> {
    pub(super) fn compute<'a>(
        &self,
        term: TermKey,
        name: &str,
        child_runs: impl Fn(TermKey) -> Result<super::wiring::Held<'a, HopRunsOf>>,
    ) -> Result<HopRunsOf> {
        let cx = self.source.wires();
        let table = self.table;
        let my_sites = self.sites;
        let shapes = self.shapes;
        let composite = self.composite;
        anyhow::ensure!(
            my_sites.count <= u64::from(u32::MAX),
            "a block type holds more devices than the locators number"
        );
        let pins = cx.pins(term)?;
        let device = cx.kind(term)?.is_some_and(|kind| kind.is_device());
        let (some_below, some_free) = self.below;
        let inside = device || (some_below && !some_free);
        let root = term == cx.root();
        let nets = pins.nets.len();
        let mut runs: Vec<Vec<HRun>> = vec![Vec::new(); nets];
        let mut ports: Vec<Vec<(u64, u64)>> = vec![Vec::new(); nets];
        let mut edges: Vec<Edge> = Vec::new();
        let mut stats = HopStats::default();
        let mut acc = Acc {
            parts: ClosedClasses::default(),
            terms: Default::default(),
            direct: 0,
            lanes: 0,
            unsupported: None,
            lane_memo: HashMap::new(),
        };

        if !root {
            for stub in &pins.stubs {
                ports[stub.net.0 as usize].push((stub.net_offset, stub.net_offset + stub.len));
            }
        }
        let mut part_halves = super::paths::PartHalves::new(cx, table, inside);
        for (class, net) in pins.nets.iter().enumerate() {
            let class = class as u32;
            for e in &net.ends {
                match e.end {
                    End::Part { cell, pin } => {
                        let child = cx.child(term, cell);
                        for (span, pat) in part_halves.runs(child, pin, e.len)? {
                            let site = my_sites.offset.get(cell.index()).copied().unwrap_or(0);
                            runs[class as usize].push(HRun {
                                lo: e.offset + span.start,
                                hi: e.offset + span.end,
                                pat: *pat,
                                loc: Loc::single(table, site),
                            });
                        }
                    }
                    End::Stub {
                        cell,
                        class: child_class,
                        offset,
                    } => {
                        let child = cx.child(term, cell);
                        let theirs = child_runs(child)?;
                        let lift = my_sites.offset.get(cell.index()).copied().unwrap_or(0);
                        let Some(child_runs) = theirs.exposed.get(child_class.0 as usize) else {
                            continue;
                        };
                        let start = child_runs.partition_point(|r| r.hi <= offset);
                        for r in &child_runs[start..] {
                            if r.lo >= offset + e.len {
                                break;
                            }
                            let (a, b) = (r.lo.max(offset), r.hi.min(offset + e.len));
                            match r.kind {
                                PKind::Half(pat) => runs[class as usize].push(HRun {
                                    lo: e.offset + (a - offset),
                                    hi: e.offset + (b - offset),
                                    pat: table.rot_trim(pat, a - r.lo, b - a),
                                    loc: r.loc.advance(a - r.lo).lift(lift),
                                }),
                                PKind::Bridge { steps, target } => {
                                    for bit in a..b {
                                        let tbit = (target.0, target.1 + (bit - r.lo));
                                        if (child_class.0, bit) >= tbit {
                                            continue;
                                        }
                                        let Some((tnet, toff)) =
                                            pins.net_above(cell, LocalNet(tbit.0), tbit.1)
                                        else {
                                            continue;
                                        };
                                        edges.push(Edge {
                                            a: (class, e.offset + (bit - offset)),
                                            b: (tnet.0, toff),
                                            steps: table.steps_of(steps),
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if device {
            for (class, offset, pin) in self.source.own_bits(term)? {
                if !cx.exports(term)?.contains_key(&pin) {
                    continue;
                }
                let (ty, _) = super::reach::canonical_below(cx, term, pin)?;
                if !cx.kind(ty)?.is_some_and(is_end) {
                    continue;
                }
                let id = table.half((term, pin), &[]);
                // A composite switch's port is behind the chip it is bound to.
                let site = match composite {
                    Some(c) => {
                        let port = cx.terminal_id(term, LocalPin(pin))?;
                        u64::from(c.chip_site(name, &port)?)
                    }
                    None => 0,
                };
                runs[class as usize].push(HRun {
                    lo: offset,
                    hi: offset + 1,
                    pat: table.pat(&[id]),
                    loc: Loc::single(table, site),
                });
            }
        }
        super::paths::add_passive_edges(self.source, term, inside, &pins, &mut edges)?;
        let sweep = net_segments(&mut runs, ports, &edges, |r| (r.lo, r.hi));

        let items_at = |node: Node| -> (Vec<(u32, u64)>, bool) {
            match sweep.segment_at(node) {
                Some(s) => (
                    sweep
                        .active(s)
                        .iter()
                        .map(|r| {
                            let run = &runs[node.0 as usize][*r as usize];
                            let bit = node.1 - run.lo;
                            let p = table.pat_of(run.pat);
                            (
                                p[(bit % p.len() as u64) as usize],
                                run.loc.advance(bit).first(table),
                            )
                        })
                        .collect(),
                    s.port,
                ),
                None => (Vec::new(), false),
            }
        };

        let mut ents: Vec<Vec<(u64, u64, Ent)>> = (0..nets).map(|_| Vec::new()).collect();
        let mut walked = vec![false; edges.len()];
        for class in 0..nets {
            for seg in &sweep.classes[class] {
                let (a, b) = (seg.lo, seg.hi);
                if !seg.edge {
                    let active = sweep.active(seg);
                    match (active.len(), seg.port) {
                        (2, _) => {
                            let (r0, r1) = (
                                &runs[class][active[0] as usize],
                                &runs[class][active[1] as usize],
                            );
                            let pa = table.rot_trim(r0.pat, a - r0.lo, b - a);
                            let pb = table.rot_trim(r1.pat, a - r1.lo, b - a);
                            let (la, lb) = (r0.loc.advance(a - r0.lo), r1.loc.advance(a - r1.lo));
                            close_range(table, shapes, &mut acc, pa, pb, la, lb, b - a);
                        }
                        (1, true) => {
                            let r = &runs[class][active[0] as usize];
                            ents[class].push((
                                a,
                                b,
                                Ent::Run(
                                    table.rot_trim(r.pat, a - r.lo, b - a),
                                    r.loc.advance(a - r.lo),
                                ),
                            ));
                        }
                        _ => {}
                    }
                    continue;
                }
                let node: Node = (class as u32, a);
                let Some((end_node, steps)) = walk_chain(node, &edges, &sweep.ends, &mut walked)?
                else {
                    continue;
                };
                let (start_halves, start_port) = items_at(node);
                let (end_halves, end_port) = items_at(end_node);
                let a_half = (start_halves.len() == 1).then(|| start_halves[0]);
                let b_half = (end_halves.len() == 1).then(|| end_halves[0]);
                match (a_half, b_half) {
                    (Some((x, sx)), Some((y, sy))) => {
                        let (lane, bad) = lane_of(table, shapes, x, &steps, y);
                        if let (Some(why), None) = (bad, &acc.unsupported) {
                            acc.unsupported = Some(why);
                        }
                        acc.lane(lane, sx, sy);
                    }
                    _ => {
                        if let Some((x, sx)) = a_half {
                            if end_port && end_halves.is_empty() {
                                ents[end_node.0 as usize].push((
                                    end_node.1,
                                    end_node.1 + 1,
                                    Ent::Bit(table.extend(x, &steps), sx),
                                ));
                            }
                        }
                        if let Some((y, sy)) = b_half {
                            if start_port && start_halves.is_empty() {
                                ents[node.0 as usize].push((
                                    node.1,
                                    node.1 + 1,
                                    Ent::Bit(table.extend(y, &reversed(&steps)), sy),
                                ));
                            }
                        }
                        if a_half.is_none()
                            && b_half.is_none()
                            && start_port
                            && end_port
                            && start_halves.is_empty()
                            && end_halves.is_empty()
                        {
                            ents[node.0 as usize].push((
                                node.1,
                                node.1 + 1,
                                Ent::Bridge(steps.clone().into(), end_node),
                            ));
                            ents[end_node.0 as usize].push((
                                end_node.1,
                                end_node.1 + 1,
                                Ent::Bridge(reversed(&steps).into(), node),
                            ));
                        }
                    }
                }
            }
        }

        // The exposed runs and accumulated closures own what survived the sweep.
        drop((sweep, runs, edges));
        // Join what continues.
        let mut irregular = 0u64;
        let mut exposed: Vec<Vec<HopRun>> = Vec::with_capacity(nets);
        for list in ents.iter_mut() {
            list.sort_by_key(|(lo, _, _)| *lo);
            let mut out: Vec<HopRun> = Vec::new();
            let mut i = 0;
            while i < list.len() {
                let (lo, hi, _) = &list[i];
                let (lo, hi) = (*lo, *hi);
                match &list[i].2 {
                    Ent::Bit(..) => {
                        let (mut ids, mut sites) = (Vec::new(), Vec::new());
                        let mut end = lo;
                        while i < list.len() && list[i].0 == end {
                            let Ent::Bit(h, s) = &list[i].2 else { break };
                            ids.push(*h);
                            sites.push(*s);
                            end = list[i].1;
                            i += 1;
                        }
                        pack(table, lo, &ids, &sites, &mut irregular, &mut out);
                        continue;
                    }
                    Ent::Run(pat, loc) => {
                        let len = table.pat_of(*pat).len() as u64;
                        let joins = out.last().is_some_and(|last| {
                            last.hi == lo
                                && last.kind == PKind::Half(*pat)
                                && (last.hi - last.lo) % len == 0
                                && last.loc.continues(last.hi - last.lo, *loc)
                        });
                        if joins {
                            out.last_mut().expect("a run").hi = hi;
                        } else {
                            out.push(HopRun {
                                lo,
                                hi,
                                kind: PKind::Half(*pat),
                                loc: *loc,
                            });
                        }
                    }
                    Ent::Bridge(steps, target) => {
                        let kind = PKind::Bridge {
                            steps: table.steps(steps),
                            target: *target,
                        };
                        let joins = out.last().is_some_and(|last| {
                            last.hi == lo
                                && matches!(
                                    (last.kind, kind),
                                    (
                                        PKind::Bridge { steps: s1, target: t1 },
                                        PKind::Bridge { steps: s2, target: t2 },
                                    ) if s1 == s2 && t1.0 == t2.0 && t1.1 + (last.hi - last.lo) == t2.1
                                )
                        });
                        if joins {
                            out.last_mut().expect("a run").hi = hi;
                        } else {
                            out.push(HopRun {
                                lo,
                                hi,
                                kind,
                                loc: Loc::single(table, 0),
                            });
                        }
                    }
                }
                i += 1;
            }
            exposed.push(coalesce_translated_half_runs(table, out));
        }
        drop(ents);
        // The classes and the groups.
        let Acc {
            mut parts,
            terms,
            direct,
            lanes,
            unsupported,
            lane_memo,
        } = acc;
        drop(lane_memo);
        // The links between the chips of a composite switch close inside it.
        if let Some(c) = composite {
            for (lo, hi) in &c.links {
                parts.push((*lo, *hi, INTERNAL_LINK), None);
            }
        }
        let class_runs = parts.into_runs();
        stats.terminal_entries = terms.iter().map(Vec::len).sum();
        let terminal_runs: Vec<(GroupKind, ClassRun)> = terms
            .into_iter()
            .enumerate()
            .flat_map(|(kind, list)| {
                coalesce(list)
                    .into_iter()
                    .map(move |run| (GroupKind::of(kind as u8), run))
            })
            .collect();
        stats.exposed_runs = exposed.iter().map(Vec::len).sum();
        stats.lanes = lanes;
        stats.classes = class_runs.class_count();
        stats.class_runs = class_runs.len();
        stats.terminal_runs = terminal_runs.len();
        stats.irregular_lists = irregular;
        stats.direct_links = direct;
        Ok(HopRunsOf {
            exposed,
            class_runs,
            terminal_runs,
            direct,
            unsupported,
            stats,
        })
    }
}

/// Close the `len` lanes where two runs with patterns `pa`, `pb` and locators `la`, `lb` meet.
#[allow(clippy::too_many_arguments)]
fn close_range(
    table: &PathTable,
    shapes: &[Shape],
    acc: &mut Acc,
    pa: u32,
    pb: u32,
    la: Loc,
    lb: Loc,
    len: u64,
) {
    // The lanes of a pair of patterns over `len` bits, once: the same pair meets again and again.
    let lanes = match acc.lane_memo.get(&(pa, pb, len)) {
        Some(found) => Arc::clone(found),
        None => {
            let (a, b) = (table.pat_of(pa), table.pat_of(pb));
            let lane_cycle = super::paths::period_lcm(a.len() as u64, b.len() as u64).min(len);
            let mut lanes: Vec<Lane> = Vec::with_capacity(lane_cycle as usize);
            for i in 0..lane_cycle {
                let (lane, bad) = lane_of(
                    table,
                    shapes,
                    a[(i % a.len() as u64) as usize],
                    &[],
                    b[(i % b.len() as u64) as usize],
                );
                if let (Some(why), None) = (bad, &acc.unsupported) {
                    acc.unsupported = Some(why);
                }
                lanes.push(lane);
            }
            let lanes = Arc::new(lanes);
            acc.lane_memo.insert((pa, pb, len), Arc::clone(&lanes));
            lanes
        }
    };
    // The lane kind has the period of `lanes`, the sites of the two ends their own periods: over
    // the least common period the lanes at one position repeat with the sites moved by a constant.
    let (sites_a, sites_b) = (table.pat_of(la.pat), table.pat_of(lb.pat));
    let (pa_len, pb_len) = (sites_a.len() as u64, sites_b.len() as u64);
    let cycle = super::paths::period_lcm(
        super::paths::period_lcm(lanes.len() as u64, pa_len.max(1)),
        pb_len.max(1),
    )
    .min(len);
    let site = |loc: Loc, pat: &[u32], i: u64| -> i64 {
        let period = pat.len() as u64;
        let at = u64::from(loc.phase) + i;
        (loc.base + loc.adv * (at / period) + u64::from(pat[(at % period) as usize])) as i64
    };
    // Each position occurs once when the cycle spans the range.
    if cycle == len
        && len > 1
        && acc.parts.rows.is_empty()
        && acc.parts.words.record((pa, pb, len), la, lb, &lanes, |r| {
            (site(la, &sites_a, r), site(lb, &sites_b, r))
        })
    {
        acc.lanes += len;
        return;
    }
    let (step_a, step_b) = if cycle == len {
        (0, 0)
    } else {
        (
            (la.adv * (cycle / pa_len)) as i64,
            (lb.adv * (cycle / pb_len)) as i64,
        )
    };
    for r in 0..cycle {
        let count = (len - r).div_ceil(cycle);
        let (x0, y0) = (site(la, &sites_a, r), site(lb, &sites_b, r));
        match lanes[(r % lanes.len() as u64) as usize] {
            Lane::Class { fwd, rev } => acc.class_lanes(fwd, rev, x0, y0, (step_a, step_b), count),
            Lane::Anchor { link } => {
                acc.lanes += count;
                acc.terminal_lanes(0, link, x0, y0, (step_a, step_b), count);
            }
            Lane::AnchorSecond { link } => {
                acc.lanes += count;
                acc.terminal_lanes(0, link, y0, x0, (step_b, step_a), count);
            }
            Lane::Direct { link } => {
                acc.lanes += count;
                acc.direct += count;
                acc.terminal_lanes(
                    GroupKind::Direct as u8,
                    link,
                    x0,
                    y0,
                    (step_a, step_b),
                    count,
                );
                acc.terminal_lanes(
                    GroupKind::SelfEnd as u8,
                    link,
                    x0,
                    x0,
                    (step_a, step_a),
                    count,
                );
            }
            Lane::Dangling | Lane::Unsupported => acc.lanes += count,
        }
    }
}

/// The per-bit loop the runs of [`close_range`] replace: the test oracle.
#[cfg(test)]
fn close_range_by_bits(
    table: &PathTable,
    shapes: &[Shape],
    acc: &mut Acc,
    pa: u32,
    pb: u32,
    la: Loc,
    lb: Loc,
    len: u64,
) {
    let (a, b) = (table.pat_of(pa), table.pat_of(pb));
    let (mut sa, mut sb) = (LocIter::new(table, la), LocIter::new(table, lb));
    for i in 0..len {
        let (lane, _) = lane_of(
            table,
            shapes,
            a[(i % a.len() as u64) as usize],
            &[],
            b[(i % b.len() as u64) as usize],
        );
        acc.lane(lane, sa.next().expect("sites"), sb.next().expect("sites"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composite_port_binding_identifies_its_switch() {
        let switch = Composite {
            port_site: HashMap::from([("uplink".into(), 1)]),
            ..Composite::default()
        };
        assert_eq!(switch.chip_site("tray", "uplink").unwrap(), 1);
        assert_eq!(
            switch
                .chip_site("tray", "downlink")
                .unwrap_err()
                .to_string(),
            "port downlink of the composite switch tray is bound to no chip"
        );
    }

    fn table() -> PathTable {
        PathTable::new()
    }

    fn sites(table: &PathTable, loc: Loc, n: u64) -> Vec<u64> {
        LocIter::new(table, loc).take(n as usize).collect()
    }

    fn run(table: &PathTable, base: u64, adv: u64, pat: &[u32]) -> Loc {
        Loc {
            base,
            adv,
            period: pat.len() as u32,
            phase: 0,
            pat: table.pat(pat),
        }
    }

    fn half(lo: u64, hi: u64, signature: u32, loc: Loc) -> HopRun {
        HopRun {
            lo,
            hi,
            kind: PKind::Half(signature),
            loc,
        }
    }

    #[test]
    fn translated_half_group_preserves_wrapping_phase_and_translated_sites() {
        let t = table();
        let signature = t.pat(&[11, 17]);
        let locator = Loc {
            base: 100,
            adv: 5,
            period: 3,
            phase: 2,
            pat: t.pat(&[0, 2, 1]),
        };
        let runs = [0u64, 1, 2, 3]
            .into_iter()
            .map(|i| {
                half(
                    i * 4,
                    (i + 1) * 4,
                    signature,
                    Loc {
                        base: locator.base + i * 10,
                        ..locator
                    },
                )
            })
            .collect::<Vec<_>>();
        let expected = runs
            .iter()
            .flat_map(|r| sites(&t, r.loc, r.hi - r.lo))
            .collect::<Vec<_>>();
        let (end, merged) = translated_half_group(&t, &runs, 0);
        assert_eq!(end, runs.len());
        let merged = merged.expect("four translated runs should become one locator period");
        assert_eq!((merged.lo, merged.hi), (0, 16));
        assert_eq!(merged.kind, PKind::Half(signature));
        assert_eq!(sites(&t, merged.loc, merged.hi - merged.lo), expected);
        assert_eq!(coalesce_translated_half_runs(&t, runs.clone()), [merged]);
    }

    #[test]
    fn translated_half_group_materializes_only_when_run_count_covers_pattern_cost() {
        let t = table();
        let signature = t.pat(&(0..16).collect::<Vec<_>>());
        let loc = run(&t, 7, 0, &[0]);
        let runs = (0u64..16)
            .map(|i| {
                half(
                    i * 16,
                    (i + 1) * 16,
                    signature,
                    Loc {
                        base: 7 + i * 2,
                        ..loc
                    },
                )
            })
            .collect::<Vec<_>>();
        let expected = runs
            .iter()
            .flat_map(|r| sites(&t, r.loc, r.hi - r.lo))
            .collect::<Vec<_>>();
        let (end, merged) = translated_half_group(&t, &runs, 0);
        let merged = merged.expect("sixteen sites replace sixteen run records");
        assert_eq!(end, 16);
        assert_eq!((merged.loc.period, merged.loc.adv), (16, 2));
        assert_eq!(sites(&t, merged.loc, merged.hi - merged.lo), expected);
    }

    #[test]
    fn translated_half_group_consumes_rejected_spans_once_and_preserves_them() {
        let t = table();
        let sig = t.pat(&[1, 2]);
        let other_sig = t.pat(&[1, 3]);
        let loc = run(&t, 20, 0, &[0]);
        let mk = |lo, hi, signature, base| half(lo, hi, signature, Loc { base, ..loc });

        let gaps = vec![mk(0, 2, sig, 20), mk(3, 5, sig, 22)];
        assert_eq!(translated_half_group(&t, &gaps, 0), (1, None));
        let different = vec![mk(0, 2, sig, 20), mk(2, 4, other_sig, 22)];
        assert_eq!(translated_half_group(&t, &different, 0), (1, None));
        let different_locators = vec![
            mk(0, 2, sig, 20),
            half(
                2,
                4,
                sig,
                Loc {
                    pat: t.pat(&[3]),
                    base: 22,
                    ..loc
                },
            ),
        ];
        assert_eq!(translated_half_group(&t, &different_locators, 0), (1, None));
        let partial = vec![mk(0, 3, sig, 20), mk(3, 6, sig, 22), mk(6, 9, sig, 24)];
        assert_eq!(translated_half_group(&t, &partial, 0).0, 3);
        assert!(translated_half_group(&t, &partial, 0).1.is_none());

        let changed_stride = vec![mk(0, 4, sig, 20), mk(4, 8, sig, 22), mk(8, 12, sig, 25)];
        assert_eq!(translated_half_group(&t, &changed_stride, 0).0, 2);
        assert_eq!(
            coalesce_translated_half_runs(&t, changed_stride.clone()),
            changed_stride
        );
        let reversed = vec![mk(0, 2, sig, 22), mk(2, 4, sig, 20)];
        assert_eq!(translated_half_group(&t, &reversed, 0), (1, None));
    }

    #[test]
    fn huge_unchanged_spans_are_not_materialized_or_rejoined_by_postpass() {
        let t = table();
        let signature = t.pat(&[1]);
        let loc = run(&t, 5, 0, &[0]);
        let width = 1u64 << 40;
        let runs = vec![
            half(0, width, signature, loc),
            half(width, width * 2, signature, loc),
        ];
        assert_eq!(translated_half_group(&t, &runs, 0), (2, None));
        assert_eq!(coalesce_translated_half_runs(&t, runs.clone()), runs);
    }

    #[test]
    fn a_locator_through_two_lifts_and_a_clip() {
        let t = PathTable::new();
        // Two sites per group, groups four sites apart: 10 11 14 15 18 19.
        let a = run(&t, 10, 4, &[0, 1]);
        assert_eq!(sites(&t, a, 6), [10, 11, 14, 15, 18, 19]);
        // A cell at 3 below a cell at 100, then a clip that drops three bits.
        let up = a.lift(3).lift(100);
        assert_eq!(sites(&t, up, 6), [113, 114, 117, 118, 121, 122]);
        let clipped = up.advance(3);
        assert_eq!(sites(&t, clipped, 3), [118, 121, 122]);
        assert_eq!(clipped.first(&t), 118);
        // Clipping a whole number of periods keeps the pattern and moves the base.
        let by_period = up.advance(4);
        assert_eq!((by_period.phase, by_period.base), (0, 121 + 0 - 0));
        assert_eq!(sites(&t, by_period, 2), [121, 122]);
        // The clip of a clip is the clip of the sum.
        assert_eq!(up.advance(1).advance(2), up.advance(3));
    }

    #[test]
    fn two_runs_join_only_when_the_second_continues_the_first() {
        let t = PathTable::new();
        let first = run(&t, 0, 2, &[0]);
        // Three bits on sites 0 2 4: the next bit is behind site 6.
        assert!(first.continues(3, run(&t, 6, 2, &[0])));
        assert!(
            !first.continues(3, run(&t, 7, 2, &[0])),
            "a gap in the sites"
        );
        assert!(!first.continues(3, run(&t, 6, 4, &[0])), "another stride");
        assert!(
            !first.continues(3, run(&t, 6, 2, &[0, 0])),
            "another pattern of the group"
        );
        // Inside a group: two bits per group of 4 sites, a run of 3 bits ends mid-group.
        let pairs = run(&t, 0, 4, &[0, 1]);
        assert!(
            !pairs.continues(3, run(&t, 4, 4, &[0, 1])),
            "a group cut in two"
        );
        let mid = pairs.advance(3);
        assert_eq!((mid.base, mid.phase), (4, 1));
        assert!(pairs.continues(3, mid));
        assert!(pairs.continues(4, run(&t, 8, 4, &[0, 1])));
    }

    #[test]
    fn the_smallest_locator_is_fitted_to_a_list_of_sites() {
        let t = PathTable::new();
        let mut irregular = 0;
        let sites_list = [7u64, 8, 11, 12, 15, 16];
        let loc = Loc::fit(&t, &sites_list, &mut irregular);
        assert_eq!((loc.period, loc.adv, irregular), (2, 4, 0));
        assert_eq!(sites(&t, loc, 6), sites_list);
        // No period: the whole list is the pattern, and it is counted.
        let odd = [5u64, 9, 6, 20];
        let loc = Loc::fit(&t, &odd, &mut irregular);
        assert_eq!(irregular, 1);
        assert_eq!(sites(&t, loc, 4), odd);
        // One site behind every bit.
        let one = Loc::fit(&t, &[9, 9, 9], &mut irregular);
        assert_eq!((one.period, one.adv, one.base), (1, 0, 9));
    }

    #[test]
    fn a_crossbar_of_two_ports_is_never_a_hub() {
        use ComponentKind::{Computer, Switch};
        assert_eq!(shape_of(Switch, 3, 0, false, false), Ok(Shape::Hub));
        assert_eq!(shape_of(Switch, 64, 0, false, true), Ok(Shape::Hub));
        // Two ports: a chain of two distinct neighbours, not contracted as a hub (and not
        // modelled: the design is outside the skeleton).
        assert_eq!(shape_of(Switch, 2, 0, false, false), Ok(Shape::Hub));
        assert_eq!(shape_of(Switch, 1, 0, false, false), Ok(Shape::Terminal));
        assert_eq!(shape_of(Computer, 8, 0, false, false), Ok(Shape::Terminal));
        // A computer with NVLink ports is an envelope only when the design has a view.
        assert_eq!(shape_of(Computer, 8, 4, false, true), Ok(Shape::Terminal));
        assert!(shape_of(Computer, 8, 4, false, false).is_err());
        assert_eq!(shape_of(Switch, 8, 0, true, true), Ok(Shape::Terminal));
    }

    #[test]
    fn natural_order_puts_2_before_10() {
        let mut names = vec!["halls[10]", "halls[2]", "halls[1]", "halls[100]", "a"];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(
            names,
            ["a", "halls[1]", "halls[2]", "halls[10]", "halls[100]"]
        );
    }
}

#[cfg(test)]
mod class_run_tests {
    use super::*;

    fn class(lo: u32, hi: u32) -> LocalClass {
        LocalClass {
            lo,
            hi,
            link: 7,
            lanes: 1,
        }
    }

    fn expanded(runs: &[ClassRun]) -> Vec<LocalClass> {
        runs.iter().flat_map(ClassRun::expand).collect()
    }

    #[test]
    fn closure_coalesces_in_the_original_allocation() {
        let mut parts = Vec::with_capacity(128);
        for i in 0..72 {
            parts.push(RunPart::single(LocalClass {
                lo: i,
                hi: i * i,
                link: i,
                lanes: 1 + u64::from(i % 2),
            }));
        }
        let allocation = parts.as_ptr();
        let parts = coalesce_parts(parts);
        assert_eq!(parts.len(), 72);
        assert_eq!(parts.as_ptr(), allocation);
    }

    #[test]
    fn equal_class_keys_retain_the_encounter_order_of_signed_shapes() {
        let right = RunPart {
            lo: 1,
            hi: 99,
            link: 3,
            lanes: 2,
            offsets: vec![0, 8],
            dims: vec![(1, -2, 0, 4)],
        };
        let left = RunPart {
            offsets: vec![0, 7],
            ..right.clone()
        };
        let mut merged_left = left.clone();
        merged_left.lanes = 4;
        assert_eq!(
            coalesce_parts(vec![right.clone(), left.clone(), left.clone()]),
            [right.clone(), merged_left]
        );
        assert_eq!(
            coalesce_parts(vec![left.clone(), right.clone(), left.clone()]),
            [left.clone(), right, left]
        );
    }

    #[test]
    fn closed_classes_store_default_offsets_without_heap_vectors() {
        assert!(std::mem::size_of::<ClassOrigin>() <= std::mem::size_of::<RunPart>() / 2);
        let mut closed = ClosedClasses::default();
        let mut raw = Vec::new();
        for i in 0..10_000 {
            let origin = (i / 2, i % 512, 7);
            closed.push(origin, None);
            raw.push(RunPart::single(LocalClass {
                lo: origin.0,
                hi: origin.1,
                link: origin.2,
                lanes: 1,
            }));
        }
        assert_eq!(closed.len(), raw.len());
        assert!(closed.dimensions.is_empty());
        assert_eq!(closed.materialized_bundles(), coalesce_parts(raw));
    }

    #[test]
    fn closed_classes_keep_order_and_signed_dimensions_across_lane_bundles() {
        let a = ((1, 64, 7), Some((2, -3, 0, 5)));
        let b = ((1, 64, 7), Some((-2, 7, 0, 3)));
        let c = ((7, 8, 13), None);
        let d = ((7, 8, 14), None);
        let e = ((1, 64, 9), Some((2, -3, 0, 5)));
        let compare = |rows: Vec<((u32, u32, u32), Option<Dimension>)>| {
            let mut closed = ClosedClasses::default();
            let mut raw = Vec::new();
            for (origin, dimension) in rows {
                closed.push(origin, dimension);
                raw.push(RunPart {
                    lo: origin.0,
                    hi: origin.1,
                    link: origin.2,
                    lanes: 1,
                    offsets: vec![0],
                    dims: dimension.into_iter().collect(),
                });
            }
            let closed = closed.materialized_bundles();
            assert_eq!(closed, coalesce_parts(raw));
            closed
        };
        assert_ne!(
            compare(vec![a, b, a, c, d, e]),
            compare(vec![a, a, b, c, d, e])
        );
        let mut seed = 12_345u64;
        let input = (0..12_288)
            .map(|i| {
                seed = 48_271 * seed % 2_147_483_647;
                let origin = (seed as u32 % 100, seed as u32 % 140, i % 5);
                (origin, seed.is_multiple_of(7).then_some((-1, 1, 0, 5)))
            })
            .collect();
        compare(input);
    }

    /// A line of `n` cells joined neighbour to neighbour, sorted by (lo, hi, link).
    fn line(n: u32) -> Vec<LocalClass> {
        (0..n - 1).map(|i| class(i, i + 1)).collect()
    }

    /// The same, closed into a ring: the closing link is `(0, n - 1)` and sorts after `(0, 1)`.
    fn ring(n: u32) -> Vec<LocalClass> {
        let mut all = line(n);
        all.push(class(0, n - 1));
        all.sort_unstable();
        all
    }

    /// Every left hub joined to every right hub: `m` x `m` links.
    fn bipartite(m: u32) -> Vec<LocalClass> {
        let mut all = Vec::new();
        for i in 0..m {
            for j in 0..m {
                all.push(class(i, m + j));
            }
        }
        all
    }

    #[test]
    fn the_runs_expand_to_the_classes_they_came_from() {
        for input in [
            line(2),
            line(10),
            ring(10),
            ring(3),
            bipartite(7),
            Vec::new(),
        ] {
            assert_eq!(expanded(&encode_runs(input.iter().copied())), input);
        }
        let mut odd: Vec<LocalClass> = [(0, 1, 1), (0, 5, 1), (1, 2, 2), (2, 3, 2), (4, 9, 1)]
            .iter()
            .map(|&(lo, hi, lanes)| LocalClass {
                lo,
                hi,
                link: 7,
                lanes,
            })
            .collect();
        odd.sort_unstable();
        assert_eq!(expanded(&encode_runs(odd.iter().copied())), odd);
    }

    #[test]
    fn a_line_and_a_ring_are_a_constant_number_of_runs() {
        let counts = |f: fn(u32) -> Vec<LocalClass>| -> Vec<usize> {
            [10u32, 1000, 1_000_000]
                .iter()
                .map(|&n| encode_runs(f(n)).len())
                .collect()
        };
        let lines = counts(line);
        assert!(lines.iter().all(|&c| c == 1), "{lines:?}");
        let rings = counts(ring);
        assert!(rings.windows(2).all(|w| w[0] == w[1]), "{rings:?}");
        assert!(rings[0] <= 3, "{rings:?}");
    }

    /// The shape of the reduced 2GW's datacenter term: two classes at each pair of hubs, the links
    /// numbered in the order the lanes closed, so they step by a constant along the pairs.
    fn two_links_per_pair(rows: u32, columns: u32) -> Vec<LocalClass> {
        let mut all = Vec::new();
        for r in 0..rows {
            for c in 0..columns {
                let base = 2881 + 16 * c + 4000 * r;
                for link in [base, base + 2] {
                    all.push(LocalClass {
                        lo: r,
                        hi: 1408 + c,
                        link,
                        lanes: 1,
                    });
                }
            }
        }
        all
    }

    #[test]
    fn links_numbered_in_closing_order_are_an_arithmetic_progression_along_a_run() {
        for (rows, columns) in [(1u32, 24u32), (3, 24), (50, 1000)] {
            let input = two_links_per_pair(rows, columns);
            let runs = encode_runs(input.iter().copied());
            assert_eq!(expanded(&runs), input, "{rows} x {columns}");
            assert_eq!(runs.len(), 1, "{rows} x {columns}: {} runs", runs.len());
            assert_eq!(runs[0].parts[0].offsets, vec![0, 2]);
        }
    }

    #[test]
    fn a_pair_with_different_lane_counts_or_a_gap_in_the_progression_splits_the_run() {
        let mut input = two_links_per_pair(1, 6);
        input[7].link += 5;
        let runs = encode_runs(input.iter().copied());
        assert_eq!(expanded(&runs), input);
        assert!(runs.len() >= 2);
    }

    /// The reduced 2GW's datacenter term: per low hub three stretches (2, 16 and 18 pairs, two
    /// links each, links stepping by 15 or 16), the same three at the next low hub moved by (1, 18).
    fn rows_of_three_stretches(rows: u32) -> Vec<LocalClass> {
        let mut all = Vec::new();
        for r in 0..rows {
            let stretches = [
                (1408u32, 2u32, 2881u32, 15u32),
                (1410, 16, 2912, 16),
                (1984, 18, 3168, 16),
            ];
            for (hi0, pairs, link0, step) in stretches {
                for c in 0..pairs {
                    for offset in [0, 2] {
                        all.push(LocalClass {
                            lo: r,
                            hi: hi0 + 18 * r + c,
                            link: link0 + step * c + offset,
                            lanes: 1,
                        });
                    }
                }
            }
        }
        all
    }

    #[test]
    fn a_row_that_breaks_into_three_stretches_repeats_as_one_run() {
        for rows in [2u32, 3, 256, 5000] {
            let input = rows_of_three_stretches(rows);
            let runs = encode_runs(input.iter().copied());
            if rows <= 256 {
                assert_eq!(expanded(&runs), input, "{rows} rows");
            }
            assert_eq!(runs.len(), 1, "{rows} rows: {} runs", runs.len());
            assert_eq!(runs[0].parts.len(), 3);
            assert_eq!(runs[0].repetitions(), u64::from(rows));
        }
    }

    #[test]
    fn sorted_closed_classes_add_overlapping_lanes_and_order_signed_spans() {
        for signed_span in [false, true] {
            let mut closed = ClosedClasses::default();
            closed.push((1, 7, 3), None);
            closed.push((1, 7, 1), None);
            closed.push((1, 7, 3), None);
            if signed_span {
                closed.push((2, 7, 3), Some((-1, 0, 0, 2)));
            }
            let runs = HopRunsOf {
                class_runs: closed.into_runs(),
                ..Default::default()
            };
            let mut expected = vec![
                LocalClass {
                    lo: 1,
                    hi: 7,
                    link: 1,
                    lanes: 1,
                },
                LocalClass {
                    lo: 1,
                    hi: 7,
                    link: 3,
                    lanes: if signed_span { 3 } else { 2 },
                },
            ];
            if signed_span {
                expected.push(LocalClass {
                    lo: 2,
                    hi: 7,
                    link: 3,
                    lanes: 1,
                });
            }
            assert_eq!(runs.class_runs.sorted, !signed_span);
            assert_eq!(runs.classes().collect::<Vec<_>>(), expected);
        }
    }

    #[test]
    fn packed_class_runs_keep_signed_axes_repeats_and_raw_order() {
        let simple: Vec<_> = (0..3)
            .map(|i| LocalClass {
                lo: 100 + i,
                hi: 200 - i,
                link: 600 - 3 * i,
                lanes: 15,
            })
            .collect();
        let repeated = rows_of_three_stretches(12);
        let shifted = |value: LocalClass| LocalClass {
            lo: value.lo + 200,
            hi: value.hi + 300,
            link: value.link + 400,
            ..value
        };
        let input: Vec<_> = repeated
            .iter()
            .copied()
            .chain(simple.iter().copied())
            .chain(repeated.iter().copied().map(shifted))
            .collect();
        let raw = encode_runs(input.iter().copied());
        let packed = ClassRuns::coalesce(input.iter().copied().map(RunPart::single).collect());
        assert_eq!(packed.len(), 3);
        assert_eq!(packed.class_count(), input.len());
        assert_eq!(packed.expand().collect::<Vec<_>>(), input);
        assert_eq!(packed.as_slice(), raw);
        assert_eq!(packed[1].parts[0].dims, [(1, -1, -3, 3)]);
        assert_eq!(packed[0].parts.len(), 3);
        assert_eq!(packed[2].repeat.len(), 1);
        assert_eq!(
            (&packed).into_iter().collect::<Vec<_>>(),
            raw.iter().collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_complete_bipartite_pattern_is_one_two_dimensional_run() {
        for m in [3u32, 30, 1000] {
            let runs = encode_runs(bipartite(m));
            assert_eq!(runs.len(), 1, "m = {m}");
            assert_eq!(runs[0].parts[0].dims.len(), 2, "m = {m}");
            assert_eq!(runs[0].len(), u64::from(m) * u64::from(m));
        }
    }

    // -----------------------------------------------------------------------------------------
    // `close_range` emits runs, not one entry per bit.

    fn new_acc() -> Acc {
        Acc {
            parts: ClosedClasses::default(),
            terms: Default::default(),
            direct: 0,
            lanes: 0,
            unsupported: None,
            lane_memo: HashMap::new(),
        }
    }

    /// The classes a closing met, sorted, the lanes of one class added (what the term held).
    fn canonical(acc: &Acc) -> Vec<LocalClass> {
        let mut all: Vec<LocalClass> = acc
            .parts
            .views()
            .flat_map(|part| part.expand((0, 0, 0)))
            .collect();
        all.sort_unstable();
        let mut kept: Vec<LocalClass> = Vec::new();
        for c in all {
            match kept.last_mut() {
                Some(last) if (last.lo, last.hi, last.link) == (c.lo, c.hi, c.link) => {
                    last.lanes += c.lanes;
                }
                _ => kept.push(c),
            }
        }
        kept
    }

    /// The groups the terminal lanes of an accumulator make (what the term held before runs).
    fn canonical_groups(acc: &Acc) -> Vec<TermGroup> {
        let mut lanes = Vec::new();
        for (kind, list) in acc.terms.iter().enumerate() {
            for part in list {
                for c in part.expand_shifted((0, 0, 0)) {
                    lanes.push((c.lo, kind as u8, c.link, c.hi, c.lanes));
                }
            }
        }
        groups_of(lanes)
    }

    /// Hubs with the half ids `h[0..n]`: every half is the end of a different block type.
    fn hubs(table: &PathTable, n: u32) -> (Vec<u32>, Vec<Shape>) {
        let ids = (0..n)
            .map(|t| table.half((TermKey(t), 0), &[]))
            .collect::<Vec<_>>();
        (ids, vec![Shape::Hub; n as usize])
    }

    #[test]
    fn close_range_equals_the_per_bit_loop_on_every_small_shape() {
        let t = PathTable::new();
        let (ids, mut shapes) = hubs(&t, 7);
        // Two of the halves are devices with no crossbar: terminal lanes, anchored either way.
        shapes[5] = Shape::Terminal;
        shapes[6] = Shape::Terminal;
        let patterns: [&[usize]; 4] = [&[0], &[0, 1], &[2, 3, 4], &[0, 5, 6, 1]];
        // (base, adv, pattern offsets, phase)
        let locs: [(u64, u64, &[u32], u32); 5] = [
            (0, 1, &[0], 0),
            (10, 4, &[0, 1], 0),
            (10, 4, &[0, 1], 1),
            (900, 3, &[0, 2, 3], 2),
            (500, 0, &[0, 1, 2, 3, 4], 3),
        ];
        let mut met = 0;
        for pa in patterns {
            for pb in patterns {
                for la in locs {
                    for lb in locs {
                        for len in [1u64, 2, 5, 12, 60, 97] {
                            let pat_a = t.pat(&pa.iter().map(|&i| ids[i]).collect::<Vec<_>>());
                            let pat_b = t.pat(&pb.iter().map(|&i| ids[i]).collect::<Vec<_>>());
                            let mk = |(base, adv, offsets, phase): (u64, u64, &[u32], u32)| Loc {
                                base,
                                adv,
                                period: offsets.len() as u32,
                                phase: phase % offsets.len() as u32,
                                pat: t.pat(offsets),
                            };
                            let (loc_a, loc_b) = (mk(la), mk(lb));
                            let (mut runs, mut bits) = (new_acc(), new_acc());
                            close_range(&t, &shapes, &mut runs, pat_a, pat_b, loc_a, loc_b, len);
                            close_range_by_bits(
                                &t, &shapes, &mut bits, pat_a, pat_b, loc_a, loc_b, len,
                            );
                            assert_eq!(
                                canonical(&runs),
                                canonical(&bits),
                                "{pa:?} {pb:?} {la:?} {lb:?} {len}"
                            );
                            assert_eq!(runs.lanes, bits.lanes);
                            assert_eq!(runs.direct, bits.direct);
                            assert_eq!(
                                canonical_groups(&runs),
                                canonical_groups(&bits),
                                "groups: {pa:?} {pb:?} {la:?} {lb:?} {len}"
                            );
                            met += 1;
                        }
                    }
                }
            }
        }
        assert!(met > 1000);
    }

    #[test]
    fn the_runs_of_a_closing_do_not_grow_with_the_bits() {
        let t = PathTable::new();
        let (ids, mut shapes) = hubs(&t, 5);
        // The third half is a terminal: some lanes are terminal lanes, anchored at either end.
        shapes[2] = Shape::Terminal;
        let pat_a = t.pat(&[ids[0], ids[1]]);
        let pat_b = t.pat(&[ids[2], ids[3], ids[4]]);
        // Two sets of sites that never cross: a gap of 50 groups between them.
        let loc_a = Loc {
            base: 0,
            adv: 2,
            period: 2,
            phase: 0,
            pat: t.pat(&[0, 1]),
        };
        let loc_b = Loc {
            base: 1_000_000_000,
            adv: 3,
            period: 3,
            phase: 0,
            pat: t.pat(&[0, 1, 2]),
        };
        let mut counts = Vec::new();
        for len in [6_000u64, 60_000, 6_000_000, 600_000_000] {
            let mut acc = new_acc();
            close_range(&t, &shapes, &mut acc, pat_a, pat_b, loc_a, loc_b, len);
            counts.push(acc.parts.len() + acc.terms.iter().map(Vec::len).sum::<usize>());
            assert_eq!(acc.lanes, len);
        }
        assert!(counts.windows(2).all(|w| w[0] == w[1]), "{counts:?}");
    }
}
