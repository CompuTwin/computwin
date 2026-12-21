//! Incast congestion scenario — many-to-one traffic pattern.
//!
//! Simulates a common AI all-reduce workload where many compute NICs send
//! to a single target NIC, causing queue buildup and tail-drop at the
//! leaf switch port serving the target. Senders are chosen inside the
//! target's declared reachability domain (RT-ARCH-756).

use std::collections::BTreeMap;

use crate::engine::SimEngine;
use crate::error::{Result, SimError};
use crate::machines::store_forward::{SwitchPortConfig, QUEUE_CAPACITY};
use crate::machines::traffic_source::SourceConfig;
use crate::machines::{UnifiedConfig, UnifiedSm};
use crate::topology::PacketTopology;

/// Endpoint receive model for the incast destination NIC (RT-ARCH-170).
///
/// Both values are simulation assumptions chosen by the scenario author. They
/// are not hardware facts about any NIC: no NIC receive buffer or receive rate
/// is modeled from part data. The destination runs the store-and-forward
/// delivery machine, so arriving packets enter a bounded endpoint buffer
/// (tail-drop when full) and are consumed at a fixed service rate. Drops and
/// post-service occupancy samples recorded there belong to the destination's
/// own ComputeNic vertex, which aggregates in the `endpoint` tier group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EndpointReceiveModel {
    /// Assumed endpoint receive buffer, in packets (`1..=QUEUE_CAPACITY`).
    pub buffer_packets: u32,
    /// Assumed packets consumed per tick. The delivery machine services
    /// exactly one packet per tick, so `1` is the only supported value.
    pub packets_per_tick: u32,
}

impl Default for EndpointReceiveModel {
    /// The historical assumption: a 16-packet buffer drained at one packet per tick.
    fn default() -> Self {
        Self {
            buffer_packets: 16,
            packets_per_tick: 1,
        }
    }
}

impl EndpointReceiveModel {
    fn validate(&self) -> Result<SwitchPortConfig> {
        if self.packets_per_tick != 1 {
            return Err(SimError::Other(format!(
                "endpoint receive model assumes {} packets per tick; the delivery machine \
                 services exactly 1",
                self.packets_per_tick
            )));
        }
        if self.buffer_packets == 0 || self.buffer_packets as usize > QUEUE_CAPACITY {
            return Err(SimError::Other(format!(
                "endpoint receive buffer of {} packets is outside 1..={QUEUE_CAPACITY}",
                self.buffer_packets
            )));
        }
        Ok(SwitchPortConfig {
            max_queue_depth: self.buffer_packets,
            _pad: 0,
        })
    }
}

/// What [`IncastScenario::configure`] actually set up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IncastConfiguration {
    /// The destination NIC.
    pub target: u32,
    /// The sending NICs, ascending; at most `num_senders`, all in the
    /// target's reachability domain.
    pub senders: Vec<u32>,
}

/// Incast scenario configuration.
#[derive(Clone, Debug)]
pub struct IncastScenario {
    /// Number of sender compute NICs
    pub num_senders: usize,
    /// Target vertex index (destination compute NIC), or None for auto-select
    pub target_vertex: Option<u32>,
    /// Packet size in bytes
    pub packet_size: u16,
    /// Send interval in ticks
    pub send_interval: u16,
    /// Simulation duration in ticks
    pub duration_ticks: u64,
    /// Explicit endpoint receive assumption for the destination NIC.
    pub destination_receive: EndpointReceiveModel,
}

impl Default for IncastScenario {
    fn default() -> Self {
        Self {
            num_senders: 8,
            target_vertex: None,
            packet_size: 1500,
            send_interval: 1,
            duration_ticks: 100,
            destination_receive: EndpointReceiveModel::default(),
        }
    }
}

impl IncastScenario {
    /// Reject runs that could generate nothing or lose packets uncounted:
    /// a zero-size packet is the engine's empty-slot marker.
    fn validate(&self) -> Result<()> {
        let zero = |field: &'static str| {
            Err(SimError::InvalidScenario {
                field,
                reason: "must be at least 1".to_string(),
            })
        };
        if self.num_senders == 0 {
            return zero("num_senders");
        }
        if self.send_interval == 0 {
            return zero("send_interval");
        }
        if self.packet_size == 0 {
            return zero("packet_size");
        }
        Ok(())
    }

    /// Configure the sim engine for this scenario.
    ///
    /// - Endpoints are the graph's `ComputeNic` vertices. The default target
    ///   is the last one by index; an explicit target must be one.
    /// - Senders are the first `num_senders` NICs, other than the target, in
    ///   the target's declared reachability domain (every NIC under a global
    ///   scope), so every sender is required to reach the target.
    /// - Every non-NIC vertex forwards (store-and-forward switch); NICs that
    ///   are neither sender nor target stay inactive and count what reaches
    ///   them as blackholed.
    /// - The target runs the explicit endpoint receive model (RT-ARCH-170).
    ///
    /// Nothing is written unless the whole configuration is valid.
    pub fn configure<T: PacketTopology + ?Sized>(
        &self,
        engine: &mut SimEngine<UnifiedSm, T>,
    ) -> Result<IncastConfiguration> {
        let (selected, destination_config) = self.prepare(engine.graph())?;
        self.apply(engine, &selected, destination_config);
        Ok(selected)
    }

    pub(crate) fn prepare(
        &self,
        graph: &(impl PacketTopology + ?Sized),
    ) -> Result<(IncastConfiguration, UnifiedConfig)> {
        self.validate()?;
        let destination_config = UnifiedConfig::switch(self.destination_receive.validate()?);
        let nv = graph.num_vertices() as u32;
        let target = match self.target_vertex {
            Some(target) if target >= nv => {
                return Err(SimError::VertexOutOfRange(target, u64::from(nv)))
            }
            Some(target) if !graph.is_compute_nic(target) => {
                return Err(SimError::NotAnEndpoint {
                    vertex: target,
                    node_type: graph
                        .vertex_kind(target)
                        .map(|kind| format!("{kind:?}"))
                        .unwrap_or_default(),
                })
            }
            Some(target) => target,
            None => graph.last_compute_nic().ok_or(SimError::NoEndpoints)?,
        };
        let senders = graph.incast_senders(target, self.num_senders)?;
        Ok((IncastConfiguration { target, senders }, destination_config))
    }

    pub(crate) fn apply<T: PacketTopology + ?Sized>(
        &self,
        engine: &mut SimEngine<UnifiedSm, T>,
        selected: &IncastConfiguration,
        destination_config: UnifiedConfig,
    ) {
        let target = selected.target;
        let senders = &selected.senders;
        let switch_config = UnifiedConfig::switch(SwitchPortConfig {
            max_queue_depth: QUEUE_CAPACITY as u32,
            _pad: 0,
        });
        let source = UnifiedConfig::source(SourceConfig {
            dst: target,
            packet_size: self.packet_size,
            send_interval: self.send_interval,
        });
        let mut endpoints: BTreeMap<_, _> = senders.iter().map(|&v| (v, source)).collect();
        // The target consumes packets through the store-and-forward delivery
        // path under the explicit endpoint receive model.
        endpoints.insert(target, destination_config);
        engine.configure_vertex_roles(switch_config, UnifiedConfig::default(), endpoints);
        engine.start_active_incast(
            senders,
            target,
            crate::machines::UnifiedStats::set_switch_observations,
        );
    }
}
