//! RT-ARCH-794: a design with an explicitly unknown cable length is written in the one FabricDef
//! format and carries the one FabricDef identity, like a design whose lengths are known,
//! and the identity covers the authored reason.
use fabric_model::codec::{self, DocumentContext};
use fabric_model::connector_geometry::CheckedConnectorCatalog;
use fabric_model::{
    CableMedium, ComputeDef, ConnectionDef, FabricDef, Length, PortDef, Provenance, Unverified,
};
use fabric_trust::{validate_fabricdef_root, FabricDefRootSource};

fn known() -> FabricDef {
    let mut fabric = FabricDef::new("unknown-cable-length");
    for name in ["host0", "host1"] {
        fabric.computes.push(ComputeDef {
            name: name.into(),
            path: name.into(),
            num_nics: 1,
            ports: vec![PortDef {
                index: 0,
                path: format!("{name}/nic0"),
                direction: Default::default(),
            }],
            ..Default::default()
        });
    }
    fabric.connections.push(ConnectionDef {
        src_path: "host0/nic0".into(),
        dst_path: "host1/nic0".into(),
        positions: 2,
        length_nm: Some(Length::from_cm(100).unwrap()),
        length_unknown: None,
        cable_name: None,
        segment_cable_ids: Vec::new(),
        bundle_name: None,
        medium: CableMedium::Fiber,
        mate_key: None,
        polarity: None,
    });
    fabric
}

fn unknown(reason: &str) -> FabricDef {
    let mut fabric = known();
    fabric.connections[0].length_nm = None;
    fabric.connections[0].length_unknown = Some(reason.into());
    fabric
}

fn admit(fabric: FabricDef) -> FabricDef {
    let catalog = CheckedConnectorCatalog::select_builtin().unwrap();
    validate_fabricdef_root(
        FabricDefRootSource::Generated,
        &catalog,
        Unverified::new(fabric, Provenance::with_source("test", "unknown-length")),
    )
    .unwrap()
    .into_inner()
}

#[test]
fn unknown_length_is_written_in_the_one_fabric_def_format_and_reopens() {
    let admitted = admit(unknown("not measured"));
    let value = serde_json::to_value(&admitted).unwrap();
    assert_eq!(value["format"], "computwin.fabric-def.v1");
    let decoded: FabricDef =
        codec::decode_json_value(value, DocumentContext::new("fabric_def", "1")).unwrap();
    let reopened = admit(decoded);
    assert_eq!(reopened.connections[0].length_nm, None);
    assert_eq!(
        reopened.connections[0].length_unknown.as_deref(),
        Some("not measured")
    );
}

#[test]
fn known_and_unknown_lengths_are_written_in_the_same_format() {
    let known = serde_json::to_value(admit(known())).unwrap();
    let unknown = serde_json::to_value(admit(unknown("not measured"))).unwrap();
    assert_eq!(known["format"], "computwin.fabric-def.v1");
    assert_eq!(known["format"], unknown["format"]);
}

#[test]
fn unknown_length_has_the_one_identity_that_covers_the_reason() {
    let first = fabric_trust::fabric_def_identity(&unknown("not measured")).unwrap();
    let second = fabric_trust::fabric_def_identity(&unknown("measured later")).unwrap();
    assert!(
        first
            .to_string()
            .starts_with("computwin.fabric-def-digest.v1:sha256:"),
        "{first}"
    );
    assert_ne!(first, second, "the authored reason is part of the identity");
    let known = fabric_trust::fabric_def_identity(&known()).unwrap();
    assert!(
        known
            .to_string()
            .starts_with("computwin.fabric-def-digest.v1:sha256:"),
        "{known}"
    );
}
