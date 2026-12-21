//! RT-ARCH-066 architecture guard: `fabric-model` owns materialized schemas and
//! strict codecs only. `FabricDef -> MaterializedView` construction policy
//! (connector pairing, cable/strand/bundle/trunk/BOM synthesis, rack
//! placement projection) must live in an integration owner.
//!
//! The tests read the workspace sources, so they also guard crates that are
//! not in `fabric-engine`'s dependency graph. They were red (`#[ignore]`d) on
//! the pre-move tree and are enforced since the RT-ARCH-066 move.

use std::path::{Path, PathBuf};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

fn read(relative: &str) -> String {
    std::fs::read_to_string(workspace_root().join(relative))
        .unwrap_or_else(|error| panic!("read {relative}: {error}"))
}

/// Construction entry points that take a `&FabricDef`.
const CONSTRUCTORS: &[&str] = &[
    "materialize",
    "materialize_with_staging_stats",
    "materialize_base_only",
];

/// Construction policy that must move with the constructors.
const POLICY_ENTRY_POINTS: &[&str] = &["fn build_device_rack_map"];

/// Identifiers re-exported from `materialized` by `fabric-model/src/lib.rs`.
fn model_materialized_reexports(lib: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut rest = lib;
    while let Some(start) = rest.find("pub use materialized::") {
        let after = &rest[start + "pub use materialized::".len()..];
        let end = after.find(';').expect("terminated re-export");
        let body = &after[..end];
        names.extend(
            body.split(|c: char| !(c.is_alphanumeric() || c == '_'))
                .filter(|token| !token.is_empty())
                .map(str::to_string),
        );
        rest = &after[end..];
    }
    names
}

fn violations() -> Vec<String> {
    let lib = read("crates/fabric-model/src/lib.rs");
    let materialized = read("crates/fabric-model/src/materialized.rs");
    let reexports = model_materialized_reexports(&lib);
    let mut found = Vec::new();
    for name in CONSTRUCTORS {
        if reexports.iter().any(|reexport| reexport == name) {
            found.push(format!("fabric-model/src/lib.rs re-exports `{name}`"));
        }
        for signature in [format!("pub fn {name}("), format!("pub fn {name}<")] {
            if materialized.contains(&signature) {
                found.push(format!(
                    "fabric-model/src/materialized.rs declares `{signature}`"
                ));
            }
        }
    }
    for entry in POLICY_ENTRY_POINTS {
        if materialized.contains(entry) {
            found.push(format!(
                "fabric-model/src/materialized.rs contains construction policy `{entry}`"
            ));
        }
    }
    found
}

#[test]
fn model_exports_no_materialized_view_constructor() {
    let found = violations();
    assert!(found.is_empty(), "{found:#?}");
}

/// Every `.rs` file under `dir`, recursively, as `(relative path, source)`.
fn rust_sources(dir: &Path, out: &mut Vec<(String, String)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries = entries
        .map(|entry| entry.unwrap().path())
        .collect::<Vec<_>>();
    entries.sort();
    for path in entries {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        if path.is_dir() {
            if name != "target" && !name.starts_with('.') {
                rust_sources(&path, out);
            }
        } else if name.ends_with(".rs") {
            let source = std::fs::read_to_string(&path).unwrap();
            let relative = path
                .strip_prefix(workspace_root())
                .unwrap()
                .to_string_lossy()
                .into_owned();
            out.push((relative, source));
        }
    }
}

/// Construction reached through `fabric-model`: a qualified path, or a
/// constructor named inside a `use fabric_model::...` statement.
fn model_construction_references(source: &str) -> Vec<String> {
    let mut found = Vec::new();
    for name in CONSTRUCTORS
        .iter()
        .chain(&["MATERIALIZE_STAGING_BATCH", "MaterializeStagingStats"])
    {
        for prefix in ["fabric_model::", "fabric_model::materialized::"] {
            let qualified = format!("{prefix}{name}");
            for (at, _) in source.match_indices(&qualified) {
                let next = source[at + qualified.len()..].chars().next();
                if !next.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                    found.push(qualified.clone());
                }
            }
        }
    }
    let mut rest = source;
    while let Some(start) = rest.find("use fabric_model::") {
        let after = &rest[start..];
        let end = after.find(';').unwrap_or(after.len());
        let statement = &after[..end];
        for token in statement.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
            if CONSTRUCTORS.contains(&token) {
                found.push(format!("use fabric_model::..{token}"));
            }
        }
        rest = &after[end..];
    }
    found
}

/// Box 3: no caller anywhere in the workspace constructs through
/// `fabric-model`; the integration owner is `fabric_engine::materialization`.
#[test]
fn no_production_caller_uses_model_construction() {
    let root = workspace_root();
    let mut sources = Vec::new();
    rust_sources(&root.join("crates"), &mut sources);
    rust_sources(&root.join("tests"), &mut sources);
    assert!(
        sources.len() > 100,
        "source walk found {} files",
        sources.len()
    );
    let found = sources
        .iter()
        // This guard spells the forbidden forms in its own samples.
        .filter(|(path, _)| !path.ends_with("materialization_ownership.rs"))
        .flat_map(|(path, source)| {
            model_construction_references(source)
                .into_iter()
                .map(move |reference| format!("{path}: {reference}"))
        })
        .collect::<Vec<_>>();
    assert!(found.is_empty(), "{found:#?}");
}

/// Production entry points that construct materialized views (RT-ARCH-066
/// box 3 caller list). Each must name the owner directly. Native manufacturing
/// constructs at the CLI composition root (`native_manufacturing.rs`), not in
/// the L3 `fabric-artifacts` emitter (RT-ARCH-257).
const PRODUCTION_CALLERS: &[&str] = &[
    "crates/fabric-cli/src/cmd/artifacts.rs",
    "crates/fabric-cli/src/native_manufacturing.rs",
    "crates/fabric-engine/src/graph_lowering.rs",
    "crates/fabric-viewer/src/state.rs",
];

/// Box 5: `fabric-model` keeps no forwarding, deprecated or renamed
/// construction wrapper, and every production caller names the owner.
#[test]
fn no_forwarding_wrapper_remains() {
    let mut dsl = Vec::new();
    rust_sources(&workspace_root().join("crates/fabric-model/src"), &mut dsl);
    let mut found = Vec::new();
    for (path, source) in &dsl {
        if source.contains("fabric_engine") {
            found.push(format!("{path} names fabric_engine"));
        }
        for name in CONSTRUCTORS {
            for signature in [format!("fn {name}("), format!("fn {name}<")] {
                if source.contains(&signature) {
                    found.push(format!("{path} declares `{signature}`"));
                }
            }
        }
        for (at, _) in source.match_indices("#[deprecated") {
            let window: String = source[at..].lines().take(4).collect();
            if window.contains("materializ") {
                found.push(format!("{path} keeps a deprecated materialization item"));
            }
        }
    }
    // RT-ARCH-257: the L3 artifact emitter receives construction through its
    // composition-root seam and never names the engine-owned constructor.
    let mut artifacts = Vec::new();
    rust_sources(
        &workspace_root().join("crates/fabric-artifacts/src"),
        &mut artifacts,
    );
    assert!(
        !artifacts.is_empty(),
        "fabric-artifacts source walk is empty"
    );
    for (path, source) in &artifacts {
        if source.contains("fabric_engine") {
            found.push(format!("{path} names fabric_engine"));
        }
    }
    for caller in PRODUCTION_CALLERS {
        let source = read(caller);
        let owner = if caller.starts_with("crates/fabric-engine/src/") {
            "crate::materialization::"
        } else {
            "fabric_engine::materialization::"
        };
        if !source.contains(owner) {
            found.push(format!("{caller} does not name `{owner}`"));
        }
    }
    assert!(found.is_empty(), "{found:#?}");
}

/// The caller guard must see both spellings it forbids.
#[test]
fn caller_guard_sees_qualified_and_imported_construction() {
    let sample = "use fabric_model::{FabricDef, materialize_base_only};\n\
                  let v = fabric_model::materialized::materialize_base_only(&f);\n\
                  let w = fabric_model::materialized_cable_length_m(a, b, d);\n";
    assert_eq!(
        model_construction_references(sample),
        vec![
            "fabric_model::materialized::materialize_base_only".to_string(),
            "use fabric_model::..materialize_base_only".to_string(),
        ]
    );
}

/// The guard's parser must see the re-exports it is meant to forbid, so a
/// change to the `pub use` shape cannot silently turn the guard green.
#[test]
fn reexport_parser_sees_a_constructor_reexport() {
    let sample = "pub use materialized::{\n    materialize, parse_materialized,\n};\n";
    let names = model_materialized_reexports(sample);
    assert_eq!(names, vec!["materialize", "parse_materialized"]);
}
