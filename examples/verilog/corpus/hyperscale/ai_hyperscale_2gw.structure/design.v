// RackTwin module experiment: composition is elaborated by Yosys.
// Hardware facts: specifications.json; physical policies: constraints.json.
// rt_wiring_rule delegates physical wiring to the existing engine.

(* rt_kind = "compute", rt_spec = "node_6a579130ec5c" *)
module compute_node_6a579130ec5c();
endmodule

(* rt_kind = "nv_switch", rt_spec = "node_6369e3b8b483" *)
module nv_switch_node_6369e3b8b483();
endmodule

(* rt_kind = "patch_panel", rt_spec = "node_d7acdd7daa42" *)
module patch_panel_node_d7acdd7daa42();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "compute_rack", rt_spec = "templates/compute_rack" *)
module template_compute_rack #(
    parameter COUNT_0 = 18,
    parameter COUNT_1 = 9
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "gb200_tray_s0_{i}", rt_count = "integer", rt_index = i *)
    compute_node_6a579130ec5c n0_gb200_tray_s0_();
  end
  for (i = 0; i < COUNT_1; i = i + 1) begin : repeat_1
    (* rt_role = "node", rt_order = 1, rt_name = "nvswitch_tray_s1_{i}", rt_count = "integer", rt_index = i *)
    nv_switch_node_6369e3b8b483 n1_nvswitch_tray_s1_();
  end
  (* rt_role = "node", rt_order = 2, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_d7acdd7daa42 n2_pp1();
endmodule

(* rt_kind = "patch_panel", rt_spec = "node_fdc772e9ba91" *)
module patch_panel_node_fdc772e9ba91();
endmodule

(* rt_kind = "switch", rt_spec = "node_89baff360ac5" *)
module switch_node_89baff360ac5();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "leaf_rack", rt_spec = "templates/leaf_rack" *)
module template_leaf_rack #(
    parameter COUNT_1 = 8
)();
  genvar i;
  (* rt_role = "node", rt_order = 0, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_fdc772e9ba91 n0_pp1();
  for (i = 0; i < COUNT_1; i = i + 1) begin : repeat_1
    (* rt_role = "node", rt_order = 1, rt_name = "leaf{i}", rt_count = "integer", rt_index = i *)
    switch_node_89baff360ac5 n1_leaf();
  end
endmodule

(* rt_kind = "switch", rt_spec = "node_13a16189a12e" *)
module switch_node_13a16189a12e();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "spine_rack", rt_spec = "templates/spine_rack" *)
module template_spine_rack #(
    parameter COUNT_0 = 8
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "spine{i}", rt_count = "integer", rt_index = i *)
    switch_node_13a16189a12e n0_spine();
  end
endmodule

(* rt_kind = "rack", rt_spec = "node_720cbe118b7f" *)
module rack_node_720cbe118b7f();
  (* rt_role = "template" *)
  template_compute_rack contents();
endmodule

(* rt_kind = "rack", rt_spec = "node_917af05bf63c" *)
module rack_node_917af05bf63c();
  (* rt_role = "template" *)
  template_leaf_rack contents();
endmodule

(* rt_kind = "row", rt_spec = "node_a8a0c0fc8cac" *)
module row_node_a8a0c0fc8cac #(
    parameter COUNT_0 = 16,
    parameter COUNT_1 = 5
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  for (i = 0; i < COUNT_1; i = i + 1) begin : repeat_1
    (* rt_role = "node", rt_order = 1, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_917af05bf63c n1_LEAF_RACK_();
  end
endmodule

(* rt_kind = "rack", rt_spec = "node_e74789dd08ea" *)
module rack_node_e74789dd08ea();
  (* rt_role = "template" *)
  template_spine_rack contents();
endmodule

(* rt_kind = "row", rt_spec = "node_ebaa38e10836" *)
module row_node_ebaa38e10836 #(
    parameter COUNT_0 = 10
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_9e93977152e0" *)
module plane_node_9e93977152e0();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_ebaa38e10836 n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_c36645a63ab9" *)
module row_node_c36645a63ab9 #(
    parameter COUNT_0 = 10
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_b35933c42df7" *)
module plane_node_b35933c42df7();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_c36645a63ab9 n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_7d25d380940f" *)
module row_node_7d25d380940f #(
    parameter COUNT_0 = 10
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_319d7044328a" *)
module plane_node_319d7044328a();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_7d25d380940f n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_c49dae016db3" *)
module row_node_c49dae016db3 #(
    parameter COUNT_0 = 10
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_bc961fd1050f" *)
module plane_node_bc961fd1050f();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_c49dae016db3 n0_SPINE_ROW();
endmodule

(* rt_kind = "hall", rt_spec = "node_fabf72170ff2" *)
module hall_node_fabf72170ff2 #(
    parameter COUNT_0 = 16
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "ROW_{i}", rt_count = "integer", rt_index = i *)
    row_node_a8a0c0fc8cac n0_ROW_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "PLANE_0", rt_count = "null" *)
  plane_node_9e93977152e0 n1_PLANE_0();
  (* rt_role = "node", rt_order = 2, rt_name = "PLANE_1", rt_count = "null" *)
  plane_node_b35933c42df7 n2_PLANE_1();
  (* rt_role = "node", rt_order = 3, rt_name = "PLANE_2", rt_count = "null" *)
  plane_node_319d7044328a n3_PLANE_2();
  (* rt_role = "node", rt_order = 4, rt_name = "PLANE_3", rt_count = "null" *)
  plane_node_bc961fd1050f n4_PLANE_3();
endmodule

(* rt_kind = "floor", rt_spec = "node_f5b08f98424c" *)
module floor_node_f5b08f98424c #(
    parameter COUNT_0 = 16
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "HALL_{i}", rt_count = "integer", rt_index = i *)
    hall_node_fabf72170ff2 n0_HALL_();
  end
endmodule

(* rt_kind = "datacenter", rt_spec = "node_2249fae5efc1" *)
module datacenter_node_2249fae5efc1 #(
    parameter COUNT_0 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "FLOOR_{i}", rt_count = "integer", rt_index = i *)
    floor_node_f5b08f98424c n0_FLOOR_();
  end
endmodule

(* rt_role = "design" *)
module design();
  (* rt_role = "node", rt_order = 0, rt_name = "DC", rt_count = "null" *)
  datacenter_node_2249fae5efc1 n0_DC();
  (* rt_role = "definition" *)
  template_compute_rack definition_0();
  (* rt_role = "definition" *)
  template_leaf_rack definition_1();
  (* rt_role = "definition" *)
  template_spine_rack definition_2();
endmodule
