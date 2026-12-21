//! The same stock board both independently placed and enclosed in a rack.
#[derive(Clone, Copy)]
pub enum BoardScope {
    Shared,
    Variant,
    NoConstraints,
}

pub fn stage_board_ownership(outside: &str, scope: BoardScope) -> tempfile::TempDir {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let stock = root.join("examples/designs/board-pads");
    let fixture = tempfile::tempdir().unwrap();
    let dir = fixture.path();
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(stock.join("design.json")).unwrap()).unwrap();
    for (file, original, field) in [
        ("fabric.v", "libraries/devices/fabric.v", "sources"),
        (
            "illustrative.json",
            "specifications/illustrative.json",
            "specifications",
        ),
    ] {
        std::fs::copy(root.join(original), dir.join(file)).unwrap();
        manifest[field].as_array_mut().unwrap().push(file.into());
    }
    let mut source = std::fs::read_to_string(stock.join("design.v")).unwrap();
    if matches!(scope, BoardScope::NoConstraints) {
        manifest["constraints"] = serde_json::json!([]);
        source = source.replace(
            "  // nets",
            "  bp_copper connected_pads(.a(U1__p3),.b(U1__p4));\n  // nets",
        );
    }
    std::fs::write(dir.join("design.json"), manifest.to_string()).unwrap();
    std::fs::write(
        dir.join("design.v"),
        source.replace(
            "  bp_board board();",
            &format!(
                "  bp_board {outside}();\n  carrier enclosed();\n\
             wire a, b;\n\
             rt_server a_host(.uplink(a));\n\
             rt_server b_host(.uplink(b));\n\
             rt_fiber #(.LENGTH_MM(1000)) lead(.a(a), .b(b));"
            ),
        ) + "\n(* rt_spec=\"test.carrier.v1\" *)\nmodule carrier;\n\
               bp_board board();\n\
               bp_fp_mountinghole_2_2mm_m2 H2();\nendmodule\n",
    )
    .unwrap();
    let mut specs: serde_json::Value =
        serde_json::from_slice(&std::fs::read(stock.join("specifications.json")).unwrap()).unwrap();
    specs["components"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "id": "test.carrier.v1", "kind": "rack", "revision": "1",
            "source": {"title": "Test enclosure", "reference": "Authored for this fixture", "revision": "1"},
            "terminals": [], "interfaces": {}, "modes": [],
            "facts": {"rack_units": {"value": {"literal": 42}, "unit": "rack_units"}}
        }));
    std::fs::write(dir.join("specifications.json"), specs.to_string()).unwrap();
    // These intentional open pads apply to both boards. Name both paths here
    // so the fixture still exercises its independent root-scope placements.
    let mut constraints = String::new();
    for owner in [outside, "enclosed/board"] {
        constraints.push_str(&format!(
            "set_property RT_NO_CONNECT true [concat [get_pins {{{owner}/U1/p3}}] [get_pins {{{owner}/U1/p4}}]]\n"
        ));
    }
    if matches!(scope, BoardScope::Variant) {
        constraints.push_str(&format!(
            "set_property RT_PLACEMENT {{8.25 7.4 90 top}} [get_cells {outside}/U1]\n\
             set_property RT_PLACEMENT {{8.25 7.4 0 top}} [get_cells enclosed/board/U1]\n"
        ));
    }
    std::fs::write(dir.join("constraints.tcl"), constraints).unwrap();
    fixture
}
