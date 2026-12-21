use super::*;
use fabric_validate::{domains::DomainDescriptors, graph::summarize_full_mesh_reachability};
use fabric_verilog::{elaborate::Elaborator, project::Project};
use std::path::Path;

#[test]
fn repeated_scope_names_flat_report_members_without_listing_claims() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let stock = root.join("examples/designs/lane-shuffle-800g");
    let dir = tempfile::tempdir().unwrap();
    for file in ["components.v", "constraints.tcl"] {
        std::fs::copy(stock.join(file), dir.path().join(file)).unwrap();
    }
    let source = std::fs::read_to_string(stock.join("design.v")).unwrap();
    let repeated = source.replace(
        "    ls8_plane plane();",
        "    genvar i;\n    generate for (i=0; i<12; i=i+1) begin:planes\n        ls8_plane plane();\n    end endgenerate",
    );
    assert_ne!(repeated, source);
    let design = dir.path().join("design.v");
    std::fs::write(&design, repeated).unwrap();
    std::os::unix::fs::symlink(
        root.join("specifications/configured/lane-shuffle-800g.json"),
        dir.path().join("specifications.json"),
    )
    .unwrap();
    let mut manifest = serde_json::from_slice::<serde_json::Value>(
        &std::fs::read(stock.join("design.json")).unwrap(),
    )
    .unwrap();
    manifest["specifications"] = serde_json::json!(["specifications.json"]);
    std::fs::write(dir.path().join("design.json"), manifest.to_string()).unwrap();

    let project = Project::load(&design).unwrap();
    let blocks = Elaborator::default()
        .elaborate_blocks(&project, &BTreeMap::new())
        .unwrap();
    let evaluated = crate::build::scoped::evaluate(&project, &blocks).unwrap();
    let (registry, _) = crate::verilog::read_specifications(&project).unwrap();
    let context = || {
        BuildCx::new(&blocks, &registry)
            .unwrap()
            .with_scoped(&evaluated)
    };
    let fabric = fabric_components(&context()).unwrap();
    let cx = context();
    let domains = cx.get::<crate::build::domains::Domains>(Whole).unwrap();
    assert_eq!(domains.classes.len(), 1);
    assert_eq!(domains.classes[0].count, 12);
    let scope = Scope::new(&cx, &fabric).unwrap().unwrap();
    assert_eq!(cx.claim_placement_listings(), 0);
    assert_eq!(scope.domain_total(), 12);

    let archive = tempfile::tempdir().unwrap();
    crate::model_store::physical::build_archive(&design, archive.path(), Default::default(), false)
        .unwrap();
    let (_, db) = crate::model_store::physical::open_archive(archive.path()).unwrap();
    let expanded = crate::model_store::physical::load_primary(&db)
        .unwrap()
        .fabric()
        .unwrap();
    let flat_scope = crate::native_reachability_scope_contract(&expanded).unwrap();
    let (graph, _graph_dir) =
        fabric_verify::generators::build_graph_from_def_with_scope(&expanded, flat_scope).unwrap();
    let descriptors = DomainDescriptors::from_fabric(&expanded);
    let flat = fabric_validate::graph::word_reachability(&summarize_full_mesh_reachability(
        &graph,
        &descriptors,
    ));
    let term = fabric_validate::graph::word_reachability(&scope.full_mesh().unwrap().unwrap());
    assert_eq!((term.passed, term.severity), (flat.passed, flat.severity));
    assert_eq!(term.message, flat.message);
    assert_eq!(term.details, flat.details);
    for dom in &scope.doms {
        let name = &fabric.domains[dom.declared.unwrap()].name;
        let mut expected = expanded.required_reachability_domains[name].clone();
        expected.sort_by(|a, b| crate::build::domains::member_order(a, b));
        for (position, member) in expected.iter().enumerate() {
            assert_eq!(&scope.member(dom, position as u128).unwrap(), member);
        }
    }
    assert_eq!(cx.claim_placement_listings(), 0);
}
