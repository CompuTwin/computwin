// Structural net permutation controls external patch-lead endpoints. Net
// aliases are not physical parts or overrides of manufactured internal maps.
module structural_shuffle #(parameter TO0=1, TO1=2, TO2=0)
  (inout wire [2:0] front, back);
  genvar position;
  generate for (position=0; position<3; position=position+1) begin: links
    localparam DEST = position == 0 ? TO0 : (position == 1 ? TO1 : TO2);
    assign back[DEST] = front[position];
  end endgenerate
endmodule

(* rt_spec="configured.designer-shuffle-rack.v1" *)
module shuffle_rack;
  wire [2:0] left_panel_ports, right_panel_ports, af, ab, bf, bb;
  wire [2:0] left_edge_uplinks, right_edge_uplinks;
  wire [3:0] left_fabric_ports, right_fabric_ports;
  wire [1:0] leaf_uplinks;
  structural_shuffle panel_a(.front(af), .back(ab));
  structural_shuffle #(.TO0(1), .TO1(2), .TO2(0)) panel_b(.front(bf), .back(bb));
  assign bf = ab;
  assign right_panel_ports = bb;
  designer_shuffle_backbone left_fabric(.ports(left_fabric_ports));
  designer_shuffle_backbone right_fabric(.ports(right_fabric_ports));
  genvar i;
  generate for (i=0; i<3; i=i+1) begin: pairs
    designer_shuffle_edge left(.panel(left_panel_ports[i]), .backbone(left_edge_uplinks[i]));
    designer_shuffle_edge right(.panel(right_panel_ports[i]), .backbone(right_edge_uplinks[i]));
    designer_shuffle_patch patch_in(.a(left_panel_ports[i]), .b(af[i]));
    designer_shuffle_patch left_backbone(.a(left_edge_uplinks[i]), .b(left_fabric_ports[i]));
    designer_shuffle_patch right_backbone(.a(right_edge_uplinks[i]), .b(right_fabric_ports[i]));
  end endgenerate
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
