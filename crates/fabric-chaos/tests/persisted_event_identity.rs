//! RT-ARCH-054 box 3: chaos events resolve persisted identities of the checked
//! GraphIR and never reconstruct them from cable names or endpoint paths.
use std::collections::{BTreeMap, BTreeSet};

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
                path: format!("{name}/p{i}"),
                direction: PortDirection::Up,
            })
            .collect(),
        ..Default::default()
    });
}

/// Two leaves and a spine. Four named cables in two declared bundles. The cable
/// names are chosen so a name-prefix grouping would cross the declared bundles:
/// `CAB-100` (tray-a) shares the prefix `CAB-10` with `CAB-101`/`CAB-102` (tray-b).
fn bundled_fabric() -> FabricDef {
    let mut fabric = FabricDef::new("rt054-bundles");
    switch(&mut fabric, "leaf0", "leaf", 4);
    switch(&mut fabric, "leaf1", "leaf", 4);
    switch(&mut fabric, "spine0", "spine", 4);
    for (src, dst, cable, bundle) in [
        ("leaf0/p0", "spine0/p0", "CAB-100", "tray-a"),
        ("leaf0/p1", "spine0/p1", "XYZ-9", "tray-a"),
        ("leaf1/p0", "spine0/p2", "CAB-101", "tray-b"),
        ("leaf1/p1", "spine0/p3", "CAB-102", "tray-b"),
    ] {
        fabric.add_connection(ConnectionDef {
            src_path: src.into(),
            dst_path: dst.into(),
            positions: 2,
            length_nm: Some(fabric_model::Length::from_cm(300).unwrap()),
            length_unknown: None,
            cable_name: Some(cable.into()),
            bundle_name: Some(bundle.into()),
            medium: CableMedium::Fiber,
            mate_key: None,
            polarity: None,
            segment_cable_ids: Vec::new(),
        });
    }
    fabric
}

fn only(kind: &str) -> ChaosConfig {
    ChaosConfig {
        event_probability: 1.0,
        intensity: 1.0,
        weight_cable_cut: u32::from(kind == "cut"),
        weight_degradation: 0,
        weight_wrong_cable: 0,
        weight_bundle_damage: u32::from(kind == "bundle"),
        weight_transceiver_flap: u32::from(kind == "flap"),
    }
}

fn idle_technician() -> TechnicianConfig {
    TechnicianConfig {
        travel_ticks: 1,
        repair_ticks: 1,
        error_rate: 0.0,
    }
}

#[test]
fn bundle_damage_groups_by_persisted_bundle_not_name_prefix() {
    let fabric = bundled_fabric();
    let bundles: BTreeMap<String, BTreeSet<String>> =
        fabric
            .connections
            .iter()
            .fold(BTreeMap::new(), |mut acc, connection| {
                acc.entry(connection.bundle_name.clone().unwrap())
                    .or_insert_with(BTreeSet::new)
                    .insert(connection.canonical_cable_identity());
                acc
            });
    let mut bundle_events = 0;
    for seed in 0..32u64 {
        let mut engine = ChaosEngine::new(fabric.clone(), only("bundle"), idle_technician(), seed)
            .expect("engine");
        for _ in 0..20 {
            let result = engine.tick();
            for (event, targets) in result.chaos_events.iter().zip(&result.chaos_event_targets) {
                let ChaosEvent::BundleDamage { bundle_prefix, .. } = event else {
                    continue;
                };
                bundle_events += 1;
                let members = bundles.get(bundle_prefix).unwrap_or_else(|| {
                    panic!("bundle identity {bundle_prefix:?} is not a persisted bundle")
                });
                assert!(!targets.is_empty());
                for target in targets {
                    let identity = target
                        .cable_identity
                        .as_ref()
                        .expect("damaged cable resolves a persisted identity");
                    assert!(
                        members.contains(identity),
                        "{identity} is not a member of persisted bundle {bundle_prefix}"
                    );
                }
            }
        }
    }
    assert!(bundle_events > 0, "fixture must exercise bundle damage");
}

#[test]
fn transceiver_flaps_never_synthesize_an_identity() {
    // The fixture declares no transceivers, so no flap can name a persisted one.
    let fabric = bundled_fabric();
    for seed in 0..16u64 {
        let mut engine = ChaosEngine::new(fabric.clone(), only("flap"), idle_technician(), seed)
            .expect("engine");
        for _ in 0..20 {
            for event in engine.tick().chaos_events {
                if let ChaosEvent::TransceiverFlap { transceiver_id, .. } = event {
                    panic!("flap names undeclared transceiver {transceiver_id:?}");
                }
            }
        }
    }
}

#[test]
fn every_chaos_target_resolves_a_persisted_cable_identity() {
    let fabric = bundled_fabric();
    let persisted: BTreeSet<String> = fabric
        .connections
        .iter()
        .map(ConnectionDef::canonical_cable_identity)
        .collect();
    let mut checked = 0;
    for seed in 0..8u64 {
        let mut engine = ChaosEngine::new(
            fabric.clone(),
            ChaosConfig {
                event_probability: 1.0,
                ..Default::default()
            },
            idle_technician(),
            seed,
        )
        .expect("engine");
        for _ in 0..40 {
            let result = engine.tick();
            for targets in &result.chaos_event_targets {
                for target in targets {
                    let identity = target
                        .cable_identity
                        .as_ref()
                        .unwrap_or_else(|| panic!("target {target:?} has no persisted identity"));
                    assert!(persisted.contains(identity));
                    checked += 1;
                }
            }
        }
    }
    assert!(checked > 0);
}
