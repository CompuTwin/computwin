#![cfg(feature = "verilog")]
//! RT-ARCH-812 findings 3 and 6 in the built model: `RT_PLACEMENT` and `RT_NO_CONNECT` of the
//! board fixture (`examples/designs/board-pads`) are stored on the part's topology component as
//! exact integers, and survive a persist and reload of the fabric. Facts only; the CLI side
//! (rejections, inspect answers) is in `fabric-cli/tests/board_facts.rs`.
use fabric_model::internal_topology::{ComponentPlacement, PlacementSide, TopologyComponent};
use std::path::Path;

fn component<'a>(compiled: &'a crate::phys::PhysicalTestBuild, id: &str) -> &'a TopologyComponent {
    compiled
        .fabric
        .internal_topology
        .as_ref()
        .expect("the board is an internal topology")
        .instances
        .iter()
        .flat_map(|instance| &instance.topology.components)
        .find(|component| component.id == id)
        .unwrap_or_else(|| panic!("no component {id}"))
}

fn compile() -> crate::phys::PhysicalTestBuild {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/designs/board-pads/design.json");
    crate::phys::build(&path).unwrap_or_else(|e| panic!("{e:#}"))
}

#[test]
fn placement_is_stored_exactly_on_the_component() {
    let compiled = compile();
    assert_eq!(
        component(&compiled, "U1").placement,
        Some(ComponentPlacement {
            x_nm: 8_250_000,
            y_nm: 7_400_000,
            rotation_udeg: 0,
            side: PlacementSide::Top
        })
    );
    assert_eq!(
        component(&compiled, "R1").placement,
        Some(ComponentPlacement {
            x_nm: 11_650_000,
            y_nm: 1_250_000,
            rotation_udeg: -45_500_000,
            side: PlacementSide::Top
        })
    );
    assert_eq!(
        component(&compiled, "C2").placement.map(|p| p.side),
        Some(PlacementSide::Bottom)
    );
    // The mounting hole has no pad and is still placed.
    assert!(component(&compiled, "H1").placement.is_some());
    assert!(component(&compiled, "H1").ports.is_empty());
    // Nets and copper are not parts on the board and carry no placement.
    assert_eq!(component(&compiled, "N_GND").placement, None);
}

#[test]
fn declared_no_connect_terminals_are_stored_sorted_on_their_component() {
    let compiled = compile();
    assert_eq!(component(&compiled, "U1").no_connect, ["3", "4"]);
    assert!(component(&compiled, "C1").no_connect.is_empty());
    assert!(component(&compiled, "U1").ports.contains(&"EP".to_string()));
}

#[test]
fn board_facts_round_trip_through_the_persisted_component_record() {
    let compiled = compile();
    let original = component(&compiled, "U1");
    let json = serde_json::to_string(original).unwrap();
    assert!(json.contains("\"placement\""), "{json}");
    assert!(json.contains("\"no_connect\":[\"3\",\"4\"]"), "{json}");
    let back: TopologyComponent = serde_json::from_str(&json).unwrap();
    assert_eq!(&back, original);
    // A part without them keeps its bytes: neither field is written.
    let plain = serde_json::to_string(component(&compiled, "N_GND")).unwrap();
    assert!(
        !plain.contains("placement") && !plain.contains("no_connect"),
        "{plain}"
    );
}
