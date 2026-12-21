#![allow(deprecated)]
use fabric_chaos::config::{ChaosConfig, Scenario, TechnicianConfig};
use fabric_chaos::engine::ChaosEngine;
use fabric_chaos::events::{select_event_type, ChaosEvent, EventType, TRANSCEIVER_FLAPPING_KIND};
use fabric_chaos::technician::TechnicianModel;
use fabric_chaos::ticket::{TicketPriority, TicketQueue, TicketStatus};
use fabric_chaos::timeline::TimelineEventKind;

use chrono::Utc;
use fabric_model::FabricDef;

mod support;
use fabric_reconcile::{Diff, Evidence, EvidenceKind, ObservedLink, ObservedTopology};
use rand::rngs::StdRng;
use rand::SeedableRng;

/// Create a minimal FabricDef with a few connections for testing.
fn make_test_fabric() -> FabricDef {
    support::native_fabric("enterprise-240kw")
}

fn ensure_workspace_root() {
    use std::sync::Once;
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        let manifest = env!("CARGO_MANIFEST_DIR");
        let root = std::path::Path::new(&manifest)
            .parent()
            .unwrap()
            .parent()
            .unwrap();
        std::env::set_current_dir(root).unwrap();
    });
}

// ── Event generation tests ──

#[test]
fn test_event_type_selection_weighted() {
    let config = ChaosConfig::default();
    let mut rng = StdRng::seed_from_u64(42);
    let mut counts = [0u32; 5];

    for _ in 0..10000 {
        match select_event_type(&config, &mut rng) {
            EventType::CableCut => counts[0] += 1,
            EventType::Degradation => counts[1] += 1,
            EventType::WrongCable => counts[2] += 1,
            EventType::BundleDamage => counts[3] += 1,
            EventType::TransceiverFlap => counts[4] += 1,
        }
    }

    // With weights 40/30/20/10/5, expect roughly 38%/29%/19%/10%/5%.
    assert!(
        counts[0] > 3000 && counts[0] < 5000,
        "CableCut: {}",
        counts[0]
    );
    assert!(
        counts[1] > 2000 && counts[1] < 4000,
        "Degradation: {}",
        counts[1]
    );
    assert!(
        counts[2] > 1000 && counts[2] < 3000,
        "WrongCable: {}",
        counts[2]
    );
    assert!(
        counts[3] > 500 && counts[3] < 1500,
        "BundleDamage: {}",
        counts[3]
    );
    assert!(
        counts[4] > 250 && counts[4] < 750,
        "TransceiverFlap: {}",
        counts[4]
    );
}

#[test]
fn test_transceiver_flap_selection_when_only_weighted() {
    let config = ChaosConfig {
        weight_cable_cut: 0,
        weight_degradation: 0,
        weight_wrong_cable: 0,
        weight_bundle_damage: 0,
        weight_transceiver_flap: 1,
        ..Default::default()
    };
    let mut rng = StdRng::seed_from_u64(42);

    assert_eq!(
        select_event_type(&config, &mut rng),
        EventType::TransceiverFlap
    );
}

// ── Technician state machine tests ──

#[test]
fn test_technician_state_transitions() {
    let config = TechnicianConfig {
        travel_ticks: 3,
        repair_ticks: 2,
        error_rate: 0.0, // No botches for deterministic test
    };
    let mut tech = TechnicianModel::new(config);
    let mut rng = StdRng::seed_from_u64(42);

    // Should be idle initially
    assert_eq!(tech.state_label(), "idle");

    // Create a fake ticket for pickup
    let ticket = fabric_chaos::ticket::WorkTicket {
        id: 1,
        created_at_tick: 0,
        priority: TicketPriority::High,
        status: TicketStatus::InProgress,
        description: "test".to_string(),
        endpoints: ("a".to_string(), "b".to_string()),
        repair_data: None,
        resolved_at_tick: None,
    };

    // Tick 1: Pick up ticket → Traveling
    let evt = tech.tick(Some(&ticket), &mut rng);
    assert!(evt.is_some());
    assert_eq!(tech.state_label(), "traveling");

    // Tick 2-3: Still traveling
    let evt = tech.tick(None, &mut rng);
    assert!(evt.is_none());
    assert_eq!(tech.state_label(), "traveling");

    let evt = tech.tick(None, &mut rng);
    assert!(evt.is_none());
    assert_eq!(tech.state_label(), "traveling");

    // Tick 4: Arrive → Repairing
    let evt = tech.tick(None, &mut rng);
    assert!(evt.is_some());
    assert_eq!(tech.state_label(), "repairing");

    // Tick 5: Still repairing
    let evt = tech.tick(None, &mut rng);
    assert!(evt.is_none());

    // Tick 6: Repair complete → Idle
    let evt = tech.tick(None, &mut rng);
    assert!(evt.is_some());
    assert_eq!(tech.state_label(), "idle");
    assert_eq!(tech.repairs_completed, 1);
    assert_eq!(tech.repairs_botched, 0);
}

// ── Ticket deduplication tests ──

#[test]
fn test_ticket_dedup() {
    let mut queue = TicketQueue::new();

    let diff = Diff::Missing {
        related: Vec::new(),
        description: "Link A→B missing".to_string(),
        desired_src: "sw0".to_string(),
        desired_dst: "sw1".to_string(),
        run: None,
    };

    // First ticket should be created
    let id1 = queue.create_from_diff(&diff, 1, None);
    assert!(id1.is_some());

    // Second ticket for same endpoints should be deduplicated
    let id2 = queue.create_from_diff(&diff, 2, None);
    assert!(id2.is_none());

    assert_eq!(queue.open_count(), 1);

    // Resolve the first ticket
    queue.resolve(id1.unwrap(), 10);

    // Now a new ticket should be creatable
    let id3 = queue.create_from_diff(&diff, 11, None);
    assert!(id3.is_some());
}

// ── Scenario presets test ──

#[test]
fn test_scenario_presets() {
    let calm = Scenario::CalmDay.chaos_config();
    let bad = Scenario::BadDay.chaos_config();
    let disaster = Scenario::Disaster.chaos_config();

    assert!(calm.effective_probability() < bad.effective_probability());
    assert!(bad.effective_probability() < disaster.effective_probability());
}

// ── Seeded RNG determinism test ──

#[test]
fn test_seeded_determinism() {
    ensure_workspace_root();

    let fabric = make_test_fabric();

    let mut engine1 = ChaosEngine::new(
        fabric.clone(),
        ChaosConfig::default(),
        TechnicianConfig::default(),
        123,
    )
    .expect("exact chaos seed projection");

    let mut engine2 = ChaosEngine::new(
        fabric,
        ChaosConfig::default(),
        TechnicianConfig::default(),
        123,
    )
    .expect("exact chaos seed projection");

    // Run 20 ticks on each — should produce identical results
    for _ in 0..20 {
        let r1 = engine1.tick();
        let r2 = engine2.tick();
        assert_eq!(r1.tick, r2.tick);
        assert_eq!(r1.chaos_events.len(), r2.chaos_events.len());
        assert_eq!(r1.new_tickets.len(), r2.new_tickets.len());
    }
}

// ── Integration test: run 100 ticks ──

#[test]
fn test_100_tick_integration() {
    ensure_workspace_root();

    let fabric = make_test_fabric();
    let mut engine = ChaosEngine::new(
        fabric,
        ChaosConfig {
            event_probability: 0.15,
            intensity: 2.0,
            ..Default::default()
        },
        TechnicianConfig::default(),
        42,
    )
    .expect("exact chaos seed projection");

    let mut total_chaos_events = 0;
    let mut total_tickets_created = 0;

    for _ in 0..100 {
        let result = engine.tick();
        total_chaos_events += result.chaos_events.len();
        total_tickets_created += result.new_tickets.len();
    }

    assert_eq!(engine.current_tick(), 100);

    // With 15% * 2.0 = 30% event probability over 100 ticks,
    // we should see at least some chaos events and tickets
    assert!(total_chaos_events > 0, "Expected chaos events, got 0");
    assert!(
        total_tickets_created > 0,
        "Expected tickets to be created, got 0"
    );

    // Verify timeline has entries
    assert!(!engine.timeline.is_empty());

    // Verify stats history has entries
    assert_eq!(engine.stats_history.all().len(), 100);

    // Health should have degraded from initial 100%
    let final_health = engine.health_pct();
    println!(
        "After 100 ticks: {} chaos events, {} tickets, health={:.1}%, {} repairs, {} botches",
        total_chaos_events,
        total_tickets_created,
        final_health,
        engine.technician.repairs_completed,
        engine.technician.repairs_botched,
    );
}

// ── Mutator round-trip test ──

#[test]
fn test_mutator_remove_restore() {
    let evidence = Evidence {
        source: "test".into(),
        kind: EvidenceKind::Import,
        last_seen: Utc::now(),
        confidence: 1.0,
    };

    let mut observed = ObservedTopology {
        name: "test".to_string(),
        gathered_at: Utc::now(),
        devices: vec![],
        links: vec![
            ObservedLink {
                src_device: "sw0".to_string(),
                src_port: "p0".to_string(),
                dst_device: "sw1".to_string(),
                dst_port: "p0".to_string(),
                cable_id: Some("CAB-001".to_string()),
                connector_type: Some("LC Duplex".to_string()),
                medium: None,
                length_m: Some(10.0),
                evidence: evidence.clone(),
            },
            ObservedLink {
                src_device: "sw0".to_string(),
                src_port: "p1".to_string(),
                dst_device: "sw2".to_string(),
                dst_port: "p0".to_string(),
                cable_id: Some("CAB-002".to_string()),
                connector_type: Some("LC Duplex".to_string()),
                medium: None,
                length_m: Some(15.0),
                evidence: evidence.clone(),
            },
        ],
    };

    assert_eq!(observed.links.len(), 2);

    // Remove link 0
    let original = fabric_chaos::mutator::remove_link(&mut observed, 0).unwrap();
    assert_eq!(observed.links.len(), 1);
    assert_eq!(original.src_device, "sw0");
    assert_eq!(original.dst_device, "sw1");

    // Restore it
    fabric_chaos::mutator::restore_link(&mut observed, original, chrono::DateTime::UNIX_EPOCH);
    assert_eq!(observed.links.len(), 2);
}

// ── Event target tests ──

fn cable_cut_only_config() -> ChaosConfig {
    ChaosConfig {
        event_probability: 1.0,
        intensity: 1.0,
        weight_cable_cut: 100,
        weight_degradation: 0,
        weight_wrong_cable: 0,
        weight_bundle_damage: 0,
        weight_transceiver_flap: 0,
        ..Default::default()
    }
}

fn transceiver_flap_only_config() -> ChaosConfig {
    ChaosConfig {
        event_probability: 1.0,
        intensity: 1.0,
        weight_cable_cut: 0,
        weight_degradation: 0,
        weight_wrong_cable: 0,
        weight_bundle_damage: 0,
        weight_transceiver_flap: 100,
        ..Default::default()
    }
}

#[test]
fn cable_cut_event_carries_cable_id_target() {
    ensure_workspace_root();
    let fabric = make_test_fabric();

    let mut engine = ChaosEngine::new(
        fabric,
        cable_cut_only_config(),
        TechnicianConfig::default(),
        7,
    )
    .expect("exact chaos seed projection");
    let result = engine.tick();

    assert_eq!(result.chaos_events.len(), 1, "expected one chaos event");
    assert_eq!(
        result.chaos_event_targets.len(),
        result.chaos_events.len(),
        "targets must be parallel-indexed"
    );
    let targets = &result.chaos_event_targets[0];
    assert_eq!(targets.len(), 1, "cable cut affects one cable");
    assert!(!targets[0].src_device.is_empty(), "src_device must be set");
    assert!(!targets[0].dst_device.is_empty(), "dst_device must be set");
    assert!(!targets[0].src_port.is_empty(), "src_port must be set");
    assert!(!targets[0].dst_port.is_empty(), "dst_port must be set");
}

#[test]
fn transceiver_flap_tick_carries_transceiver_target_and_timeline() {
    ensure_workspace_root();
    let fabric = make_test_fabric();

    let mut engine = ChaosEngine::new(
        fabric,
        transceiver_flap_only_config(),
        TechnicianConfig::default(),
        13,
    )
    .expect("exact chaos seed projection");
    let result = engine.tick();

    assert_eq!(result.chaos_events.len(), 1, "expected one chaos event");
    let ChaosEvent::TransceiverFlap {
        transceiver_id,
        device,
        port,
        peer_device,
        peer_port,
        ..
    } = &result.chaos_events[0]
    else {
        panic!("expected TransceiverFlap, got {:?}", result.chaos_events[0]);
    };

    assert!(
        engine
            .desired()
            .transceivers
            .iter()
            .any(|transceiver| transceiver.id == *transceiver_id),
        "event must retain an exact authored transceiver identity"
    );
    assert!(!device.is_empty());
    assert!(!port.is_empty());
    assert!(!peer_device.is_empty());
    assert!(!peer_port.is_empty());
    assert_eq!(
        result.chaos_event_targets.len(),
        result.chaos_events.len(),
        "targets must be parallel-indexed"
    );
    let targets = &result.chaos_event_targets[0];
    assert_eq!(targets.len(), 1, "transceiver flap affects one link");
    assert_eq!(
        targets[0].transceiver_id.as_deref(),
        Some(transceiver_id.as_str())
    );
    assert!(!targets[0].src_device.is_empty());
    assert!(!targets[0].dst_device.is_empty());

    let timeline_entry = engine
        .timeline
        .all()
        .iter()
        .find(|entry| {
            matches!(
                entry.kind,
                TimelineEventKind::Chaos(ChaosEvent::TransceiverFlap { .. })
            )
        })
        .expect("expected transceiver flap timeline entry");
    assert!(timeline_entry.message.contains(TRANSCEIVER_FLAPPING_KIND));
    assert_eq!(timeline_entry.kind.severity(), "warning");
}

#[test]
fn picked_up_ticket_event_carries_cable_id_target() {
    ensure_workspace_root();
    let fabric = make_test_fabric();

    let mut tech = TechnicianConfig::default();
    tech.error_rate = 0.0;

    let mut engine = ChaosEngine::new(fabric, cable_cut_only_config(), tech, 11)
        .expect("exact chaos seed projection");

    // Run a few ticks until the tech picks up a ticket.
    let mut found_pickup = false;
    for _ in 0..10 {
        let result = engine.tick();
        if let Some(idx) = result.technician_events.iter().position(|e| {
            matches!(
                e,
                fabric_chaos::technician::TechnicianEvent::PickedUpTicket { .. }
            )
        }) {
            assert_eq!(
                result.technician_event_targets.len(),
                result.technician_events.len(),
                "tech targets must be parallel-indexed"
            );
            let targets = &result.technician_event_targets[idx];
            assert!(!targets.is_empty(), "pickup target list must not be empty");
            assert!(!targets[0].src_device.is_empty());
            assert!(!targets[0].dst_device.is_empty());
            found_pickup = true;
            break;
        }
    }
    assert!(
        found_pickup,
        "expected technician to pick up a ticket within 10 ticks"
    );
}

// ── Botched repairs (RT-ARCH-772) ──

fn botching_technician() -> TechnicianConfig {
    TechnicianConfig {
        travel_ticks: 1,
        repair_ticks: 1,
        error_rate: 1.0,
    }
}

fn ticket_endpoints(a: &str, b: &str) -> (String, String) {
    if a <= b {
        (a.to_string(), b.to_string())
    } else {
        (b.to_string(), a.to_string())
    }
}

#[test]
fn botched_repair_damage_is_a_recorded_chaos_event() {
    ensure_workspace_root();
    let fabric = support::native_fabric("onboarding-leaf-spine");
    let mut engine =
        ChaosEngine::new(fabric, cable_cut_only_config(), botching_technician(), 3).unwrap();
    // One generated cut, then no more: any later chaos event is the
    // technician's damage.
    let first = engine.tick();
    assert_eq!(first.chaos_events.len(), 1);
    engine.update_chaos_config(ChaosConfig {
        event_probability: 0.0,
        ..cable_cut_only_config()
    });
    for _ in 0..50 {
        let result = engine.tick();
        assert_eq!(result.chaos_event_targets.len(), result.chaos_events.len());
        assert_eq!(result.chaos_event_tickets.len(), result.chaos_events.len());
        if !result.technician_events.iter().any(|event| {
            matches!(
                event,
                fabric_chaos::technician::TechnicianEvent::RepairBotched { .. }
            )
        }) {
            continue;
        }
        assert_eq!(
            result.chaos_events.len(),
            1,
            "botched repair records its damage as a chaos event"
        );
        let damage = &result.chaos_events[0];
        assert!(matches!(damage, ChaosEvent::CableCut { .. }), "{damage:?}");
        let targets = &result.chaos_event_targets[0];
        assert_eq!(targets.len(), 1);
        assert_eq!(result.chaos_event_tickets, vec![None]);
        let cable = targets[0]
            .cable_identity
            .clone()
            .expect("botched cut carries a persisted cable identity");
        assert!(engine
            .desired()
            .connections
            .iter()
            .any(|connection| connection.canonical_cable_identity() == cable));
        let endpoints = ticket_endpoints(&targets[0].src_port, &targets[0].dst_port);
        // The next reconcile opens a ticket for the cut cable.
        engine.tick();
        assert!(
            engine.tickets.open_ticket_id_for(&endpoints).is_some(),
            "no ticket for botched cut {cable}"
        );
        return;
    }
    panic!("no botched repair within 50 ticks");
}

#[test]
fn every_divergence_from_desired_is_ticketed() {
    ensure_workspace_root();
    let fabric = support::fixture_fabric(support::C04);
    let desired: Vec<(String, String)> = fabric
        .connections
        .iter()
        .map(|connection| ticket_endpoints(&connection.src_path, &connection.dst_path))
        .collect();
    let mut engine = ChaosEngine::new(
        fabric,
        ChaosConfig {
            event_probability: 0.2,
            ..cable_cut_only_config()
        },
        botching_technician(),
        17,
    )
    .unwrap();
    let mut botched = 0;
    for _ in 0..300 {
        let result = engine.tick();
        botched += result
            .technician_events
            .iter()
            .filter(|event| {
                matches!(
                    event,
                    fabric_chaos::technician::TechnicianEvent::RepairBotched { .. }
                )
            })
            .count();
        // Damage the technician did after this tick's reconcile is ticketed
        // by the next one; everything else must already have a ticket.
        let fresh: Vec<(String, String)> = result
            .chaos_event_targets
            .iter()
            .zip(&result.chaos_event_tickets)
            .filter(|(_, ticket)| ticket.is_none())
            .flat_map(|(targets, _)| targets.iter())
            .chain(result.technician_event_targets.iter().flatten())
            .map(|target| ticket_endpoints(&target.src_port, &target.dst_port))
            .collect();
        let present: std::collections::HashSet<(String, String)> = engine
            .observed()
            .links
            .iter()
            .map(|link| ticket_endpoints(&link.src_port, &link.dst_port))
            .collect();
        for endpoints in &desired {
            if present.contains(endpoints) || fresh.contains(endpoints) {
                continue;
            }
            assert!(
                engine.tickets.open_ticket_id_for(endpoints).is_some(),
                "tick {}: {endpoints:?} is missing without a ticket",
                result.tick
            );
        }
    }
    assert!(botched > 0, "the run must exercise botched repairs");
}
