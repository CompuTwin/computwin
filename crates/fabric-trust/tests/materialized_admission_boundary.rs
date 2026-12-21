//! RT-ARCH-361 source boundary: production code admits a materialized view
//! only through a `Validated` FabricDef root and `validate_materialized_view`,
//! which re-proves cable assemblies against the root's bound checked catalog.
//! The bare comparators (`validate_materialized`, `_with_policy`,
//! `_with_catalog`, `_diagnostic_projection`) mint nothing and skip that
//! proof, so production
//! may call them only from the justified non-admission uses below.
//!
//! The scanner reads `crates/*/src`, drops everything from a file's first
//! `#[cfg(test)]` on and every `//` comment, and ignores method calls (a
//! leading `.`) and the comparators' own definitions.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

const COMPARATORS: &[&str] = &[
    "validate_materialized_diagnostic_projection",
    "validate_materialized_with_catalog",
    "validate_materialized_with_policy",
    "validate_materialized",
];

/// `(crate-relative path, enclosing fn, comparator, count, justification)`.
const ALLOWLIST: &[(&str, &str, &str, usize, &str)] = &[
    (
        "fabric-trust/src/lib.rs",
        "validate_materialized_view_with_policy",
        "validate_materialized_with_catalog",
        1,
        "the admission itself: compares records through the bound catalog after re-proving assemblies with it",
    ),
    (
        "fabric-trust/src/materialized.rs",
        "validate_materialized",
        "validate_materialized_with_policy",
        1,
        "comparator delegating to its default-policy form; not an admission",
    ),
    (
        "fabric-trust/src/materialized.rs",
        "validate_materialized_with_policy",
        "validate_materialized_with_catalog",
        1,
        "comparator delegating with the built-in catalog; not an admission",
    ),
];

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

fn identifier_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// `(enclosing fn, comparator)` for every production call in `source`.
fn scan(source: &str) -> Vec<(String, &'static str)> {
    let production = source.split("#[cfg(test)]").next().unwrap_or("");
    let mut enclosing = String::from("<module>");
    let mut found = Vec::new();
    for line in production.lines() {
        let code = line.split("//").next().unwrap_or("");
        if let Some(at) = code.find("fn ") {
            let name: String = code[at + 3..]
                .chars()
                .take_while(|c| identifier_char(*c))
                .collect();
            if !name.is_empty() && (at == 0 || !identifier_char(code[..at].chars().last().unwrap()))
            {
                enclosing = name;
                continue; // A definition line names, never calls, the comparator.
            }
        }
        let mut rest = code;
        while let Some(start) = rest.find("validate_materialized") {
            let before = rest[..start].chars().last();
            let tail = &rest[start..];
            let name: String = tail.chars().take_while(|c| identifier_char(*c)).collect();
            let after = tail[name.len()..].trim_start();
            let comparator = COMPARATORS.iter().find(|c| **c == name);
            if let Some(comparator) = comparator {
                let qualified_or_bare = before.is_none_or(|c| !identifier_char(c) && c != '.');
                if qualified_or_bare && after.starts_with('(') {
                    found.push((enclosing.clone(), *comparator));
                }
            }
            rest = &tail[name.len().max(1)..];
        }
    }
    found
}

#[test]
fn bare_materialized_comparators_are_called_only_from_allowlisted_non_admission_sites() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut observed = BTreeMap::<(String, String, &str), usize>::new();
    let mut entries: Vec<_> = fs::read_dir(crates)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();
    for crate_dir in entries.into_iter().filter(|p| p.join("src").is_dir()) {
        let mut files = Vec::new();
        collect(&crate_dir.join("src"), &mut files);
        for file in files {
            let relative = file
                .strip_prefix(crates)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            for (function, comparator) in scan(&fs::read_to_string(&file).unwrap()) {
                *observed
                    .entry((relative.clone(), function, comparator))
                    .or_default() += 1;
            }
        }
    }
    let expected: BTreeMap<(String, String, &str), usize> = ALLOWLIST
        .iter()
        .map(|&(path, function, comparator, count, reason)| {
            assert!(
                !reason.is_empty(),
                "{path}::{function} needs a justification"
            );
            ((path.to_owned(), function.to_owned(), comparator), count)
        })
        .collect();
    assert_eq!(
        observed, expected,
        "production bare-comparator calls differ from the RT-ARCH-361 allowlist; \
         admit through validate_materialized_view with a Validated root instead"
    );
}

#[test]
fn scanner_reports_a_production_admission_through_a_bare_comparator() {
    let source = "pub fn admit(f: &FabricDef, v: &MaterializedView) {\n\
                  let _ = fabric_trust::validate_materialized(f, v);\n\
                  let _ = index.validate_materialized(v); // method, ignored\n\
                  }\n#[cfg(test)]\nmod tests { fn t() { validate_materialized(f, v); } }\n";
    assert_eq!(
        scan(source),
        vec![("admit".to_owned(), "validate_materialized")]
    );
}

/// Only the catalog-requiring root in `lib.rs` may call `check_fabricdef_root`
/// or `check_fabricdef_obligations`. The retired flat `system_model.rs` decoder
/// is gone.
#[test]
fn root_obligations_are_only_called_from_lib_root_admission() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    assert!(
        !src.join("system_model.rs").exists(),
        "retired flat system_model.rs decoder must remain deleted"
    );
    let production = |file: &str| {
        let source = fs::read_to_string(src.join(file)).unwrap();
        source
            .split("#[cfg(test)]")
            .next()
            .unwrap()
            .lines()
            .map(|line| line.split("//").next().unwrap_or(""))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let mut callers = Vec::new();
    let mut files = Vec::new();
    collect(&src, &mut files);
    for file in files {
        let relative = file
            .strip_prefix(&src)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let code = production(&relative);
        let calls = code.matches("check_fabricdef_root(").count()
            - code.matches("fn check_fabricdef_root(").count()
            + code.matches("check_fabricdef_obligations(").count()
            - code.matches("fn check_fabricdef_obligations(").count();
        if calls > 0 {
            callers.push((relative, calls));
        }
    }
    callers.sort();
    assert_eq!(
        callers,
        [("lib.rs".to_owned(), 2)],
        "only the catalog-requiring root in lib.rs may run root obligations"
    );
}
