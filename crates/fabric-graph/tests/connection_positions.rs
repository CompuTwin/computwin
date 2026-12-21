use fabric_graph::{
    physical::{CableMedium, ConnectorType},
    PhysicalIndex, PhysicalIndexBuilder,
};

#[test]
fn physical_positions_preserve_typed_medium_and_reject_prior_format() {
    let dir = tempfile::tempdir().unwrap();
    let mut builder = PhysicalIndexBuilder::new();
    let a = builder.add_connector("a", ConnectorType::Simplex).unwrap();
    let b = builder.add_connector("b", ConnectorType::Simplex).unwrap();
    let cable = builder.add_cable("copper", a, b, None).unwrap();
    builder
        .set_cable_medium(cable, CableMedium::Copper)
        .unwrap();
    builder.add_position(cable, 0, a, 0, b, 0, 50).unwrap();
    builder.write(dir.path()).unwrap();
    let reopened = PhysicalIndex::open(dir.path()).unwrap();
    assert_eq!(reopened.position_count(), 1);
    assert_eq!(reopened.cable_positions(cable), vec![0]);
    assert_eq!(
        reopened.cable(0).unwrap().medium(),
        Some(CableMedium::Copper)
    );
    let path = dir.path().join("meta.json");
    let mut metadata: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    metadata["format_version"] = 2.into();
    std::fs::write(path, serde_json::to_vec(&metadata).unwrap()).unwrap();
    assert!(PhysicalIndex::open(dir.path()).is_err());
}
