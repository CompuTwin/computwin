#![cfg(feature = "verilog")]
//! RT-ARCH-188 (review 2026-10-19): panel composition boundary controls.
//!
//! Panel path composition only consumes connections incident on an authored
//! panel-continuity endpoint. These controls pin what happens at the two
//! boundaries that partition leaves uncovered:
//!
//! * a binary connection that shares a *device* port with a panel path
//!   (the port branches, but the branch never touches a panel face);
//! * a cable-assembly leg that lands directly on a panel port.

use std::path::Path;

fn panels_project(edit: impl FnOnce(String) -> String) -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/panels");
    for file in ["design.v", "design.json", "devices.json"] {
        std::fs::copy(source.join(file), directory.path().join(file)).unwrap();
    }
    let hdl = directory.path().join("design.v");
    let text = std::fs::read_to_string(&hdl).unwrap();
    std::fs::write(&hdl, edit(text)).unwrap();
    directory
}

fn replace_once(source: &str, from: &str, to: &str) -> String {
    assert_eq!(
        source.matches(from).count(),
        1,
        "fixture edit must be exact"
    );
    source.replacen(from, to, 1)
}

fn compile_error(directory: &tempfile::TempDir) -> String {
    match crate::phys::build(&directory.path().join("design.v")) {
        Ok(compiled) => panic!(
            "design must be rejected; compiled connections: {:#?}",
            compiled
                .fabric
                .connections
                .iter()
                .map(|c| (&c.src_path, &c.dst_path, &c.segment_cable_ids))
                .collect::<Vec<_>>()
        ),
        Err(error) => format!("{error:#}"),
    }
}

/// A second binary cable on `left_ports[0]` shares a device port with the
/// panel path but never touches a panel face, so it is outside panel
/// composition. It must still be rejected, precisely, as a branch.
#[test]
fn device_port_branch_next_to_panel_path_is_rejected() {
    let directory = panels_project(|text| {
        replace_once(
            &text,
            "panel_plain panel_b(.front(bf),.back(bb));",
            "panel_plain panel_b(.front(bf),.back(bb));\n\
             wire spare_port;\n\
             server spare(.uplink(spare_port));\n\
             fiber branch(.a(left_ports[0]),.b(spare_port));",
        )
    });
    let error = compile_error(&directory);
    assert!(
        error.contains("cable rack/branch/a requires exactly one physical endpoint, got 2"),
        "{error}"
    );
}

/// A second binary cable on panel face `af[0]` branches inside the panel path.
#[test]
fn panel_face_branch_is_rejected() {
    let directory = panels_project(|text| {
        replace_once(
            &text,
            "panel_plain panel_b(.front(bf),.back(bb));",
            "panel_plain panel_b(.front(bf),.back(bb));\n\
             wire spare_port;\n\
             server spare(.uplink(spare_port));\n\
             fiber branch(.a(af[0]),.b(spare_port));",
        )
    });
    let error = compile_error(&directory);
    assert!(
        error.contains("cable rack/branch/a requires exactly one physical endpoint, got 2"),
        "{error}"
    );
}

fn designer_project(design: &str) -> tempfile::TempDir {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let copy = tempfile::tempdir().unwrap();
    for name in [
        "examples/designs/designer-shuffle/design.v",
        "examples/designs/designer-shuffle/design.json",
        "examples/designs/designer-shuffle/generation.lock.json",
        "examples/designs/designer-shuffle/mapping.json",
        "examples/designs/designer-shuffle/mapping.py",
        "scripts/generate_shuffle_parts.py",
        "libraries/devices/designer_shuffle_parts.v",
        "libraries/devices/designer_shuffle_support.v",
        "specifications/configured/designer-shuffle-parts.json",
        "specifications/configured/designer-shuffle-support.json",
    ] {
        let target = copy.path().join(name);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::copy(root.join(name), target).unwrap();
    }
    std::fs::write(
        copy.path()
            .join("examples/designs/designer-shuffle/design.v"),
        design,
    )
    .unwrap();
    copy
}

const LEG_ON_PANEL: &str = r#"
(* rt_spec="configured.designer-shuffle-rack.v1" *)
module shuffle_rack;
  wire [2:0] af, ab, edge_ports, edge_uplinks;
  wire [3:0] face, host, fabric_ports;
  wire leaf_uplink;
  designer_shuffle_panel panel_a(.front(af), .back(ab));
  designer_shuffle_backbone fabric(.ports(fabric_ports));
  designer_shuffle_leaf leaf(.f0(face), .uplink(leaf_uplink));
  designer_shuffle_harness harness(.a(face), .b({host[3], af}));
  designer_shuffle_server server(.uplink(host[3]));
  genvar i;
  generate for (i=0; i<3; i=i+1) begin: pairs
    designer_shuffle_edge edge_switch(.panel(edge_ports[i]), .backbone(edge_uplinks[i]));
    designer_shuffle_patch patch(.a(ab[i]), .b(edge_ports[i]));
    designer_shuffle_patch uplink(.a(edge_uplinks[i]), .b(fabric_ports[i]));
  end endgenerate
  designer_shuffle_patch leaf_patch(.a(leaf_uplink), .b(fabric_ports[3]));
endmodule

module design;
  shuffle_rack rack();
endmodule
"#;

/// A harness leg (b0..b2) lands directly on panel front ports. Until RT-ARCH-105
/// schema 2 this was an unsupported composed path; it is now a multi-segment
/// leg (coordinator-delegated decision 2026-10-19): the leg hands over at the
/// panel face and composes through the panel and its patch, never failing with
/// the generic "lacks authored cable identity". The full oracle, persistence
/// and mutation controls live in `verilog_panel_harness.rs`.
#[test]
fn assembly_leg_on_panel_port_composes_through_the_panel() {
    let project = designer_project(LEG_ON_PANEL);
    let model = crate::phys::build(
        &project
            .path()
            .join("examples/designs/designer-shuffle/design.v"),
    )
    .unwrap_or_else(|error| panic!("{error:#}"));
    let leg = model
        .fabric
        .connections
        .iter()
        .find(|c| c.src_path == "rack/leaf/l0")
        .expect("leaf lane 0 leg");
    assert_eq!(leg.dst_path, "rack/pairs[2]/edge_switch/panel");
    assert_eq!(
        leg.segment_cable_ids,
        ["rack/harness", "rack/pairs[2]/patch"]
    );
}
