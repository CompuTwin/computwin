//! Independent original-expansion oracle for authored installed optic facts.
pub fn assert_source_optics(
    source: &fabric_model::FabricDef,
    native: &fabric_model::FabricDef,
    map_path: impl Fn(&str) -> String,
) {
    use std::collections::BTreeMap;
    assert!(
        !source.transceivers.is_empty(),
        "original source must author installed optics"
    );
    assert_eq!(
        native.transceivers.len(),
        source.transceivers.len(),
        "all source installed optics preserved"
    );
    let expected: BTreeMap<_, _> = source
        .transceivers
        .iter()
        .map(|optic| {
            let mut mapped = optic.clone();
            mapped.id = map_path(&optic.id);
            mapped.device_path = optic.device_path.as_deref().map(&map_path);
            mapped.bind_port = map_path(&optic.bind_port);
            mapped.connector_ids = optic.connector_ids.iter().map(|p| map_path(p)).collect();
            mapped.connector_lane_ports = optic
                .connector_lane_ports
                .iter()
                .map(|ports| ports.iter().map(|p| map_path(p)).collect())
                .collect();
            assert!(
                mapped.part.is_none(),
                "generic source must not gain a vendor part number"
            );
            assert!(
                mapped.connector_lane_ports.is_empty(),
                "source exposes faces, not electrical lanes"
            );
            (mapped.id.clone(), serde_json::to_value(mapped).unwrap())
        })
        .collect();
    assert_eq!(
        expected.len(),
        source.transceivers.len(),
        "source mapping must preserve distinct installed identities"
    );
    let actual: BTreeMap<_, _> = native
        .transceivers
        .iter()
        .map(|optic| (optic.id.clone(), serde_json::to_value(optic).unwrap()))
        .collect();
    assert_eq!(
        actual.len(),
        native.transceivers.len(),
        "unique installed identities"
    );
    assert_eq!(
        actual.len(),
        expected.len(),
        "all source installed optics preserved"
    );
    for (id, expected) in expected {
        assert_eq!(actual.get(&id), Some(&expected), "installed optic {id}");
    }
}
