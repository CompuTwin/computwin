//! Consolidated integration tests (integration): one binary instead of 4.
//! Each former test file is a module, so test names are `<file>::<test>`.

mod attachments;
mod cable_media;
mod captured_specifications;
mod connection_positions;
mod cpu_caches;
mod fiber_polarity_vocabulary;
mod generation_lock;
mod optical_vocabulary;
mod pin_map_errors;
mod power_vocabulary;
mod stand_ins;
mod strict_enum_fields;
mod terminal_templates;

/// RT-ARCH-799: what only some kinds may do is a method of the vocabulary type, so a check asks
/// the type and no check names a kind of one scale.
#[test]
fn the_vocabulary_type_states_which_kinds_scope_designators_and_carry_vendor_pins() {
    use fabric_design::specification::ComponentKind as K;
    assert!(K::Board.scopes_designators());
    assert!(!K::CpuPackage.scopes_designators());
    assert!(!K::Rack.scopes_designators());
    assert!(K::CpuPackage.carries_vendor_pins());
    assert!(!K::Board.carries_vendor_pins());
    assert!(!K::Switch.carries_vendor_pins());
}

/// RT-ARCH-989: a device is a computer or a switch, stated once on the vocabulary type.
#[test]
fn the_vocabulary_type_states_which_kinds_are_devices() {
    use fabric_design::specification::ComponentKind as K;
    assert!(K::Computer.is_device() && K::Switch.is_device());
    for other in [
        K::Rack,
        K::Panel,
        K::Cable,
        K::Board,
        K::CpuPackage,
        K::Datacenter,
        K::Tray,
        K::RackEquipment,
    ] {
        assert!(!other.is_device(), "{other:?}");
    }
}

#[test]
fn constraint_identity_sources_match_owned_files_in_protocol_order() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for (actual, name) in fabric_design::constraint_source_bytes().into_iter().zip([
        "constraints.rs",
        "constraint_domains.rs",
        "constraint_diagnostics.rs",
    ]) {
        assert_eq!(actual, std::fs::read(root.join(name)).unwrap(), "{name}");
    }
}
