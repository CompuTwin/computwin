use std::path::Path;

#[test]
fn workspace_has_no_artifact_generation_owner_or_runtime_dependency() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let lib = std::fs::read_to_string(root.join("src/lib.rs")).expect("read workspace lib.rs");
    let manifest =
        std::fs::read_to_string(root.join("Cargo.toml")).expect("read workspace manifest");
    let dependencies = manifest
        .split("[dependencies]")
        .nth(1)
        .and_then(|tail| tail.split("[dev-dependencies]").next())
        .expect("workspace manifest has a dependencies section");

    assert!(
        !lib.lines().any(|line| line.trim() == "pub mod artifacts;"),
        "fabric-workspace must not expose construction-artifact generation"
    );
    assert!(
        !root.join("src/artifacts.rs").exists(),
        "duplicate construction-artifact implementation must be deleted"
    );
    assert!(
        !dependencies.contains("fabric-artifacts"),
        "fabric-workspace must not depend on the artifact-egress layer at runtime"
    );
}

#[test]
fn production_pricing_exposes_no_fuzzy_match_or_auto_approval_surface() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let source =
        std::fs::read_to_string(root.join("src/price_list.rs")).expect("read price list source");

    for forbidden in [
        "fuzzy_match_candidates",
        "jaccard_similarity",
        "auto_accept_threshold",
        "review_threshold",
        "tokenize_for_matching",
    ] {
        assert!(
            !source.contains(forbidden),
            "production pricing must not retain heuristic primitive '{forbidden}'"
        );
    }
}
