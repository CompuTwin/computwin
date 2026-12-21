use std::fs;
use std::path::Path;
use std::process::Command;
use std::{collections::BTreeMap, collections::BTreeSet};

#[test]
fn trusted_core_manifest_does_not_depend_on_transform_impl_crates() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let workspace_root = manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("workspace root");
    let manifest = fs::read_to_string(manifest_dir.join("Cargo.toml")).expect("read manifest");

    // This is the first executable TCB fence for the new architecture. It is
    // intentionally direct and local: the trusted witness crate must not start
    // calling untrusted transform implementations such as expansion or pull
    // advisory analysis helpers into the minting dependency path. Broader
    // workspace layer checks will grow from this.
    let forbidden_deps = [
        "fabric-analysis",
        "fabric-expand",
        "fabric-reconcile",
        "fabric-workspace",
        "fabric-cli",
        "fabric-engine",
        "fabric-chaos",
        "fabric-sim",
        "fabric-wasm",
        "fabric-viewer",
    ];

    let production_deps = direct_workspace_dependencies(&manifest);
    for dep in forbidden_deps {
        assert!(
            !production_deps.contains(dep),
            "fabric-trust must not directly depend on untrusted or auxiliary production crate {dep}"
        );
    }

    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let output = Command::new(cargo)
        .args([
            "tree",
            "-p",
            "fabric-trust",
            "-e",
            "normal",
            "--prefix",
            "none",
        ])
        .current_dir(workspace_root)
        .output()
        .expect("run cargo tree for fabric-trust");
    assert!(
        output.status.success(),
        "cargo tree failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    // Test-only transform implementations may create fixtures for an
    // independent validator without joining the production TCB. Inspect only
    // normal edges here; the manifest assertion above independently checks
    // direct production dependencies.
    let tree = String::from_utf8_lossy(&output.stdout);
    for dep in forbidden_deps {
        let forbidden_package_line = format!("{dep} v");
        let forbidden_workspace_path = format!("/crates/{dep}");
        assert!(
            !tree
                .lines()
                .any(|line| line.starts_with(&forbidden_package_line)
                    || line.contains(&forbidden_workspace_path)),
            "fabric-trust dependency path must not include untrusted or auxiliary crate {dep}\n{tree}"
        );
    }
}

#[test]
fn new_trust_architecture_crates_obey_downward_or_lateral_dependencies() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let workspace_root = manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("workspace root");

    // Focus this executable layer lint on the new architecture crates. The
    // legacy workspace still has known L4/L1 direct edges while extraction is
    // in progress, but these crates are the physical boundary for the new
    // witness chain and should not regress.
    let layers = BTreeMap::from([
        ("fabric-model", 0u8),
        ("fabric-graph", 0u8),
        // Portable captured-design facts for native refinement (RT-ARCH-128).
        ("fabric-design", 1u8),
        ("fabric-reconcile", 2u8),
        ("fabric-validate", 2u8),
        ("fabric-trust", 2u8),
        ("fabric-artifacts", 3u8),
    ]);

    let checked_crates = [
        (
            "fabric-design",
            1u8,
            BTreeSet::from(["fabric-model".to_string()]),
        ),
        (
            "fabric-trust",
            2u8,
            BTreeSet::from([
                "fabric-design".to_string(),
                "fabric-model".to_string(),
                "fabric-graph".to_string(),
                "fabric-validate".to_string(),
            ]),
        ),
        (
            "fabric-artifacts",
            3u8,
            BTreeSet::from([
                "fabric-model".to_string(),
                "fabric-reconcile".to_string(),
                "fabric-trust".to_string(),
            ]),
        ),
    ];

    let metadata = workspace_metadata(workspace_root);
    for (crate_name, crate_layer, allowed_deps) in checked_crates {
        let manifest_path = workspace_root
            .join("crates")
            .join(crate_name)
            .join("Cargo.toml");
        let manifest = fs::read_to_string(&manifest_path)
            .unwrap_or_else(|err| panic!("read {}: {err}", manifest_path.display()));
        // RT-ARCH-257: every feature's dependencies count. An optional or
        // target-specific dependency must not bypass the layering, so take the
        // union of the manifest's [dependencies] table and Cargo's complete
        // (all-feature, all-target) normal dependency list.
        let mut direct_deps = direct_workspace_dependencies(&manifest);
        direct_deps.extend(all_feature_workspace_dependencies(&metadata, crate_name));

        for dep in &direct_deps {
            assert!(
                allowed_deps.contains(dep),
                "{crate_name} has unexpected direct workspace dependency {dep}; \
                 allowed deps are {allowed_deps:?}"
            );

            let dep_layer = layers
                .get(dep.as_str())
                .unwrap_or_else(|| panic!("missing layer for dependency {dep}"));
            assert!(
                *dep_layer <= crate_layer,
                "{crate_name} (L{crate_layer}) must not depend upward on {dep} (L{dep_layer})"
            );
            assert!(
                crate_layer.saturating_sub(*dep_layer) <= 1 || *dep_layer == 0,
                "{crate_name} (L{crate_layer}) skips down to {dep} (L{dep_layer}); \
                 only adjacent/lateral dependencies or the L0 kernel exception are allowed"
            );
        }
    }
}

/// `cargo metadata --no-deps` for the workspace: every package's declared
/// dependencies, independent of which features or targets are active.
fn workspace_metadata(workspace_root: &Path) -> serde_json::Value {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let output = Command::new(cargo)
        .args([
            "metadata",
            "--format-version",
            "1",
            "--no-deps",
            "--offline",
        ])
        .current_dir(workspace_root)
        .output()
        .expect("run cargo metadata");
    assert!(
        output.status.success(),
        "cargo metadata failed\nstderr:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("parse cargo metadata")
}

/// Workspace (`fabric-*`) normal and build dependencies of `crate_name`,
/// including optional (feature-gated) and target-specific ones. Only
/// dev-dependencies are excluded; they never reach a production build.
fn all_feature_workspace_dependencies(
    metadata: &serde_json::Value,
    crate_name: &str,
) -> BTreeSet<String> {
    let package = metadata["packages"]
        .as_array()
        .expect("metadata packages")
        .iter()
        .find(|package| package["name"] == crate_name)
        .unwrap_or_else(|| panic!("cargo metadata has no package {crate_name}"));
    package["dependencies"]
        .as_array()
        .expect("package dependencies")
        .iter()
        .filter(|dep| dep["kind"].as_str() != Some("dev"))
        .filter_map(|dep| dep["name"].as_str())
        .filter(|name| name.starts_with("fabric-"))
        .map(str::to_string)
        .collect()
}

#[test]
fn optional_and_target_specific_dependencies_count_for_layering() {
    // Mutation control for RT-ARCH-257: the exact edge that bypassed the
    // manifest-table check (an optional, feature-gated fabric-engine) and a
    // target-specific edge must both be visible to the layering lint.
    let metadata = serde_json::json!({"packages": [{
        "name": "fabric-artifacts",
        "dependencies": [
            {"name": "fabric-model", "kind": null, "optional": false, "target": null},
            {"name": "fabric-engine", "kind": null, "optional": true, "target": null},
            {"name": "fabric-verilog", "kind": null, "optional": false,
             "target": "cfg(unix)"},
            {"name": "fabric-expand", "kind": "dev", "optional": false, "target": null},
            {"name": "serde", "kind": null, "optional": false, "target": null}
        ]
    }]});
    assert_eq!(
        all_feature_workspace_dependencies(&metadata, "fabric-artifacts"),
        BTreeSet::from([
            "fabric-model".to_string(),
            "fabric-engine".to_string(),
            "fabric-verilog".to_string(),
        ])
    );
}

fn direct_workspace_dependencies(manifest: &str) -> BTreeSet<String> {
    let mut deps = BTreeSet::new();
    let mut in_dependencies = false;

    for line in manifest.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_dependencies = trimmed == "[dependencies]";
            continue;
        }
        if !in_dependencies || !trimmed.starts_with("fabric-") {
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
