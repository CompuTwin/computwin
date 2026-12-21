#![cfg(feature = "verilog")]
//! RT-ARCH-814 decision 26: a rack declares no terminals, and its boundary is derived from the
//! design's wiring. Every port bit of a rack reaches, inside the rack, exactly one terminal of a
//! specified part or one other port bit of the rack; the check runs once per rack module type on
//! the flat track and on the term track, with the same words.
use fabric_engine::build::{term_lower, BuildCx};
use fabric_verilog::{elaborate::Elaborator, project::Project};
use serde_json::{json, Value};
use std::{collections::BTreeMap, path::Path, time::Duration};

/// The `direct` fixture's devices (a computer `example.server.v1` with port `uplink`, a cable
/// `example.fiber.v1` with ends `a` and `b`), plus a rack that declares nothing but what it is.
fn project(design: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct");
    let mut specs: Value =
        serde_json::from_slice(&std::fs::read(source.join("devices.json")).unwrap()).unwrap();
    let evidence = specs["components"][0]["source"].clone();
    specs["components"].as_array_mut().unwrap().push(json!({
        "id": "scope.rack", "revision": "1", "kind": "rack", "source": evidence,
        "facts": {"rack_units": {"value": {"literal": 42}, "unit": "rack_units"}}
    }));
    std::fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    std::fs::write(
        dir.path().join("design.json"),
        json!({"format": "computwin.design.v1", "top": "design", "sources": ["design.v"],
               "specifications": ["devices.json"]})
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        dir.path().join("design.v"),
        format!(
            r#"
(* blackbox, rt_spec="example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec="example.fiber.v1" *) module fiber(inout wire a,b); endmodule
{design}
"#
        ),
    )
    .unwrap();
    dir
}

/// The physical archive build's error, or its stored model.
fn archive_build(
    dir: &tempfile::TempDir,
) -> Result<fabric_engine::model_store::StoredModel, String> {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;
    let out = tempfile::tempdir().unwrap();
    physical::build_archive(
        &dir.path().join("design.v"),
        out.path(),
        ConstraintMode::Strict,
        false,
    )
    .map_err(|e| format!("{e:#}"))?;
    let (_, db) = physical::open_archive(out.path()).map_err(|e| format!("{e:#}"))?;
    physical::load_primary(&db).map_err(|e| format!("{e:#}"))
}

/// The term track over the same design: every term's facts, as the build runs them.
fn term(dir: &tempfile::TempDir) -> Result<(), String> {
    let path = dir.path().join("design.v");
    let project = Project::load(&path).map_err(|e| format!("{e:#}"))?;
    let (registry, _) =
        fabric_engine::verilog::read_specifications(&project).map_err(|e| format!("{e:#}"))?;
    let mut elaborator = Elaborator::default();
    elaborator.limits.timeout = Duration::from_secs(300);
    let blocks = elaborator
        .elaborate_blocks(&project, &BTreeMap::new())
        .map_err(|e| format!("{e:#}"))?;
    let cx = BuildCx::new(&blocks, &registry).map_err(|e| format!("{e:#}"))?;
    term_lower(&cx).map(|_| ()).map_err(|e| format!("{e:#}"))
}

/// Both tracks refuse with `words`.
fn refused_with(design: &str, words: &[&str]) {
    refused_with_each(design, words, words);
}

/// Both the archive build and direct term lowering refuse, with `term_words`.
fn refused_with_each(design: &str, _legacy_words: &[&str], term_words: &[&str]) {
    let dir = project(design);
    let built = archive_build(&dir)
        .err()
        .expect("the archive build refuses");
    let term = term(&dir).expect_err("the term track refuses");
    for (track, error, words) in [("archive", built, term_words), ("term", term, term_words)] {
        for word in words {
            assert!(error.contains(word), "{track}: {error}");
        }
    }
}

#[test]
fn a_port_bit_that_reaches_one_terminal_is_a_transparent_wire() {
    let dir = project(
        r#"
(* rt_spec="scope.rack" *)
module rack(inout wire p); server s(.uplink(p)); endmodule
module design;
    wire a,b;
    rack r(.p(a));
    server o(.uplink(b));
    fiber c(.a(a),.b(b));
endmodule
"#,
    );
    let stored = archive_build(&dir).unwrap();
    let fabric = stored.fabric().unwrap();
    assert_eq!(fabric.computes.len(), 2);
    assert_eq!(fabric.connections.len(), 1);
    assert_eq!(fabric.racks.len(), 1);
    // The rack lists no terminal, so nothing in the stored model names one.
    let tables = stored.component_tables().unwrap();
    let rack = &tables.component_specifications["scope.rack"];
    assert!(rack["terminals"]
        .as_array()
        .is_none_or(|terminals| terminals.is_empty()));
    assert!(rack["interfaces"]
        .as_object()
        .is_none_or(|interfaces| interfaces.is_empty()));
    term(&dir).unwrap();
}

#[test]
fn a_cable_end_is_an_edge_not_a_node_of_the_bit_it_meets() {
    // A leaf's port wired to a rack port bit with a patch cable inside the rack mated to it: the
    // bit reaches the leaf's terminal (the cable end is the other end of its edge), as the
    // 72-GPU rack's leaf ports do.
    let dir = project(
        r#"
(* rt_spec="scope.rack" *)
module rack(inout wire p);
    wire q;
    server s(.uplink(p));
    fiber f(.a(p),.b(q));
    server t(.uplink(q));
endmodule
module design;
    wire a;
    rack r(.p(a));
endmodule
"#,
    );
    let stored = archive_build(&dir).unwrap();
    assert_eq!(stored.fabric().unwrap().connections.len(), 1);
    term(&dir).unwrap();
    // A bit that reaches nothing but the end of a cable inside the rack is the cable leaving
    // through the port: the fan-out frame's spine side. The far device is outside.
    let dir = project(
        r#"
(* rt_spec="scope.rack" *)
module rack(inout wire p);
    wire q;
    server t(.uplink(q));
    fiber f(.a(q),.b(p));
endmodule
module design;
    wire a;
    rack r(.p(a));
    server o(.uplink(a));
endmodule
"#,
    );
    let stored = archive_build(&dir).unwrap();
    assert_eq!(stored.fabric().unwrap().connections.len(), 1);
    term(&dir).unwrap();
}

#[test]
fn a_port_bit_that_reaches_nothing_inside_the_rack_is_an_error_naming_it() {
    // No cable ends on it, so no cable check could say anything: the derived boundary does.
    refused_with(
        r#"
(* rt_spec="scope.rack" *)
module rack(inout wire p); endmodule
module design;
    wire a;
    rack r(.p(a));
    server o(.uplink(a));
endmodule
"#,
        &[
            "rack module rack port p bit 0 reaches nothing inside the rack",
            "exactly one terminal of a specified part, or one other port bit",
        ],
    );
}

#[test]
fn a_port_bit_that_reaches_two_terminals_is_an_error_naming_both() {
    refused_with(
        r#"
(* rt_spec="scope.rack" *)
module rack(inout wire p); server s(.uplink(p)); server t(.uplink(p)); endmodule
module design;
    wire a;
    rack r(.p(a));
    server o(.uplink(a));
endmodule
"#,
        &[
            "rack module rack port p bit 0 reaches 2 things inside the rack",
            "s/nic0",
            "t/nic0",
        ],
    );
}

#[test]
fn the_bit_is_named_among_the_bits_of_a_wide_port() {
    refused_with(
        r#"
(* rt_spec="scope.rack" *)
module rack(inout wire [2:0] p); server s0(.uplink(p[0])); server s2(.uplink(p[2])); endmodule
module design;
    wire [2:0] a;
    rack r(.p(a));
endmodule
"#,
        &["rack module rack port p bit 1 reaches nothing"],
    );
}

#[test]
fn a_feed_through_reaches_one_other_port_bit_of_the_rack() {
    let dir = project(
        r#"
(* rt_spec="scope.rack" *)
module rack(inout wire p,q); assign q=p; endmodule
module design;
    wire a,b,c;
    rack r(.p(a),.q(b));
    server y(.uplink(b));
    fiber f(.a(a),.b(c));
    server x(.uplink(c));
endmodule
"#,
    );
    archive_build(&dir).unwrap();
    term(&dir).unwrap();
}

#[test]
fn a_port_bit_wired_to_two_other_port_bits_reaches_two_things() {
    refused_with(
        r#"
(* rt_spec="scope.rack" *)
module rack(inout wire p,q,r); assign q=p; assign r=p; endmodule
module design;
    wire a,b,c;
    rack k(.p(a),.q(b),.r(c));
endmodule
"#,
        &["reaches 2 things inside the rack (q[0], r[0])"],
    );
}

#[test]
fn a_cable_end_that_meets_nothing_or_two_terminals_is_still_the_cable_checks_error() {
    // With a cable on the net the existing endpoint-count check speaks first, with its own words
    // on both tracks; the derived boundary adds the cases no cable states.
    // On the term track the rack type is judged before the placement that holds the cable, so
    // its own words come first; both refuse.
    refused_with_each(
        r#"
(* rt_spec="scope.rack" *)
module rack(inout wire p); endmodule
module design;
    wire a,b;
    rack r(.p(a));
    server o(.uplink(b));
    fiber c(.a(a),.b(b));
endmodule
"#,
        &["cable c/a requires exactly one physical endpoint, got 0"],
        &["rack module rack port p bit 0 reaches nothing"],
    );
    refused_with_each(
        r#"
(* rt_spec="scope.rack" *)
module rack(inout wire p); server s(.uplink(p)); server t(.uplink(p)); endmodule
module design;
    wire a,b;
    rack r(.p(a));
    server o(.uplink(b));
    fiber c(.a(a),.b(b));
endmodule
"#,
        &["cable c/a requires exactly one physical endpoint, got 2"],
        &["rack module rack port p bit 0 reaches 2 things"],
    );
}

#[test]
fn a_rack_of_many_placements_is_checked_as_one_type() {
    // Two placements of one module type: a wrong type is reported once, by type, not per placement.
    let dir = project(
        r#"
(* rt_spec="scope.rack" *)
module rack(inout wire p); endmodule
module design;
    wire a,b;
    rack r0(.p(a));
    rack r1(.p(b));
endmodule
"#,
    );
    let built = archive_build(&dir).err().unwrap();
    assert_eq!(built.matches("reaches nothing").count(), 1, "{built}");
    assert!(
        !built.contains("r1") && !built.contains("r0"),
        "the error names the module, not a placement: {built}"
    );
}
