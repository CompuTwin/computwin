use std::path::Path;

pub const LEG_ON_PANEL: &str = r#"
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

pub fn designer_project(design: &str) -> tempfile::TempDir {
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

pub fn declared_panel_hdl(count: usize, use_switch_ring: bool) -> String {
    let panel = if use_switch_ring {
        LEG_ON_PANEL
            .replace(
                "wire [2:0] af, ab, edge_ports, edge_uplinks;",
                "wire [2:0] af, ab, edge_ports, edge_uplinks, ring_in, ring_out;",
            )
            .replace(
                "designer_shuffle_edge edge_switch(.panel(edge_ports[i]), .backbone(edge_uplinks[i]));",
                r#"
    designer_shuffle_backbone edge_switch(.ports({ring_in[i], ring_out[i], edge_uplinks[i], edge_ports[i]}));
    designer_shuffle_patch ring(.a(ring_out[i]), .b(ring_in[(i+1)%3]));
"#,
            )
    } else {
        LEG_ON_PANEL.to_owned()
    };
    panel
        .replace(
            "designer_shuffle_patch leaf_patch(.a(leaf_uplink), .b(fabric_ports[3]));",
            r#"
  wire [3:0] fanout_ports;
  wire second_io, third_io;
  designer_shuffle_backbone fanout(.ports(fanout_ports));
  designer_shuffle_server second(.uplink(second_io));
  designer_shuffle_server third(.uplink(third_io));
  designer_shuffle_patch leaf_patch(.a(leaf_uplink), .b(fanout_ports[0]));
  designer_shuffle_patch to_fanout(.a(fabric_ports[3]), .b(fanout_ports[1]));
  designer_shuffle_patch to_second(.a(second_io), .b(fanout_ports[2]));
  designer_shuffle_patch to_third(.a(third_io), .b(fanout_ports[3]));
"#,
        )
        .replace(
            "shuffle_rack rack();",
            &format!(
                "genvar i; for(i=2;i<{};i=i+8) begin: racks shuffle_rack rack(); end",
                2 + 8 * count
            ),
        )
}

pub const DOMAIN_AND_PLANES: &str = r#"
current_block shuffle_rack {
  set d [create_network_domain local]
  set_property RT_REACHABILITY_TERMINALS [concat [get_pins server/uplink] [get_pins second/uplink] [get_pins third/uplink]] $d
}
set p [create_plane z_route]
set q [create_plane a_switch]
set c [create_contract panel_report]
set_property RT_CONTRACT_PLANES [list $p $q] $c
set_property RT_CONTRACT_DISJOINT {switch cable lane} $c
set_property RT_CONTRACT_JUDGE_ENDPOINT_LOCAL true $c
set_property RT_CONTRACT_MIN_PLANES 1 $c
set_property RT_CONTRACT_MAX_PLANES_LOST 1 $c
set_property RT_CONTRACT_SEVERITY warning $c
"#;
pub const PLANE_ELEMENTS: &str = r#"
set_property RT_PLANE_ELEMENTS [concat [get_lanes {PREFIXharness} -index 0] [get_lanes {PREFIXharness} -index 3] [get_cells {PREFIXpairs[2]/uplink}] [get_cells {PREFIXto_fanout}] [get_cells {PREFIXto_second}] [get_cells {PREFIXto_third}]] [get_planes z_route]
set_property RT_PLANE_ELEMENTS [get_cells {PREFIXpairs[2]/edge_switch}] [get_planes a_switch]
"#;
