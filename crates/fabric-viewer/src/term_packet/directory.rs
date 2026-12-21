//! Packet vertex ranks over the sealed term DAG.

use super::packet_devices;
use anyhow::{ensure, Context, Result};
use fabric_engine::scoped_records::ScopedRecords;
use fabric_graph::{NodeType, Tier};
use fabric_model::normalized::{Table, TermKey, REL};
use fabric_model::SwitchTierDef;
use std::collections::{BTreeMap, BTreeSet};

use std::array;

const TIERS: usize = 5;
const SEQUENCES: usize = 3;
const SWITCH: usize = 0;
const COMPUTE: usize = 1;
const FORWARDER: usize = 2;
const NO_TIER: usize = 0;

struct Device {
    local: String,
    slots: Vec<Slot>,
    nics: usize,
    tier: usize,
    authored_tier: Option<u32>,
    crossbar: bool,
    forwarding: Vec<String>,
}
struct Slot {
    label: String,
    kind: NodeType,
    projected_hub: Option<String>,
}
pub(super) struct Selected<'a> {
    scope: String,
    device: &'a Device,
    position: u32,
    pub(super) id: u32,
}
impl Selected<'_> {
    fn slot(&self) -> &Slot {
        &self.device.slots[self.position as usize]
    }

    pub(super) fn kind(&self) -> NodeType {
        self.slot().kind
    }

    pub(super) fn path(&self) -> String {
        self.absolute(&self.slot().label)
    }

    pub(super) fn tier(&self) -> Option<u32> {
        self.device.authored_tier
    }

    fn absolute(&self, path: &str) -> String {
        if path.starts_with('#') {
            format!("{}{path}", self.scope)
        } else {
            joined(&self.scope, path)
        }
    }

    pub(super) fn visit_crossbar(&self, mut visit: impl FnMut(Neighbor)) {
        if self.device.crossbar {
            let first = self.id - self.position;
            let hub = first + self.device.slots.len() as u32 - 1;
            if self.id == hub {
                (first..hub).for_each(|id| visit(Neighbor::Rank(id)));
            } else {
                visit(Neighbor::Rank(hub));
            }
        }
        if let Some(hub) = &self.slot().projected_hub {
            visit(Neighbor::Path(self.absolute(hub)));
        }
        for port in &self.device.forwarding {
            visit(Neighbor::Path(self.absolute(port)));
        }
    }
}

pub(super) enum Neighbor {
    Rank(u32),
    Path(String),
}

#[derive(Default)]
struct Scope {
    children: Vec<(String, usize)>,
    devices: [Vec<Device>; SEQUENCES],
}

pub(crate) struct Directory {
    input: Vec<Scope>,
    state: Vec<Option<[Sequence; SEQUENCES]>>,
    root: usize,
    passes: Vec<Pass>,
    pub(super) vertices: u32,
    pub(super) nics: u32,
    pub(super) authored_tiers: Vec<SwitchTierDef>,
    terminals: BTreeMap<(TermKey, u32), u128>,
    pub(super) forwarding_edges: u128,
}

struct Sequence {
    steps: Vec<Step>,
    first: Option<(String, String)>,
    seen: Vec<usize>,
    counts: [Counts; TIERS],
}

#[derive(Clone, Copy)]
enum Step {
    Own(usize),
    Child(usize),
}

#[derive(Clone, Copy, Default)]
struct Counts {
    vertices: [u32; TIERS],
    nics: [u32; TIERS],
    end: usize,
}

#[derive(Clone, Copy)]
struct Pass {
    seq: usize,
    enter: usize,
    mask: u8,
}

impl Counts {
    fn selected(self, mask: u8, want_nic: bool) -> u32 {
        let counts = if want_nic { self.nics } else { self.vertices };
        counts
            .into_iter()
            .enumerate()
            .filter(|(tier, _)| mask & (1 << tier) != 0)
            .map(|(_, count)| count)
            .sum()
    }
}

fn joined(prefix: &str, local: &str) -> String {
    match (prefix.is_empty(), local.is_empty()) {
        (true, _) => local.to_owned(),
        (_, true) => prefix.to_owned(),
        _ => format!("{prefix}/{local}"),
    }
}

impl Directory {
    fn new(
        input: Vec<Scope>,
        root: usize,
        authored_tiers: Vec<SwitchTierDef>,
        terminals: BTreeMap<(TermKey, u32), u128>,
        forwarding_edges: u128,
    ) -> Option<Self> {
        let n = input.len();
        let mut state = (0..n).map(|_| None).collect::<Vec<_>>();
        let mut pending = vec![false; n];
        Self::compile(&input, root, &mut pending, &mut state)?;
        let roots = state[root].as_ref()?;
        let mut tiers = roots[SWITCH].seen.clone();
        for &tier in &roots[COMPUTE].seen {
            if !tiers.contains(&tier) {
                tiers.push(tier);
            }
        }
        if tiers.is_empty() {
            tiers.push(NO_TIER);
        }
        let mut passes = Vec::new();
        for (at, tier) in tiers.into_iter().enumerate() {
            // Leading unranked devices belong to the first observed tier.
            let mask = (1 << tier) | u8::from(at == 0);
            passes.push(Pass {
                seq: SWITCH,
                enter: NO_TIER,
                mask,
            });
            passes.push(Pass {
                seq: COMPUTE,
                enter: roots[SWITCH].counts[NO_TIER].end,
                mask,
            });
        }
        passes.push(Pass {
            seq: FORWARDER,
            enter: NO_TIER,
            mask: 1,
        });
        let mut vertices = 0u32;
        let mut nics = 0u32;
        for pass in &passes {
            let counts = roots[pass.seq].counts[pass.enter];
            vertices = vertices.checked_add(counts.selected(pass.mask, false))?;
            nics = nics.checked_add(counts.selected(pass.mask, true))?;
        }
        Some(Self {
            input,
            state,
            root,
            passes,
            authored_tiers,
            terminals,
            forwarding_edges,
            vertices,
            nics,
        })
    }

    fn compile(
        input: &[Scope],
        at: usize,
        pending: &mut [bool],
        state: &mut [Option<[Sequence; SEQUENCES]>],
    ) -> Option<()> {
        if state.get(at)?.is_some() {
            return Some(());
        }
        if std::mem::replace(pending.get_mut(at)?, true) {
            return None;
        }
        let scope = &input[at];
        for (_, child) in &scope.children {
            Self::compile(input, *child, pending, state)?;
        }
        let mut sequences = Vec::with_capacity(SEQUENCES);
        for seq in 0..SEQUENCES {
            let mut intervals = Vec::new();
            for (i, device) in scope.devices[seq].iter().enumerate() {
                if device.nics > device.slots.len() || device.tier >= TIERS {
                    return None;
                }
                intervals.push((device.local.clone(), device.local.clone(), Step::Own(i)));
            }
            for (i, (prefix, child)) in scope.children.iter().enumerate() {
                if let Some((first, last)) = &state[*child].as_ref()?[seq].first {
                    intervals.push((joined(prefix, first), joined(prefix, last), Step::Child(i)));
                }
            }
            intervals.sort_unstable_by(|a, b| a.0.cmp(&b.0));
            if intervals.windows(2).any(|pair| pair[0].1 >= pair[1].0) {
                return None;
            }
            let first = intervals
                .first()
                .zip(intervals.last())
                .map(|(first, last)| (first.0.clone(), last.1.clone()));
            let steps: Vec<_> = intervals.into_iter().map(|(_, _, step)| step).collect();
            let mut counts = array::from_fn(|end| Counts {
                end,
                ..Counts::default()
            });
            let mut seen = Vec::new();
            for step in &steps {
                match *step {
                    Step::Own(i) => {
                        let device = &scope.devices[seq][i];
                        let tier = device.tier;
                        if tier != NO_TIER && !seen.contains(&tier) {
                            seen.push(tier);
                        }
                        for count in &mut counts {
                            if tier != NO_TIER {
                                count.end = tier;
                            }
                            count.vertices[count.end] = count.vertices[count.end]
                                .checked_add(u32::try_from(device.slots.len()).ok()?)?;
                            count.nics[count.end] = count.nics[count.end]
                                .checked_add(u32::try_from(device.nics).ok()?)?;
                        }
                    }
                    Step::Child(i) => {
                        let (_, child) = scope.children[i];
                        let child = &state[child].as_ref()?[seq];
                        for &tier in &child.seen {
                            if !seen.contains(&tier) {
                                seen.push(tier);
                            }
                        }
                        for count in &mut counts {
                            let other = child.counts[count.end];
                            count.end = other.end;
                            for tier in 0..TIERS {
                                count.vertices[tier] =
                                    count.vertices[tier].checked_add(other.vertices[tier])?;
                                count.nics[tier] =
                                    count.nics[tier].checked_add(other.nics[tier])?;
                            }
                        }
                    }
                }
            }
            // Counts per carry bucket must also have a representable sum.
            for count in &counts {
                count
                    .vertices
                    .into_iter()
                    .try_fold(0u32, u32::checked_add)?;
            }
            sequences.push(Sequence {
                steps,
                first,
                seen,
                counts,
            });
        }
        pending[at] = false;
        state[at] = Some(sequences.try_into().ok()?);
        Some(())
    }

    pub(super) fn selected(&self, mut rank: u32, want_nic: bool) -> Option<Selected<'_>> {
        let initial = self.state[self.root].as_ref()?;
        let mut floor = 0;
        for &pass in &self.passes {
            let counts = initial[pass.seq].counts[pass.enter];
            let size = counts.selected(pass.mask, want_nic);
            if rank < size {
                return self.select_in(rank, self.root, want_nic, pass, floor);
            }
            rank -= size;
            floor += counts.selected(pass.mask, false);
        }
        None
    }

    pub(super) fn rank(&self, path: &str) -> Option<u32> {
        let initial = self.state[self.root].as_ref()?;
        let mut floor = 0;
        for &pass in &self.passes {
            if let Some(rank) = self.rank_in(self.root, pass.enter, pass, path, floor) {
                return Some(rank);
            }
            floor += initial[pass.seq].counts[pass.enter].selected(pass.mask, false);
        }
        None
    }

    fn rank_in(
        &self,
        term: usize,
        mut carry: usize,
        pass: Pass,
        path: &str,
        mut floor: u32,
    ) -> Option<u32> {
        let scope = &self.input[term];
        let state = &self.state[term].as_ref()?[pass.seq];
        for step in &state.steps {
            match *step {
                Step::Own(index) => {
                    let device = &scope.devices[pass.seq][index];
                    if device.tier != NO_TIER {
                        carry = device.tier;
                    }
                    if pass.mask & (1 << carry) == 0 {
                        continue;
                    }
                    if let Some(slot) = device.slots.iter().position(|slot| slot.label == path) {
                        return Some(floor + slot as u32);
                    }
                    floor += device.slots.len() as u32;
                }
                Step::Child(index) => {
                    let (prefix, child) = &scope.children[index];
                    if let Some(tail) = path.strip_prefix(prefix).and_then(|tail| {
                        if tail.is_empty() || tail.starts_with('#') {
                            Some(tail)
                        } else {
                            tail.strip_prefix('/')
                        }
                    }) {
                        if let Some(rank) = self.rank_in(*child, carry, pass, tail, floor) {
                            return Some(rank);
                        }
                    }
                    let counts = self.state[*child].as_ref()?[pass.seq].counts[carry];
                    carry = counts.end;
                    floor += counts.selected(pass.mask, false);
                }
            }
        }
        None
    }

    fn select_in(
        &self,
        mut rank: u32,
        mut term: usize,
        want_nic: bool,
        pass: Pass,
        mut floor: u32,
    ) -> Option<Selected<'_>> {
        let mut address = String::new();
        let mut enter = pass.enter;
        'descend: loop {
            let scope = &self.input[term];
            let state = &self.state[term].as_ref()?[pass.seq];
            for step in &state.steps {
                match *step {
                    Step::Own(i) => {
                        let device = &scope.devices[pass.seq][i];
                        if device.tier != NO_TIER {
                            enter = device.tier;
                        }
                        if pass.mask & (1 << enter) == 0 {
                            continue;
                        }
                        let slots = device.slots.len() as u32;
                        let size = if want_nic { device.nics as u32 } else { slots };
                        if rank < size {
                            return Some(Selected {
                                scope: address,
                                device,
                                position: rank,
                                id: floor + rank,
                            });
                        }
                        rank -= size;
                        floor += slots;
                    }
                    Step::Child(i) => {
                        let (prefix, child) = &scope.children[i];
                        let counts = self.state[*child].as_ref()?[pass.seq].counts[enter];
                        let size = counts.selected(pass.mask, want_nic);
                        if rank < size {
                            address = joined(&address, prefix);
                            term = *child;
                            continue 'descend;
                        }
                        rank -= size;
                        enter = counts.end;
                        floor += counts.selected(pass.mask, false);
                    }
                }
            }
            return None;
        }
    }
}

impl Directory {
    /// Compile only shape-stable packet bodies. Unsupported bodies use the
    /// ordinary checked reader until their placement semantics are proved.
    pub(super) fn read(records: &ScopedRecords) -> Result<Option<Self>> {
        let model = records.model();
        if model.present.contains(&Table::Connections)
            || model.root_facts.contains_key("internal_topology")
            || model
                .root_facts
                .get("groups")
                .is_some_and(|v| v.as_array().is_none_or(|array| !array.is_empty()))
            || !model.context_overrides.is_empty()
            || !model.placement_overrides.is_empty()
            || model
                .rows
                .keys()
                .any(|row| row.table == Table::TopoDeviceForwarding)
        {
            return Ok(None);
        }

        let tiers: Vec<SwitchTierDef> = model
            .root_facts
            .get("switch_tiers")
            .map(|value| serde_json::from_value(value.clone()))
            .transpose()?
            .unwrap_or_default();
        let bodies = [
            Table::Switches,
            Table::Computes,
            Table::TopoInstances,
            Table::AuxiliarySwitchKinds,
        ];
        for (row, value) in &model.rows {
            if row.term == model.root {
                continue;
            }
            let is_relative = |path: Option<&serde_json::Value>| {
                path.and_then(serde_json::Value::as_str)
                    .and_then(|s| s.strip_prefix(REL))
                    .is_some_and(|suffix| suffix.is_empty() || suffix.starts_with('/'))
            };
            match row.table {
                Table::Switches | Table::Computes => {
                    if !is_relative(value.get("path")) {
                        return Ok(None);
                    }
                    for field in ["ports", "nvlink_ports"] {
                        if let Some(ports) = value.get(field) {
                            let Some(ports) = ports.as_array() else {
                                return Ok(None);
                            };
                            if ports.iter().any(|port| !is_relative(port.get("path"))) {
                                return Ok(None);
                            }
                        }
                    }
                }
                Table::TopoInstances => {
                    if !is_relative(value.get("owner_path")) {
                        return Ok(None);
                    }
                    let Some(bindings) =
                        value.get("bindings").and_then(serde_json::Value::as_array)
                    else {
                        return Ok(None);
                    };
                    if bindings
                        .iter()
                        .any(|binding| !is_relative(binding.get("fabric_port_path")))
                    {
                        return Ok(None);
                    }
                }
                Table::AuxiliarySwitchKinds => {
                    if row
                        .key
                        .strip_prefix(REL)
                        .is_none_or(|suffix| !(suffix.is_empty() || suffix.starts_with('/')))
                    {
                        return Ok(None);
                    }
                }
                _ => {}
            }
        }

        let root = (model.root, 0);
        let mut pending = vec![root];
        let mut positions = BTreeMap::from([(root, 0)]);
        let mut input = vec![Scope::default()];
        let mut terminals = BTreeMap::<(TermKey, u32), u128>::new();
        let mut forwarding_edges = 0u128;
        while let Some((base, context)) = pending.pop() {
            let index = positions[&(base, context)];
            let term = records.term_of_public(base, context);
            let mut scope = Scope::default();
            for (cell, child) in model
                .cells_of(base)
                .iter()
                .zip(records.child_contexts(base, context))
            {
                let next = positions.len();
                let child_index = *positions.entry(child).or_insert_with(|| {
                    input.push(Scope::default());
                    pending.push(child);
                    next
                });
                scope.children.push((cell.name.clone(), child_index));
            }
            if bodies
                .into_iter()
                .any(|table| records.has_disclosure_rows(term, table))
            {
                let address = if (base, context) == root {
                    String::new()
                } else {
                    records
                        .representative(base, context)
                        .context("packet term has no representative")?
                };
                let at = records.placement(&address)?;
                ensure!(
                    at.term == term && at.context == context,
                    "packet term has the wrong representative"
                );
                let mut fabric = records.parts_fabric(&at, false)?;
                let internal = fabric.internal_graph().map_err(anyhow::Error::msg)?;
                ensure!(
                    internal.vertices.is_empty()
                        && internal.links.is_empty()
                        && internal.spokes.is_empty(),
                    "packet simulation needs saved incidence for internal topology terminals"
                );
                let projection = fabric
                    .nvlink_projection_detached()
                    .map_err(anyhow::Error::msg)?;
                let role = |tier: Option<Tier>| tier.map_or(NO_TIER, |tier| tier as usize + 1);
                let local = |path: &str| local_path(&address, path);
                let mut declared = Vec::new();
                packet_devices(&mut fabric, &projection, &tiers, &mut declared);
                let tier_by_owner = declared
                    .iter()
                    .filter_map(|device| Some((device.path.clone(), device.tier?)))
                    .collect::<BTreeMap<_, _>>();
                for device in declared {
                    let owner = local(&device.path)?;
                    let mut slots = Vec::new();
                    let mut nics = 0;
                    let weight = records.placements_of(base, context);
                    if device.crossbar {
                        forwarding_edges = forwarding_edges
                            .checked_add(
                                weight
                                    .checked_mul(device.ports.len() as u128)
                                    .context("packet edge count overflow")?,
                            )
                            .context("packet edge count overflow")?;
                    }
                    for port in device.ports {
                        nics += usize::from(port.kind == NodeType::ComputeNic);
                        let hub = port.owner.as_ref().and_then(|owner| {
                            projection
                                .forwarding
                                .get(owner)
                                .filter(|ports| ports.len() >= 2)
                                .map(|_| format!("{owner}#crossbar"))
                        });
                        let label = local(&port.path)?;
                        if let Some(key) = records.packet_slot_terminal(&at, &label)? {
                            let count = terminals.entry(key).or_default();
                            *count = count
                                .checked_add(weight)
                                .context("packet slot count overflow")?;
                        }
                        slots.push(Slot {
                            label,
                            kind: port.kind,
                            projected_hub: hub.as_deref().map(local).transpose()?,
                        });
                    }
                    if slots
                        .iter()
                        .take(nics)
                        .any(|slot| slot.kind != NodeType::ComputeNic)
                    {
                        return Ok(None);
                    }
                    if device.crossbar {
                        slots.push(Slot {
                            label: format!("{owner}#crossbar"),
                            kind: NodeType::CrossbarPort,
                            projected_hub: None,
                        });
                    }
                    scope.devices[if device.switch { SWITCH } else { COMPUTE }].push(Device {
                        local: owner,
                        slots,
                        nics,
                        tier: role(device.group),
                        authored_tier: device.tier,
                        crossbar: device.crossbar,
                        forwarding: Vec::new(),
                    });
                }
                for (name, ports) in projection.forwarding {
                    if ports.len() >= 2 {
                        if ports.len() > usize::from(u16::MAX) + 1 {
                            return Ok(None);
                        }
                        let weight = records.placements_of(base, context);
                        forwarding_edges = forwarding_edges
                            .checked_add(
                                weight
                                    .checked_mul(ports.len() as u128)
                                    .context("packet edge count overflow")?,
                            )
                            .context("packet edge count overflow")?;
                        let authored_tier = tier_by_owner
                            .iter()
                            .filter(|(owner, _)| {
                                name == **owner
                                    || name
                                        .strip_prefix(owner.as_str())
                                        .is_some_and(|tail| tail.starts_with('/'))
                            })
                            .max_by_key(|(owner, _)| owner.len())
                            .map(|(_, &tier)| tier);
                        let owner = local(&name)?;
                        scope.devices[FORWARDER].push(Device {
                            local: owner.clone(),
                            slots: vec![Slot {
                                label: format!("{owner}#crossbar"),
                                kind: NodeType::CrossbarPort,
                                projected_hub: None,
                            }],
                            nics: 0,
                            tier: NO_TIER,
                            authored_tier,
                            crossbar: false,
                            forwarding: ports
                                .iter()
                                .map(|port| local(&port.path))
                                .collect::<Result<_>>()?,
                        });
                    }
                }
            }
            input[index] = scope;
        }
        if !unique_packet_labels(&input) {
            return Ok(None);
        }
        Ok(Self::new(input, 0, tiers, terminals, forwarding_edges))
    }
}

/// No placement can share a vertex label with a second device or forwarding
/// body. An incoming map records only names asserted by ancestor scopes.
fn unique_packet_labels(input: &[Scope]) -> bool {
    let mut seen = BTreeSet::new();
    let mut pending = vec![(0usize, BTreeSet::<String>::new())];
    while let Some((term, inherited)) = pending.pop() {
        if !seen.insert((term, inherited.clone())) {
            continue;
        }
        let scope = &input[term];
        let mut visible = inherited;
        for device in scope.devices.iter().flatten() {
            if device.crossbar && device.slots.len() > usize::from(u16::MAX) + 2 {
                return false;
            }
            for slot in &device.slots {
                if !visible.insert(slot.label.clone()) {
                    return false;
                }
            }
        }
        for (name, child) in &scope.children {
            let inherited = visible
                .iter()
                .filter_map(|path| {
                    let suffix = path.strip_prefix(name)?;
                    if suffix.starts_with('#') {
                        Some(suffix.to_owned())
                    } else {
                        suffix.strip_prefix('/').map(str::to_owned)
                    }
                })
                .collect();
            pending.push((*child, inherited));
        }
    }
    true
}

impl Directory {
    /// Every closing physical pin must be exposed as one canonical packet
    /// vertex in each placement of its device. A missing retained port does
    /// not disappear merely because the fixed incast leaves it unqueried.
    pub(super) fn covers_connections(
        &self,
        records: &ScopedRecords,
        paths: &fabric_engine::build::paths::PlainCablePathUsage,
    ) -> bool {
        let counts = &records.model().placement_counts;
        paths
            .classes()
            .values()
            .flat_map(BTreeMap::keys)
            .all(|link| {
                [link.a, link.b].into_iter().all(|end| {
                    self.terminals
                        .get(&end)
                        .is_some_and(|&count| count > 0 && counts.get(&end.0) == Some(&count))
                })
            })
    }
}

fn local_path(scope: &str, path: &str) -> Result<String> {
    if scope.is_empty() {
        return Ok(path.to_owned());
    }
    let tail = path
        .strip_prefix(scope)
        .context("packet path leaves its placing scope")?;
    if tail.is_empty() {
        return Ok(String::new());
    }
    Ok(tail
        .strip_prefix('/')
        .context("packet path leaves its placing scope")?
        .to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term::TermModel;
    use crate::term_packet::{
        logical::CheckedWireBodies, query::QueryPacketTopology, TermPacketTopology,
    };
    use fabric_engine::model_store::{physical, MODEL_FILE};
    use fabric_model::optical::ConstraintMode;
    use fabric_sim::topology::PacketTopology;
    use std::path::Path;
    use std::sync::Arc;

    #[test]
    fn scoped_packet_rows_equal_the_complete_archived_topology() {
        for (name, vertices, nics) in [
            ("minimal-leaf-spine", 59, 8),
            ("nvl72-two-racks", 12_732, 288),
        ] {
            let source = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../examples/designs")
                .join(name)
                .join("design.v");
            let archive = tempfile::tempdir().unwrap();
            physical::build_archive(&source, archive.path(), ConstraintMode::Strict, false)
                .unwrap();
            let (_, conn) = physical::open_archive(archive.path()).unwrap();
            let stored = physical::load_primary(&conn).unwrap();
            let model = Arc::new(TermModel::from_physical_records(stored.into()));
            if name == "minimal-leaf-spine" {
                use fabric_engine::build::routes::{prove_packet_cable_rows, CableRow};

                assert_eq!(prove_packet_cable_rows(&model.stored).unwrap(), Some(16));
                let (key, raw) = model
                    .stored
                    .model
                    .rows
                    .iter()
                    .find(|(key, row)| {
                        key.table == Table::Cables
                            && row["ends"][0][0]["terminal"].is_array()
                            && row["ends"][0][0].get("exits").is_none()
                    })
                    .expect("a wholly local cable lane");
                let mut row: CableRow = serde_json::from_value(raw.clone()).unwrap();
                let (_, pin) = row.ends[0][0].terminal.as_mut().unwrap();
                *pin += 1;
                let damaged_db = archive.path().join("changed.sqlite");
                std::fs::copy(archive.path().join(MODEL_FILE), &damaged_db).unwrap();
                {
                    let rw = rusqlite::Connection::open(&damaged_db).unwrap();
                    let changed_rows = rw
                        .execute(
                            "update physical_fact set value=?1 where term=?2 and collection='cables' and key=?3",
                            rusqlite::params![
                                serde_json::to_string(&row).unwrap(),
                                key.term.0,
                                key.key,
                            ],
                        )
                        .unwrap();
                    assert_eq!(changed_rows, 1);
                }
                let changed = physical::seal(&damaged_db).unwrap();
                let damaged_conn = physical::open_sealed(&damaged_db, &changed).unwrap();
                let altered = physical::load_primary(&damaged_conn).unwrap();
                assert_eq!(prove_packet_cable_rows(&altered).unwrap(), None);
                let damaged_model = Arc::new(TermModel::from_physical_records(altered.into()));
                assert!(QueryPacketTopology::read(damaged_model).unwrap().is_none());
            }
            let dense = TermPacketTopology::read(&model).unwrap();
            let records = model.scoped().unwrap();
            let directory = Directory::read(records).unwrap().unwrap();
            assert_eq!((directory.vertices, directory.nics), (vertices, nics));
            let wires = CheckedWireBodies::read(records, |path| directory.rank(path))
                .unwrap()
                .unwrap();
            let query = QueryPacketTopology::new(model, directory, wires, None);
            assert_eq!(query.num_vertices(), dense.num_vertices());
            assert_eq!(query.last_compute_nic(), dense.last_compute_nic());
            for index in 0..vertices {
                let expected = dense.vertex(index).unwrap();
                assert_eq!(query.vertex_index(expected.path), Some(index));
                assert_eq!(query.vertex_path(index).unwrap(), expected.path);
                assert_eq!(query.vertex_kind(index), Some(expected.kind));
                assert_eq!(
                    query.vertex_tier(index).unwrap(),
                    dense.vertex_tier(index).unwrap()
                );
                let row = dense.flow_links(index).unwrap();
                assert_eq!(
                    query.flow_links(index).unwrap(),
                    row,
                    "{name}: {}",
                    expected.path
                );
                for (slot, &expected) in row.iter().enumerate() {
                    assert_eq!(
                        query
                            .flow_link_at(index, u16::try_from(slot).unwrap())
                            .unwrap(),
                        Some(expected),
                    );
                }
                assert_eq!(
                    query
                        .flow_link_at(index, u16::try_from(row.len()).unwrap())
                        .unwrap(),
                    None
                );
            }
        }
    }
}
