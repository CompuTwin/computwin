pub fn stage_placed_panel_latency(root: &std::path::Path) -> tempfile::TempDir {
    let fixture = root.join("tests/fixtures/verilog/single-panel-route");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    std::fs::copy(fixture.join("design.json"), path.join("design.json")).unwrap();
    let body = std::fs::read_to_string(fixture.join("design.v")).unwrap();
    let body = body
        .replace(
            "module spr_trunk(inout",
            "module spr_trunk #(parameter LENGTH_MM=5000)(inout",
        )
        .replace(
            "module design;",
            "module route #(parameter LENGTH_MM=5000);",
        )
        .replace(
            "spr_trunk trunk(",
            "spr_trunk #(.LENGTH_MM(LENGTH_MM)) trunk(",
        );
    std::fs::write(
        path.join("design.v"),
        format!("{body}\nmodule design;\n    route #(.LENGTH_MM(3000)) alpha();\n    route #(.LENGTH_MM(7000)) zeta();\nendmodule\n"),
    )
    .unwrap();
    let layout = std::fs::read_to_string(fixture.join("constraints.tcl")).unwrap();
    std::fs::write(
        path.join("constraints.tcl"),
        format!(r#"
current_block route {{
{layout}
    create_network_domain pair
    set_property RT_REACHABILITY_TERMINALS [list {{*}}[get_pins SRC/node/p] {{*}}[get_pins DST/leaf/p]] [get_domains pair]
    set_property RT_MAX_HOP_COUNT 10 [get_domains pair]
    set_property RT_MAX_LATENCY_PS 40000 [get_domains pair]
}}
"#),
    )
    .unwrap();
    let mut specs: serde_json::Value =
        serde_json::from_slice(&std::fs::read(fixture.join("devices.json")).unwrap()).unwrap();
    for part in specs["components"].as_array_mut().unwrap() {
        match part["id"].as_str().unwrap() {
            "spr.computer.v1" | "spr.switch.v1" => {
                let ps = if part["id"] == "spr.computer.v1" {
                    1500
                } else {
                    500
                };
                part["modes"][0]["optic_latency"] =
                    serde_json::json!({"value":{"literal":ps},"unit":"picoseconds"});
            }
            "spr.panel.v1" => {
                part["panel"]["internal_latency"] =
                    serde_json::json!({"value":{"literal":600},"unit":"picoseconds"});
            }
            "spr.patch.v1" | "spr.trunk.v1" => {
                part["cable"]["propagation_delay"] =
                    serde_json::json!({"value":{"literal":5000},"unit":"picoseconds_per_meter"});
                if part["id"] == "spr.trunk.v1" {
                    part["facts"]["length"]["value"] = serde_json::json!({"parameter":"LENGTH_MM"});
                }
            }
            _ => continue,
        }
        part["source"]["title"] = "Configured fixture figure".into();
    }
    std::fs::write(path.join("devices.json"), specs.to_string()).unwrap();
    dir
}

pub fn stage_panel_with_peer(root: &std::path::Path, repeat_first: bool) -> tempfile::TempDir {
    let dir = stage_placed_panel_latency(root);
    let path = dir.path();
    edit_design(path, &[
        ("module spr_switch(inout wire p);", "module spr_switch(inout wire [2:0] p);"),
        (
            "wire s, b;\n    spr_switch leaf(.p(s));",
            "wire [2:0] s; wire b, n;\n    spr_switch leaf(.p(s));\n    spr_computer peer(.p(n));\n    spr_patch extension(.a(n), .b(s[1]));",
        ),
        ("spr_patch patch(.a(b), .b(s));", "spr_patch patch(.a(b), .b(s[0]));"),
    ]);
    let rules = path.join("constraints.tcl");
    let source = std::fs::read_to_string(&rules).unwrap();
    let source = source
        .lines()
        .filter(|line| !line.contains("RT_MAX_LATENCY_PS"))
        .collect::<Vec<_>>()
        .join("\n");
    let source = source
        .replace(
            "[get_cells DST/leaf]",
            "[get_cells DST/leaf]\nset_property RT_RACK_U 7 [get_cells DST/peer]",
        )
        .replace(
            "[get_pins DST/leaf/p]",
            "[get_pins {DST/leaf/p[0]}] {*}[get_pins DST/peer/p]",
        );
    std::fs::write(&rules, source).unwrap();
    let spec = path.join("devices.json");
    let mut catalog: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&spec).unwrap()).unwrap();
    let leaf = catalog["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|part| part["id"] == "spr.switch.v1")
        .unwrap();
    let pins = leaf["terminals"].as_array_mut().unwrap();
    for i in 1..=2 {
        let mut pin = pins[0].clone();
        pin["id"] = format!("p{i}").into();
        pin["logical_index"] = serde_json::json!(i);
        pins.push(pin);
    }
    leaf["interfaces"]["p"]["binding"]["terminals"] = serde_json::json!(["p0", "p1", "p2"]);
    std::fs::write(spec, catalog.to_string()).unwrap();
    if repeat_first {
        edit_design(
            dir.path(),
            &[(
                "route #(.LENGTH_MM(3000)) alpha();",
                "route #(.LENGTH_MM(3000)) alpha();
    route #(.LENGTH_MM(3000)) alpha_copy();",
            )],
        );
    }
    dir
}

fn edit_design(path: &std::path::Path, replacements: &[(&str, &str)]) {
    let design = path.join("design.v");
    let mut hdl = std::fs::read_to_string(&design).unwrap();
    for (before, after) in replacements {
        assert!(hdl.contains(before), "{before}");
        hdl = hdl.replace(before, after);
    }
    std::fs::write(design, hdl).unwrap();
}
