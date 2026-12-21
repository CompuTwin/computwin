#![cfg(feature = "verilog")]
//! RT-ARCH-799 (design choice 6): a reference designator is the Tcl property
//! `RT_REFERENCE_DESIGNATOR` on a part instance. It is carried in the persisted constraint
//! obligations and is unique within the board that owns the part. Each test states the rule it
//! pins. The fixtures are illustrative parts, not vendor facts.
use fabric_verilog::constraints::{ConstraintProperty, ConstraintValue};
use serde_json::{json, Value};
use std::fs;

fn source() -> Value {
    json!({"title": "Illustrative designator fixture", "reference": "fixture", "revision": "1"})
}

fn part(id: &str, kind: &str) -> Value {
    json!({"id": id, "revision": "1", "kind": kind, "source": source(),
           "interfaces": {}, "terminals": [], "modes": [], "facts": {}})
}

fn specs() -> Vec<Value> {
    vec![
        part("fx.board.v1", "board"),
        part("fx.pkg.v1", "cpu_package"),
        part("fx.die.v1", "die"),
        part("fx.cap.v1", "component"),
    ]
}

const HDL: &str = r#"
(* blackbox, rt_spec = "fx.die.v1" *) module die; endmodule
(* blackbox, rt_spec = "fx.cap.v1" *) module cap; endmodule
(* rt_spec = "fx.pkg.v1" *) module pkg; die d(); endmodule
module plain; endmodule
(* rt_spec = "fx.board.v1" *)
module board;
    pkg p();
    cap c1();
    cap c2();
endmodule
module design;
    board b1();
    board b2();
    cap loose1();
    cap loose2();
    plain wrapper();
endmodule
"#;

#[derive(Debug)]
struct DesignatorModel {
    archive: tempfile::TempDir,
    constraints: fabric_verilog::constraints::ConstraintSet,
}

fn compile(tcl: &str) -> anyhow::Result<DesignatorModel> {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;

    let dir = tempfile::tempdir().unwrap();
    let specs = json!({"format": "computwin.specifications.v1", "components": specs()});
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    fs::write(dir.path().join("design.v"), HDL).unwrap();
    fs::write(dir.path().join("constraints.tcl"), tcl).unwrap();
    fs::write(
        dir.path().join("design.json"),
        json!({"format": "computwin.design.v1", "top": "design", "sources": ["design.v"],
               "include_dirs": [], "library_dirs": [], "defines": {},
               "specifications": ["devices.json"], "constraints": ["constraints.tcl"],
               "parameters": {}, "parameter_domains": {}, "objectives": []})
        .to_string(),
    )
    .unwrap();
    let archive = tempfile::tempdir()?;
    physical::build_archive(
        &dir.path().join("design.v"),
        archive.path(),
        ConstraintMode::Strict,
        false,
    )?;
    let (_, db) = physical::open_archive(archive.path())?;
    let stored = physical::load_primary(&db)?;
    let constraints = match stored.constraint_declarations()? {
        Some(c) => c,
        None => serde_json::from_value(
            stored
                .producer
                .get("constraint_evaluation")
                .expect("constraint evaluation")["root"]
                .clone(),
        )?,
    };
    Ok(DesignatorModel {
        archive,
        constraints,
    })
}

fn error_of(tcl: &str) -> String {
    match compile(tcl) {
        Ok(_) => panic!("the design must be rejected"),
        Err(error) => format!("{error:#}"),
    }
}

fn set(designator: &str, cell: &str) -> String {
    format!("set_property RT_REFERENCE_DESIGNATOR {designator} [get_cells {{{cell}}}]\n")
}

/// Accept: the property attaches to part instances of any kind, is carried into the persisted
/// constraint obligations with its target, and the same designator may stand on two boards.
#[test]
fn designators_are_carried_and_may_repeat_on_different_boards() {
    let compiled = compile(
        &[
            set("U1", "b1/p"),
            set("U2", "b1/p/d"),
            set("C1", "b1/c1"),
            set("U1", "b2/p"),
            set("C1", "b2/c1"),
            set("TP_3.a-b", "b2/c2"),
        ]
        .concat(),
    )
    .expect("designators are accepted");
    let mut carried: Vec<(String, String)> = compiled
        .constraints
        .obligations
        .iter()
        .filter(|o| o.property == ConstraintProperty::ReferenceDesignator)
        .map(|o| match &o.value {
            ConstraintValue::Text(text) => (o.target.clone(), text.clone()),
            other => panic!("designator value {other:?}"),
        })
        .collect();
    carried.sort();
    let want = |target: &str, value: &str| (target.to_owned(), value.to_owned());
    assert_eq!(
        carried,
        vec![
            want("b1/c1", "C1"),
            want("b1/p", "U1"),
            want("b1/p/d", "U2"),
            want("b2/c1", "C1"),
            want("b2/c2", "TP_3.a-b"),
            want("b2/p", "U1"),
        ]
    );
    // The obligations survive reopening from the persisted snapshot, where the as-built comparison reads them.
    let (_, db) =
        fabric_engine::model_store::physical::open_archive(compiled.archive.path()).unwrap();
    let reopened = fabric_engine::model_store::physical::load_primary(&db).unwrap();
    let persisted_set: fabric_verilog::constraints::ConstraintSet =
        match reopened.constraint_declarations().unwrap() {
            Some(set) => set,
            None => serde_json::from_value(
                reopened
                    .producer
                    .get("constraint_evaluation")
                    .expect("persisted constraint evaluation")["root"]
                    .clone(),
            )
            .unwrap(),
        };
    let persisted: Vec<(&str, &str)> = persisted_set
        .obligations
        .iter()
        .filter(|o| o.property == ConstraintProperty::ReferenceDesignator)
        .map(|o| match &o.value {
            ConstraintValue::Text(t) => (o.target.as_str(), t.as_str()),
            other => panic!("designator value {other:?}"),
        })
        .collect();
    assert_eq!(persisted.len(), 6);
    assert!(persisted.contains(&("b2/c2", "TP_3.a-b")), "{persisted:?}");
}

/// Reject: two parts of one board cannot print the same designator, whatever their depth in
/// the board; the error names the designator, both instances and the board.
#[test]
fn a_duplicate_within_one_board_names_both_instances() {
    let error = error_of(&[set("U1", "b1/p"), set("U1", "b1/c1")].concat());
    for needle in [
        "reference designator U1 is used by both",
        "b1/p",
        "b1/c1",
        "board b1",
    ] {
        assert!(error.contains(needle), "{needle}: {error}");
    }
    let nested = error_of(&[set("U1", "b2/c2"), set("U1", "b2/p/d")].concat());
    for needle in ["reference designator U1", "b2/c2", "b2/p/d", "board b2"] {
        assert!(nested.contains(needle), "{needle}: {nested}");
    }
}

/// Reject: parts with no board above them share the design itself as their scope.
#[test]
fn parts_outside_any_board_share_the_design_scope() {
    compile(&set("R1", "loose1")).expect("one is fine");
    let error = error_of(&[set("R1", "loose1"), set("R1", "loose2")].concat());
    for needle in ["reference designator R1", "loose1", "loose2", "the design"] {
        assert!(error.contains(needle), "{needle}: {error}");
    }
}

/// Reject: a designator names a part, so a cell with no specification (a plain wrapper module)
/// takes none.
#[test]
fn a_cell_that_is_not_a_part_takes_no_designator() {
    let error = error_of(&set("X1", "wrapper"));
    assert!(error.contains("not a part instance"), "{error}");
}

/// Reject: a designator is one token, because the as-built comparison matches it against names
/// in a routed netlist.
#[test]
fn a_designator_is_one_plain_token() {
    for bad in ["{U 1}", "{U\"1}", "{U/1}"] {
        let error = error_of(&set(bad, "b1/p"));
        assert!(error.contains("must be one token"), "{bad}: {error}");
    }
}
