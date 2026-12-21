//! The full public link coordinates and the smaller set of slots used by a
//! fixed incast. Only a machine with a local-link transition can use the latter.
use crate::link::{LinkTable, LogicalLink};
use crate::packet::PacketSlot;
use crate::routing::RoutingView;
use crate::topology::PacketFlowLink;
use crate::traits::PortStateMachine;

pub(super) type FlowTick<SM> = fn(
    &SM,
    &mut <SM as PortStateMachine>::State,
    &<SM as PortStateMachine>::Config,
    &mut <SM as PortStateMachine>::Stats,
    &[PacketSlot],
    &mut [PacketSlot],
    u32,
    u64,
    &RoutingView,
);

pub(super) enum EngineLinks<SM: PortStateMachine> {
    Complete(LinkTable),
    Fixed(LinkTable<PacketFlowLink>, FlowTick<SM>),
}

pub(super) enum Neighbors<'a, SM: PortStateMachine> {
    Complete(&'a [LogicalLink]),
    Fixed(&'a [PacketFlowLink], FlowTick<SM>),
}

impl<SM: PortStateMachine> EngineLinks<SM> {
    pub(super) fn neighbors(&self, vertex: u32) -> Neighbors<'_, SM> {
        match self {
            Self::Complete(links) => Neighbors::Complete(links.links_of(vertex)),
            Self::Fixed(links, tick) => Neighbors::Fixed(links.links_of(vertex), *tick),
        }
    }

    pub(super) fn slot(&self, vertex: u32, ordinal: usize) -> usize {
        match self {
            Self::Complete(links) => links.global_link_idx(vertex, ordinal),
            Self::Fixed(links, _) => links.global_link_idx(vertex, ordinal),
        }
    }

    pub(super) fn max_degree(&self) -> usize {
        match self {
            Self::Complete(links) => links.max_degree(),
            Self::Fixed(links, _) => links.max_degree(),
        }
    }

    pub(super) fn total_links(&self) -> usize {
        match self {
            Self::Complete(links) => links.total_links(),
            Self::Fixed(links, _) => links.total_links(),
        }
    }
}

impl<SM: PortStateMachine> Neighbors<'_, SM> {
    pub(super) fn len(&self) -> usize {
        match self {
            Self::Complete(row) => row.len(),
            Self::Fixed(row, _) => row.len(),
        }
    }

    pub(super) fn peer(&self, i: usize) -> (u32, u16) {
        match self {
            Self::Complete(row) => (row[i].neighbor_idx, row[i].reverse_link_idx),
            Self::Fixed(row, _) => (row[i].neighbor_idx, row[i].reverse_link_idx),
        }
    }
}
