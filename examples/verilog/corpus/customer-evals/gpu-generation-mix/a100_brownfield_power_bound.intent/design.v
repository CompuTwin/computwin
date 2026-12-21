// RackTwin module experiment: composition is elaborated by Yosys.
// Hardware facts: specifications.json; physical policies: constraints.json.
// rt_wiring_rule delegates physical wiring to the existing engine.

(* rt_kind = "compute", rt_spec = "node_a3167a45c2e4" *)
module compute_node_a3167a45c2e4();
endmodule

(* rt_kind = "nv_switch", rt_spec = "node_fb2f95ed55f9" *)
module nv_switch_node_fb2f95ed55f9();
endmodule

(* rt_kind = "patch_panel", rt_spec = "node_a6f144b06b14" *)
module patch_panel_node_a6f144b06b14();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "compute_rack", rt_spec = "templates/compute_rack" *)
module template_compute_rack #(
    parameter COUNT_0 = 4,
    parameter COUNT_1 = 8
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "dgx_a100_node_s0_{i}", rt_count = "integer", rt_index = i *)
    compute_node_a3167a45c2e4 n0_dgx_a100_node_s0_();
  end
  for (i = 0; i < COUNT_1; i = i + 1) begin : repeat_1
    (* rt_role = "node", rt_order = 1, rt_name = "a100_nvlink_switch_plane_s1_{i}", rt_count = "integer", rt_index = i *)
    nv_switch_node_fb2f95ed55f9 n1_a100_nvlink_switch_plane_s1_();
  end
  (* rt_role = "node", rt_order = 2, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_a6f144b06b14 n2_pp1();
endmodule

(* rt_kind = "patch_panel", rt_spec = "node_e45401d08bfe" *)
module patch_panel_node_e45401d08bfe();
endmodule

(* rt_kind = "switch", rt_spec = "node_de63e1b2bfc5" *)
module switch_node_de63e1b2bfc5();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "leaf_rack", rt_spec = "templates/leaf_rack" *)
module template_leaf_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_e45401d08bfe n0_pp1();
  (* rt_role = "node", rt_order = 1, rt_name = "leaf", rt_count = "null" *)
  switch_node_de63e1b2bfc5 n1_leaf();
endmodule

(* rt_kind = "switch", rt_spec = "node_49b5848f5510" *)
module switch_node_49b5848f5510();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "spine_rack", rt_spec = "templates/spine_rack" *)
module template_spine_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "spine", rt_count = "null" *)
  switch_node_49b5848f5510 n0_spine();
endmodule

(* rt_kind = "rack", rt_spec = "node_720cbe118b7f" *)
module rack_node_720cbe118b7f();
  (* rt_role = "template" *)
  template_compute_rack contents();
endmodule

(* rt_kind = "row", rt_spec = "node_d7f9b5afa6a0" *)
module row_node_d7f9b5afa6a0 #(
    parameter COUNT_0 = 6
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
endmodule

(* rt_kind = "rack", rt_spec = "node_1f59ebf716de" *)
module rack_node_1f59ebf716de();
  (* rt_role = "template" *)
  template_leaf_rack contents();
endmodule

(* rt_kind = "plane", rt_spec = "node_8fb67de95fb5" *)
module plane_node_8fb67de95fb5 #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_a5fc3a8b00a2" *)
module plane_node_a5fc3a8b00a2 #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_1380bcdc7d0d" *)
module plane_node_1380bcdc7d0d #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_9570627f8887" *)
module plane_node_9570627f8887 #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_73446e8dcef7" *)
module plane_node_73446e8dcef7 #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_32d04fff8e82" *)
module plane_node_32d04fff8e82 #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_0b8a4e22636b" *)
module plane_node_0b8a4e22636b #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_b6411a7017af" *)
module plane_node_b6411a7017af #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_1a163ea253da" *)
module row_node_1a163ea253da();
  (* rt_role = "node", rt_order = 0, rt_name = "LEAF_PLANE_0", rt_count = "null" *)
  plane_node_8fb67de95fb5 n0_LEAF_PLANE_0();
  (* rt_role = "node", rt_order = 1, rt_name = "LEAF_PLANE_1", rt_count = "null" *)
  plane_node_a5fc3a8b00a2 n1_LEAF_PLANE_1();
  (* rt_role = "node", rt_order = 2, rt_name = "LEAF_PLANE_2", rt_count = "null" *)
  plane_node_1380bcdc7d0d n2_LEAF_PLANE_2();
  (* rt_role = "node", rt_order = 3, rt_name = "LEAF_PLANE_3", rt_count = "null" *)
  plane_node_9570627f8887 n3_LEAF_PLANE_3();
  (* rt_role = "node", rt_order = 4, rt_name = "LEAF_PLANE_4", rt_count = "null" *)
  plane_node_73446e8dcef7 n4_LEAF_PLANE_4();
  (* rt_role = "node", rt_order = 5, rt_name = "LEAF_PLANE_5", rt_count = "null" *)
  plane_node_32d04fff8e82 n5_LEAF_PLANE_5();
  (* rt_role = "node", rt_order = 6, rt_name = "LEAF_PLANE_6", rt_count = "null" *)
  plane_node_0b8a4e22636b n6_LEAF_PLANE_6();
  (* rt_role = "node", rt_order = 7, rt_name = "LEAF_PLANE_7", rt_count = "null" *)
  plane_node_b6411a7017af n7_LEAF_PLANE_7();
endmodule

(* rt_kind = "rack", rt_spec = "node_e74789dd08ea" *)
module rack_node_e74789dd08ea();
  (* rt_role = "template" *)
  template_spine_rack contents();
endmodule

(* rt_kind = "row", rt_spec = "node_41386c7cccdd" *)
module row_node_41386c7cccdd #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_8b2ef674f51c" *)
module plane_node_8b2ef674f51c();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_41386c7cccdd n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_691cb98280c4" *)
module row_node_691cb98280c4 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_f51884a4bb0f" *)
module plane_node_f51884a4bb0f();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_691cb98280c4 n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_c8e8b2947b7a" *)
module row_node_c8e8b2947b7a #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_fe2f5eb54df1" *)
module plane_node_fe2f5eb54df1();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_c8e8b2947b7a n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_5bd374e39af3" *)
module row_node_5bd374e39af3 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_f7cf12afc3e0" *)
module plane_node_f7cf12afc3e0();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_5bd374e39af3 n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_f8269a201d6e" *)
module row_node_f8269a201d6e #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_4e70b2df9d20" *)
module plane_node_4e70b2df9d20();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_f8269a201d6e n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_e1be83a314a9" *)
module row_node_e1be83a314a9 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_14e445dc6ba3" *)
module plane_node_14e445dc6ba3();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_e1be83a314a9 n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_9b8efec90de2" *)
module row_node_9b8efec90de2 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_4b367925ef8e" *)
module plane_node_4b367925ef8e();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_9b8efec90de2 n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_547d22133fab" *)
module row_node_547d22133fab #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_a0b01d998cd5" *)
module plane_node_a0b01d998cd5();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_547d22133fab n0_SPINE_ROW();
endmodule

(* rt_kind = "hall", rt_spec = "node_6ff8b7396d1c" *)
module hall_node_6ff8b7396d1c #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "ROW_{i}", rt_count = "integer", rt_index = i *)
    row_node_d7f9b5afa6a0 n0_ROW_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "LEAF_ROW", rt_count = "null" *)
  row_node_1a163ea253da n1_LEAF_ROW();
  (* rt_role = "node", rt_order = 2, rt_name = "PLANE_0", rt_count = "null" *)
  plane_node_8b2ef674f51c n2_PLANE_0();
  (* rt_role = "node", rt_order = 3, rt_name = "PLANE_1", rt_count = "null" *)
  plane_node_f51884a4bb0f n3_PLANE_1();
  (* rt_role = "node", rt_order = 4, rt_name = "PLANE_2", rt_count = "null" *)
  plane_node_fe2f5eb54df1 n4_PLANE_2();
  (* rt_role = "node", rt_order = 5, rt_name = "PLANE_3", rt_count = "null" *)
  plane_node_f7cf12afc3e0 n5_PLANE_3();
  (* rt_role = "node", rt_order = 6, rt_name = "PLANE_4", rt_count = "null" *)
  plane_node_4e70b2df9d20 n6_PLANE_4();
  (* rt_role = "node", rt_order = 7, rt_name = "PLANE_5", rt_count = "null" *)
  plane_node_14e445dc6ba3 n7_PLANE_5();
  (* rt_role = "node", rt_order = 8, rt_name = "PLANE_6", rt_count = "null" *)
  plane_node_4b367925ef8e n8_PLANE_6();
  (* rt_role = "node", rt_order = 9, rt_name = "PLANE_7", rt_count = "null" *)
  plane_node_a0b01d998cd5 n9_PLANE_7();
endmodule

(* rt_kind = "datacenter", rt_spec = "node_7491ef097728" *)
module datacenter_node_7491ef097728();
  (* rt_role = "node", rt_order = 0, rt_name = "HALL", rt_count = "null" *)
  hall_node_6ff8b7396d1c n0_HALL();
endmodule

(* rt_role = "design" *)
module design();
  (* rt_role = "node", rt_order = 0, rt_name = "DC", rt_count = "null" *)
  datacenter_node_7491ef097728 n0_DC();
  (* rt_role = "definition" *)
  template_compute_rack definition_0();
  (* rt_role = "definition" *)
  template_leaf_rack definition_1();
  (* rt_role = "definition" *)
  template_spine_rack definition_2();
endmodule
