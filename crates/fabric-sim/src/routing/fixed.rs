//! Packet buffers and immutable next-hop decisions for a checked, fixed incast.
//! Vertex IDs and local ordinals stay in the canonical topology coordinate system.

use super::{QueryRoutes, RoutesView, RoutingMode, RoutingView};
use crate::error::{Result, SimError};
use crate::link::LinkTable;
use crate::scenarios::IncastConfiguration;
use crate::topology::{PacketFlowLink, PacketTopology};
use rustc_hash::FxHashMap;
use std::collections::{btree_map::Entry, BTreeMap};
use std::sync::Arc;

pub(super) struct FixedRoutes {
    pub(super) graph: Arc<dyn PacketTopology>,
    pub(super) target: u32,
    pub(super) hops: FxHashMap<(u32, u32), Option<u16>>,
}

impl RoutingView {
    pub(crate) fn for_incast(
        graph: Arc<dyn PacketTopology>,
        mode: RoutingMode,
        selection: &IncastConfiguration,
    ) -> Result<(LinkTable<PacketFlowLink>, Self)> {
        let target = selection.target;
        let mut routes = QueryRoutes::new(graph.as_ref(), mode, target)?;
        // Both selected ends must have reciprocal incidence even if the
        // sender has no outgoing edge and the search finishes immediately.
        routes.checked_links(target)?;
        let mut rows: BTreeMap<u32, Vec<PacketFlowLink>> = BTreeMap::new();
        let mut hops = FxHashMap::default();
        for &sender in &selection.senders {
            let mut v = sender;
            // The source emits at hop zero. After 255 forwarding switches the
            // following receiver observes and drops the expired packet.
            for distance in 0..=usize::from(u8::MAX) + 1 {
                let links = match rows.entry(v) {
                    Entry::Occupied(row) => row.into_mut(),
                    Entry::Vacant(row) => row.insert(routes.checked_links(v)?.to_vec()),
                };
                if v == target || distance > usize::from(u8::MAX) || hops.contains_key(&(sender, v))
                {
                    break;
                }
                let hop = routes.next_hop(v, sender)?;
                hops.insert((sender, v), hop);
                let Some(ordinal) = hop else { break };
                v = links
                    .get(usize::from(ordinal))
                    .ok_or_else(|| {
                        SimError::RoutingBuild(format!(
                            "flow from {sender} selected missing link {ordinal} at vertex {v}"
                        ))
                    })?
                    .neighbor_idx;
            }
        }
        let links = LinkTable::for_rows(graph.num_vertices() as u32, rows)?;
        Ok((
            links,
            Self {
                routes: RoutesView::Fixed(Arc::new(FixedRoutes {
                    graph,
                    target,
                    hops,
                })),
            },
        ))
    }
}
