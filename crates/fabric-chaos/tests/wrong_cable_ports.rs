//! RT-ARCH-054: a wrong-cable event re-plugs a designed cable only into real,
//! unused PortDefs of the design inventory; it never invents port names, and
//! it produces no event when the design has no free port.
use std::collections::BTreeSet;

use fabric_chaos::config::{ChaosConfig, TechnicianConfig};
use fabric_chaos::engine::ChaosEngine;
use fabric_chaos::events::ChaosEvent;
use fabric_model::{CableMedium, ConnectionDef, FabricDef, PortDef, PortDirection, SwitchDef};

fn switch(fabric: &mut FabricDef, name: &str, tier: &str, ports: u32) {
    fabric.add_switch(SwitchDef {
        name: name.into(),
        path: name.into(),
        tier: tier.into(),
        num_ports: ports,
        ports: (0..ports)
            .map(|i| PortDef {
                index: i,
                path: format!("{name}/port-{i}"),
                direction: PortDirection::Up,
            })
            .collect(),
        ..Default::default()
    });
}

/// Two leaves on one spine. With `spare`, every switch has unused PortDefs.
fn fabric(spare: bool) -> FabricDef {
    let mut fabric = FabricDef::new("rt054-wrong-cable");
    let extra = if spare { 3 } else { 0 };
    switch(&mut fabric, "leaf0", "leaf", 1 + extra);
    switch(&mut fabric, "leaf1", "leaf", 1 + extra);
    switch(&mut fabric, "spine0", "spine", 2 + extra);
    for (src, dst) in [
        ("leaf0/port-0", "spine0/port-0"),
        ("leaf1/port-0", "spine0/port-1"),
    ] {
        fabric.add_connection(ConnectionDef {
            src_path: src.into(),
            dst_path: dst.into(),
            positions: 2,
            length_nm: Some(fabric_model::Length::from_cm(300).unwrap()),
            length_unknown: None,
            cable_name: None,
            bundle_name: None,
            medium: CableMedium::Fiber,
            mate_key: None,
            polarity: None,
            segment_cable_ids: Vec::new(),
        });
    }
    fabric
}

fn wrong_cable_only() -> ChaosConfig {
    ChaosConfig {
        event_probability: 1.0,
        intensity: 1.0,
        weight_cable_cut: 0,
        weight_degradation: 0,
        weight_wrong_cable: 1,
        weight_bundle_damage: 0,
        weight_transceiver_flap: 0,
    }
}

fn technician() -> TechnicianConfig {
    TechnicianConfig {
        travel_ticks: 1,
        repair_ticks: 1,
        error_rate: 0.0,
    }
}

fn occupied_ports(engine: &ChaosEngine) -> BTreeSet<String> {
    engine
        .observed()
        .links
        .iter()
        .flat_map(|l| [l.src_port.clone(), l.dst_port.clone()])
        .collect()
}

#[test]
fn wrong_cable_uses_only_real_unused_design_ports() {
    let design = fabric(true);
    let designed: BTreeSet<&str> = design
        .connections
        .iter()
        .flat_map(|c| [c.src_path.as_str(), c.dst_path.as_str()])
        .collect();
    let mut events = 0;
    for seed in 0..32u64 {
        let mut engine = ChaosEngine::new(design.clone(), wrong_cable_only(), technician(), seed)
            .expect("engine");
        // Ports occupied when the tick starts: chaos runs first in a tick, so
        // a wrong cable may only take ports free at the end of the last tick.
        let mut occupied = occupied_ports(&engine);
        for _ in 0..30 {
            let result = engine.tick();
            for event in &result.chaos_events {
                let ChaosEvent::WrongCable {
                    wrong_src_device,
                    wrong_src_port,
                    wrong_dst_device,
                    wrong_dst_port,
                    ..
                } = event
                else {
                    continue;
                };
                events += 1;
                for (device, port) in [
                    (wrong_src_device, wrong_src_port),
                    (wrong_dst_device, wrong_dst_port),
                ] {
                    assert_eq!(
                        design.port_owner_path(port).unwrap(),
                        Some(device.as_str()),
                        "wrong-cable port {port} is not a PortDef of {device}"
                    );
                    assert!(
                        !designed.contains(port.as_str()),
                        "wrong-cable port {port} is a designed endpoint"
                    );
                    assert!(
                        !occupied.contains(port.as_str()),
                        "wrong-cable port {port} was already in use"
                    );
                }
            }
            occupied = occupied_ports(&engine);
        }
    }
    assert!(events > 0, "fixture must exercise wrong-cable events");
}

#[test]
fn wrong_cable_is_rejected_when_the_design_has_no_free_port() {
    let design = fabric(false);
    for seed in 0..16u64 {
        let mut engine = ChaosEngine::new(design.clone(), wrong_cable_only(), technician(), seed)
            .expect("engine");
        for _ in 0..30 {
            let result = engine.tick();
            assert!(
                !result
                    .chaos_events
                    .iter()
                    .any(|e| matches!(e, ChaosEvent::WrongCable { .. })),
                "no free PortDef exists, so no wrong-cable event may be generated"
            );
            for link in &engine.observed().links {
                for port in [&link.src_port, &link.dst_port] {
                    assert!(
                        design.port_owner_path(port).unwrap().is_some(),
                        "observed link uses invented port {port}"
                    );
                }
            }
        }
    }
}
