// RackTwin module experiment: composition is elaborated by Yosys.
// Hardware facts: specifications.json; physical policies: constraints.json.
// rt_wiring_rule delegates physical wiring to the existing engine.

(* rt_kind = "compute", rt_spec = "node_998a474dddd6" *)
module compute_node_998a474dddd6();
endmodule

(* rt_kind = "nv_switch", rt_spec = "node_82421f2ae70d" *)
module nv_switch_node_82421f2ae70d();
endmodule

(* rt_kind = "patch_panel", rt_spec = "node_81a7fd99c571" *)
module patch_panel_node_81a7fd99c571();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "compute_rack", rt_spec = "templates/compute_rack" *)
module template_compute_rack #(
    parameter COUNT_0 = 8,
    parameter COUNT_1 = 8
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "gpu_node_s0_{i}", rt_count = "integer", rt_index = i *)
    compute_node_998a474dddd6 n0_gpu_node_s0_();
  end
  for (i = 0; i < COUNT_1; i = i + 1) begin : repeat_1
    (* rt_role = "node", rt_order = 1, rt_name = "nvswitch_tray_s1_{i}", rt_count = "integer", rt_index = i *)
    nv_switch_node_82421f2ae70d n1_nvswitch_tray_s1_();
  end
  (* rt_role = "node", rt_order = 2, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_81a7fd99c571 n2_pp1();
endmodule

(* rt_kind = "switch", rt_spec = "node_b133e2106160" *)
module switch_node_b133e2106160();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "core_rack", rt_spec = "templates/core_rack" *)
module template_core_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "core", rt_count = "null" *)
  switch_node_b133e2106160 n0_core();
endmodule

(* rt_kind = "patch_panel", rt_spec = "node_e45401d08bfe" *)
module patch_panel_node_e45401d08bfe();
endmodule

(* rt_kind = "switch", rt_spec = "node_d3877d2abb68" *)
module switch_node_d3877d2abb68();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "leaf_rack", rt_spec = "templates/leaf_rack" *)
module template_leaf_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_e45401d08bfe n0_pp1();
  (* rt_role = "node", rt_order = 1, rt_name = "leaf", rt_count = "null" *)
  switch_node_d3877d2abb68 n1_leaf();
endmodule

(* rt_kind = "switch", rt_spec = "node_5efcc0531cda" *)
module switch_node_5efcc0531cda();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "spine_rack", rt_spec = "templates/spine_rack" *)
module template_spine_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "spine", rt_count = "null" *)
  switch_node_5efcc0531cda n0_spine();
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

(* rt_kind = "row", rt_spec = "node_92de2a4513bd" *)
module row_node_92de2a4513bd #(
    parameter COUNT_0 = 8
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "rack", rt_spec = "node_dd32ab03b1fb" *)
module rack_node_dd32ab03b1fb();
  (* rt_role = "template" *)
  template_core_rack contents();
endmodule

(* rt_kind = "row", rt_spec = "node_64bed7c91d64" *)
module row_node_64bed7c91d64 #(
    parameter COUNT_0 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "CORE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_dd32ab03b1fb n0_CORE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_13a2aab75561" *)
module plane_node_13a2aab75561();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_92de2a4513bd n0_SPINE_ROW();
  (* rt_role = "node", rt_order = 1, rt_name = "CORE_ROW", rt_count = "null" *)
  row_node_64bed7c91d64 n1_CORE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_7528bde15de1" *)
module row_node_7528bde15de1 #(
    parameter COUNT_0 = 8
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_ee2168be3cb0" *)
module row_node_ee2168be3cb0 #(
    parameter COUNT_0 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "CORE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_dd32ab03b1fb n0_CORE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_0b6a25c025d4" *)
module plane_node_0b6a25c025d4();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_7528bde15de1 n0_SPINE_ROW();
  (* rt_role = "node", rt_order = 1, rt_name = "CORE_ROW", rt_count = "null" *)
  row_node_ee2168be3cb0 n1_CORE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_a20c51ce3150" *)
module row_node_a20c51ce3150 #(
    parameter COUNT_0 = 8
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_2ee50c1e508a" *)
module row_node_2ee50c1e508a #(
    parameter COUNT_0 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "CORE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_dd32ab03b1fb n0_CORE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_97290aa3c106" *)
module plane_node_97290aa3c106();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_a20c51ce3150 n0_SPINE_ROW();
  (* rt_role = "node", rt_order = 1, rt_name = "CORE_ROW", rt_count = "null" *)
  row_node_2ee50c1e508a n1_CORE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_cec4a808bf07" *)
module row_node_cec4a808bf07 #(
    parameter COUNT_0 = 8
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_9532445bfcc0" *)
module row_node_9532445bfcc0 #(
    parameter COUNT_0 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "CORE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_dd32ab03b1fb n0_CORE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_5a47a19a6dde" *)
module plane_node_5a47a19a6dde();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_cec4a808bf07 n0_SPINE_ROW();
  (* rt_role = "node", rt_order = 1, rt_name = "CORE_ROW", rt_count = "null" *)
  row_node_9532445bfcc0 n1_CORE_ROW();
endmodule

(* rt_kind = "hall", rt_spec = "node_a50cf4f8028d" *)
module hall_node_a50cf4f8028d #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "ROW_{i}", rt_count = "integer", rt_index = i *)
    row_node_0d42fb6291b9 n0_ROW_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "PLANE_0", rt_count = "null" *)
  plane_node_13a2aab75561 n1_PLANE_0();
  (* rt_role = "node", rt_order = 2, rt_name = "PLANE_1", rt_count = "null" *)
  plane_node_0b6a25c025d4 n2_PLANE_1();
  (* rt_role = "node", rt_order = 3, rt_name = "PLANE_2", rt_count = "null" *)
  plane_node_97290aa3c106 n3_PLANE_2();
  (* rt_role = "node", rt_order = 4, rt_name = "PLANE_3", rt_count = "null" *)
  plane_node_5a47a19a6dde n4_PLANE_3();
endmodule

(* rt_kind = "datacenter", rt_spec = "node_011e8ef66e97" *)
module datacenter_node_011e8ef66e97();
  (* rt_role = "node", rt_order = 0, rt_name = "HALL", rt_count = "null" *)
  hall_node_a50cf4f8028d n0_HALL();
endmodule

(* rt_role = "design" *)
module design();
  (* rt_role = "node", rt_order = 0, rt_name = "DC", rt_count = "null" *)
  datacenter_node_011e8ef66e97 n0_DC();
  (* rt_role = "definition" *)
  template_compute_rack definition_0();
  (* rt_role = "definition" *)
  template_core_rack definition_1();
  (* rt_role = "definition" *)
  template_leaf_rack definition_2();
  (* rt_role = "definition" *)
  template_spine_rack definition_3();
endmodule
