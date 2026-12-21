//! RT-ARCH-079: successful physical-route traversal over one prebuilt
//! projection allocates no owned state proportional to the route count.
//!
//! A counting global allocator records allocation events on the test thread
//! only. The same synthetic corpus shape (one direct, one single-panel and one
//! chained two-panel route per unit) is traced at N and 4N units.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Arc;

use fabric_engine::physical_routes::{
    diagnose_physical_route_for_connection, diagnose_physical_routes, PhysicalRouteProjection,
};
use fabric_model::connector_id::{ConnectorId, PanelSide};
use fabric_model::schema::{WiringPattern, WiringPatternName};
use fabric_model::{CableMedium, ConnectionDef, ConnectorDef, FabricDef, PatchPanelDef};

struct CountingAllocator;

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    static EVENTS: Cell<usize> = const { Cell::new(0) };
}

fn record_event() {
    // `try_with` keeps the allocator usable during thread teardown.
    let _ = COUNTING.try_with(|counting| {
        if counting.get() {
            let _ = EVENTS.try_with(|events| events.set(events.get() + 1));
        }
    });
}

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        record_event();
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        record_event();
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        record_event();
        unsafe { System.realloc(ptr, layout, new_size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

/// Allocation events made on this thread while `run` executes.
fn count_allocations<T>(run: impl FnOnce() -> T) -> (T, usize) {
    EVENTS.with(|events| events.set(0));
    COUNTING.with(|counting| counting.set(true));
    let value = run();
    COUNTING.with(|counting| counting.set(false));
    (value, EVENTS.with(Cell::get))
}

fn connector(id: ConnectorId, bind_port: Option<&str>, mate_key: &str) -> ConnectorDef {
    ConnectorDef {
        authored_cable_id: None,
        id,
        connector_type: "Mpo8".to_string(),
        bind_port: bind_port.map(str::to_string),
        parent: None,
        parent_index: None,
        position: None,
        mate_key: Some(mate_key.to_string()),
        bundle_name: None,
        label: None,
        label_positions: None,
        length_m: Some(1.0),
        part: None,
        medium: Some(CableMedium::Fiber),
    }
}

fn straight_panel(id: &str) -> PatchPanelDef {
    PatchPanelDef {
        front_ports: None,
        back_ports: None,
        geometry: None,
        row_layout: None,
        id: id.to_string(),
        rack_id: "rack".to_string(),
        positions: 1,
        connector_type: "Mpo8".to_string(),
        panel_type: "allocation-test-panel".to_string(),
        label: None,
        position_3d: None,
        height_u: Some(1),
        tray: None,
        part: None,
        modules: Vec::new(),
        accessories: Vec::new(),
        template: None,
        wiring: Some(WiringPattern::Named(WiringPatternName::StraightThrough)),
        front_connector: Some("Mpo8".to_string()),
        back_connector: Some("Mpo8".to_string()),
        back_positions: Some(1),
    }
}

fn connection(source: &str, target: &str, length_cm: u32) -> ConnectionDef {
    ConnectionDef {
        src_path: source.to_string(),
        dst_path: target.to_string(),
        positions: 8,
        length_nm: Some(fabric_model::Length::from_cm(u64::from(length_cm)).unwrap()),
        length_unknown: None,
        cable_name: None,
        segment_cable_ids: Vec::new(),
        bundle_name: None,
        medium: CableMedium::Fiber,
        mate_key: None,
        polarity: None,
    }
}

/// `units` direct, single-panel and chained two-panel routes each.
fn corpus(units: usize) -> FabricDef {
    let mut fabric = FabricDef::default();
    for unit in 0..units {
        // Direct.
        let (source, target) = (format!("u{unit}.direct.a"), format!("u{unit}.direct.b"));
        let key = format!("u{unit}-direct");
        fabric.connectors.push(connector(
            ConnectorId::direct_for_pair(&source, &target),
            Some(&source),
            &key,
        ));
        fabric.connectors.push(connector(
            ConnectorId::direct_for_pair(&target, &source),
            Some(&target),
            &key,
        ));
        fabric.connections.push(connection(&source, &target, 100));

        // One panel: patch, panel crossing, drop.
        let (source, target) = (format!("u{unit}.panel.a"), format!("u{unit}.panel.b"));
        let panel = format!("u{unit}.panel");
        fabric.panels.push(straight_panel(&panel));
        let front = ConnectorId::panel_face_at(&panel, 0, PanelSide::Front);
        let back = ConnectorId::panel_face_at(&panel, 0, PanelSide::Back);
        let (patch, drop) = (format!("u{unit}-patch"), format!("u{unit}-drop"));
        fabric.connectors.push(connector(
            ConnectorId::direct_for_pair(&source, &front.to_string()),
            Some(&source),
            &patch,
        ));
        fabric.connectors.push(connector(front, None, &patch));
        fabric.connectors.push(connector(back.clone(), None, &drop));
        fabric.connectors.push(connector(
            ConnectorId::direct_for_pair(&back.to_string(), &target),
            Some(&target),
            &drop,
        ));
        fabric.connections.push(connection(&source, &target, 200));

        // Chained panels: patch, panel, trunk, panel, patch.
        let (source, target) = (format!("u{unit}.chain.a"), format!("u{unit}.chain.b"));
        let (near, far) = (format!("u{unit}.near"), format!("u{unit}.far"));
        fabric.panels.push(straight_panel(&near));
        fabric.panels.push(straight_panel(&far));
        let near_front = ConnectorId::panel_face_at(&near, 0, PanelSide::Front);
        let near_back = ConnectorId::panel_face_at(&near, 0, PanelSide::Back);
        let far_back = ConnectorId::panel_face_at(&far, 0, PanelSide::Back);
        let far_front = ConnectorId::panel_face_at(&far, 0, PanelSide::Front);
        let (near_patch, trunk, far_patch) = (
            format!("u{unit}-near-patch"),
            format!("u{unit}-trunk"),
            format!("u{unit}-far-patch"),
        );
        fabric.connectors.push(connector(
            ConnectorId::direct_for_pair(&source, &near_front.to_string()),
            Some(&source),
            &near_patch,
        ));
        fabric
            .connectors
            .push(connector(near_front, None, &near_patch));
        fabric.connectors.push(connector(near_back, None, &trunk));
        fabric.connectors.push(connector(far_back, None, &trunk));
        fabric
            .connectors
            .push(connector(far_front.clone(), None, &far_patch));
        fabric.connectors.push(connector(
            ConnectorId::direct_for_pair(&far_front.to_string(), &target),
            Some(&target),
            &far_patch,
        ));
        fabric.connections.push(connection(&source, &target, 300));
    }
    fabric
}

/// Routes and cable segments seen by one successful visit, and its
/// allocation events. `per_route_vec` makes the visitor itself allocate one
/// `Vec` per route, the counter's positive control.
fn visit(fabric: &FabricDef, per_route_vec: bool) -> ((usize, usize), usize) {
    let catalog = fabric_model::breakout::default_connector_catalog();
    let projection =
        PhysicalRouteProjection::build_with_catalog(fabric, &catalog).expect("valid projection");
    count_allocations(|| {
        let mut routes = 0usize;
        let mut cables = 0usize;
        projection
            .try_visit_validated_routes(|_, _, route| {
                routes += 1;
                cables += route.cable_segments().count();
                if per_route_vec {
                    std::hint::black_box(Vec::<u8>::with_capacity(1));
                }
                Ok::<(), std::convert::Infallible>(())
            })
            .expect("synthetic corpus validates");
        (routes, cables)
    })
}

#[test]
fn successful_route_traversal_allocates_no_owned_state_proportional_to_route_count() {
    const N: usize = 64;
    let small = corpus(N);
    let large = corpus(4 * N);

    // Warm process-wide lazies (catalog statics, hasher keys) outside the
    // measured window so both sizes see the same steady state.
    let _ = visit(&small, false);

    let ((small_routes, small_cables), small_events) = visit(&small, false);
    let ((large_routes, large_cables), large_events) = visit(&large, false);
    assert_eq!((small_routes, small_cables), (3 * N, 6 * N));
    assert_eq!((large_routes, large_cables), (12 * N, 24 * N));
    assert_eq!(
        small_events, large_events,
        "successful traversal allocated {small_events} times for {small_routes} routes and \
         {large_events} times for {large_routes} routes; it must not allocate per route"
    );

    // Positive control: one visitor `Vec` per route is visible to the counter.
    let (_, small_control) = visit(&small, true);
    let (_, large_control) = visit(&large, true);
    assert!(
        large_control - small_control >= large_routes - small_routes,
        "the counter must observe one allocation per route ({small_control} vs {large_control})"
    );

    // Negative control: the owned diagnostic route path still grows linearly.
    let owned = |fabric: &FabricDef| {
        let diagnostic = diagnose_physical_routes(Arc::new(fabric.clone())).expect("diagnostic");
        let connections = fabric.connections.len();
        count_allocations(|| {
            for connection_index in 0..connections {
                let route = diagnose_physical_route_for_connection(&diagnostic, connection_index)
                    .expect("owned diagnostic route");
                std::hint::black_box(route);
            }
        })
        .1
    };
    let (small_owned, large_owned) = (owned(&small), owned(&large));
    assert!(
        small_owned >= small_routes && large_owned >= 4 * small_owned - small_owned / 8,
        "owned routes must allocate per route ({small_owned} vs {large_owned})"
    );
}

#[path = "../src/transceiver_comparison.rs"]
mod transceiver_comparison;

#[test]
fn persisted_transceiver_comparison_avoids_temporary_json_trees() {
    let a: fabric_model::TransceiverDef = serde_json::from_value(serde_json::json!({
        "id": "optic", "capacity_bps": 400_000_000_000u64, "bind_port": "rack/port",
        "connector_ids": ["rack/a", "rack/b"], "connector_types": ["Mpo8", "Mpo8"],
        "part": null
    }))
    .unwrap();
    let b = a.clone();
    let (equal, allocations) = count_allocations(|| transceiver_comparison::equal(&a, &b).unwrap());
    assert!(equal);
    eprintln!("transceiver comparison allocations: {allocations}");
    assert_eq!(
        allocations, 0,
        "borrowed scalar/vector comparison must not allocate JSON trees"
    );
}

#[test]
fn persisted_transceiver_with_part_avoids_temporary_json_trees() {
    let a: fabric_model::TransceiverDef = serde_json::from_value(serde_json::json!({
        "id": "optic", "capacity_bps": 400_000_000_000u64, "bind_port": "rack/port",
        "connector_ids": ["rack/a", "rack/b"], "connector_types": ["Mpo8", "Mpo8"],
        "part": {"manufacturer":"m", "part_number":"p", "sku":null,
            "vendor":null, "model":null, "description":null, "uom":"each",
            "qty":1, "tags":["tag"], "unit_price":1.25, "currency":"USD"}
    }))
    .unwrap();
    let b = a.clone();
    let (equal, allocations) = count_allocations(|| transceiver_comparison::equal(&a, &b).unwrap());
    assert!(equal);
    eprintln!("transceiver with part comparison allocations: {allocations}");
    assert_eq!(
        allocations, 0,
        "part fields must not allocate temporary JSON trees"
    );
}

#[test]
fn equally_short_keyed_links_reuse_the_existing_predecessor_paths() {
    use fabric_analysis::{reachability::TerminalGraph, weighted_paths::weighted_paths};

    struct Links(usize);
    impl TerminalGraph for Links {
        fn vertex_count(&self) -> u64 {
            4
        }
        fn for_each_neighbor(&self, vertex: u32, visit: &mut dyn FnMut(u32)) {
            self.for_each_keyed_neighbor(vertex, &mut |next, _, _| visit(next));
        }
        fn for_each_keyed_neighbor(&self, vertex: u32, visit: &mut dyn FnMut(u32, u64, u32)) {
            let edges: &[(u32, u32)] = match vertex {
                0 => &[(1, 2), (2, 1)],
                1 => &[(0, 2), (3, 1)],
                2 => &[(0, 1), (3, 9)],
                3 => &[(1, 1), (2, 9)],
                _ => unreachable!(),
            };
            for &(next, key) in edges {
                for _ in 0..self.0 {
                    visit(next, 1, key);
                }
            }
        }
    }
    let mut counts = Vec::new();
    for copies in [1, 256] {
        let (paths, allocations) = count_allocations(|| weighted_paths(&Links(copies), 0));
        assert_eq!(paths.distance, [0, 1, 1, 2]);
        assert_eq!(paths.path_to(3).unwrap(), [0, 2, 3]);
        assert!(allocations > 0);
        counts.push(allocations);
    }
    assert_eq!(
        counts[0], counts[1],
        "allocations grew with equal-cost links: {counts:?}"
    );
}
