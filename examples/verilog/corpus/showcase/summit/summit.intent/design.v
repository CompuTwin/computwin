// RackTwin module experiment: composition is elaborated by Yosys.
// Hardware facts: specifications.json; physical policies: constraints.json.
// rt_wiring_rule delegates physical wiring to the existing engine.

(* rt_kind = "compute", rt_spec = "node_89a7310d4eba" *)
module compute_node_89a7310d4eba();
endmodule

(* rt_kind = "patch_panel", rt_spec = "node_836fcbcce55f" *)
module patch_panel_node_836fcbcce55f();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "compute_rack", rt_spec = "templates/compute_rack" *)
module template_compute_rack #(
    parameter COUNT_0 = 8
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "node{i}", rt_count = "integer", rt_index = i *)
    compute_node_89a7310d4eba n0_node();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_836fcbcce55f n1_pp1();
endmodule

(* rt_kind = "switch", rt_spec = "node_76613be449d5" *)
module switch_node_76613be449d5();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "core_rack", rt_spec = "templates/core_rack" *)
module template_core_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "core", rt_count = "null" *)
  switch_node_76613be449d5 n0_core();
endmodule

(* rt_kind = "patch_panel", rt_spec = "node_e45401d08bfe" *)
module patch_panel_node_e45401d08bfe();
endmodule

(* rt_kind = "switch", rt_spec = "node_1592c87c3152" *)
module switch_node_1592c87c3152();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "leaf_rack", rt_spec = "templates/leaf_rack" *)
module template_leaf_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_e45401d08bfe n0_pp1();
  (* rt_role = "node", rt_order = 1, rt_name = "leaf", rt_count = "null" *)
  switch_node_1592c87c3152 n1_leaf();
endmodule

(* rt_kind = "switch", rt_spec = "node_2c4de3f2e9bf" *)
module switch_node_2c4de3f2e9bf();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "spine_rack", rt_spec = "templates/spine_rack" *)
module template_spine_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "spine", rt_count = "null" *)
  switch_node_2c4de3f2e9bf n0_spine();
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

(* rt_kind = "plane", rt_spec = "node_ed360dfdc9bb" *)
module plane_node_ed360dfdc9bb #(
    parameter COUNT_0 = 11
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_d64475d605c0" *)
module plane_node_d64475d605c0 #(
    parameter COUNT_0 = 11
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_b3962f8571ce" *)
module row_node_b3962f8571ce #(
    parameter COUNT_0 = 24
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "LEAF_PLANE_0", rt_count = "null" *)
  plane_node_ed360dfdc9bb n1_LEAF_PLANE_0();
  (* rt_role = "node", rt_order = 2, rt_name = "LEAF_PLANE_1", rt_count = "null" *)
  plane_node_d64475d605c0 n2_LEAF_PLANE_1();
endmodule

(* rt_kind = "rack", rt_spec = "node_e74789dd08ea" *)
module rack_node_e74789dd08ea();
  (* rt_role = "template" *)
  template_spine_rack contents();
endmodule

(* rt_kind = "row", rt_spec = "node_2b2cd3d415a8" *)
module row_node_2b2cd3d415a8 #(
    parameter COUNT_0 = 264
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

(* rt_kind = "row", rt_spec = "node_c459504ec8c9" *)
module row_node_c459504ec8c9 #(
    parameter COUNT_0 = 132
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "CORE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_dd32ab03b1fb n0_CORE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_4dcfa3e671d6" *)
module plane_node_4dcfa3e671d6();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_2b2cd3d415a8 n0_SPINE_ROW();
  (* rt_role = "node", rt_order = 1, rt_name = "CORE_ROW", rt_count = "null" *)
  row_node_c459504ec8c9 n1_CORE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_8e7bfcdadedd" *)
module row_node_8e7bfcdadedd #(
    parameter COUNT_0 = 264
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_154746055989" *)
module row_node_154746055989 #(
    parameter COUNT_0 = 132
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "CORE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_dd32ab03b1fb n0_CORE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_a7463729f8cc" *)
module plane_node_a7463729f8cc();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_8e7bfcdadedd n0_SPINE_ROW();
  (* rt_role = "node", rt_order = 1, rt_name = "CORE_ROW", rt_count = "null" *)
  row_node_154746055989 n1_CORE_ROW();
endmodule

(* rt_kind = "hall", rt_spec = "node_04dfec2bead6" *)
module hall_node_04dfec2bead6 #(
    parameter COUNT_0 = 24
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "ROW_{i}", rt_count = "integer", rt_index = i *)
    row_node_b3962f8571ce n0_ROW_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "PLANE_0", rt_count = "null" *)
  plane_node_4dcfa3e671d6 n1_PLANE_0();
  (* rt_role = "node", rt_order = 2, rt_name = "PLANE_1", rt_count = "null" *)
  plane_node_a7463729f8cc n2_PLANE_1();
endmodule

(* rt_kind = "datacenter", rt_spec = "node_13d0a9d06de3" *)
module datacenter_node_13d0a9d06de3();
  (* rt_role = "node", rt_order = 0, rt_name = "HALL", rt_count = "null" *)
  hall_node_04dfec2bead6 n0_HALL();
endmodule

(* rt_role = "design" *)
module design();
  (* rt_role = "node", rt_order = 0, rt_name = "DC", rt_count = "null" *)
  datacenter_node_13d0a9d06de3 n0_DC();
  (* rt_role = "definition" *)
  template_compute_rack definition_0();
  (* rt_role = "definition" *)
  template_core_rack definition_1();
  (* rt_role = "definition" *)
  template_leaf_rack definition_2();
  (* rt_role = "definition" *)
  template_spine_rack definition_3();
endmodule
