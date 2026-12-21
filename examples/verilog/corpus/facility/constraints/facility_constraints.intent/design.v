// RackTwin module experiment: composition is elaborated by Yosys.
// Hardware facts: specifications.json; physical policies: constraints.json.
// rt_wiring_rule delegates physical wiring to the existing engine.

(* rt_kind = "compute", rt_spec = "node_bda535d9f77d" *)
module compute_node_bda535d9f77d();
endmodule

(* rt_kind = "patch_panel", rt_spec = "node_d347ed98cba2" *)
module patch_panel_node_d347ed98cba2();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "compute_rack", rt_spec = "templates/compute_rack" *)
module template_compute_rack #(
    parameter COUNT_0 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "compute_tray_s0_{i}", rt_count = "integer", rt_index = i *)
    compute_node_bda535d9f77d n0_compute_tray_s0_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_d347ed98cba2 n1_pp1();
endmodule

(* rt_kind = "switch", rt_spec = "node_b213e0668ae9" *)
module switch_node_b213e0668ae9();
endmodule

(* rt_kind = "patch_panel", rt_spec = "node_4c80a4c492f1" *)
module patch_panel_node_4c80a4c492f1();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "leaf_rack", rt_spec = "templates/leaf_rack" *)
module template_leaf_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "leaf", rt_count = "null" *)
  switch_node_b213e0668ae9 n0_leaf();
  (* rt_role = "node", rt_order = 1, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_4c80a4c492f1 n1_pp1();
endmodule

(* rt_kind = "switch", rt_spec = "node_59db96720e0a" *)
module switch_node_59db96720e0a();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "spine_rack", rt_spec = "templates/spine_rack" *)
module template_spine_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "spine", rt_count = "null" *)
  switch_node_59db96720e0a n0_spine();
endmodule

(* rt_kind = "rack", rt_spec = "node_930e45fecf31" *)
module rack_node_930e45fecf31();
  (* rt_role = "template" *)
  template_compute_rack contents();
endmodule

(* rt_kind = "row", rt_spec = "node_d7137fdf071f" *)
module row_node_d7137fdf071f #(
    parameter COUNT_0 = 8
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_930e45fecf31 n0_RACK_();
  end
endmodule

(* rt_kind = "rack", rt_spec = "node_4614faea72f5" *)
module rack_node_4614faea72f5();
  (* rt_role = "template" *)
  template_leaf_rack contents();
endmodule

(* rt_kind = "row", rt_spec = "node_84d35c60b269" *)
module row_node_84d35c60b269 #(
    parameter COUNT_0 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_4614faea72f5 n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "rack", rt_spec = "node_9d0852df3858" *)
module rack_node_9d0852df3858();
  (* rt_role = "template" *)
  template_spine_rack contents();
endmodule

(* rt_kind = "row", rt_spec = "node_0e2c5b1aa44b" *)
module row_node_0e2c5b1aa44b #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_9d0852df3858 n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "hall", rt_spec = "node_94cd98644be4" *)
module hall_node_94cd98644be4 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "ROW_{i}", rt_count = "integer", rt_index = i *)
    row_node_d7137fdf071f n0_ROW_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "LEAF_ROW", rt_count = "null" *)
  row_node_84d35c60b269 n1_LEAF_ROW();
  (* rt_role = "node", rt_order = 2, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_0e2c5b1aa44b n2_SPINE_ROW();
endmodule

(* rt_kind = "datacenter", rt_spec = "node_2fa722b50397" *)
module datacenter_node_2fa722b50397();
  (* rt_role = "node", rt_order = 0, rt_name = "HALL", rt_count = "null" *)
  hall_node_94cd98644be4 n0_HALL();
endmodule

(* rt_role = "design" *)
module design();
  (* rt_role = "node", rt_order = 0, rt_name = "DC", rt_count = "null" *)
  datacenter_node_2fa722b50397 n0_DC();
  (* rt_role = "definition" *)
  template_compute_rack definition_0();
  (* rt_role = "definition" *)
  template_leaf_rack definition_1();
  (* rt_role = "definition" *)
  template_spine_rack definition_2();
endmodule
