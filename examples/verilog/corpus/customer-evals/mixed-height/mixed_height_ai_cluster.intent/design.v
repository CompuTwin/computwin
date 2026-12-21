// RackTwin module experiment: composition is elaborated by Yosys.
// Hardware facts: specifications.json; physical policies: constraints.json.
// rt_wiring_rule delegates physical wiring to the existing engine.

(* rt_kind = "compute", rt_spec = "node_19ad7054e38e" *)
module compute_node_19ad7054e38e();
endmodule

(* rt_kind = "compute", rt_spec = "node_6e4c0c2bb83f" *)
module compute_node_6e4c0c2bb83f();
endmodule

(* rt_kind = "patch_panel", rt_spec = "node_f878aa4c8a3f" *)
module patch_panel_node_f878aa4c8a3f();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "compute_rack", rt_spec = "templates/compute_rack" *)
module template_compute_rack #(
    parameter COUNT_0 = 4,
    parameter COUNT_1 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "gpu_4u_s0_{i}", rt_count = "integer", rt_index = i *)
    compute_node_19ad7054e38e n0_gpu_4u_s0_();
  end
  for (i = 0; i < COUNT_1; i = i + 1) begin : repeat_1
    (* rt_role = "node", rt_order = 1, rt_name = "gpu_1u_s1_{i}", rt_count = "integer", rt_index = i *)
    compute_node_6e4c0c2bb83f n1_gpu_1u_s1_();
  end
  (* rt_role = "node", rt_order = 2, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_f878aa4c8a3f n2_pp1();
endmodule

(* rt_kind = "patch_panel", rt_spec = "node_0bc46dc35356" *)
module patch_panel_node_0bc46dc35356();
endmodule

(* rt_kind = "switch", rt_spec = "node_75666b604fc0" *)
module switch_node_75666b604fc0();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "leaf_rack", rt_spec = "templates/leaf_rack" *)
module template_leaf_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_0bc46dc35356 n0_pp1();
  (* rt_role = "node", rt_order = 1, rt_name = "leaf", rt_count = "null" *)
  switch_node_75666b604fc0 n1_leaf();
endmodule

(* rt_kind = "switch", rt_spec = "node_13a16189a12e" *)
module switch_node_13a16189a12e();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "spine_rack", rt_spec = "templates/spine_rack" *)
module template_spine_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "spine", rt_count = "null" *)
  switch_node_13a16189a12e n0_spine();
endmodule

(* rt_kind = "rack", rt_spec = "node_720cbe118b7f" *)
module rack_node_720cbe118b7f();
  (* rt_role = "template" *)
  template_compute_rack contents();
endmodule

(* rt_kind = "rack", rt_spec = "node_5c3e4cc22236" *)
module rack_node_5c3e4cc22236();
  (* rt_role = "template" *)
  template_leaf_rack contents();
endmodule

(* rt_kind = "row", rt_spec = "node_50c781145a1c" *)
module row_node_50c781145a1c #(
    parameter COUNT_0 = 4,
    parameter COUNT_1 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  for (i = 0; i < COUNT_1; i = i + 1) begin : repeat_1
    (* rt_role = "node", rt_order = 1, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_5c3e4cc22236 n1_LEAF_RACK_();
  end
endmodule

(* rt_kind = "rack", rt_spec = "node_e74789dd08ea" *)
module rack_node_e74789dd08ea();
  (* rt_role = "template" *)
  template_spine_rack contents();
endmodule

(* rt_kind = "row", rt_spec = "node_2fa76b7f2042" *)
module row_node_2fa76b7f2042 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "hall", rt_spec = "node_2a737f0e306c" *)
module hall_node_2a737f0e306c #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "ROW_{i}", rt_count = "integer", rt_index = i *)
    row_node_50c781145a1c n0_ROW_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_2fa76b7f2042 n1_SPINE_ROW();
endmodule

(* rt_kind = "datacenter", rt_spec = "node_32205e81b740" *)
module datacenter_node_32205e81b740();
  (* rt_role = "node", rt_order = 0, rt_name = "HALL", rt_count = "null" *)
  hall_node_2a737f0e306c n0_HALL();
endmodule

(* rt_role = "design" *)
module design();
  (* rt_role = "node", rt_order = 0, rt_name = "DC", rt_count = "null" *)
  datacenter_node_32205e81b740 n0_DC();
  (* rt_role = "definition" *)
  template_compute_rack definition_0();
  (* rt_role = "definition" *)
  template_leaf_rack definition_1();
  (* rt_role = "definition" *)
  template_spine_rack definition_2();
endmodule
