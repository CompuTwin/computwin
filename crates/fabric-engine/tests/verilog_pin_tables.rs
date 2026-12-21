#![cfg(feature = "verilog")]
//! RT-ARCH-799 work 5: a vendor pin table (CSV) named in the manifest is compared with the
//! terminals of the specification it names, whatever part that is. A pin is a terminal's id and its
//! function is the child port it exports (none when it exports nothing), so the table is compared
//! with those and nothing else. The design is the
//! site-to-die `die-rtl` project (a package and its real RTL die) copied to a scratch directory;
//! its table is an illustrative fixture, not a vendor fact.
use serde_json::{json, Value};
use std::{fs, path::Path};

fn example() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/designs/site-to-die")
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// Compile the `die-rtl` project with `tables` as its `vendor_pin_tables` (none when empty) and
/// `edit` applied to the table text; returns the error text, or None when it compiled.
fn compile(tables: Value, table_text: &dyn Fn(&str) -> String) -> Result<(), String> {
    let dir = tempfile::tempdir().unwrap();
    copy_tree(&example(), dir.path());
    let csv = dir.path().join("vendor/st-package-pins.csv");
    let original = fs::read_to_string(&csv).unwrap();
    fs::write(&csv, table_text(&original)).unwrap();
    let manifest_path = dir.path().join("die-rtl/design.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    if !tables.as_array().unwrap().is_empty() {
        manifest["vendor_pin_tables"] = tables;
    }
    fs::write(&manifest_path, manifest.to_string()).unwrap();
    let archive = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::build_archive(
        &manifest_path,
        archive.path(),
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )
    .map(|_| ())
    .map_err(|error| {
        assert!(
            !fabric_engine::build::uncomposed::is_uncomposed(&error)
                || !format!("{error:#}").contains("vendor pin table"),
            "the pin tables are still refused: {error:#}"
        );
        format!("{error:#}")
    })
}

fn table() -> Value {
    json!([{"specification": "site-to-die.package.v1", "path": "../vendor/st-package-pins.csv"}])
}

fn same(text: &str) -> String {
    text.to_owned()
}

fn replaced(from: &'static str, to: &'static str) -> impl Fn(&str) -> String {
    move |text| {
        assert!(text.contains(from), "the fixture changed: {from}");
        text.replacen(from, to, 1)
    }
}

/// A table that agrees with the specification's terminals changes nothing, and so does none.
#[test]
fn an_agreeing_table_and_no_table_both_compile() {
    compile(table(), &same).unwrap_or_else(|error| panic!("{error}"));
    compile(json!([]), &same).unwrap_or_else(|error| panic!("{error}"));
}

/// The function of a pin is the child port it exports: a table that says otherwise fails, and the
/// failure names the pin, both functions and the file.
#[test]
fn a_function_that_disagrees_names_the_pin_and_both_functions() {
    let error = compile(table(), &replaced("B2,tx\n", "B2,txd\n")).unwrap_err();
    assert!(
        error.contains("vendor pin table ../vendor/st-package-pins.csv")
            && error.contains("site-to-die.package.v1")
            && error.contains("pin B2 function: the specification exports child port tx, the vendor table says txd"),
        "{error}"
    );
    // Only the disagreeing pin is named.
    assert!(!error.contains("pin B1"), "{error}");
}

/// A pin on one side only is a disagreement too, in either direction, and every one is named.
#[test]
fn pins_on_one_side_only_are_named() {
    let error = compile(table(), &replaced("A1,clk\n", "")).unwrap_err();
    assert!(
        error.contains("pin A1: the specification has it but the vendor table does not"),
        "{error}"
    );
    let error = compile(table(), &|text: &str| format!("{text}E1,spare\n")).unwrap_err();
    assert!(
        error.contains(
            "pin E1: the vendor table has it (function spare) but the specification does not"
        ),
        "{error}"
    );
    let error = compile(table(), &|text: &str| {
        text.replacen("A1,clk\n", "A1,clock\n", 1)
            .replacen("D1,vdd", "D1,vcc", 1)
    })
    .unwrap_err();
    assert!(
        error.contains("pin A1 function") && error.contains("pin D1 function"),
        "every disagreement is named: {error}"
    );
}

/// A table that cannot be read is an error naming the file and the line, and so is a
/// declaration that names nothing the design can compare.
#[test]
fn a_malformed_table_or_declaration_is_rejected_naming_its_source() {
    let error = compile(table(), &|_: &str| "ball,fn\nA1,clk\n".to_owned()).unwrap_err();
    assert!(
        error.contains("../vendor/st-package-pins.csv") && error.contains("header"),
        "{error}"
    );
    let error = compile(table(), &|text: &str| format!("{text}B2,tx\n")).unwrap_err();
    assert!(
        error.contains("../vendor/st-package-pins.csv:12")
            && error.contains("pin B2 is listed more than once"),
        "{error}"
    );
    let error = compile(table(), &|text: &str| format!("{text}E1\n")).unwrap_err();
    assert!(
        error.contains("../vendor/st-package-pins.csv:12") && error.contains("columns"),
        "{error}"
    );
    let error = compile(
        json!([{"specification": "site-to-die.nowhere.v1", "path": "../vendor/st-package-pins.csv"}]),
        &same,
    )
    .unwrap_err();
    assert!(error.contains("site-to-die.nowhere.v1"), "{error}");
    let error = compile(
        json!([{"specification": "site-to-die.package.v1", "path": "../vendor/missing.csv"}]),
        &same,
    )
    .unwrap_err();
    assert!(error.contains("../vendor/missing.csv"), "{error}");
    let both = json!([
        {"specification": "site-to-die.package.v1", "path": "../vendor/st-package-pins.csv"},
        {"specification": "site-to-die.package.v1", "path": "../vendor/st-package-pins.csv"}
    ]);
    let error = compile(both, &same).unwrap_err();
    assert!(error.contains("declared more than once"), "{error}");
}

/// A comment line (`#`) is allowed so a fixture can say what it is, and blank lines are skipped.
#[test]
fn comment_and_blank_lines_are_skipped() {
    compile(table(), &|text: &str| {
        format!("# illustrative fixture\n\n{text}\n")
    })
    .unwrap_or_else(|error| panic!("{error}"));
}

/// A table is not limited to a package: the die's own specification takes one too, and its pins are
/// compared the same way. The die's terminals export nothing, so each has no function; a table
/// that lists all nine with none compiles, and one that leaves a pin out or gives one a function
/// names that pin (RT-ARCH-799).
#[test]
fn a_table_for_a_part_that_is_not_a_package_is_compared_too() {
    let die =
        json!([{"specification": "site-to-die.core.v1", "path": "../vendor/st-package-pins.csv"}]);
    let rows = |_original: &str| -> String {
        let mut table = String::from("ball,function\n");
        for pin in [
            "clk", "rst_n", "rx", "tx", "tck", "tms", "tdi", "tdo", "vdd",
        ] {
            table.push_str(&format!("{pin},\n"));
        }
        table
    };
    compile(die.clone(), &rows).unwrap_or_else(|error| panic!("{error}"));
    let error = compile(die.clone(), &|text: &str| {
        rows(text).replacen("vdd,\n", "", 1)
    })
    .unwrap_err();
    assert!(
        error.contains("site-to-die.core.v1")
            && error.contains("pin vdd: the specification has it but the vendor table does not"),
        "{error}"
    );
    let error = compile(die, &|text: &str| {
        rows(text).replacen("tx,\n", "tx,txd\n", 1)
    })
    .unwrap_err();
    assert!(
        error.contains(
            "pin tx function: the specification exports no child port, the vendor table says txd"
        ),
        "{error}"
    );
}

/// The complete site-to-die project reaches the checked pin-table step on the sealed build path.
#[test]
fn site_to_die_reports_the_flat_vendor_pin_error_on_the_sealed_term_path() {
    let dir = tempfile::tempdir().unwrap();
    copy_tree(&example(), dir.path());
    let csv = dir.path().join("vendor/st-package-pins.csv");
    let original = fs::read_to_string(&csv).unwrap();
    fs::write(&csv, replaced("B2,tx\n", "B2,txd\n")(&original)).unwrap();
    let design = dir.path().join("design.json");
    let archive = tempfile::tempdir().unwrap();
    let term = fabric_engine::model_store::physical::build_archive(
        &design,
        archive.path(),
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )
    .map(|_| ())
    .unwrap_err();
    let term = format!("{term:#}");
    assert!(term.contains("pin B2 function"), "{term}");
}
