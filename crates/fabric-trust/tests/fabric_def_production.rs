//! RT-ARCH-073: production trust evidence mints the FabricDef identity
//! (RT-ARCH-775: computwin.fabric-def-digest.v1) under a receipt of the one schema.

use fabric_model::{FabricDef, Provenance, Unverified};
use fabric_trust::{
    fabric_def_identity, validate_fabricdef_root, FabricDefIdentity, FabricDefRootSource,
    FABRIC_DEF_DIGEST_TAG, RECEIPT_SCHEMA_VERSION, TRUST_SEMANTICS_VERSION,
};

fn root(fabric: FabricDef) -> fabric_trust::Validated<FabricDef> {
    validate_fabricdef_root(
        FabricDefRootSource::Generated,
        &crate::fabric_def_production::checked_connector_catalog(),
        Unverified::new(fabric, Provenance::with_source("rt073", "production")),
    )
    .expect("empty generated FabricDef is a valid root")
}

#[test]
fn production_versions_name_the_one_evidence_schema() {
    assert_eq!(RECEIPT_SCHEMA_VERSION, 1);
    assert_eq!(TRUST_SEMANTICS_VERSION, "computwin.trust-receipt.v1");
    assert_eq!(FABRIC_DEF_DIGEST_TAG, "computwin.fabric-def-digest.v1");
}

#[test]
fn fabricdef_root_mints_the_typed_identity() {
    let fabric = FabricDef::new("rt073-production");
    let validated = root(fabric.clone());
    let receipt = validated.receipt();
    assert_eq!(receipt.schema_version(), 1);
    assert_eq!(receipt.semantics_version(), "computwin.trust-receipt.v1");
    let hash = receipt.last_out_hash().as_str();
    let identity: FabricDefIdentity = hash.parse().expect("root hash is a typed identity");
    assert!(hash.starts_with("computwin.fabric-def-digest.v1:sha256:"));
    assert_eq!(identity, fabric_def_identity(&fabric).unwrap());
}

/// RT-ARCH-073: the root receipt's validator text records the one root semantics version, and the
/// row-scope semantics version exactly when the source class discharged that obligation.
#[test]
fn root_receipt_validator_names_the_one_semantics_version() {
    let validated = root(FabricDef::new("rt073-semantics"));
    let link = &validated.receipt().links()[0];
    assert!(
        link.validator
            .contains("computwin.fabricdef-root-semantics.v1"),
        "{}",
        link.validator
    );
    assert!(
        link.validator
            .contains("computwin.fabricdef-row-scope-semantics.v1"),
        "{}",
        link.validator
    );
}

/// RT-ARCH-361: the explicitly constructed and checked built-in connector
/// catalog this test binds at every FabricDef trust root.
fn checked_connector_catalog() -> fabric_model::connector_geometry::CheckedConnectorCatalog {
    fabric_model::connector_geometry::CheckedConnectorCatalog::select_builtin()
        .expect("built-in connector catalog is checked")
}
