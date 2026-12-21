// RackTwin module experiment: composition is elaborated by Yosys.
// Hardware facts: specifications.json; physical policies: constraints.json.
// rt_wiring_rule delegates physical wiring to the existing engine.

(* rt_kind = "compute", rt_spec = "node_10bb2b5254cb" *)
module compute_node_10bb2b5254cb();
endmodule

(* rt_kind = "nv_switch", rt_spec = "node_82421f2ae70d" *)
module nv_switch_node_82421f2ae70d();
endmodule

(* rt_kind = "patch_panel", rt_spec = "node_d8619c1d610f" *)
module patch_panel_node_d8619c1d610f();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "compute_rack", rt_spec = "templates/compute_rack" *)
module template_compute_rack #(
    parameter COUNT_0 = 8
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "gpu_node_s0_{i}", rt_count = "integer", rt_index = i *)
    compute_node_10bb2b5254cb n0_gpu_node_s0_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "nvswitch_tray_s1", rt_count = "null" *)
  nv_switch_node_82421f2ae70d n1_nvswitch_tray_s1();
  (* rt_role = "node", rt_order = 2, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_d8619c1d610f n2_pp1();
endmodule

(* rt_kind = "patch_panel", rt_spec = "node_e45401d08bfe" *)
module patch_panel_node_e45401d08bfe();
endmodule

(* rt_kind = "switch", rt_spec = "node_50ac8d2b9e09" *)
module switch_node_50ac8d2b9e09();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "leaf_rack", rt_spec = "templates/leaf_rack" *)
module template_leaf_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_e45401d08bfe n0_pp1();
  (* rt_role = "node", rt_order = 1, rt_name = "leaf", rt_count = "null" *)
  switch_node_50ac8d2b9e09 n1_leaf();
endmodule

(* rt_kind = "switch", rt_spec = "node_e04abe098c99" *)
module switch_node_e04abe098c99();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "spine_rack", rt_spec = "templates/spine_rack" *)
module template_spine_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "spine", rt_count = "null" *)
  switch_node_e04abe098c99 n0_spine();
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

(* rt_kind = "plane", rt_spec = "node_70b987643483" *)
module plane_node_70b987643483 #(
    parameter COUNT_0 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_8b9f11acef71" *)
module plane_node_8b9f11acef71 #(
    parameter COUNT_0 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_aee9b49b925e" *)
module plane_node_aee9b49b925e #(
    parameter COUNT_0 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_e0045813e9a9" *)
module plane_node_e0045813e9a9 #(
    parameter COUNT_0 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_0d42fb6291b9" *)
module row_node_0d42fb6291b9 #(
    parameter COUNT_0 = 8
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "LEAF_PLANE_0", rt_count = "null" *)
  plane_node_70b987643483 n1_LEAF_PLANE_0();
  (* rt_role = "node", rt_order = 2, rt_name = "LEAF_PLANE_1", rt_count = "null" *)
  plane_node_8b9f11acef71 n2_LEAF_PLANE_1();
  (* rt_role = "node", rt_order = 3, rt_name = "LEAF_PLANE_2", rt_count = "null" *)
  plane_node_aee9b49b925e n3_LEAF_PLANE_2();
  (* rt_role = "node", rt_order = 4, rt_name = "LEAF_PLANE_3", rt_count = "null" *)
  plane_node_e0045813e9a9 n4_LEAF_PLANE_3();
endmodule

(* rt_kind = "rack", rt_spec = "node_e74789dd08ea" *)
module rack_node_e74789dd08ea();
  (* rt_role = "template" *)
  template_spine_rack contents();
endmodule

(* rt_kind = "row", rt_spec = "node_1d6adb58bb81" *)
module row_node_1d6adb58bb81 #(
    parameter COUNT_0 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_181d32860b7d" *)
module plane_node_181d32860b7d();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_1d6adb58bb81 n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_eaa8e0d00e52" *)
module row_node_eaa8e0d00e52 #(
    parameter COUNT_0 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_a4927add5b53" *)
module plane_node_a4927add5b53();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_eaa8e0d00e52 n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_a2d500d124c1" *)
module row_node_a2d500d124c1 #(
    parameter COUNT_0 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_b5dd23a1925d" *)
module plane_node_b5dd23a1925d();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_a2d500d124c1 n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_7040ec379725" *)
module row_node_7040ec379725 #(
    parameter COUNT_0 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_d5985ab8a11c" *)
module plane_node_d5985ab8a11c();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_7040ec379725 n0_SPINE_ROW();
endmodule

(* rt_kind = "hall", rt_spec = "node_f73cc22309a9" *)
module hall_node_f73cc22309a9 #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "ROW_{i}", rt_count = "integer", rt_index = i *)
    row_node_0d42fb6291b9 n0_ROW_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "PLANE_0", rt_count = "null" *)
  plane_node_181d32860b7d n1_PLANE_0();
  (* rt_role = "node", rt_order = 2, rt_name = "PLANE_1", rt_count = "null" *)
  plane_node_a4927add5b53 n2_PLANE_1();
  (* rt_role = "node", rt_order = 3, rt_name = "PLANE_2", rt_count = "null" *)
  plane_node_b5dd23a1925d n3_PLANE_2();
  (* rt_role = "node", rt_order = 4, rt_name = "PLANE_3", rt_count = "null" *)
  plane_node_d5985ab8a11c n4_PLANE_3();
endmodule

(* rt_kind = "datacenter", rt_spec = "node_6519eba05eee" *)
module datacenter_node_6519eba05eee();
  (* rt_role = "node", rt_order = 0, rt_name = "HALL", rt_count = "null" *)
  hall_node_f73cc22309a9 n0_HALL();
endmodule

(* rt_role = "design" *)
module design();
  (* rt_role = "node", rt_order = 0, rt_name = "DC", rt_count = "null" *)
  datacenter_node_6519eba05eee n0_DC();
  (* rt_role = "definition" *)
  template_compute_rack definition_0();
  (* rt_role = "definition" *)
  template_leaf_rack definition_1();
  (* rt_role = "definition" *)
  template_spine_rack definition_2();
endmodule
