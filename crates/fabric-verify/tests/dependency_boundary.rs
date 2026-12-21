//! Verifier independence ratchet (RT-ARCH-056 / 057 / 060).
//!
//! The verifier and trust crates check producer output; they must not link the
//! production expansion they check, or the Z3 solver that expansion uses.
//! Producer-side projections reach `fabric-verify` only through the
//! caller-supplied `authority::ResolvedDesignProjector` port, implemented in
//! composition roots such as `fabric-cli` and `fabric-dev-context`.
//! Dev-dependencies may still build fixtures with `fabric-expand`, so this test
//! inspects only normal edges.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::process::Command;

/// Crates that must stay out of the verifier and trust normal dependency trees.
const FORBIDDEN: [&str; 3] = ["fabric-expand", "z3", "z3-sys"];

fn workspace_root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
}

fn normal_tree(package: &str) -> BTreeSet<String> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let output = Command::new(cargo)
        .args([
            "tree", "--locked", "-p", package, "-e", "normal", "--prefix", "none", "--format",
            "{p}",
        ])
        .current_dir(workspace_root())
        .output()
        .unwrap_or_else(|error| panic!("run cargo tree for {package}: {error}"));
    assert!(
        output.status.success(),
        "cargo tree -p {package} failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .map(str::to_owned)
        .collect()
}

fn direct_normal_dependencies(manifest: &str) -> BTreeSet<String> {
    let mut deps = BTreeSet::new();
    let mut in_dependencies = false;
    for line in manifest.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_dependencies = trimmed == "[dependencies]";
            continue;
        }
        if !in_dependencies || trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(name) = trimmed
            .split([' ', '=', '.'])
            .next()
            .filter(|name| !name.is_empty())
        {
            deps.insert(name.to_string());
        }
    }
    deps
}

fn assert_tree_excludes_forbidden(package: &str) {
    let tree = normal_tree(package);
    assert!(
        tree.contains(package),
        "cargo tree for {package} did not list the package itself: {tree:?}"
    );
    let found: Vec<_> = FORBIDDEN
        .iter()
        .filter(|forbidden| tree.contains(**forbidden))
        .collect();
    assert!(
        found.is_empty(),
        "{package} normal dependency tree must not include {found:?}; \
         keep producer expansion out of the verifier"
    );
}

#[test]
fn verifier_manifest_has_no_direct_production_expansion_dependency() {
    let manifest = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"))
        .expect("read fabric-verify manifest");
    let direct = direct_normal_dependencies(&manifest);
    assert!(
        direct.contains("fabric-model"),
        "manifest parser lost [dependencies]: {direct:?}"
    );
    for forbidden in FORBIDDEN {
        assert!(
            !direct.contains(forbidden),
            "fabric-verify [dependencies] must not name {forbidden}"
        );
    }
}

#[test]
fn verifier_normal_tree_excludes_production_expansion_and_z3() {
    assert_tree_excludes_forbidden("fabric-verify");
}

#[test]
fn trust_normal_tree_excludes_production_expansion_and_z3() {
    assert_tree_excludes_forbidden("fabric-trust");
}
