#![cfg(feature = "verilog")]
//! The Azure AI inspired design at generated rack populations, verified by analysis
//! (RT-ARCH-809): wiring, cable chains, NVLink, placement and constraints are formulas of the
//! population (`support/cloud_analysis.rs`) and each wrong design must be rejected.
include!("support/topology_analysis.rs");
include!("support/cloud_analysis.rs");

const SPECIFICATIONS: &str = "specifications/configured/azure-ai-inspired.json";

struct AzureModel {
    archive: tempfile::TempDir,
    seal: fabric_engine::model_store::Seal,
    stored: fabric_engine::model_store::StoredModel,
}

fn compile(racks: usize) -> (tempfile::TempDir, AzureModel) {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;

    let dir = cloud::variant(
        "azure-ai-inspired",
        SPECIFICATIONS,
        &[
            "devices/azure_ai.v",
            "topologies/azure_ai.v",
            "topologies/full_bipartite.v",
            "topologies/rotating_tier.v",
            "topologies/edge_enterprise.v",
            "topologies/exact_packing.vh",
        ],
        racks,
    );
    let archive = tempfile::tempdir().unwrap();
    let built = physical::build_archive(
        &dir.path().join("design.v"),
        archive.path(),
        ConstraintMode::Strict,
        false,
    )
    .unwrap();
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    (
        dir,
        AzureModel {
            archive,
            seal: built.seal,
            stored,
        },
    )
}

#[test]
fn azure_ai_generated_populations_satisfy_their_parameter_derived_structure() {
    use fabric_engine::model_store::physical;
    for racks in [2, 3] {
        let (_dir, native) = compile(racks);
        let spec = cloud::Spec {
            family: cloud::AZURE,
            racks,
        };
        assert_eq!(
            cloud::violations(&native.stored, &spec),
            Vec::<String>::new(),
            "{racks} racks"
        );
        let (_, db) = physical::open_archive(native.archive.path()).unwrap();
        let restored = physical::load_primary(&db).unwrap();
        assert_eq!(cloud::violations(&restored, &spec), Vec::<String>::new());
    }
}

#[test]
fn azure_ai_rejects_wrong_wiring_and_persisted_fact_corruption() {
    use fabric_engine::model_store::{self, physical};
    let (_dir, native) = compile(2);
    cloud::mutations_are_rejected(
        &native.stored,
        &cloud::Spec {
            family: cloud::AZURE,
            racks: 2,
        },
    );
    let sqlite_path = native.archive.path().join(model_store::MODEL_FILE);
    let mut bytes = std::fs::read(&sqlite_path).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    std::fs::write(&sqlite_path, &bytes).unwrap();
    assert!(
        physical::open_sealed(&sqlite_path, &native.seal).is_err(),
        "tampered model snapshot must reject"
    );
}
