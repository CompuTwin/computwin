use super::{
    boundary_join::JoinPlan,
    net_ranks::{NetRankPlans, Phase},
    LocalCell, LocalTerminalWire, LocalWiring, TermKey,
};
use crate::{
    verilog::RawAttachmentLookup,
    verilog_internal::{Endpoint, TerminalNetLookup},
};
use anyhow::Result;
use std::{
    collections::BTreeMap,
    num::NonZeroUsize,
    sync::{Arc, Mutex},
};

use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) type NetCoordinate = (u32, u64);

/// A placed net keeps its local rank plans and its link to the owning parent.
/// Forward and inverse queries both cross the original ordered boundary spans.
pub(super) struct OwnerTerminalNets {
    by_name: BTreeMap<Arc<str>, usize>,
    owners: Vec<PlacedNets>,
    nodes: Vec<NetNode>,
    boundaries: Vec<PlacedBoundary>,
    next_net: usize,
    ranks: NetRankPlans,
    inherited_roots: Option<Box<RootNetPartition>>,
    closed_peers: BTreeMap<TermKey, ClosedPeers>,
    closed_peer_walks: AtomicUsize,
    shared_peer_reads: AtomicUsize,
}

#[derive(Default)]
struct NetNode {
    first_net: usize,
    parent: Option<NonZeroUsize>,
    cell: u32,
    own_ranks: usize,
    boundary_ranks: usize,
    owner: Option<NonZeroUsize>,
    boundary: Option<NonZeroUsize>,
}

pub(super) struct RootNetPartition {
    representatives: BTreeMap<usize, usize>,
    members: BTreeMap<usize, Vec<NetCoordinate>>,
}

struct PlacedBoundary {
    term: TermKey,
    plan: Arc<JoinPlan>,
    children: Vec<(LocalCell, usize)>,
    complete_child: bool,
}

/// Demand-driven inverses of nets that originate inside complete child
/// universes. Each peer keeps its terminal occurrence and a relative preorder
/// ordinal. Actual labels and alias normalization belong to the placement.
#[derive(Default)]
struct ClosedPeers {
    repeated: bool,
    by_net: Mutex<BTreeMap<NetCoordinate, Arc<[RelativePeer]>>>,
}

struct RelativePeer {
    node_offset: usize,
    slot: usize,
}

struct PlacedNets {
    owner: Arc<str>,
    wiring: Arc<LocalWiring>,
    node: usize,
}

impl PlacedNets {
    fn visit_slot(
        &self,
        slot: usize,
        visit: &mut dyn FnMut(&str, &str, bool) -> Result<()>,
    ) -> Result<()> {
        visit(
            &self.owner,
            &self.wiring.terminal_names[slot],
            self.wiring.terminals[slot].2,
        )
    }
}

impl RootNetPartition {
    pub(super) fn new(partition: &[usize], point: impl Fn(usize) -> Option<NetCoordinate>) -> Self {
        let mut representatives = BTreeMap::new();
        let mut members = BTreeMap::new();
        for (net, &id) in partition.iter().enumerate() {
            if id == net {
                continue;
            }
            representatives.insert(net, id);
            let joined = members
                .entry(id)
                .or_insert_with(|| vec![point(id).expect("a root net")]);
            joined.push(point(net).expect("a root net"));
        }
        Self {
            representatives,
            members,
        }
    }

    pub(super) fn from_coordinates(
        coordinates: Vec<NetCoordinate>,
        pairs: &[[NetCoordinate; 2]],
    ) -> Self {
        let mut representatives = BTreeMap::new();
        let partition = coordinates
            .iter()
            .copied()
            .enumerate()
            .map(|(rank, point)| {
                let representative = pairs
                    .binary_search_by_key(&point, |pair| pair[0])
                    .ok()
                    .map_or(point, |at| pairs[at][1]);
                *representatives.entry(representative).or_insert(rank)
            })
            .collect::<Vec<_>>();
        Self::new(&partition, |net| coordinates.get(net).copied())
    }

    pub(super) fn representative(&self, net: usize) -> usize {
        self.representatives.get(&net).copied().unwrap_or(net)
    }

    pub(super) fn members(&self, net: usize) -> Option<&[NetCoordinate]> {
        self.members.get(&net).map(Vec::as_slice)
    }
}

/// Visit local occurrences in source order across one or several joined coordinates.
pub(super) fn visit_slots(
    wiring: &LocalWiring,
    points: &[NetCoordinate],
    mut visit: impl FnMut(usize) -> Result<()>,
) -> Result<bool> {
    let mut merged = Vec::new();
    let slots = if let [point] = points {
        wiring
            .slots_by_wire
            .get(point)
            .map_or(&[][..], Vec::as_slice)
    } else {
        merged.extend(points.iter().flat_map(|point| {
            wiring
                .slots_by_wire
                .get(point)
                .into_iter()
                .flatten()
                .copied()
        }));
        merged.sort_unstable();
        &merged
    };
    for &slot in slots {
        visit(slot)?;
    }
    Ok(!slots.is_empty())
}

/// Follow actual child coordinates in the original slot order, once per point.
pub(super) fn visit_children(
    boundary: &JoinPlan,
    points: &[NetCoordinate],
    mut visit: impl FnMut(LocalCell, &[NetCoordinate]) -> Result<()>,
) -> Result<()> {
    let mut children = Vec::new();
    for &point in points {
        boundary.children_at(point, |cell, child| children.push((cell, child)));
    }
    children.sort_unstable();
    children.dedup();
    for entries in children.chunk_by(|left, right| left.0 == right.0) {
        let cell = entries[0].0;
        let mut multiple = Vec::new();
        let points = if let [(_, point)] = entries {
            std::slice::from_ref(point)
        } else {
            multiple.extend(entries.iter().map(|entry| entry.1));
            &multiple
        };
        visit(cell, points)?;
    }
    Ok(())
}

impl Default for OwnerTerminalNets {
    fn default() -> Self {
        Self {
            by_name: BTreeMap::new(),
            owners: Vec::new(),
            nodes: vec![NetNode::default()],
            boundaries: Vec::new(),
            next_net: 0,
            ranks: NetRankPlans::default(),
            inherited_roots: None,
            closed_peers: BTreeMap::new(),
            closed_peer_walks: AtomicUsize::new(0),
            shared_peer_reads: AtomicUsize::new(0),
        }
    }
}

impl OwnerTerminalNets {
    /// The placed IDs already refer to their immutable rank plans.
    pub(super) fn finish(&mut self) {
        self.ranks.finish();
        self.closed_peers.retain(|_, peers| peers.repeated);
    }

    pub(super) fn add_child(&mut self, parent: usize, cell: LocalCell, child: usize) {
        debug_assert_eq!(self.nodes.len(), child);
        let parent = self.nodes[parent].boundary.map(|boundary| {
            self.boundaries[boundary.get() - 1]
                .children
                .push((cell, child));
            NonZeroUsize::new(parent + 1).expect("a placed parent ordinal")
        });
        self.nodes.push(NetNode {
            first_net: self.next_net,
            parent,
            cell: cell.0,
            ..Default::default()
        });
    }

    fn coverage(&mut self, node: usize) -> usize {
        let placed = &self.nodes[node];
        let Some(parent) = placed.parent else {
            return 0;
        };
        let cell = LocalCell(placed.cell);
        let boundary = self.nodes[parent.get() - 1]
            .boundary
            .expect("a placed parent boundary");
        let boundary = &self.boundaries[boundary.get() - 1];
        self.ranks
            .coverage(boundary.term, cell, || boundary.plan.coverage(cell))
    }

    pub(super) fn set_boundary(&mut self, node: usize, term: TermKey, plan: Arc<JoinPlan>) {
        if plan.is_empty() {
            return;
        }
        debug_assert_eq!(node + 1, self.nodes.len());
        let coverage = self.coverage(node);
        let placed = &mut self.nodes[node];
        placed.boundary_ranks = self.ranks.plan(
            term,
            Phase::Boundary {
                own: placed.own_ranks,
            },
            coverage,
            |emit| {
                plan.replay(|parent, _, _| emit(parent));
            },
        );
        self.next_net += self.ranks.get(placed.boundary_ranks).len();
        self.boundaries.push(PlacedBoundary {
            term,
            plan,
            children: Vec::new(),
            complete_child: false,
        });
        placed.boundary = NonZeroUsize::new(self.boundaries.len());
    }

    pub(super) fn mark_complete_child(&mut self, node: usize) {
        let Some(boundary) = self.nodes[node].boundary else {
            return;
        };
        let boundary = &mut self.boundaries[boundary.get() - 1];
        boundary.complete_child = true;
        self.closed_peers
            .entry(boundary.term)
            .and_modify(|peers| peers.repeated = true)
            .or_default();
    }

    pub(super) fn insert(
        &mut self,
        node: usize,
        term: TermKey,
        owner: String,
        wiring: Arc<LocalWiring>,
    ) {
        if wiring.terminals.is_empty() {
            return;
        }
        debug_assert_eq!(node + 1, self.nodes.len());
        let coverage = self.coverage(node);
        let placed = &mut self.nodes[node];
        placed.own_ranks = self.ranks.plan(term, Phase::Terminals, coverage, |emit| {
            for (_, wire, _) in &wiring.terminals {
                let LocalTerminalWire::Net(point) = *wire else {
                    unreachable!("physical terminal wires checked before assignment")
                };
                emit(point);
            }
        });
        self.next_net += self.ranks.get(placed.own_ranks).len();
        let owner = Arc::<str>::from(owner);
        self.by_name.insert(Arc::clone(&owner), self.owners.len());
        self.owners.push(PlacedNets {
            owner,
            wiring,
            node,
        });
        placed.owner = NonZeroUsize::new(self.owners.len());
    }

    fn net_at(&self, mut node: usize, mut point: NetCoordinate) -> Option<usize> {
        loop {
            let placed = &self.nodes[node];
            let own = self.ranks.get(placed.own_ranks);
            if let Some(rank) = own.rank(point) {
                return Some(placed.first_net + rank);
            }
            if let Some(rank) = self.ranks.get(placed.boundary_ranks).rank(point) {
                return Some(placed.first_net + own.len() + rank);
            }

            let parent = placed.parent?.get() - 1;
            let cell = LocalCell(placed.cell);
            let plan = self.nodes[parent]
                .boundary
                .expect("a placed parent boundary");
            point = self.boundaries[plan.get() - 1]
                .plan
                .parent_at(cell, point)?;
            node = parent;
        }
    }

    /// Only a net starting at the checked root can continue into its parent.
    pub(super) fn root_coordinate(&self, net: usize) -> Option<NetCoordinate> {
        let root = &self.nodes[0];
        let own = self.ranks.get(root.own_ranks);
        own.point(net).or_else(|| {
            self.ranks
                .get(root.boundary_ranks)
                .point(net.checked_sub(own.len())?)
        })
    }

    pub(super) fn root_coordinates(&self) -> Vec<NetCoordinate> {
        let root = &self.nodes[0];
        let count =
            self.ranks.get(root.own_ranks).len() + self.ranks.get(root.boundary_ranks).len();
        (0..count)
            .map(|rank| self.root_coordinate(rank).expect("a root net coordinate"))
            .collect()
    }

    /// Merge only proved ancestor joins on root-local IDs. Inverse traversal
    /// still visits actual occurrences in the original within-owner order.
    pub(super) fn join_roots(&mut self, partition: &[usize]) {
        self.inherited_roots = Some(Box::new(RootNetPartition::new(partition, |net| {
            self.root_coordinate(net)
        })));
    }

    /// Express a placed coordinate quotient in this universe's original
    /// root rank order. The join representative need not be the first
    /// coordinate or even be materialized in this local view.
    pub(super) fn join_coordinates(&mut self, pairs: &[[NetCoordinate; 2]]) {
        self.inherited_roots = (!pairs.is_empty()).then(|| {
            Box::new(RootNetPartition::from_coordinates(
                self.root_coordinates(),
                pairs,
            ))
        });
    }

    fn net_of_slot(&self, placed: &PlacedNets, slot: usize) -> Option<usize> {
        let LocalTerminalWire::Net(point) = placed.wiring.terminals[slot].1 else {
            return None;
        };
        let net = self.net_at(placed.node, point)?;
        Some(
            self.inherited_roots
                .as_ref()
                .and_then(|roots| roots.representatives.get(&net).copied())
                .unwrap_or(net),
        )
    }

    fn visit_node(
        &self,
        node: usize,
        points: &[NetCoordinate],
        visit: &mut impl FnMut(&PlacedNets, usize) -> Result<()>,
    ) -> Result<bool> {
        let mut found = false;
        if let Some(owner) = self.nodes[node].owner {
            let part = &self.owners[owner.get() - 1];
            found = visit_slots(&part.wiring, points, |slot| visit(part, slot))?;
        }
        if let Some(boundary) = self.nodes[node].boundary {
            let boundary = &self.boundaries[boundary.get() - 1];
            visit_children(&boundary.plan, points, |cell, points| {
                if let Ok(index) = boundary
                    .children
                    .binary_search_by_key(&cell, |&(slot, _)| slot)
                {
                    let child = boundary.children[index].1;
                    found |= self.visit_node(child, points, visit)?;
                }
                Ok(())
            })?;
        }
        Ok(found)
    }

    fn visit_placed(
        &self,
        node: usize,
        points: &[NetCoordinate],
        visit: &mut dyn FnMut(&str, &str, bool) -> Result<()>,
    ) -> Result<bool> {
        self.visit_node(node, points, &mut |owner, slot| {
            owner.visit_slot(slot, visit)
        })
    }

    fn visit_closed(
        &self,
        node: usize,
        point: NetCoordinate,
        plans: &ClosedPeers,
        visit: &mut dyn FnMut(&str, &str, bool) -> Result<()>,
    ) -> Result<bool> {
        let peers = {
            let mut by_net = plans.by_net.lock().expect("a closed peer plan lock");
            match by_net.entry(point) {
                std::collections::btree_map::Entry::Occupied(slot) => {
                    self.shared_peer_reads.fetch_add(1, Ordering::Relaxed);
                    Arc::clone(slot.get())
                }
                std::collections::btree_map::Entry::Vacant(slot) => {
                    self.closed_peer_walks.fetch_add(1, Ordering::Relaxed);
                    let mut peers = Vec::new();
                    self.visit_node(node, &[point], &mut |owner, slot| {
                        peers.push(RelativePeer {
                            node_offset: owner.node - node,
                            slot,
                        });
                        Ok(())
                    })?;
                    Arc::clone(slot.insert(peers.into()))
                }
            }
        };
        for peer in peers.iter() {
            let owner = self.nodes[node + peer.node_offset]
                .owner
                .expect("a relative terminal owner");
            self.owners[owner.get() - 1].visit_slot(peer.slot, visit)?;
        }
        Ok(!peers.is_empty())
    }

    pub(super) fn owner_count(&self) -> usize {
        self.owners.len()
    }

    pub(super) fn peer_storage(&self) -> (usize, usize) {
        let references = self.nodes.capacity() * std::mem::size_of::<NetNode>()
            + self.boundaries.capacity() * std::mem::size_of::<PlacedBoundary>()
            + self
                .boundaries
                .iter()
                .map(|boundary| {
                    boundary.children.capacity() * std::mem::size_of::<(LocalCell, usize)>()
                })
                .sum::<usize>();
        (
            self.owners
                .iter()
                .map(|row| row.wiring.terminals.len())
                .sum(),
            references,
        )
    }

    /// Compare the demanded inverse against the old per-occurrence construction.
    pub(super) fn verify_raw_peers(&self) -> Result<()> {
        let mut expected = BTreeMap::<usize, Vec<_>>::new();
        for part in &self.owners {
            for slot in 0..part.wiring.terminals.len() {
                let net = self
                    .net_of_slot(part, slot)
                    .expect("a physical terminal has a net");
                expected.entry(net).or_default().push((
                    part.owner.as_ref(),
                    part.wiring.terminal_names[slot].as_ref(),
                    part.wiring.terminals[slot].2,
                ));
            }
        }
        for net in 0..self.next_net {
            let rows = expected.get(&net).map_or(&[][..], Vec::as_slice);
            let mut count = 0;
            let found = self.visit_raw(net, &mut |owner, terminal, required| {
                anyhow::ensure!(
                    rows.get(count) == Some(&(owner, terminal, required)),
                    "raw peer order or identity differs at net {net}, occurrence {count}"
                );
                count += 1;
                Ok(())
            })?;
            anyhow::ensure!(
                found == !rows.is_empty() && count == rows.len(),
                "raw peer count differs at net {net}"
            );
        }
        Ok(())
    }

    /// The independent boundary comparison can still enumerate exact keys.
    pub(super) fn entries(&self) -> impl Iterator<Item = (Endpoint, usize)> + '_ {
        self.owners.iter().flat_map(move |placed| {
            placed
                .wiring
                .terminal_slots
                .iter()
                .map(move |(terminal, &slot)| {
                    (
                        (placed.owner.to_string(), terminal.to_string()),
                        self.net_of_slot(placed, slot)
                            .expect("a physical terminal has a net"),
                    )
                })
        })
    }

    pub(super) fn closed_peer_work(&self) -> (usize, usize) {
        (
            self.closed_peer_walks.load(Ordering::Relaxed),
            self.shared_peer_reads.load(Ordering::Relaxed),
        )
    }

    pub(super) fn plan_observation(&self) -> (usize, usize, usize) {
        self.ranks.observations()
    }
}

impl TerminalNetLookup for OwnerTerminalNets {
    fn net_of(&self, (owner, terminal): &Endpoint) -> Option<usize> {
        let placed = &self.owners[*self.by_name.get(owner.as_str())?];
        let &slot = placed.wiring.terminal_slots.get(terminal.as_str())?;
        self.net_of_slot(placed, slot)
    }
}

impl RawAttachmentLookup for OwnerTerminalNets {
    fn visit_raw(
        &self,
        net: usize,
        visit: &mut dyn FnMut(&str, &str, bool) -> Result<()>,
    ) -> Result<bool> {
        if net >= self.next_net {
            return Ok(false);
        }
        if let Some(roots) = &self.inherited_roots {
            if let Some(points) = roots.members.get(&net) {
                return self.visit_placed(0, points, visit);
            }
            if roots.representatives.contains_key(&net) {
                return Ok(false);
            }
        }
        // The last placement starting at this ID or earlier owns the net.
        // Placements that add none share the start of the next placement.
        let node = self.nodes.partition_point(|placed| placed.first_net <= net) - 1;
        let placed = &self.nodes[node];
        let relative = net - placed.first_net;
        let own = self.ranks.get(placed.own_ranks);
        let point = own
            .point(relative)
            .or_else(|| {
                self.ranks
                    .get(placed.boundary_ranks)
                    .point(relative - own.len())
            })
            .expect("a global net is assigned by its placed rank plan");
        // A local rank is assigned only when no parent mapping owns this
        // point. Only complete subtrees have fixed descendant ordinals.
        // Placed root partitions and partial owner projections stay live.
        if let Some(boundary) = placed.boundary {
            let boundary = &self.boundaries[boundary.get() - 1];
            if boundary.complete_child {
                if let Some(plans) = self.closed_peers.get(&boundary.term) {
                    return self.visit_closed(node, point, plans, visit);
                }
                self.closed_peer_walks.fetch_add(1, Ordering::Relaxed);
            }
        }
        self.visit_placed(node, &[point], visit)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        build::internal::{LocalPin, LocalTerminalWire},
        verilog::AttachmentPeers,
    };

    fn recipe(records: &[(&str, bool, NetCoordinate)]) -> Arc<LocalWiring> {
        let terminal_names: Vec<Arc<str>> =
            records.iter().map(|(id, _, _)| Arc::from(*id)).collect();
        let terminals = records
            .iter()
            .enumerate()
            .map(|(pin, (_, required, wire))| {
                (
                    LocalPin(pin as u32),
                    LocalTerminalWire::Net(*wire),
                    *required,
                )
            })
            .collect::<Vec<_>>();
        Arc::new(LocalWiring {
            pools: Default::default(),
            slots_by_wire: LocalWiring::slots_by_wire(&terminals),
            terminal_fault: None,
            terminals,
            terminal_slots: terminal_names
                .iter()
                .cloned()
                .enumerate()
                .map(|(slot, name)| (name, slot))
                .collect(),
            terminal_names,
        })
    }

    #[test]
    fn indexed_peers_preserve_raw_occurrences_and_ordered_canonical_flags() {
        let mut nets = OwnerTerminalNets::default();
        nets.set_boundary(
            0,
            TermKey(0),
            Arc::new(JoinPlan::from_points(&[
                (7, (0, 7), LocalCell(0), (0, 0)),
                (8, (0, 8), LocalCell(0), (0, 1)),
                (7, (0, 7), LocalCell(1), (0, 1)),
                (7, (0, 7), LocalCell(1), (0, 0)),
                (7, (0, 7), LocalCell(1), (0, 1)), // Same occupied point only once.
                (7, (0, 7), LocalCell(2), (0, 0)),
                (7, (0, 7), LocalCell(2), (0, 1)),
                (8, (0, 8), LocalCell(2), (0, 1)), // Overwrites the prior parent.
                (7, (0, 7), LocalCell(3), (0, 0)), // An omitted child.
                (6, (0, 6), LocalCell(3), (0, 0)), // No physical occurrence.
            ])),
        );
        nets.add_child(0, LocalCell(0), 1);
        nets.insert(
            1,
            TermKey(1),
            "z".into(),
            recipe(&[("pin", true, (0, 0)), ("pin", false, (0, 1))]),
        );
        nets.add_child(0, LocalCell(1), 2);
        nets.insert(
            2,
            TermKey(2),
            "b".into(),
            recipe(&[
                ("b0", false, (0, 1)),
                ("b1", false, (0, 0)),
                ("local", true, (0, 2)),
            ]),
        );
        nets.add_child(0, LocalCell(2), 3);
        nets.insert(
            3,
            TermKey(3),
            "a".into(),
            recipe(&[("link", false, (0, 0)), ("other", false, (0, 1))]),
        );
        nets.verify_raw_peers().unwrap();
        assert_eq!(nets.net_of(&("z".into(), "pin".into())), Some(2));
        let mut raw = Vec::new();
        assert!(nets
            .visit_raw(1, &mut |owner, terminal, required| {
                raw.push((owner.to_owned(), terminal.to_owned(), required));
                Ok(())
            })
            .unwrap());
        assert_eq!(
            raw,
            [
                ("z".into(), "pin".into(), true),
                ("b".into(), "b0".into(), false),
                ("b".into(), "b1".into(), false),
                ("a".into(), "link".into(), false),
            ]
        );

        let aliases = BTreeMap::from([(("z".into(), "pin".into()), ("a".into(), "link".into()))]);
        let peers = AttachmentPeers::joined(&nets, &aliases);
        assert!(peers.get(0).unwrap().is_none());
        let local = peers.on(3).unwrap();
        assert_eq!(local.len(), 1);
        assert_eq!(local[0].owner, "b");
        assert_eq!(local[0].terminal, "local");
        assert!(local[0].required);
        let ordered = peers.on(1).unwrap();
        let actual: Vec<_> = ordered
            .iter()
            .map(|p| (p.owner.as_str(), p.terminal.as_str(), p.required))
            .collect();
        assert_eq!(
            actual,
            [("a", "link", true), ("b", "b0", false), ("b", "b1", false)]
        );

        nets.join_roots(&[0, 1, 1]);
        assert_eq!(nets.net_of(&("z".into(), "pin".into())), Some(1));
        assert!(!nets.visit_raw(2, &mut |_, _, _| unreachable!()).unwrap());
        let mut joined = Vec::new();
        assert!(nets
            .visit_raw(1, &mut |owner, terminal, required| {
                joined.push((owner.to_owned(), terminal.to_owned(), required));
                Ok(())
            })
            .unwrap());
        assert_eq!(
            joined,
            [
                ("z".into(), "pin".into(), true),
                ("z".into(), "pin".into(), false),
                ("b".into(), "b0".into(), false),
                ("b".into(), "b1".into(), false),
                ("a".into(), "link".into(), false),
                ("a".into(), "other".into(), false),
            ]
        );
        nets.verify_raw_peers().unwrap();
    }
    #[test]
    fn equal_local_ranks_resolve_through_each_placed_boundary() {
        let mut nets = OwnerTerminalNets::default();
        let incoming = (1, 3);
        let private = (9, 9);
        nets.set_boundary(
            0,
            TermKey(0),
            Arc::new(JoinPlan::from_points(&[
                (5, (0, 0), LocalCell(0), incoming),
                (6, (0, 1), LocalCell(1), incoming),
                (7, (0, 2), LocalCell(0), incoming), // Overwrites cell 0 only.
            ])),
        );

        let parts = recipe(&[("shared", true, incoming), ("local", false, private)]);
        let inside = Arc::new(JoinPlan::from_points(&[
            (12, private, LocalCell(0), (2, 2)),
            (13, incoming, LocalCell(0), (2, 3)),
            (14, (10, 7), LocalCell(0), (2, 4)),
        ]));
        let peers = recipe(&[
            ("local", false, (2, 2)),
            ("outer", false, (2, 3)),
            ("interior", false, (2, 4)),
        ]);
        for (cell, node, owner) in [(LocalCell(0), 1, "first"), (LocalCell(1), 3, "second")] {
            nets.add_child(0, cell, node);
            nets.insert(node, TermKey(1), owner.into(), Arc::clone(&parts));
            nets.set_boundary(node, TermKey(1), Arc::clone(&inside));
            nets.mark_complete_child(node);
            nets.add_child(node, LocalCell(0), node + 1);
            nets.insert(
                node + 1,
                TermKey(2),
                format!("{owner}/leaf"),
                Arc::clone(&peers),
            );
        }
        nets.finish();
        assert_eq!(nets.nodes[1].own_ranks, nets.nodes[3].own_ranks);
        assert_eq!(nets.nodes[1].boundary_ranks, nets.nodes[3].boundary_ranks);
        assert_eq!(nets.nodes[2].own_ranks, nets.nodes[4].own_ranks);

        let expected = [
            ("first", "shared", 2),
            ("second", "shared", 1),
            ("first/leaf", "local", 3),
            ("first/leaf", "outer", 2),
            ("first/leaf", "interior", 4),
            ("second/leaf", "local", 5),
            ("second/leaf", "outer", 1),
            ("second/leaf", "interior", 6),
        ];
        for (owner, terminal, net) in expected {
            assert_eq!(
                nets.net_of(&(owner.into(), terminal.into())),
                Some(net),
                "follow the exact placed boundary for {owner}/{terminal}",
            );
        }
        assert_eq!(nets.next_net, 7);
        assert!(!nets.visit_raw(0, &mut |_, _, _| unreachable!()).unwrap());

        assert!(!nets.visit_raw(7, &mut |_, _, _| unreachable!()).unwrap());
        let raw = |net| {
            let mut rows = Vec::new();
            assert!(nets
                .visit_raw(net, &mut |owner, terminal, required| {
                    rows.push((owner.to_owned(), terminal.to_owned(), required));
                    Ok(())
                })
                .unwrap());
            rows
        };
        assert_eq!(
            raw(3),
            [
                ("first".into(), "local".into(), false),
                ("first/leaf".into(), "local".into(), false)
            ]
        );
        assert_eq!(
            raw(5),
            [
                ("second".into(), "local".into(), false),
                ("second/leaf".into(), "local".into(), false)
            ]
        );
        assert_eq!(
            raw(2),
            [
                ("first".into(), "shared".into(), true),
                ("first/leaf".into(), "outer".into(), false)
            ]
        );
        assert_eq!(
            raw(1),
            [
                ("second".into(), "shared".into(), true),
                ("second/leaf".into(), "outer".into(), false)
            ]
        );
        assert_eq!(nets.closed_peer_work(), (1, 1));
        nets.verify_raw_peers().unwrap();
        nets.join_roots(&[0, 1, 1]);
        nets.verify_raw_peers().unwrap();
    }
}
