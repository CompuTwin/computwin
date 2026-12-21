//! Native Verilog fixtures shared by the chaos integration tests.
#![allow(dead_code)]
use fabric_model::FabricDef;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

fn build_fabric(entry: &std::path::Path) -> anyhow::Result<FabricDef> {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;
    let archive = tempfile::tempdir()?;
    physical::build_archive(entry, archive.path(), ConstraintMode::Strict, false)?;
    let (_seal, db) = physical::open_archive(archive.path())?;
    physical::load_primary(&db)?.fabric()
}

/// Compile the native Verilog project `examples/designs/<name>` once per test
/// binary; concurrent elaborations would compete for the elaborator budget.
pub fn native_fabric(name: &str) -> FabricDef {
    static CACHE: OnceLock<Mutex<BTreeMap<String, FabricDef>>> = OnceLock::new();
    let mut cache = CACHE.get_or_init(Default::default).lock().unwrap();
    cache
        .entry(name.to_string())
        .or_insert_with(|| {
            let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
            build_fabric(&root.join(format!("examples/designs/{name}/design.v")))
                .unwrap_or_else(|error| panic!("{name}: native compile: {error:#}"))
        })
        .clone()
}

/// Compile the native project manifest at `relative` (from the workspace
/// root) once per test binary, like [`native_fabric`].
pub fn fixture_fabric(relative: &str) -> FabricDef {
    static CACHE: OnceLock<Mutex<BTreeMap<String, FabricDef>>> = OnceLock::new();
    let mut cache = CACHE.get_or_init(Default::default).lock().unwrap();
    cache
        .entry(relative.to_string())
        .or_insert_with(|| {
            let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
            build_fabric(&root.join(relative))
                .unwrap_or_else(|error| panic!("{relative}: native compile: {error:#}"))
        })
        .clone()
}

/// The C04 progression fixture: 64 copper and 64 fiber connections.
pub const C04: &str = "tests/fixtures/verilog/progression/C04/design.json";
