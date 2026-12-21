// RackTwin module experiment: composition is elaborated by Yosys.
// Hardware facts: specifications.json; physical policies: constraints.json.
// rt_wiring_rule delegates physical wiring to the existing engine.

(* rt_kind = "compute", rt_spec = "node_5645a5f13da3" *)
module compute_node_5645a5f13da3();
endmodule

(* rt_kind = "nv_switch", rt_spec = "node_fe8b01ce771e" *)
module nv_switch_node_fe8b01ce771e();
endmodule

(* rt_kind = "patch_panel", rt_spec = "node_79e554145c65" *)
module patch_panel_node_79e554145c65();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "compute_rack", rt_spec = "templates/compute_rack" *)
module template_compute_rack #(
    parameter COUNT_0 = 8
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "gpu_node_s0_{i}", rt_count = "integer", rt_index = i *)
    compute_node_5645a5f13da3 n0_gpu_node_s0_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "nvswitch_tray_s1", rt_count = "null" *)
  nv_switch_node_fe8b01ce771e n1_nvswitch_tray_s1();
  (* rt_role = "node", rt_order = 2, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_79e554145c65 n2_pp1();
endmodule

(* rt_kind = "patch_panel", rt_spec = "node_cdc6a66f057d" *)
module patch_panel_node_cdc6a66f057d();
endmodule

(* rt_kind = "switch", rt_spec = "node_3a469e13a844" *)
module switch_node_3a469e13a844();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "leaf_rack", rt_spec = "templates/leaf_rack" *)
module template_leaf_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_cdc6a66f057d n0_pp1();
  (* rt_role = "node", rt_order = 1, rt_name = "leaf", rt_count = "null" *)
  switch_node_3a469e13a844 n1_leaf();
endmodule

(* rt_kind = "switch", rt_spec = "node_813b78e0a749" *)
module switch_node_813b78e0a749();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "spine_rack", rt_spec = "templates/spine_rack" *)
module template_spine_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "spine", rt_count = "null" *)
  switch_node_813b78e0a749 n0_spine();
endmodule

(* rt_kind = "rack", rt_spec = "node_720cbe118b7f" *)
module rack_node_720cbe118b7f();
  (* rt_role = "template" *)
  template_compute_rack contents();
endmodule

(* rt_kind = "rack", rt_spec = "node_1f59ebf716de" *)
module rack_node_1f59ebf716de();
  (* rt_role = "template" *)
  template_leaf_rack contents();
endmodule

(* rt_kind = "plane", rt_spec = "node_61a0e148e89d" *)
module plane_node_61a0e148e89d #(
    parameter COUNT_0 = 3
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_65e940f45d65" *)
module plane_node_65e940f45d65 #(
    parameter COUNT_0 = 3
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_68508c11bace" *)
module row_node_68508c11bace #(
    parameter COUNT_0 = 24
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "LEAF_PLANE_0", rt_count = "null" *)
  plane_node_61a0e148e89d n1_LEAF_PLANE_0();
  (* rt_role = "node", rt_order = 2, rt_name = "LEAF_PLANE_1", rt_count = "null" *)
  plane_node_65e940f45d65 n2_LEAF_PLANE_1();
endmodule

(* rt_kind = "row", rt_spec = "node_c253e41a7f01" *)
module row_node_c253e41a7f01 #(
    parameter COUNT_0 = 24
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "LEAF_PLANE_0", rt_count = "null" *)
  plane_node_61a0e148e89d n1_LEAF_PLANE_0();
  (* rt_role = "node", rt_order = 2, rt_name = "LEAF_PLANE_1", rt_count = "null" *)
  plane_node_65e940f45d65 n2_LEAF_PLANE_1();
endmodule

(* rt_kind = "row", rt_spec = "node_2d9f5244a604" *)
module row_node_2d9f5244a604 #(
    parameter COUNT_0 = 24
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "LEAF_PLANE_0", rt_count = "null" *)
  plane_node_61a0e148e89d n1_LEAF_PLANE_0();
  (* rt_role = "node", rt_order = 2, rt_name = "LEAF_PLANE_1", rt_count = "null" *)
  plane_node_65e940f45d65 n2_LEAF_PLANE_1();
endmodule

(* rt_kind = "row", rt_spec = "node_09268d241af7" *)
module row_node_09268d241af7 #(
    parameter COUNT_0 = 24
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "LEAF_PLANE_0", rt_count = "null" *)
  plane_node_61a0e148e89d n1_LEAF_PLANE_0();
  (* rt_role = "node", rt_order = 2, rt_name = "LEAF_PLANE_1", rt_count = "null" *)
  plane_node_65e940f45d65 n2_LEAF_PLANE_1();
endmodule

(* rt_kind = "row", rt_spec = "node_be10357ef8c1" *)
module row_node_be10357ef8c1 #(
    parameter COUNT_0 = 24
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "LEAF_PLANE_0", rt_count = "null" *)
  plane_node_61a0e148e89d n1_LEAF_PLANE_0();
  (* rt_role = "node", rt_order = 2, rt_name = "LEAF_PLANE_1", rt_count = "null" *)
  plane_node_65e940f45d65 n2_LEAF_PLANE_1();
endmodule

(* rt_kind = "row", rt_spec = "node_85611e1bc9a7" *)
module row_node_85611e1bc9a7 #(
    parameter COUNT_0 = 24
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "LEAF_PLANE_0", rt_count = "null" *)
  plane_node_61a0e148e89d n1_LEAF_PLANE_0();
  (* rt_role = "node", rt_order = 2, rt_name = "LEAF_PLANE_1", rt_count = "null" *)
  plane_node_65e940f45d65 n2_LEAF_PLANE_1();
endmodule

(* rt_kind = "row", rt_spec = "node_72dd8a18a677" *)
module row_node_72dd8a18a677 #(
    parameter COUNT_0 = 24
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "LEAF_PLANE_0", rt_count = "null" *)
  plane_node_61a0e148e89d n1_LEAF_PLANE_0();
  (* rt_role = "node", rt_order = 2, rt_name = "LEAF_PLANE_1", rt_count = "null" *)
  plane_node_65e940f45d65 n2_LEAF_PLANE_1();
endmodule

(* rt_kind = "plane", rt_spec = "node_17d5fd794de6" *)
module plane_node_17d5fd794de6 #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_e85af05a636b" *)
module plane_node_e85af05a636b #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_692b1231a159" *)
module row_node_692b1231a159 #(
    parameter COUNT_0 = 13
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "LEAF_PLANE_0", rt_count = "null" *)
  plane_node_17d5fd794de6 n1_LEAF_PLANE_0();
  (* rt_role = "node", rt_order = 2, rt_name = "LEAF_PLANE_1", rt_count = "null" *)
  plane_node_e85af05a636b n2_LEAF_PLANE_1();
endmodule

(* rt_kind = "rack", rt_spec = "node_e74789dd08ea" *)
module rack_node_e74789dd08ea();
  (* rt_role = "template" *)
  template_spine_rack contents();
endmodule

(* rt_kind = "row", rt_spec = "node_318c35963a3e" *)
module row_node_318c35963a3e #(
    parameter COUNT_0 = 23
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_4866098de84f" *)
module plane_node_4866098de84f();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_318c35963a3e n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_c6448b86f612" *)
module row_node_c6448b86f612 #(
    parameter COUNT_0 = 23
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_ad81a64594a6" *)
module plane_node_ad81a64594a6();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_c6448b86f612 n0_SPINE_ROW();
endmodule

(* rt_kind = "hall", rt_spec = "node_7737a349c663" *)
module hall_node_7737a349c663();
  (* rt_role = "node", rt_order = 0, rt_name = "ROW_0", rt_count = "null" *)
  row_node_68508c11bace n0_ROW_0();
  (* rt_role = "node", rt_order = 1, rt_name = "ROW_1", rt_count = "null" *)
  row_node_c253e41a7f01 n1_ROW_1();
  (* rt_role = "node", rt_order = 2, rt_name = "ROW_2", rt_count = "null" *)
  row_node_2d9f5244a604 n2_ROW_2();
  (* rt_role = "node", rt_order = 3, rt_name = "ROW_3", rt_count = "null" *)
  row_node_09268d241af7 n3_ROW_3();
  (* rt_role = "node", rt_order = 4, rt_name = "ROW_4", rt_count = "null" *)
  row_node_be10357ef8c1 n4_ROW_4();
  (* rt_role = "node", rt_order = 5, rt_name = "ROW_5", rt_count = "null" *)
  row_node_85611e1bc9a7 n5_ROW_5();
  (* rt_role = "node", rt_order = 6, rt_name = "ROW_6", rt_count = "null" *)
  row_node_72dd8a18a677 n6_ROW_6();
  (* rt_role = "node", rt_order = 7, rt_name = "ROW_7", rt_count = "null" *)
  row_node_692b1231a159 n7_ROW_7();
  (* rt_role = "node", rt_order = 8, rt_name = "PLANE_0", rt_count = "null" *)
  plane_node_4866098de84f n8_PLANE_0();
  (* rt_role = "node", rt_order = 9, rt_name = "PLANE_1", rt_count = "null" *)
  plane_node_ad81a64594a6 n9_PLANE_1();
endmodule

(* rt_kind = "datacenter", rt_spec = "node_2d3012d0932f" *)
module datacenter_node_2d3012d0932f();
  (* rt_role = "node", rt_order = 0, rt_name = "HALL", rt_count = "null" *)
  hall_node_7737a349c663 n0_HALL();
endmodule

(* rt_role = "design" *)
module design();
  (* rt_role = "node", rt_order = 0, rt_name = "DC", rt_count = "null" *)
  datacenter_node_2d3012d0932f n0_DC();
  (* rt_role = "definition" *)
  template_compute_rack definition_0();
  (* rt_role = "definition" *)
  template_leaf_rack definition_1();
  (* rt_role = "definition" *)
  template_spine_rack definition_2();
endmodule
