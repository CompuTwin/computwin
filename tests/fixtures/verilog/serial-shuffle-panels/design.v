// Three copies of the configured shuffle. Adjacent trunk positions resolve opposite
// ends of one repeated cable family at the middle panel.
(* rt_spec="configured.designer-shuffle-rack.v1" *)
module shuffle_rack;
  wire [2:0] left_panel_ports, right_panel_ports, af, bb;
  wire [8:0] panel_front, panel_back;
  wire [2:0] left_edge_uplinks, right_edge_uplinks;
  wire [3:0] left_fabric_ports, right_fabric_ports;
  wire [1:0] leaf_uplinks;
  assign panel_front[2:0] = af;
  assign bb = panel_back[8:6];
  genvar position, lane;
  generate for (position=0; position<3; position=position+1) begin: panels
    designer_shuffle_panel panel(.front(panel_front[position*3+:3]), .back(panel_back[position*3+:3]));
  end
  for (position=0; position<2; position=position+1) begin: trunks
    for (lane=0; lane<3; lane=lane+1) begin: lanes
      designer_shuffle_patch trunk(.a(panel_back[position*3+lane]), .b(panel_front[(position+1)*3+lane]));
    end
  end endgenerate
  designer_shuffle_backbone left_fabric(.ports(left_fabric_ports));
  designer_shuffle_backbone right_fabric(.ports(right_fabric_ports));
  genvar i;
  generate for (i=0; i<3; i=i+1) begin: pairs
    designer_shuffle_edge left(.panel(left_panel_ports[i]), .backbone(left_edge_uplinks[i]));
    designer_shuffle_edge right(.panel(right_panel_ports[i]), .backbone(right_edge_uplinks[i]));
    designer_shuffle_patch patch_in(.a(left_panel_ports[i]), .b(af[i]));
    designer_shuffle_patch patch_out(.a(bb[i]), .b(right_panel_ports[i]));
    designer_shuffle_patch left_backbone(.a(left_edge_uplinks[i]), .b(left_fabric_ports[i]));
    designer_shuffle_patch right_backbone(.a(right_edge_uplinks[i]), .b(right_fabric_ports[i]));
  end endgenerate

  // Each instance is ONE supported multi-ended manufactured cable assembly.
  // The eight explicit strand records are not modeled as eight patch cables.
  genvar group_index, host_index;
  generate for (group_index=0; group_index<2; group_index=group_index+1) begin: groups
    wire [3:0] face, host;
    designer_shuffle_leaf leaf(.f0(face), .uplink(leaf_uplinks[group_index]));
    designer_shuffle_harness harness(.a(face), .b(host));
    for (host_index=0; host_index<4; host_index=host_index+1) begin: hosts
      designer_shuffle_server server(.uplink(host[host_index]));
    end
  end endgenerate
  designer_shuffle_patch left_leaf_uplink(.a(leaf_uplinks[0]), .b(left_fabric_ports[3]));
  designer_shuffle_patch right_leaf_uplink(.a(leaf_uplinks[1]), .b(right_fabric_ports[3]));
endmodule

module design;
  shuffle_rack rack();
endmodule
