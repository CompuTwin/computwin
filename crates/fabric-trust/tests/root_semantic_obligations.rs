//! RT-ARCH-033: `root.fabricdef` must discharge source-classed semantic
//! obligations. A digest of malformed bytes is not a validated root.

use fabric_model::schema::NodeKind;
use fabric_model::{
    CableMedium, ComputeDef, ConnectionDef, ConnectorDef, FabricDef, GraphHierarchyNodeDef,
    PortDef, PortDirection, Provenance, SwitchDef, Unverified,
};
use fabric_trust::{
    validate_fabricdef_root, FabricDefRootObligation, FabricDefRootSource,
    FabricDefRootValidationError, FABRICDEF_ROOT_SEMANTICS_VERSION,
};

fn port(index: u32, path: &str) -> PortDef {
    PortDef {
        index,
        path: path.into(),
        direction: PortDirection::Fabric,
    }
}

fn connector(id: &str, bind: &str, mate: &str, medium: Option<CableMedium>) -> ConnectorDef {
    ConnectorDef {
        authored_cable_id: None,
        id: id.into(),
        connector_type: "LcDuplex".into(),
        bind_port: Some(bind.into()),
        parent: None,
        parent_index: None,
        position: None,
        mate_key: Some(mate.into()),
        bundle_name: None,
        label: None,
        label_positions: None,
        length_m: None,
        part: None,
        medium,
    }
}

fn well_formed() -> FabricDef {
    let mut fabric = FabricDef::new("root-semantics");
    fabric.add_switch(SwitchDef {
        name: "switch".into(),
        path: "sw".into(),
        tier: "leaf".into(),
        num_ports: 2,
        ports: vec![port(0, "sw-alpha"), port(1, "sw-beta")],
        ..SwitchDef::default()
    });
    fabric.add_compute(ComputeDef {
        name: "host".into(),
        path: "host".into(),
        num_nics: 1,
        ports: vec![port(0, "host-omega")],
        ..ComputeDef::default()
    });
    fabric.add_connection(ConnectionDef {
        src_path: "host-omega".into(),
        dst_path: "sw-alpha".into(),
        positions: 2,
        length_nm: Some(fabric_model::Length::from_cm(300).unwrap()),
        length_unknown: None,
        cable_name: Some("cable".into()),
        segment_cable_ids: Vec::new(),
        bundle_name: None,
        medium: CableMedium::Fiber,
        mate_key: None,
        polarity: None,
    });
    fabric.connectors = vec![
        connector("c-a", "host-omega", "mate", Some(CableMedium::Fiber)),
        connector("c-b", "sw-alpha", "mate", Some(CableMedium::Fiber)),
    ];
    fabric.graph_hierarchy = vec![GraphHierarchyNodeDef {
        local_id: "root".into(),
        path: "root".into(),
        parent_path: None,
        kind: NodeKind::Datacenter,
        logical_plane_ordinal: None,
        sibling_order: 0,
        traversal_order: 0,
    }];
    fabric
}

fn malformed() -> Vec<(&'static str, FabricDef)> {
    let mut cases = Vec::new();

    let mut f = well_formed();
    f.switches[0].ports.clear();
    cases.push(("count-only switch bank", f));

    let mut f = well_formed();
    f.switches[0].ports[1].index = 0;
    cases.push(("duplicate port index", f));

    let mut f = well_formed();
    f.computes[0].ports[0].path = "sw-beta".into();
    f.connections[0].src_path = "sw-beta".into();
    f.connectors[0].bind_port = Some("sw-beta".into());
    cases.push(("one port owned by two devices", f));

    let mut f = well_formed();
    f.computes[0].path = "sw".into();
    cases.push(("duplicate device identity", f));

    let mut f = well_formed();
    f.connections[0].dst_path = "missing-port".into();
    cases.push(("dangling connection endpoint", f));

    let mut f = well_formed();
    f.connections[0].dst_path = "host-omega".into();
    cases.push(("self-loop connection", f));

    let mut f = well_formed();
    f.connectors.pop();
    cases.push(("unpaired mate key", f));

    let mut f = well_formed();
    f.connectors.push(connector(
        "c-c",
        "sw-beta",
        "mate",
        Some(CableMedium::Fiber),
    ));
    cases.push(("three connectors on one mate key", f));

    let mut f = well_formed();
    f.connectors[1].medium = None;
    cases.push(("mated connector without medium", f));

    let mut f = well_formed();
    f.connectors[1].medium = Some(CableMedium::Copper);
    cases.push(("mated connectors with differing media", f));

    let mut f = well_formed();
    f.device_geometry.insert(
        "sw".into(),
        fabric_model::device_geometry::DeviceGeometry {
            width_m: -1.0,
            height_m: 0.04445,
            depth_m: 0.75,
            connector_z_offset_m: 0.0,
            port_span_m: 0.4,
            port_count: 2,
            port_rows: 1,
            port_columns: 2,
            port_row_pitch_m: 0.04445,
            port_top_m: 0.04445,
            catalog_layout: None,
        },
    );
    cases.push(("invalid device geometry", f));

    cases
}

const ALL_SOURCES: [FabricDefRootSource; 4] = [
    FabricDefRootSource::StructureBuild,
    FabricDefRootSource::WorkspaceSnapshot,
    FabricDefRootSource::NativeCompilation,
    FabricDefRootSource::Generated,
];

/// Baseline-red regression (hash-only root accepted every case below); now
/// every source class rejects every malformed case before a receipt exists.
#[test]
fn malformed_fabricdefs_do_not_receive_root_fabricdef() {
    for source in ALL_SOURCES {
        let accepted: Vec<_> = malformed()
            .into_iter()
            .filter(|(_, fabric)| {
                validate_fabricdef_root(
                    source,
                    &crate::checked_connector_catalog(),
                    Unverified::new(
                        fabric,
                        Provenance::with_source("rt-arch-033", "malformed fixture"),
                    ),
                )
                .is_ok()
            })
            .map(|(name, _)| name)
            .collect();
        assert!(
            accepted.is_empty(),
            "{source:?} minted root.fabricdef for malformed FabricDefs: {accepted:?}"
        );
    }
}

/// Each malformed case fails the specific obligation that owns it, so a
/// regression cannot hide behind an unrelated earlier failure.
#[test]
fn each_malformed_case_names_its_owning_obligation() {
    let expected = [
        ("count-only switch bank", "explicit-port-banks"),
        ("duplicate port index", "unique-identities"),
        ("one port owned by two devices", "unique-identities"),
        ("duplicate device identity", "unique-identities"),
        ("dangling connection endpoint", "connection-endpoints"),
        ("self-loop connection", "connection-endpoints"),
        ("unpaired mate key", "mated-connector-pairs"),
        ("three connectors on one mate key", "mated-connector-pairs"),
        ("mated connector without medium", "mated-connector-pairs"),
        (
            "mated connectors with differing media",
            "mated-connector-pairs",
        ),
        ("invalid device geometry", "device-geometry"),
    ];
    let cases = malformed();
    assert_eq!(cases.len(), expected.len());
    for ((name, fabric), (expected_name, obligation)) in cases.into_iter().zip(expected) {
        assert_eq!(name, expected_name);
        let error = validate_fabricdef_root(
            FabricDefRootSource::StructureBuild,
            &crate::checked_connector_catalog(),
            Unverified::new(&fabric, Provenance::with_source("rt-arch-033", name)),
        )
        .expect_err(name);
        match error {
            FabricDefRootValidationError::Unmet {
                source_class,
                obligation: actual,
                ..
            } => {
                assert_eq!(source_class, "structure-build", "{name}");
                assert_eq!(actual, obligation, "{name}");
            }
            other => panic!("{name}: unexpected error {other}"),
        }
    }
}

#[test]
fn every_source_class_carries_the_complete_intrinsic_obligation_set() {
    for source in ALL_SOURCES {
        let obligations = source.obligations();
        for required in [
            FabricDefRootObligation::ReachabilityDomains,
            FabricDefRootObligation::NvlinkOwnership,
            FabricDefRootObligation::SourceOrigins,
            FabricDefRootObligation::UniqueIdentities,
            FabricDefRootObligation::ExplicitPortBanks,
            FabricDefRootObligation::ConnectionEndpoints,
            FabricDefRootObligation::MatedConnectorPairs,
            FabricDefRootObligation::DeviceGeometry,
        ] {
            assert!(
                obligations.contains(&required),
                "{source:?} omits {required:?}"
            );
        }
    }
}

#[test]
fn well_formed_root_receipt_records_semantics_version_and_source_class() {
    let fabric = well_formed();
    for source in ALL_SOURCES {
        let root = validate_fabricdef_root(
            source,
            &crate::checked_connector_catalog(),
            Unverified::new(
                &fabric,
                Provenance::with_source("rt-arch-033", "well-formed fixture"),
            ),
        )
        .expect("well-formed root");
        let links = root.receipt().links();
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].obligation, "root.fabricdef");
        assert!(
            links[0]
                .validator
                .contains(FABRICDEF_ROOT_SEMANTICS_VERSION),
            "{}",
            links[0].validator
        );
        assert!(
            links[0]
                .validator
                .ends_with(&format!("source={}", source.token())),
            "{}",
            links[0].validator
        );
    }
}

/// The digest is byte identity only: two classes over identical bytes share
/// the output hash but not the validator provenance.
#[test]
fn digest_is_identity_not_validation() {
    let fabric = well_formed();
    let a = validate_fabricdef_root(
        FabricDefRootSource::StructureBuild,
        &crate::checked_connector_catalog(),
        Unverified::new(&fabric, Provenance::with_source("rt-arch-033", "a")),
    )
    .unwrap();
    let b = validate_fabricdef_root(
        FabricDefRootSource::WorkspaceSnapshot,
        &crate::checked_connector_catalog(),
        Unverified::new(&fabric, Provenance::with_source("rt-arch-033", "b")),
    )
    .unwrap();
    assert_eq!(a.receipt().last_out_hash(), b.receipt().last_out_hash());
    assert_ne!(
        a.receipt().links()[0].validator,
        b.receipt().links()[0].validator
    );
}

/// The non-authoritative diagnostic class still refuses values GraphIR
/// cannot represent, admits the defect classes its diagnostics report, and
/// says so in the receipt.
#[test]
fn diagnostic_subject_keeps_representability_and_records_its_class() {
    let source = FabricDefRootSource::DiagnosticSubject;
    let representability = [
        "count-only switch bank",
        "dangling connection endpoint",
        "self-loop connection",
    ];
    for (name, fabric) in malformed() {
        let result = validate_fabricdef_root(
            source,
            &crate::checked_connector_catalog(),
            Unverified::new(&fabric, Provenance::with_source("rt-arch-033", name)),
        );
        if representability.contains(&name) {
            assert!(result.is_err(), "diagnostic subject admitted {name}");
        } else if name.contains("mate") || name.contains("geometry") {
            let root = result.unwrap_or_else(|error| panic!("{name}: {error}"));
            assert!(root.receipt().links()[0]
                .validator
                .ends_with("source=diagnostic-subject"));
        }
    }
    for obligation in [
        FabricDefRootObligation::UniqueIdentities,
        FabricDefRootObligation::MatedConnectorPairs,
        FabricDefRootObligation::DeviceGeometry,
    ] {
        assert!(!source.obligations().contains(&obligation));
    }
}

/// No production source may mint a non-authoritative diagnostic root.
#[test]
fn diagnostic_subject_class_is_not_named_by_production_sources() {
    fn walk(dir: &std::path::Path, hits: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, hits);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let text = std::fs::read_to_string(&path).unwrap();
                if text.contains("DiagnosticSubject") {
                    hits.push(path.display().to_string());
                }
            }
        }
    }
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut hits = Vec::new();
    for entry in std::fs::read_dir(&crates).unwrap() {
        let src = entry.unwrap().path().join("src");
        if src.is_dir() {
            walk(&src, &mut hits);
        }
    }
    hits.retain(|path| !path.ends_with("fabric-trust/src/root_semantics.rs"));
    assert!(
        hits.is_empty(),
        "production sources name DiagnosticSubject: {hits:?}"
    );
}

/// RT-ARCH-361: the explicitly constructed and checked built-in connector
/// catalog this test binds at every FabricDef trust root.
fn checked_connector_catalog() -> fabric_model::connector_geometry::CheckedConnectorCatalog {
    fabric_model::connector_geometry::CheckedConnectorCatalog::select_builtin()
        .expect("built-in connector catalog is checked")
}

/// RT-ARCH-846: the obligations run side by side; with faults in three of them the error is the
/// one the first failing obligation reports in the serial order, with the words of its single
/// fault, in a pool of one thread and in a pool of eight.
#[test]
fn three_faults_report_the_first_failing_obligation_in_one_and_in_eight_threads() {
    let cases = malformed();
    let case = |name: &str| {
        cases
            .iter()
            .find(|(case, _)| *case == name)
            .map(|(_, fabric)| fabric.clone())
            .unwrap()
    };
    let mut both = case("dangling connection endpoint");
    both.connectors = case("unpaired mate key").connectors;
    both.device_geometry = case("invalid device geometry").device_geometry;
    let admit = |threads: usize, fabric: &FabricDef| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(|| {
                validate_fabricdef_root(
                    FabricDefRootSource::StructureBuild,
                    &checked_connector_catalog(),
                    Unverified::new(fabric, Provenance::with_source("rt-arch-846", "faults")),
                )
                .map(|_| ())
            })
    };
    let first = admit(1, &case("dangling connection endpoint")).expect_err("one fault");
    assert!(matches!(
        &first,
        FabricDefRootValidationError::Unmet {
            obligation: "connection-endpoints",
            ..
        }
    ));
    // The later faults are not in the single-fault fabric, so only the first one is compared:
    // the connection words of the combined model are the single fault's words.
    for threads in [1, 8] {
        let error = admit(threads, &both).expect_err("three faults");
        assert_eq!(error, first, "{threads} threads");
    }
}
