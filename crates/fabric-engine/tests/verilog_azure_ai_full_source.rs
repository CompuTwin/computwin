#![cfg(feature = "verilog")]
//! The complete 72-rack Azure AI inspired design, verified by analysis (RT-ARCH-809).
include!("support/topology_analysis.rs");
include!("support/cloud_analysis.rs");

#[test]
fn azure_ai_complete_design_satisfies_its_parameter_derived_structure() {
    use fabric_engine::model_store::physical;
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let design = root.join("examples/designs/azure-ai-inspired/design.v");
    let archive = tempfile::tempdir().unwrap();
    let built =
        physical::build_archive(&design, archive.path(), Default::default(), false).unwrap();
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let stored = physical::load_for_graph(&db).unwrap();
    let fabric = stored.fabric().unwrap();
    let spec = cloud::Spec {
        family: cloud::AZURE,
        racks: 72,
    };
    assert_eq!(fabric.computes.len(), 576);
    assert_eq!(cloud::violations(&stored, &spec), Vec::<String>::new());
    let replay = tempfile::tempdir().unwrap();
    let rebuilt =
        physical::rebuild_matching(&design, replay.path(), Default::default(), &built.seal)
            .unwrap();
    assert_eq!(rebuilt, built.seal);
}
