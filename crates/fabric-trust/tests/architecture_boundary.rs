#[test]
fn trust_root_does_not_export_application_resolution_projection() {
    let trust_root = include_str!("../src/lib.rs");

    assert!(
        !trust_root.contains("mod projection;"),
        "application resolution projection belongs to fabric-expand, not fabric-trust"
    );
    assert!(
        !trust_root.contains("ResolvedDesignProjection"),
        "trust must expose only neutral certificate/checker contracts"
    );
}
