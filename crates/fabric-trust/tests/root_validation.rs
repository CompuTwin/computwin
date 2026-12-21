use fabric_model::{FabricDef, PositionDef, Provenance, RackDef, Unverified};
use fabric_trust::{validate_fabricdef_root, FabricDefRootValidationError};

#[test]
fn fabricdef_root_fails_closed_on_non_finite_required_float() {
    let mut fabric = FabricDef::new("non-finite-root");
    fabric.racks.push(RackDef {
        id: "rack".into(),
        row: None,
        position: None,
        position_3d: Some(PositionDef {
            x: f64::NAN,
            y: 0.0,
            z: 0.0,
        }),
        rack_type: "test".into(),
        template: None,
        part: None,
        rotation_udeg: None,
        orientation: None,
        envelope_mm: None,
    });

    let result = std::panic::catch_unwind(|| {
        validate_fabricdef_root(
            fabric_trust::FabricDefRootSource::Generated,
            &crate::root_validation::checked_connector_catalog(),
            Unverified::new(
                fabric,
                Provenance::with_source("root-validation-test", "non-finite-root"),
            ),
        )
    });

    let error = result
        .expect("root validation must return an error instead of unwinding")
        .expect_err("non-finite required float must not mint a root witness");
    assert!(
        matches!(
            error,
            FabricDefRootValidationError::Canonicalize(ref message)
                if message.contains("non-finite")
        ),
        "{error:?}"
    );
}

/// RT-ARCH-361: the explicitly constructed and checked built-in connector
/// catalog this test binds at every FabricDef trust root.
fn checked_connector_catalog() -> fabric_model::connector_geometry::CheckedConnectorCatalog {
    fabric_model::connector_geometry::CheckedConnectorCatalog::select_builtin()
        .expect("built-in connector catalog is checked")
}

/// RT-ARCH-740: a fabric that authors connectors is admitted only against the catalog its own
/// entries produce. The built-in catalog the caller happens to hold is not the design's catalog.
#[test]
fn fabricdef_root_binds_the_catalog_its_authored_connectors_extend() {
    use fabric_model::authored_connectors::{AuthoredConnector, AuthoredConnectorKind};
    let mut fabric = FabricDef::new("authored-catalog-root");
    fabric.authored_connectors.push(AuthoredConnector {
        id: "Header2".into(),
        kind: AuthoredConnectorKind::Electrical,
        positions: 2,
        active_pairs: vec![],
        mates_with: vec![],
        contacts: vec![],
        mated_pair_loss: None,
    });
    let admit = |catalog: &fabric_model::connector_geometry::CheckedConnectorCatalog| {
        validate_fabricdef_root(
            fabric_trust::FabricDefRootSource::Generated,
            catalog,
            Unverified::new(
                fabric.clone(),
                Provenance::with_source("root-validation-test", "authored-catalog-root"),
            ),
        )
    };
    let error = admit(&checked_connector_catalog())
        .expect_err("the built-in catalog is not this fabric's catalog");
    assert!(
        matches!(
            error,
            FabricDefRootValidationError::Unmet {
                obligation: "connector-catalog",
                ..
            }
        ),
        "{error:?}"
    );
    let own = fabric.checked_connector_catalog().unwrap();
    let root = admit(&own).expect("the fabric's own catalog admits it");
    assert_eq!(
        root.connector_catalog()
            .unwrap()
            .get("Header2")
            .unwrap()
            .position_count,
        2
    );
}
