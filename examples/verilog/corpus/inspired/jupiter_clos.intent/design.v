// RackTwin module experiment: composition is elaborated by Yosys.
// Hardware facts: specifications.json; physical policies: constraints.json.
// rt_wiring_rule delegates physical wiring to the existing engine.

(* rt_kind = "compute", rt_spec = "node_dcc0aaea06e9" *)
module compute_node_dcc0aaea06e9();
endmodule

(* rt_kind = "patch_panel", rt_spec = "node_de784c6f1938" *)
module patch_panel_node_de784c6f1938();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "compute_rack", rt_spec = "templates/compute_rack" *)
module template_compute_rack #(
    parameter COUNT_0 = 16
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "server_1u_s0_{i}", rt_count = "integer", rt_index = i *)
    compute_node_dcc0aaea06e9 n0_server_1u_s0_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_de784c6f1938 n1_pp1();
endmodule

(* rt_kind = "switch", rt_spec = "node_20271df1c667" *)
module switch_node_20271df1c667();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "core_rack", rt_spec = "templates/core_rack" *)
module template_core_rack #(
    parameter COUNT_0 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "core{i}", rt_count = "integer", rt_index = i *)
    switch_node_20271df1c667 n0_core();
  end
endmodule

(* rt_kind = "patch_panel", rt_spec = "node_185904f945eb" *)
module patch_panel_node_185904f945eb();
endmodule

(* rt_kind = "switch", rt_spec = "node_07b6c9c22087" *)
module switch_node_07b6c9c22087();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "leaf_rack", rt_spec = "templates/leaf_rack" *)
module template_leaf_rack #(
    parameter COUNT_1 = 8
)();
  genvar i;
  (* rt_role = "node", rt_order = 0, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_185904f945eb n0_pp1();
  for (i = 0; i < COUNT_1; i = i + 1) begin : repeat_1
    (* rt_role = "node", rt_order = 1, rt_name = "leaf{i}", rt_count = "integer", rt_index = i *)
    switch_node_07b6c9c22087 n1_leaf();
  end
endmodule

(* rt_kind = "switch", rt_spec = "node_1a4f19fed9e8" *)
module switch_node_1a4f19fed9e8();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "spine_rack", rt_spec = "templates/spine_rack" *)
module template_spine_rack #(
    parameter COUNT_0 = 8
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "spine{i}", rt_count = "integer", rt_index = i *)
    switch_node_1a4f19fed9e8 n0_spine();
  end
endmodule

(* rt_kind = "rack", rt_spec = "node_720cbe118b7f" *)
module rack_node_720cbe118b7f();
  (* rt_role = "template" *)
  template_compute_rack contents();
endmodule

(* rt_kind = "rack", rt_spec = "node_b00baecf4c99" *)
module rack_node_b00baecf4c99();
  (* rt_role = "template" *)
  template_leaf_rack contents();
endmodule

(* rt_kind = "row", rt_spec = "node_2e0904e0a7b8" *)
module row_node_2e0904e0a7b8 #(
    parameter COUNT_0 = 8,
    parameter COUNT_1 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  for (i = 0; i < COUNT_1; i = i + 1) begin : repeat_1
    (* rt_role = "node", rt_order = 1, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_b00baecf4c99 n1_LEAF_RACK_();
  end
endmodule

(* rt_kind = "rack", rt_spec = "node_e74789dd08ea" *)
module rack_node_e74789dd08ea();
  (* rt_role = "template" *)
  template_spine_rack contents();
endmodule

(* rt_kind = "row", rt_spec = "node_c550127f8d9c" *)
module row_node_c550127f8d9c #(
    parameter COUNT_0 = 1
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

(* rt_kind = "row", rt_spec = "node_c1a025f9306f" *)
module row_node_c1a025f9306f #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "CORE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_dd32ab03b1fb n0_CORE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_fb7705ce76f3" *)
module plane_node_fb7705ce76f3();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_c550127f8d9c n0_SPINE_ROW();
  (* rt_role = "node", rt_order = 1, rt_name = "CORE_ROW", rt_count = "null" *)
  row_node_c1a025f9306f n1_CORE_ROW();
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

(* rt_kind = "row", rt_spec = "node_0a5006db2917" *)
module row_node_0a5006db2917 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "CORE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_dd32ab03b1fb n0_CORE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_6cd02117b789" *)
module plane_node_6cd02117b789();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_41386c7cccdd n0_SPINE_ROW();
  (* rt_role = "node", rt_order = 1, rt_name = "CORE_ROW", rt_count = "null" *)
  row_node_0a5006db2917 n1_CORE_ROW();
endmodule

(* rt_kind = "hall", rt_spec = "node_e53c552f9243" *)
module hall_node_e53c552f9243 #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "ROW_{i}", rt_count = "integer", rt_index = i *)
    row_node_2e0904e0a7b8 n0_ROW_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "PLANE_0", rt_count = "null" *)
  plane_node_fb7705ce76f3 n1_PLANE_0();
  (* rt_role = "node", rt_order = 2, rt_name = "PLANE_1", rt_count = "null" *)
  plane_node_6cd02117b789 n2_PLANE_1();
endmodule

(* rt_kind = "datacenter", rt_spec = "node_e6fc09c15114" *)
module datacenter_node_e6fc09c15114();
  (* rt_role = "node", rt_order = 0, rt_name = "HALL", rt_count = "null" *)
  hall_node_e53c552f9243 n0_HALL();
endmodule

(* rt_role = "design" *)
module design();
  (* rt_role = "node", rt_order = 0, rt_name = "DC", rt_count = "null" *)
  datacenter_node_e6fc09c15114 n0_DC();
  (* rt_role = "definition" *)
  template_compute_rack definition_0();
  (* rt_role = "definition" *)
  template_core_rack definition_1();
  (* rt_role = "definition" *)
  template_leaf_rack definition_2();
  (* rt_role = "definition" *)
  template_spine_rack definition_3();
endmodule
