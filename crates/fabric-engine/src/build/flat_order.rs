//! Flat order keys (RT-ARCH-814 step 4b.6-1b): the order in which the flat lowering emits the
//! vertices and the edges of the hop graph, as comparable keys computed from the term tree.
//!
//! The hop graph's indices are the emission order of `HopGraphSink::add_vertex` and of its edge
//! rows (`graph_lowering::lower_fabric_contents`). Later pieces reproduce flat tie-breaks (the
//! predecessor of a shortest path by `(distance, vertex index)`, the smallest-index neighbour, the
//! first edge found), so they need to compare two vertices, or two edges, as the flat graph orders
//! them, without lowering and without listing.
//!
//! Vertices, in emission order:
//! 1. the devices in `tier_grouped_devices` order, each with its ports (a computer: NIC ports, then
//!    NVLink ports) and then its `#crossbar` when it has one. That order is the authored order of
//!    the switches, then that of the computers (a Verilog design has no groups), stably sorted by
//!    tier rank, where a device with no tier keeps the rank of the device before it;
//! 2. the crossbars of the projected forwarding owners, in the order of that map (the string order
//!    of the owner's path);
//! 3. the internal vertices, instance by instance (the instances are in the string order of their
//!    owner's path), each instance in the order its topology first meets a terminal.
//!
//! The authored order of devices is the instance order of the block tree: a preorder walk of the
//! cells, children in cell order. A key does not need the number of devices before one: the chain
//! of cell indices from the root compares exactly as the preorder does (an ancestor before what it
//! holds, siblings by index). `halls[10]` and `halls[2]` are two cells of the list, in the order
//! the list gives (the tree lists the cells in the text order of their names, so `halls[10]` comes
//! before `halls[2]`), never by a number read from the name.
//!
//! The tier carry is a fold: per block type and sequence (switches, computers), the first tiers
//! seen and the last tier, and the same for the cells before each cell. The rank of a device with
//! no tier is the tier of the nearest tiered device before it, found by walking up the chain.
use super::constraints::{resolve, Whole};
use super::parts::{bound_of, Bound};
use super::{BuildCx, Fact, LocalCell};
use anyhow::{bail, ensure, Context, Result};
use fabric_model::identifier_escape::escape;
use fabric_model::normalized::TermKey;
use fabric_verilog::specification::{ComponentKind, SwitchTier};
use std::collections::HashMap;

/// The tiers a graph port can have (`fabric_graph::Tier` of a port vertex).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    Leaf,
    Spine,
    Core,
    Compute,
}

/// The two sequences the flat lowering concatenates: the switches, then the computers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Seq {
    Switch = 0,
    Compute = 1,
}

/// What a device type states for the order: its sequence, its tier and its ports.
#[derive(Debug, Clone)]
pub struct DeviceInfo {
    pub seq: Seq,
    /// The tier of its port vertices; `None` for a device with no tier (an NVLink switch, a switch
    /// whose tier is not leaf, spine or core, a computer with no NIC port).
    pub tier: Option<Tier>,
    /// Escaped terminal name to the position of its port vertex among the device's ports.
    pub slots: HashMap<String, u32>,
    pub ports: u32,
    pub nvlink_ports: u32,
    /// Whether the device is an NVLink envelope when the design has an internal topology: a
    /// computer with NVLink ports, or an NVLink switch.
    pub nvlink_envelope: bool,
    /// An NVLink switch: an envelope also with no topology when its tier is `nvlink`.
    pub nvswitch: bool,
    /// The device's specification states the forwarding (`forwarding`): the device itself owns
    /// its NVLink forwarding, as a `device_forwarding` row of the internal topology says.
    pub owns_forwarding: bool,
    /// A composite switch (RT-ARCH-1003): a switch whose two or more chips forward and own its
    /// ports, joined by internal links. It has no `#crossbar`: its ports are ports of the chips'
    /// hubs, which the unit graph holds.
    pub composite: bool,
}

/// The comparable key of a hop vertex: the flat emission order.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum VertexKey {
    /// A port, or the `#crossbar`, of a device: `rank` of the tier group, `seq`, the chain of cell
    /// indices of the device, and the slot (`u32::MAX` for the crossbar).
    Device {
        rank: u32,
        seq: Seq,
        at: Vec<u32>,
        slot: u32,
    },
    /// The crossbar of a forwarding owner, by the owner's path (the map is in string order).
    Forwarder { owner: String },
    /// An internal vertex: the instance's owner path and the position in its emission order.
    Internal { owner: String, local: u32 },
}

impl VertexKey {
    /// The device chain and slot of a port or crossbar key.
    pub fn is_crossbar(&self) -> bool {
        matches!(self, VertexKey::Device { slot, .. } if *slot == u32::MAX)
            || matches!(self, VertexKey::Forwarder { .. })
    }
}

/// Per block type and sequence: what the subtree of one instance holds, for the tier carry.
#[derive(Debug, Clone, Default)]
struct Summary {
    /// Tiers in the order a device of the sequence first has them.
    first_seen: Vec<Tier>,
    /// The tier of the last device with a tier.
    last: Option<Tier>,
}

impl Summary {
    fn then(&mut self, other: &Summary) {
        for tier in &other.first_seen {
            if !self.first_seen.contains(tier) {
                self.first_seen.push(*tier);
            }
        }
        if other.last.is_some() {
            self.last = other.last;
        }
    }
}

/// The first unranked switch in flat vertex order, from the exact switch role of each term.
/// Store the first refusal within each carried tier, then prefer the first tier with a refusal
/// in the order in which the ranked switches appeared. A refusal preceding all ranked switches
/// belongs to the first group and precedes any refusal within that group.
pub(crate) fn first_untiered_switch<T: Copy>(
    root: usize,
    children: &[Vec<usize>],
    switches: &[(Option<Tier>, Option<T>)],
) -> Option<T> {
    #[derive(Clone)]
    struct Choices<T> {
        order: Summary,
        first: [Option<T>; 5],
    }
    fn carry(tier: Option<Tier>) -> usize {
        tier.map_or(0, |tier| tier as usize + 1)
    }
    fn choices<T: Copy>(
        term: usize,
        children: &[Vec<usize>],
        switches: &[(Option<Tier>, Option<T>)],
        seen: &mut [Option<Choices<T>>],
    ) -> Choices<T> {
        if let Some(known) = &seen[term] {
            return known.clone();
        }
        let (tier, unranked) = switches[term];
        let mut result = Choices {
            order: Summary {
                first_seen: tier.into_iter().collect(),
                last: tier,
            },
            first: [None; 5],
        };
        result.first[carry(tier)] = unranked;
        for &child in &children[term] {
            let child = choices(child, children, switches, seen);
            let before = carry(result.order.last);
            result.first[before] = result.first[before].or(child.first[0]);
            for (first, later) in result.first[1..].iter_mut().zip(&child.first[1..]) {
                *first = first.or(*later);
            }
            result.order.then(&child.order);
        }
        seen[term] = Some(result.clone());
        result
    }
    let root = choices(root, children, switches, &mut vec![None; children.len()]);
    root.first[0].or_else(|| {
        root.order
            .first_seen
            .iter()
            .find_map(|&tier| root.first[carry(Some(tier))])
    })
}

/// The tier carry of `tier_grouped_devices`, as a fold over the block types: no list of devices.
///
/// A type is its cells (the type of each, in order) and, per sequence, the tier of the instance
/// itself. The summary of an instance is its own device, then the summaries of its cells; the
/// summary of the cells before cell `c` is kept per type, so the nearest tiered device before an
/// instance is found by walking up its chain of cells.
pub struct TierFold {
    /// The type of each cell, per type.
    children: Vec<Vec<u32>>,
    /// The tier of an instance of the type, per sequence.
    own: Vec<[Option<Tier>; 2]>,
    root: u32,
    /// Per type and sequence: the summary of the subtree of an instance, its own device first.
    subtree: Vec<[Summary; 2]>,
    /// Per type and sequence: the last tier among the subtrees of the cells before cell `c`.
    prefix: Vec<[Vec<Option<Tier>>; 2]>,
    /// The tiers in the order the flat lowering first meets them: switches, then computers.
    first_seen: Vec<Tier>,
}

impl TierFold {
    /// `levels` lists the types children first (the order of `TermIds::levels`).
    pub fn new(
        children: Vec<Vec<u32>>,
        own: Vec<[Option<Tier>; 2]>,
        root: u32,
        levels: &[Vec<u32>],
    ) -> Self {
        let n = children.len();
        let mut subtree: Vec<[Summary; 2]> = vec![Default::default(); n];
        let mut prefix: Vec<[Vec<Option<Tier>>; 2]> = vec![Default::default(); n];
        for level in levels {
            for &term in level {
                let term = term as usize;
                for s in 0..2 {
                    let mut summary = Summary::default();
                    // The root is no instance: it has no device of its own.
                    if term as u32 != root {
                        if let Some(tier) = own[term][s] {
                            summary.first_seen.push(tier);
                            summary.last = Some(tier);
                        }
                    }
                    let mut only_cells = Summary::default();
                    let mut before = Vec::with_capacity(children[term].len() + 1);
                    for &child in &children[term] {
                        before.push(only_cells.last);
                        only_cells.then(&subtree[child as usize][s]);
                        summary.then(&subtree[child as usize][s]);
                    }
                    before.push(only_cells.last);
                    prefix[term][s] = before;
                    subtree[term][s] = summary;
                }
            }
        }
        let mut all = Summary::default();
        all.then(&subtree[root as usize][0]);
        all.then(&subtree[root as usize][1]);
        Self {
            children,
            own,
            root,
            subtree,
            prefix,
            first_seen: all.first_seen,
        }
    }

    /// The tiers in the order the flat lowering first meets them.
    pub fn first_seen(&self) -> &[Tier] {
        &self.first_seen
    }

    /// The tier rank of the device of sequence `seq` at `chain` (pairs of type and cell index from
    /// the root): its own tier's position among the tiers in the order first seen, or, with no
    /// tier, that of the nearest tiered device before it in the sequence of switches then
    /// computers (0 when there is none).
    pub fn rank(&self, seq: Seq, own: Option<Tier>, chain: &[(u32, u32)]) -> u32 {
        let tier = own.or_else(|| self.carried(seq, chain));
        tier.and_then(|t| self.first_seen.iter().position(|seen| *seen == t))
            .unwrap_or(0) as u32
    }

    fn carried(&self, seq: Seq, chain: &[(u32, u32)]) -> Option<Tier> {
        let s = seq as usize;
        for i in (0..chain.len()).rev() {
            let (term, cell) = chain[i];
            if let Some(tier) = self.prefix[term as usize][s][cell as usize] {
                return Some(tier);
            }
            // The instance that holds this cell comes before every cell in it.
            if i > 0 {
                let (parent, parent_cell) = chain[i - 1];
                let holder = self.children[parent as usize][parent_cell as usize];
                if let Some(tier) = self.own[holder as usize][s] {
                    return Some(tier);
                }
            }
        }
        match seq {
            Seq::Switch => None,
            Seq::Compute => self.subtree[self.root as usize][0].last,
        }
    }
}

/// The lookup object of [`FlatVertexKey`].
pub struct VertexOrder {
    devices: Vec<Option<DeviceInfo>>,
    fold: TierFold,
}

pub struct FlatVertexKey;

fn tier_of(info: &Option<DeviceInfo>, seq: Seq) -> Option<Tier> {
    info.as_ref().filter(|d| d.seq == seq).and_then(|d| d.tier)
}

/// A device type's facts, from its bound specification.
fn device_info(cx: &BuildCx<'_>, term: TermKey) -> Result<Option<DeviceInfo>> {
    let bound = cx.get::<Bound>(term)?;
    let Some(bound) = bound_of(&bound) else {
        return Ok(None);
    };
    let Some(mut info) = device_info_of(bound)? else {
        return Ok(None);
    };
    // A composite switch (RT-ARCH-1003) is told by its topology, which needs the build context.
    info.composite = info.seq == Seq::Switch && !info.nvswitch && is_composite(cx, term)?;
    Ok(Some(info))
}

/// Whether a part is a forwarding NVLink chip (`Component::is_nvlink_chip` of the flat
/// lowering): a network ASIC that forwards and whose terminals are all NVLink. Its `#crossbar` is
/// the hub of the ports of the envelope that export to it.
pub fn is_nvlink_chip(bound: &fabric_verilog::specification::BoundSpecification) -> bool {
    use fabric_verilog::specification as spec;
    let s = &bound.specification;
    s.kind == ComponentKind::NetworkAsic
        && s.forwarding.is_some()
        && !s.terminals.is_empty()
        && s.terminals.iter().all(|t| {
            !t.modes.is_empty()
                && t.modes
                    .iter()
                    .all(|m| bound.modes[m].protocol == spec::Protocol::Nvlink)
        })
}

impl DeviceInfo {
    /// An NVLink envelope: its ports are owned by the chips inside it. An NVLink switch is one
    /// in every design; a computer with NVLink ports only with an internal topology view.
    pub fn is_envelope(&self, view: bool) -> bool {
        self.nvswitch || (self.nvlink_envelope && view)
    }

    /// Whether the device has a `#crossbar` of its own: the one rule of the flat lowering
    /// (`graph_lowering.rs`), shared by the term graph's derivation. `view`: the design has an
    /// internal topology view (an NVLink envelope has no crossbar of its own, an NVLink switch
    /// never has one); `composite`: the switch is composite (RT-ARCH-1003: two or more chips
    /// forward and the links between them join its ports, so no tray crossbar).
    pub fn has_crossbar(&self, view: bool, composite: bool) -> bool {
        if composite {
            return false;
        }
        if self.is_envelope(view) {
            // An envelope has no crossbar of the ports' own, but when its specification states
            // the forwarding (`device_forwarding`: the device is the owner) the owner's
            // `#crossbar` is named after the device and joins its ports. An envelope whose chips
            // forward has the chips' crossbars instead.
            return self.owns_forwarding && self.ports >= 1;
        }
        match self.seq {
            Seq::Switch => self.ports >= 2,
            Seq::Compute => self.nvlink_ports > 0 && self.ports + self.nvlink_ports >= 2,
        }
    }
}

/// A device type's facts from its bound specification; `None` for a part that is no device.
pub fn device_info_of(
    bound: &fabric_verilog::specification::BoundSpecification,
) -> Result<Option<DeviceInfo>> {
    let specification = &bound.specification;
    let seq = match specification.kind {
        ComponentKind::Switch => Seq::Switch,
        ComponentKind::Computer => Seq::Compute,
        _ => return Ok(None),
    };
    let (ports, nvlink) = crate::verilog::port_banks("", bound)?;
    let mut slots = HashMap::new();
    for (i, port) in ports.iter().enumerate() {
        slots.insert(port.path[1..].to_owned(), i as u32);
    }
    // A switch's own NVLink bank is not lowered as ports; a computer's follows its NIC ports.
    if seq == Seq::Compute {
        for (i, port) in nvlink.iter().enumerate() {
            slots.insert(port.path[1..].to_owned(), (ports.len() + i) as u32);
        }
    }
    let nvswitch = seq == Seq::Switch && specification.switch_tier == Some(SwitchTier::Nvlink);
    let tier = match seq {
        Seq::Compute => (!ports.is_empty()).then_some(Tier::Compute),
        Seq::Switch if nvswitch => None,
        Seq::Switch => match specification.switch_tier {
            Some(SwitchTier::Leaf) => Some(Tier::Leaf),
            Some(SwitchTier::Spine) => Some(Tier::Spine),
            Some(SwitchTier::Core) => Some(Tier::Core),
            _ => None,
        },
    };
    Ok(Some(DeviceInfo {
        seq,
        tier,
        slots,
        ports: ports.len() as u32,
        nvlink_ports: nvlink.len() as u32,
        nvlink_envelope: (seq == Seq::Compute && !nvlink.is_empty()) || nvswitch,
        nvswitch,
        owns_forwarding: specification.forwarding.is_some(),
        composite: false,
    }))
}

/// Whether the switch type at `term` owns a topology instance of a composite switch's chips.
fn is_composite(cx: &BuildCx<'_>, term: TermKey) -> Result<bool> {
    Ok(cx
        .get::<super::internal::TermPhysicalTopology>(term)?
        .as_ref()
        .as_ref()
        .is_some_and(|body| body.instance().has_composite_chips()))
}

impl Fact for FlatVertexKey {
    type Key = Whole;
    type Value = VertexOrder;
    const NAME: &'static str = "FlatVertexKey";

    fn compute(cx: &BuildCx<'_>, _: Whole) -> Result<VertexOrder> {
        let ids = cx.ids();
        let mut devices = Vec::with_capacity(ids.len());
        for term in ids.keys() {
            devices.push(device_info(cx, term)?);
        }
        let children: Vec<Vec<u32>> = ids
            .keys()
            .map(|term| {
                (0..ids.block(term).cells.len())
                    .map(|c| ids.child(term, LocalCell(c as u32)).0)
                    .collect()
            })
            .collect();
        let own: Vec<[Option<Tier>; 2]> = devices
            .iter()
            .map(|d| [tier_of(d, Seq::Switch), tier_of(d, Seq::Compute)])
            .collect();
        let levels: Vec<Vec<u32>> = ids
            .levels()
            .iter()
            .map(|level| level.iter().map(|t| t.0).collect())
            .collect();
        Ok(VertexOrder {
            devices,
            fold: TierFold::new(children, own, ids.root().0, &levels),
        })
    }
}

impl VertexOrder {
    /// The facts of the device type at `term`.
    pub fn device(&self, term: TermKey) -> Option<&DeviceInfo> {
        self.devices[term.0 as usize].as_ref()
    }

    /// The key of the hop vertex `path`. `view` says whether the design has an internal topology
    /// view (it decides which devices are NVLink envelopes, and so where a `#crossbar` is).
    pub fn key(&self, cx: &BuildCx<'_>, path: &str, view: bool) -> Result<Option<VertexKey>> {
        let (owner, crossbar) = match path.strip_suffix("#crossbar") {
            Some(owner) => (owner, true),
            None => (path, false),
        };
        let resolved = resolve(cx, owner)?;
        let device = resolved.as_ref().and_then(|r| {
            let (term, cell) = *r.chain.last()?;
            let term = cx.ids().child(term, cell);
            self.device(term).map(|info| (r, term, info))
        });
        let Some((resolved, _, info)) = device else {
            // Not a device port: a crossbar of a forwarding owner or an internal vertex.
            if crossbar {
                return Ok(Some(VertexKey::Forwarder {
                    owner: owner.to_owned(),
                }));
            }
            return Ok(None);
        };
        let slot = if crossbar {
            ensure!(
                resolved.tail.is_empty(),
                "{path} is no crossbar of a device"
            );
            // An NVLink switch is an envelope in every design (its tier is `nvlink`); a computer
            // with NVLink ports only when the design has an internal topology view.
            if info.nvswitch || (info.nvlink_envelope && view) {
                return Ok(Some(VertexKey::Forwarder {
                    owner: owner.to_owned(),
                }));
            }
            u32::MAX
        } else {
            match info.slots.get(&resolved.tail) {
                Some(slot) => *slot,
                // A terminal of a component of the device's topology: an internal vertex.
                None => return Ok(None),
            }
        };
        let at: Vec<u32> = resolved.chain.iter().map(|(_, c)| c.0).collect();
        Ok(Some(VertexKey::Device {
            rank: self.fold.rank(
                info.seq,
                info.tier,
                &resolved
                    .chain
                    .iter()
                    .map(|(t, c)| (t.0, c.0))
                    .collect::<Vec<_>>(),
            ),
            seq: info.seq,
            at,
            slot,
        }))
    }
}

// ---------------------------------------------------------------------------------------------
// Edges

/// A panel path starts at the first free terminal in the same natural hierarchy order used
/// by the passive path walk. A cable's own path still follows the cable inventory's byte order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PassivePathStart(pub(super) String);

impl Ord for PassivePathStart {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        fabric_model::path_order::compare_paths(&self.0, &other.0)
    }
}

impl PartialOrd for PassivePathStart {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// The comparable key of a hop edge: the flat emission order. The variants are in the order of the
/// five groups lowering emits.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum EdgeKey {
    /// Direct segments are emitted first, in cable path, lane and strand order.
    CableStrand { id: String, lane: u32, strand: u32 },
    /// Paths composed through panels follow their starting terminal, then their strand.
    PassiveStrand {
        start: PassivePathStart,
        strand: u32,
    },
    /// A logical link of the internal topology view, by the path of the link component.
    Logical { id: String },
    /// An internal link: the instance's owner and the position in the instance's link list.
    Link { owner: String, local: u32 },
    /// A forwarding edge of a crossbar, by the crossbar and the key of the port it joins.
    Crossbar {
        crossbar: VertexKey,
        port: PortOrder,
    },
    /// A spoke of a net hub: the instance's owner and the position in the instance's spoke list.
    Spoke { owner: String, local: u32 },
}

/// The order of the ports a crossbar joins: the slot of a device's own port, or, for the crossbar
/// of a forwarding owner, the string order of the port's path (the map of forwarding ports is
/// keyed by it).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum PortOrder {
    Slot(u32),
    /// The position among the bindings of the instance that holds a chip: the ports of a chip's
    /// crossbar are in the order the instance binds them.
    Binding(u32),
    Path(String),
}

impl EdgeOrder {
    /// The key of the forwarding edge from the port at `port` (a vertex path) to the crossbar at
    /// `crossbar`.
    pub fn crossbar(
        &self,
        order: &VertexOrder,
        internal: &InternalOrder,
        cx: &BuildCx<'_>,
        view: bool,
        port: &str,
        crossbar: &str,
    ) -> Result<EdgeKey> {
        let crossbar = order
            .key(cx, crossbar, view)?
            .with_context(|| format!("{crossbar} is no crossbar"))?;
        let port = match &crossbar {
            VertexKey::Device { .. } => match order.key(cx, port, view)? {
                Some(VertexKey::Device { slot, .. }) => PortOrder::Slot(slot),
                other => bail!("the port {port} of a device's crossbar has key {other:?}"),
            },
            VertexKey::Forwarder { owner } => match internal.binding(owner, port) {
                Some(position) => PortOrder::Binding(position),
                None => PortOrder::Path(port.to_owned()),
            },
            VertexKey::Internal { .. } => bail!("an internal vertex is no crossbar"),
        };
        Ok(EdgeKey::Crossbar { crossbar, port })
    }
}

/// The lookup object of [`FlatEdgeKey`]: the lane of a terminal in its cable, read from the `Faces`
/// rows of its part type.
#[derive(Default)]
pub struct EdgeOrder {
    lanes: std::sync::Mutex<HashMap<TermKey, std::sync::Arc<HashMap<String, u32>>>>,
}

pub struct FlatEdgeKey;

impl Fact for FlatEdgeKey {
    type Key = Whole;
    type Value = EdgeOrder;
    const NAME: &'static str = "FlatEdgeKey";

    fn compute(_: &BuildCx<'_>, _: Whole) -> Result<EdgeOrder> {
        Ok(EdgeOrder::default())
    }
}

impl EdgeOrder {
    /// The lane of the terminal at `path` in its face: what the lane of a cable is, for the end of
    /// a cable that is mated lane to lane (whole port: lane 0).
    fn lane_of(&self, cx: &BuildCx<'_>, path: &str) -> Result<u32> {
        let resolved = resolve(cx, path)?.with_context(|| format!("{path} names no cell"))?;
        let (term, cell) = *resolved.chain.last().expect("a resolved path has a cell");
        let owner = cx.ids().child(term, cell);
        let known = self
            .lanes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&owner)
            .cloned();
        let lanes = match known {
            Some(lanes) => lanes,
            None => {
                let built: HashMap<String, u32> = cx
                    .get::<super::routes::Faces>(owner)?
                    .iter()
                    .map(|(id, row)| (escape(id), row.lane.unwrap_or(0)))
                    .collect();
                let built = std::sync::Arc::new(built);
                self.lanes
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(owner, std::sync::Arc::clone(&built));
                built
            }
        };
        lanes
            .get(&resolved.tail)
            .copied()
            .with_context(|| format!("{path} is no terminal with a face row"))
    }

    /// The key of strand `strand` of a flat connection.
    pub fn strand(
        &self,
        cx: &BuildCx<'_>,
        connection: &fabric_model::ConnectionDef,
        strand: u32,
    ) -> Result<EdgeKey> {
        self.strand_at(
            cx,
            &connection.src_path,
            &connection.segment_cable_ids,
            strand,
        )
    }

    pub(super) fn strand_at(
        &self,
        cx: &BuildCx<'_>,
        source: &str,
        segments: &[String],
        strand: u32,
    ) -> Result<EdgeKey> {
        // A passive path through a panel has two cables or more; a lone segment is a cable's own.
        match segments {
            [cable] => Ok(EdgeKey::CableStrand {
                id: cable.clone(),
                lane: self.lane_of(cx, source)?,
                strand,
            }),
            [] => bail!("the connection from {source} has no cable"),
            _ => Ok(EdgeKey::PassiveStrand {
                start: PassivePathStart(source.to_owned()),
                strand,
            }),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The internal topology: phase 3 vertices and the link, spoke and logical link edges

use fabric_model::internal_topology::InternalTopologyInstance;
use fabric_model::normalized::{absolutize, Model, Table};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// What lowering one instance's topology emits, in emission order: the new vertices, the links and
/// the spokes. The one function the flat lowering calls (`FabricDef::internal_graph`) gives it, on a
/// fabric that holds this instance alone (the order within an instance depends on it alone).
#[derive(Default)]
struct Emission {
    vertices: HashMap<String, u32>,
    links: HashMap<(String, String), Vec<u32>>,
    spokes: HashMap<(String, String), Vec<u32>>,
}

/// The keys of everything the internal topology adds, from the `TopoInstances` and
/// `TopoLogicalLinks` rows of a term-track model.
pub struct InternalOrder {
    /// The instances by owner path, in the string order the flat lowering visits them.
    owners: BTreeMap<String, InternalTopologyInstance>,
    /// (from port, to port) of a logical link to its identity.
    logical: HashMap<(String, String), String>,
    emitted: Mutex<HashMap<String, Arc<Emission>>>,
}

impl InternalOrder {
    /// The instances and logical links of `model`, at every placement of the term that owns them.
    pub fn new(cx: &BuildCx<'_>, model: &Model) -> Result<Self> {
        let ids = cx.ids();
        let mut owners = BTreeMap::new();
        let mut logical = HashMap::new();
        // A variant term stands at the placements its contexts name, and its base term
        // no longer does there (as the expansion lists them, `expand::with_placements`).
        let variant_paths = model.variant_paths()?;
        let replaced: std::collections::HashSet<&str> = variant_paths
            .values()
            .flatten()
            .map(String::as_str)
            .collect();
        for (row, value) in model
            .rows
            .iter()
            .filter(|(row, _)| matches!(row.table, Table::TopoInstances | Table::TopoLogicalLinks))
        {
            let placements: Vec<String> = if let Some(paths) = variant_paths.get(&row.term) {
                paths.clone()
            } else if row.term == ids.root() {
                vec![String::new()]
            } else {
                ensure!(
                    (row.term.0 as usize) < ids.len(),
                    "{} rows of a variant term that names no placement",
                    row.table.name()
                );
                cx.get::<super::constraints::PlacementsOf>(row.term)?
                    .iter()
                    .map(|chain| super::constraints::render_chain(ids, chain))
                    .filter(|path| !replaced.contains(path.as_str()))
                    .collect()
            };
            for placement in placements {
                let value = if placement.is_empty() {
                    value.clone()
                } else {
                    absolutize(value.clone(), &placement)
                };
                if row.table == Table::TopoInstances {
                    let instance: InternalTopologyInstance = serde_json::from_value(value)
                        .with_context(|| {
                            format!("a topology instance row of {}", ids.name(row.term))
                        })?;
                    let owner = instance.owner_path.clone();
                    ensure!(
                        owners.insert(owner.clone(), instance).is_none(),
                        "two topology instances are owned by {owner}"
                    );
                } else {
                    let link: fabric_model::internal_topology::LogicalInternalLink =
                        serde_json::from_value(value).with_context(|| {
                            format!("a logical link row of {}", ids.name(row.term))
                        })?;
                    logical.insert((link.from_port, link.to_port), link.id);
                }
            }
        }
        Ok(Self {
            owners,
            logical,
            emitted: Mutex::default(),
        })
    }

    /// The internal topology of explicitly selected term placements.
    pub(super) fn for_placements(
        model: &Model,
        placements: impl IntoIterator<Item = (TermKey, String)>,
    ) -> Result<Self> {
        let mut owners = BTreeMap::new();
        for (term, placement) in placements {
            let start = fabric_model::normalized::RowKey {
                term,
                table: Table::TopoInstances,
                key: String::new(),
            };
            for (_, value) in model
                .rows
                .range(start..)
                .take_while(|(row, _)| row.term == term && row.table == Table::TopoInstances)
            {
                let value = if placement.is_empty() {
                    value.clone()
                } else {
                    absolutize(value.clone(), &placement)
                };
                let instance: InternalTopologyInstance = serde_json::from_value(value)?;
                let owner = instance.owner_path.clone();
                ensure!(
                    owners.insert(owner.clone(), instance).is_none(),
                    "two topology instances are owned by {owner}"
                );
            }
        }
        Ok(Self {
            owners,
            logical: HashMap::new(),
            emitted: Mutex::default(),
        })
    }

    /// The owners of the instances.
    pub fn owner_count(&self) -> usize {
        self.owners.len()
    }

    /// The instance owners that are a prefix of `path` at a `/` boundary, longest first.
    fn candidates<'s>(&'s self, path: &'s str) -> impl Iterator<Item = &'s str> + 's {
        let mut ends: Vec<usize> = path.match_indices('/').map(|(i, _)| i).collect();
        ends.push(path.len());
        // `#net` and `#crossbar` hang off a component path.
        ends.into_iter()
            .rev()
            .map(move |end| &path[..end])
            .filter(|prefix| self.owners.contains_key(*prefix))
    }

    fn emission(
        &self,
        cx: &BuildCx<'_>,
        order: &VertexOrder,
        owner: &str,
    ) -> Result<Arc<Emission>> {
        if let Some(known) = self
            .emitted
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(owner)
        {
            return Ok(Arc::clone(known));
        }
        let instance = self.owners.get(owner).context("no instance at the owner")?;
        let graph = local_internal_graph(cx, order, owner, instance)?;
        let mut emission = Emission::default();
        for (i, vertex) in graph.vertices.iter().enumerate() {
            emission
                .vertices
                .entry(vertex.path.clone())
                .or_insert(i as u32);
        }
        for (i, link) in graph.links.iter().enumerate() {
            emission
                .links
                .entry((link.a.clone(), link.b.clone()))
                .or_default()
                .push(i as u32);
        }
        for (i, spoke) in graph.spokes.iter().enumerate() {
            emission
                .spokes
                .entry((spoke.a.clone(), spoke.b.clone()))
                .or_default()
                .push(i as u32);
        }
        let emission = Arc::new(emission);
        self.emitted
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(owner.to_owned(), Arc::clone(&emission));
        Ok(emission)
    }

    /// The key of an internal vertex (a terminal of a component, or a net hub).
    pub fn vertex(&self, cx: &BuildCx<'_>, order: &VertexOrder, path: &str) -> Result<VertexKey> {
        for owner in self.candidates(path) {
            if let Some(local) = self.emission(cx, order, owner)?.vertices.get(path) {
                return Ok(VertexKey::Internal {
                    owner: owner.to_owned(),
                    local: *local,
                });
            }
        }
        bail!("{path} is a vertex of no topology instance")
    }

    /// The key of the logical link edge from `a` to `b`.
    pub fn logical(&self, a: &str, b: &str) -> Result<EdgeKey> {
        let id = self
            .logical
            .get(&(a.to_owned(), b.to_owned()))
            .with_context(|| format!("{a} -> {b} is no logical link"))?;
        Ok(EdgeKey::Logical { id: id.clone() })
    }

    /// The key of the internal link edge `a` to `b`, or of its spoke.
    pub fn link(
        &self,
        cx: &BuildCx<'_>,
        order: &VertexOrder,
        a: &str,
        b: &str,
        spoke: bool,
    ) -> Result<EdgeKey> {
        for owner in self.candidates(b).chain(self.candidates(a)) {
            let emission = self.emission(cx, order, owner)?;
            let table = if spoke {
                &emission.spokes
            } else {
                &emission.links
            };
            if let Some(locals) = table.get(&(a.to_owned(), b.to_owned())) {
                let (owner, local) = (owner.to_owned(), locals[0]);
                return Ok(if spoke {
                    EdgeKey::Spoke { owner, local }
                } else {
                    EdgeKey::Link { owner, local }
                });
            }
        }
        bail!("{a} -> {b} is an edge of no topology instance")
    }

    /// The position of the fabric port `port` among the bindings of the instance that holds the
    /// chip `owner` (the ports of a chip's crossbar are in the order of the bindings).
    pub fn binding(&self, owner: &str, port: &str) -> Option<u32> {
        if self.owners.contains_key(owner) {
            return None;
        }
        self.candidates(owner).find_map(|instance| {
            self.owners[instance]
                .bindings
                .iter()
                .position(|b| b.fabric_port_path == port)
                .map(|p| p as u32)
        })
    }
}

/// The physical topology and emission order of one placed owner.
pub(super) fn local_internal_graph(
    cx: &BuildCx<'_>,
    order: &VertexOrder,
    owner: &str,
    instance: &InternalTopologyInstance,
) -> Result<fabric_model::internal_graph::InternalGraph> {
    let mut fabric = fabric_model::FabricDef::new("order");
    let node = fabric_model::GraphHierarchyNodeDef {
        local_id: owner.rsplit('/').next().unwrap_or(owner).to_owned(),
        path: owner.to_owned(),
        parent_path: None,
        kind: fabric_model::schema::NodeKind::Compute,
        logical_plane_ordinal: None,
        sibling_order: 0,
        traversal_order: 0,
    };
    fabric.graph_hierarchy.push(node);
    // The ports of the device the owner is: its terminals are the device's own vertices.
    if let Some(resolved) = resolve(cx, owner)? {
        if let Some((term, cell)) = resolved.chain.last().copied() {
            let term = cx.ids().child(term, cell);
            if let (Some(info), true) = (order.device(term), resolved.tail.is_empty()) {
                let mut ports: Vec<_> = info.slots.iter().collect();
                ports.sort_by_key(|(_, slot)| **slot);
                let ports = ports
                    .into_iter()
                    .map(|(tail, slot)| fabric_model::PortDef {
                        index: *slot,
                        path: format!("{owner}/{tail}"),
                        direction: Default::default(),
                    })
                    .collect();
                match info.seq {
                    Seq::Switch => fabric.switches.push(fabric_model::SwitchDef {
                        path: owner.to_owned(),
                        ports,
                        ..Default::default()
                    }),
                    Seq::Compute => fabric.computes.push(fabric_model::ComputeDef {
                        path: owner.to_owned(),
                        ports,
                        ..Default::default()
                    }),
                }
            }
        }
    }
    fabric.internal_topology = Some(fabric_model::internal_topology::InternalTopologyView {
        instances: vec![instance.clone()],
        ..Default::default()
    });
    fabric
        .internal_graph()
        .map_err(|e| anyhow::anyhow!("the topology of {owner}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_unranked_switch_carries_the_last_ranked_device_through_repeated_terms() {
        // The first occurrence of the shared generic term follows the spine, so it is in
        // group 1. Its second occurrence follows a leaf, which returns the carry to group 0.
        let children = vec![
            vec![1, 2, 3, 1, 4, 3],
            vec![],
            vec![],
            vec![5],
            vec![],
            vec![],
        ];
        let switches = [
            (None, None),
            (Some(Tier::Leaf), None),
            (Some(Tier::Spine), None),
            (None, None),
            (None, Some("endpoint")),
            (None, Some("access")),
        ];
        assert_eq!(
            first_untiered_switch(0, &children, &switches),
            Some("endpoint")
        );
        let mut with_unranked_prefix = children;
        with_unranked_prefix[0].insert(0, 3);
        assert_eq!(
            first_untiered_switch(0, &with_unranked_prefix, &switches),
            Some("access")
        );
    }

    /// A root of the given devices (each a leaf of one switch, or one computer, with a tier or none).
    fn flat(own: &[[Option<Tier>; 2]]) -> TierFold {
        let n = own.len() + 1;
        let mut children = vec![Vec::new(); n];
        children[0] = (1..n as u32).collect();
        let mut all = vec![[None, None]];
        all.extend_from_slice(own);
        TierFold::new(children, all, 0, &[(1..n as u32).collect(), vec![0]])
    }

    fn sw(tier: Option<Tier>) -> [Option<Tier>; 2] {
        [tier, None]
    }

    /// Three switches with tiers `A`, none, `B` in authored order: the one with no tier keeps the
    /// rank of the device before it, a tier is ranked in the order it was first seen.
    #[test]
    fn a_device_with_no_tier_keeps_the_rank_of_the_device_before_it() {
        let fold = flat(&[sw(Some(Tier::Leaf)), sw(None), sw(Some(Tier::Spine))]);
        assert_eq!(fold.first_seen(), [Tier::Leaf, Tier::Spine]);
        assert_eq!(fold.rank(Seq::Switch, Some(Tier::Leaf), &[(0, 0)]), 0);
        assert_eq!(fold.rank(Seq::Switch, None, &[(0, 1)]), 0);
        assert_eq!(fold.rank(Seq::Switch, Some(Tier::Spine), &[(0, 2)]), 1);
        // After the second tier it keeps the second rank.
        let fold = flat(&[sw(Some(Tier::Leaf)), sw(Some(Tier::Spine)), sw(None)]);
        assert_eq!(fold.rank(Seq::Switch, None, &[(0, 2)]), 1);
        // With no device before it, rank 0, and the first tier is rank 0 as well.
        let fold = flat(&[sw(None), sw(Some(Tier::Core))]);
        assert_eq!(fold.rank(Seq::Switch, None, &[(0, 0)]), 0);
        assert_eq!(fold.rank(Seq::Switch, Some(Tier::Core), &[(0, 1)]), 0);
    }

    /// The tiers are ranked in the order the sequence meets them, switches before computers, and a
    /// computer with no tier carries the last tier of the switches when no computer has one before it.
    #[test]
    fn the_carry_runs_from_the_switches_into_the_computers() {
        let fold = flat(&[
            sw(Some(Tier::Spine)),
            sw(Some(Tier::Leaf)),
            [None, Some(Tier::Compute)],
            [None, None],
        ]);
        assert_eq!(fold.first_seen(), [Tier::Spine, Tier::Leaf, Tier::Compute]);
        // The untiered computer follows the tiered one.
        assert_eq!(fold.rank(Seq::Compute, None, &[(0, 3)]), 2);
        // With the computer's tier absent the carry would come from the switches.
        let fold = flat(&[sw(Some(Tier::Spine)), sw(Some(Tier::Leaf)), [None, None]]);
        assert_eq!(fold.rank(Seq::Compute, None, &[(0, 2)]), 1);
    }

    /// A device that holds cells comes before them; the cells of an earlier sibling's subtree come
    /// before a later sibling.
    #[test]
    fn the_carry_walks_up_through_holders_and_earlier_subtrees() {
        // 0: root with cells [1, 4]; 1: a leaf switch holding cell 2 (no tier) and 3 (spine);
        // 4: no tier.
        let children = vec![vec![1, 4], vec![2, 3], vec![], vec![], vec![]];
        let own = vec![
            [None, None],
            [Some(Tier::Leaf), None],
            [None, None],
            [Some(Tier::Spine), None],
            [None, None],
        ];
        let fold = TierFold::new(children, own, 0, &[vec![2, 3, 4], vec![1], vec![0]]);
        // Cell 2 of cell 1: the holder's tier (Leaf, rank 0).
        assert_eq!(fold.rank(Seq::Switch, None, &[(0, 0), (1, 0)]), 0);
        // Cell 4 of the root: the last tiered device of the subtree of cell 1 (Spine, rank 1).
        assert_eq!(fold.rank(Seq::Switch, None, &[(0, 1)]), 1);
    }

    /// A key is the chain of cell indices of the list, never a number read from the cell's name:
    /// where the list puts `halls[2]` first (a list in another order than the text order of the
    /// names, as a test can build one), `halls[10]` has the later key.
    #[test]
    fn keys_follow_the_cell_list_not_the_text_of_the_cell() {
        let names = ["halls[2]", "halls[10]"];
        assert!(names[1] < names[0], "as text, halls[10] comes first");
        let key = |cell: u32| VertexKey::Device {
            rank: 0,
            seq: Seq::Switch,
            at: vec![cell, 0],
            slot: 0,
        };
        assert!(key(0) < key(1));
        // A device that holds cells comes before them, and a port before the crossbar.
        let holder = VertexKey::Device {
            rank: 0,
            seq: Seq::Switch,
            at: vec![0],
            slot: 3,
        };
        assert!(holder < key(0));
        let crossbar = VertexKey::Device {
            rank: 0,
            seq: Seq::Switch,
            at: vec![0, 0],
            slot: u32::MAX,
        };
        assert!(key(0) < crossbar && crossbar < key(1));
        // The phases are in order.
        let forwarder = VertexKey::Forwarder { owner: "a".into() };
        let internal = VertexKey::Internal {
            owner: "a".into(),
            local: 0,
        };
        assert!(key(1) < forwarder && forwarder < internal);
    }

    /// Random block trees against a direct run of `tier_grouped_devices` over the flat list of
    /// instances: the rank of every device, and the order of the keys `(rank, seq, chain)`, are the
    /// stable sort of that function.
    #[test]
    fn the_tier_fold_equals_the_flat_tier_grouping_on_random_trees() {
        struct Lcg(u64);
        impl Lcg {
            fn next(&mut self, bound: u64) -> u64 {
                self.0 = self
                    .0
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                (self.0 >> 33) % bound
            }
        }
        let tiers = [Tier::Leaf, Tier::Spine, Tier::Core, Tier::Compute];
        let mut compared = 0usize;
        for seed in 0..1000u64 {
            let mut rng = Lcg(seed + 1);
            let n = 2 + rng.next(7) as usize;
            // Type 0 is the root; a type holds cells of later types only.
            let mut children: Vec<Vec<u32>> = vec![Vec::new(); n];
            for (i, cells) in children.iter_mut().enumerate().take(n - 1) {
                for _ in 0..rng.next(4) {
                    cells.push(i as u32 + 1 + rng.next((n - 1 - i) as u64) as u32);
                }
            }
            // A device: a switch or a computer, with a tier or none (a switch with no tier is a
            // non-leaf, non-spine, non-core one; a computer with no ports has none).
            let role: Vec<Option<(Seq, Option<Tier>)>> = (0..n)
                .map(|i| {
                    if i == 0 {
                        return None;
                    }
                    match rng.next(5) {
                        0 => None,
                        1 | 2 => Some((
                            Seq::Switch,
                            (rng.next(3) != 0).then(|| tiers[rng.next(3) as usize]),
                        )),
                        _ => Some((Seq::Compute, (rng.next(3) != 0).then_some(Tier::Compute))),
                    }
                })
                .collect();
            let own: Vec<[Option<Tier>; 2]> = role
                .iter()
                .map(|r| {
                    let mut own = [None, None];
                    if let Some((seq, tier)) = r {
                        own[*seq as usize] = *tier;
                    }
                    own
                })
                .collect();
            // Children before parents: by height, computed from the cells.
            fn height(t: usize, children: &[Vec<u32>]) -> usize {
                children[t]
                    .iter()
                    .map(|c| 1 + height(*c as usize, children))
                    .max()
                    .unwrap_or(0)
            }
            let mut levels: Vec<Vec<u32>> = Vec::new();
            for t in 0..n {
                let h = height(t, &children);
                if levels.len() <= h {
                    levels.resize(h + 1, Vec::new());
                }
                levels[h].push(t as u32);
            }
            let fold = TierFold::new(children.clone(), own, 0, &levels);
            // The flat list: every instance in preorder, with its chain.
            type Chain = Vec<(u32, u32)>;
            fn walk(t: u32, chain: &mut Chain, children: &[Vec<u32>], out: &mut Vec<(u32, Chain)>) {
                for (c, child) in children[t as usize].iter().enumerate() {
                    chain.push((t, c as u32));
                    out.push((*child, chain.clone()));
                    walk(*child, chain, children, out);
                    chain.pop();
                }
            }
            let mut instances = Vec::new();
            walk(0, &mut Vec::new(), &children, &mut instances);
            // `tier_grouped_devices`: the switches, then the computers, ranked in one pass.
            let mut devices: Vec<(Seq, Option<Tier>, &Chain)> = Vec::new();
            for seq in [Seq::Switch, Seq::Compute] {
                for (t, chain) in &instances {
                    if let Some((s, tier)) = role[*t as usize] {
                        if s == seq {
                            devices.push((s, tier, chain));
                        }
                    }
                }
            }
            let mut first_seen: Vec<Tier> = Vec::new();
            let mut rank = 0usize;
            let mut ranked: Vec<(usize, Seq, Option<Tier>, &Chain)> = Vec::new();
            for (seq, tier, chain) in &devices {
                if let Some(tier) = tier {
                    rank = first_seen
                        .iter()
                        .position(|seen| seen == tier)
                        .unwrap_or_else(|| {
                            first_seen.push(*tier);
                            first_seen.len() - 1
                        });
                }
                ranked.push((rank, *seq, *tier, chain));
            }
            assert_eq!(fold.first_seen(), first_seen.as_slice(), "seed {seed}");
            let mut flat = ranked.clone();
            flat.sort_by_key(|(rank, _, _, _)| *rank);
            // The fold's rank of every device, and its order by key.
            let mut by_key: Vec<(u32, Seq, Vec<u32>)> = Vec::new();
            for (want, seq, tier, chain) in &ranked {
                let got = fold.rank(*seq, *tier, chain);
                assert_eq!(got as usize, *want, "seed {seed}: the rank of {chain:?}");
                by_key.push((got, *seq, chain.iter().map(|(_, c)| *c).collect()));
                compared += 1;
            }
            // Keys are not unique across types' chains in general, but the chains below one root
            // are: sorting by (rank, seq, chain) is the stable sort of the flat list.
            by_key.sort();
            let flat_keys: Vec<(u32, Seq, Vec<u32>)> = flat
                .iter()
                .map(|(rank, seq, _, chain)| {
                    (*rank as u32, *seq, chain.iter().map(|(_, c)| *c).collect())
                })
                .collect();
            assert_eq!(by_key, flat_keys, "seed {seed}");
        }
        assert!(compared > 1000, "{compared}");
    }
}
