//! Minimal copies of the repeating designs (RT-ARCH-891, owner rule 2026-11-22; the oracle helper
//! of V1 slice F1): a design whose structure repeats is never expanded flat at full size. Its flat
//! comparisons run on a minimal copy of the same structure, staged at test time from the original
//! with the recipe of `tests/verilog/oracles/corpus-minimal.json`; no design file is duplicated.
//! The full design is checked on the term track alone.
//!
//! A [`Recipe`] says how a design shrinks, by the first of these that fits it:
//! * `parameters`: written over the manifest's (a design that has parameters);
//! * `replace`: `[old, new]` text edits of `design.v`, each `old` matching exactly once (a design
//!   whose sizes are literals in its generate loops);
//! * `drop_lines_containing`: every line of `design.v` that contains one of the strings is
//!   removed (a generated flat design that lists its placements: it keeps the first two of each
//!   repeated module by dropping the others and every line that wires them);
//! * `manifest`: the `design-*.json` that becomes `design.json` (a directory with several
//!   manifests that share one `design.v`).
//!
//! The law that the copy keeps the structure is `fabric-engine`'s `minimal_law`
//! (`tests/support/corpus/minimal_law.rs`): every repeated module placed at least twice.
use super::root;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::OnceLock,
};

/// How a design shrinks to its minimal copy.
#[derive(Clone, Debug, Default)]
pub struct Recipe {
    pub parameters: BTreeMap<String, Value>,
    pub replace: Vec<(String, String)>,
    pub drop_lines_containing: Vec<String>,
    pub manifest: Option<String>,
}

impl Recipe {
    pub fn from_json(value: &Value) -> Recipe {
        Recipe {
            parameters: value["parameters"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            replace: value["replace"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|edit| {
                    (
                        edit[0]
                            .as_str()
                            .expect("an edit names the old text")
                            .to_owned(),
                        edit[1]
                            .as_str()
                            .expect("an edit names the new text")
                            .to_owned(),
                    )
                })
                .collect(),
            drop_lines_containing: value["drop_lines_containing"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|s| s.as_str().expect("a string").to_owned())
                .collect(),
            manifest: value["manifest"].as_str().map(str::to_owned),
        }
    }
}

fn file() -> &'static Value {
    static FILE: OnceLock<Value> = OnceLock::new();
    FILE.get_or_init(|| {
        let text =
            std::fs::read_to_string(root().join("tests/verilog/oracles/corpus-minimal.json"))
                .expect("tests/verilog/oracles/corpus-minimal.json is readable");
        serde_json::from_str(&text).expect("corpus-minimal.json parses")
    })
}

/// The recipes of the corpus designs, by corpus path (`examples/designs/<name>/design.v`).
fn variants() -> BTreeMap<String, Recipe> {
    file()["variants"]
        .as_object()
        .expect("corpus-minimal.json has a variants object")
        .iter()
        .map(|(k, v)| (k.clone(), Recipe::from_json(v)))
        .collect()
}

/// Whether the design repeats and so runs its flat comparisons on a minimal copy.
pub fn is_reduced(design: &str) -> bool {
    file()["variants"].get(design).is_some()
}

/// The corpus designs that have a minimal copy.
pub fn reduced_designs() -> Vec<String> {
    variants().into_keys().collect()
}

/// The recipe of a corpus design.
pub fn of(design: &str) -> Option<Recipe> {
    file()["variants"].get(design).map(Recipe::from_json)
}

/// The recipe of an external design (the esp32_cube copies under `F1_EXTERNAL_ROOT`), by key.
pub fn external_recipe(key: &str) -> Option<Recipe> {
    file()["external"].get(key).map(Recipe::from_json)
}

/// The directory that holds the external copies (`F1_EXTERNAL_ROOT`, default `/tmp/f1-x`).
pub fn external_root() -> PathBuf {
    PathBuf::from(std::env::var("F1_EXTERNAL_ROOT").unwrap_or_else(|_| "/tmp/f1-x".to_owned()))
}

/// Own the input for the whole comparison. A reduced input owns its temporary directory,
/// while an original design needs no cleanup. Share a reference with scoped workers.
pub struct Staged {
    pub design: PathBuf,
    _base: Option<tempfile::TempDir>,
}

impl std::ops::Deref for Staged {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.design
    }
}

fn copy_input_dir(source: &Path, destination: &Path) {
    std::fs::create_dir_all(destination).unwrap();
    for entry in std::fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        let target = destination.join(entry.file_name());
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            copy_input_dir(&entry.path(), &target);
        } else if kind.is_file() {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// The minimal copy of the design in `original` (a directory with its `design.v` and manifest)
/// under `recipe`: the directory is copied three levels below a temporary directory that links the
/// repository's `libraries` and `specifications`, so a manifest's `../../../` paths resolve as they
/// do in `examples/designs/<name>`; then the recipe is applied.
pub fn stage(original: &Path, recipe: &Recipe) -> Staged {
    let base = tempfile::tempdir().expect("a staging directory");
    for linked in ["libraries", "specifications"] {
        std::os::unix::fs::symlink(root().join(linked), base.path().join(linked)).unwrap();
    }
    let dir = base.path().join("a/b/design");
    std::fs::create_dir_all(&dir).unwrap();
    for entry in std::fs::read_dir(original).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_file() {
            std::fs::copy(entry.path(), dir.join(entry.file_name())).unwrap();
        }
    }
    if let Some(manifest) = &recipe.manifest {
        std::fs::copy(dir.join(manifest), dir.join("design.json"))
            .unwrap_or_else(|e| panic!("manifest {manifest}: {e}"));
    }
    // A mutation of design.v still needs local subdirectories named by the manifest.
    // Repository-level libraries are already available at the same relative paths.
    let manifest: Value =
        serde_json::from_slice(&std::fs::read(dir.join("design.json")).unwrap()).unwrap();
    let mut roots = std::collections::BTreeSet::new();
    for slot in [
        "sources",
        "specifications",
        "constraints",
        "include_dirs",
        "library_dirs",
        "vendor_pin_tables",
    ] {
        for entry in manifest[slot].as_array().into_iter().flatten() {
            let Some(name) = entry.as_str().or_else(|| entry["path"].as_str()) else {
                continue;
            };
            let first = Path::new(name)
                .components()
                .find(|p| *p != std::path::Component::CurDir);
            if let Some(std::path::Component::Normal(local)) = first {
                if original.join(local).is_dir() {
                    roots.insert(local.to_owned());
                }
            }
        }
    }
    for local in roots {
        copy_input_dir(&original.join(&local), &dir.join(local));
    }
    let path = dir.join("design.v");
    if !recipe.replace.is_empty() || !recipe.drop_lines_containing.is_empty() {
        let mut text = std::fs::read_to_string(&path).unwrap();
        for (old, new) in &recipe.replace {
            assert_eq!(
                text.matches(old.as_str()).count(),
                1,
                "{}: the edit {old:?} must match exactly once",
                original.display()
            );
            text = text.replacen(old.as_str(), new, 1);
        }
        if !recipe.drop_lines_containing.is_empty() {
            let before = text.lines().count();
            text = text
                .lines()
                .filter(|line| {
                    !recipe
                        .drop_lines_containing
                        .iter()
                        .any(|s| line.contains(s.as_str()))
                })
                .map(|line| format!("{line}\n"))
                .collect();
            assert!(
                text.lines().count() < before,
                "{}: drop_lines_containing matched no line",
                original.display()
            );
        }
        std::fs::write(&path, text).unwrap();
    }
    if !recipe.parameters.is_empty() {
        let manifest = dir.join("design.json");
        let mut document: Value =
            serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
        let slot = document
            .as_object_mut()
            .unwrap()
            .entry("parameters")
            .or_insert_with(|| Value::Object(Default::default()))
            .as_object_mut()
            .unwrap();
        for (name, value) in &recipe.parameters {
            slot.insert(name.clone(), value.clone());
        }
        std::fs::write(&manifest, document.to_string()).unwrap();
    }
    Staged {
        design: path,
        _base: Some(base),
    }
}

/// The minimal copy of an external design (a directory under [`external_root`]) by its key in
/// `corpus-minimal.json`'s `external` object.
pub fn external(key: &str) -> Staged {
    let recipe = external_recipe(key).unwrap_or_else(|| panic!("no external recipe {key}"));
    let dir = external_root().join(
        file()["external"][key]["dir"]
            .as_str()
            .expect("an external recipe names its dir"),
    );
    stage(&dir, &recipe)
}

/// Stage a reduced design once per comparison. Independent sweeps have independent lifetimes.
pub fn design_path(design: &str) -> Staged {
    let original = root().join(design);
    match of(design) {
        Some(recipe) => stage(
            original.parent().expect("a design file has a directory"),
            &recipe,
        ),
        None => Staged {
            design: original,
            _base: None,
        },
    }
}
