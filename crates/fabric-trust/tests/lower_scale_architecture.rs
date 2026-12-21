#[test]
fn lower_validation_streams_graph_edges_against_one_borrowed_design_index() {
    let source = include_str!("../src/lower.rs");
    let validation = source
        .split("pub fn validate_lower(")
        .nth(1)
        .expect("validate_lower source")
        .split("pub(crate) fn graph_contract_hash")
        .next()
        .expect("validate_lower body");

    assert!(
        !validation.contains("fabric_lower_contract")
            && !validation.contains("graph_lower_contract"),
        "full-scale lower validation must not build two owned BTreeMap contracts"
    );
    assert!(
        validation.contains("FxHashMap<(u32, u32), EdgePairState>")
            && source.contains("connection_index: Option<usize>")
            && source.contains("source_connections: usize"),
        "full-scale lower validation must retain one compact ordinal-pair index with source ordinals, not model-sized physical strings"
    );
    assert!(
        !source.contains("struct CanonicalConnection")
            && !validation.contains("cached_physical")
            && !validation.contains("CanonicalConnection::new"),
        "edge validation must not restore the removed order-sensitive per-edge physical cache"
    );
    let source_validation = validation
        .find("prepare_multisegment_proof(connection)")
        .expect("one source physical-proof preparation before edge traversal");
    let edge_traversal = validation
        .find("for edge in graph.edges()")
        .expect("one streaming edge traversal");
    assert!(
        source_validation < edge_traversal
            && validation.matches("for edge in graph.edges()").count() == 1
            && validation
                .matches("prepare_multisegment_proof(connection)")
                .count()
                == 1,
        "authored segment evidence must be prepared once per source row, never once per observed edge"
    );
    let crossbar_check = validation
        .find("is_crossbar(a.node_type())")
        .expect("crossbar classification");
    let path_materialization = validation
        .find("a.path()")
        .expect("design-edge path lookup");
    assert!(
        crossbar_check < path_materialization,
        "crossbar edges must be classified before endpoint paths are materialized"
    );
    assert!(
        validation.contains("usize::try_from(graph.num_edges())")
            && validation.contains("observed_total.checked_add(crossbar_edges)"),
        "full-scale lower validation must fail closed when graph or accounting cardinalities exceed usize"
    );
    assert!(
        !validation.contains("graph.num_edges() as usize")
            && !validation.contains("observed_total + crossbar_edges"),
        "full-scale lower validation must not truncate or overflow final graph accounting"
    );
}

#[test]
fn lower_physical_edge_validation_borrows_packed_evidence() {
    let source = include_str!("../src/lower.rs");
    let comparison = source
        .split("fn compare_physical_edge(")
        .nth(1)
        .expect("physical-edge comparison")
        .split("/// Validate that `graph` faithfully realizes `fabric`.")
        .next()
        .expect("physical-edge comparison body");

    assert!(
        comparison.contains("edge.attrs_ref()"),
        "normal lower validation must read one borrowed packed-attribute view"
    );
    assert!(
        !comparison.contains("edge.attrs()")
            && !comparison.contains("sort_unstable()")
            && !comparison.contains(".to_vec()")
            && !comparison.contains(".to_owned()")
            && !comparison.contains(".clone()"),
        "normal lower validation must not reconstruct or sort owned String/Vec edge attributes"
    );

    let exact_membership = source
        .split("impl PreparedMultisegmentProof<'_> {")
        .nth(1)
        .expect("allocation-free prepared physical proof matcher")
        .split("/// A formatting sink")
        .next()
        .expect("proof-preparation allocation boundary");
    for forbidden in [
        "sort_unstable()",
        ".to_vec()",
        ".to_owned()",
        ".clone()",
        ".collect::<Vec",
        "format!(",
    ] {
        assert!(
            !exact_membership.contains(forbidden),
            "successful prepared membership matching must not use allocation primitive {forbidden}"
        );
    }
    assert!(
        comparison.contains("canonical_identity_matches(connection, proof, actual_identity)"),
        "successful canonical identity validation must use borrowed structural matching"
    );
}

#[test]
fn lower_retains_only_sparse_multisegment_proofs_before_edge_traversal() {
    let source = include_str!("../src/lower.rs");
    let validation = source
        .split("pub fn validate_lower(")
        .nth(1)
        .expect("validate_lower source")
        .split("pub(crate) fn graph_contract_hash")
        .next()
        .expect("validate_lower body");
    let comparison = source
        .split("fn compare_physical_edge(")
        .nth(1)
        .expect("physical-edge comparison")
        .split("/// Validate that `graph` faithfully realizes `fabric`.")
        .next()
        .expect("physical-edge comparison body");

    assert!(
        source.contains("struct PreparedMultisegmentProof<'a>")
            && source.contains("expected_segments: HashSet<&'a str>")
            && validation.contains("FxHashMap<usize, PreparedMultisegmentProof<'_>>")
            && !validation.contains("Vec<Option<Prepared")
            && comparison.contains("proof: Option<&PreparedMultisegmentProof<'_>>")
            && source.contains("struct ExactIdentityMatcher<'a>"),
        "lower validation must retain exact owned proof state only for sparse true-multisegment connections"
    );
    assert!(
        !source.contains("for _ in 0..segments.len()"),
        "successful multi-segment identity matching must not repeatedly rescan the source set for every strand"
    );
    let preparation = validation
        .find("prepare_multisegment_proof(connection)")
        .expect("one sparse multisegment-proof preparation per source row");
    let edge_traversal = validation
        .find("for edge in graph.edges()")
        .expect("streaming graph edge traversal");
    assert!(
        preparation < edge_traversal,
        "canonical physical proofs must be prepared before graph-edge traversal"
    );
}
