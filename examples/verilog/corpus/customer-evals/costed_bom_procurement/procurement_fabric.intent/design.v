// RackTwin module experiment: composition is elaborated by Yosys.
// Hardware facts: specifications.json; physical policies: constraints.json.
// rt_wiring_rule delegates physical wiring to the existing engine.

(* rt_kind = "compute", rt_spec = "node_1a478081ec5c" *)
module compute_node_1a478081ec5c();
endmodule

(* rt_kind = "patch_panel", rt_spec = "node_aaaa53ad121c" *)
module patch_panel_node_aaaa53ad121c();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "compute_rack", rt_spec = "templates/compute_rack" *)
module template_compute_rack #(
    parameter COUNT_0 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "server_2nic_s0_{i}", rt_count = "integer", rt_index = i *)
    compute_node_1a478081ec5c n0_server_2nic_s0_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_aaaa53ad121c n1_pp1();
endmodule

(* rt_kind = "patch_panel", rt_spec = "node_e45401d08bfe" *)
module patch_panel_node_e45401d08bfe();
endmodule

(* rt_kind = "switch", rt_spec = "node_167895e00475" *)
module switch_node_167895e00475();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "leaf_rack", rt_spec = "templates/leaf_rack" *)
module template_leaf_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_e45401d08bfe n0_pp1();
  (* rt_role = "node", rt_order = 1, rt_name = "leaf", rt_count = "null" *)
  switch_node_167895e00475 n1_leaf();
endmodule

(* rt_kind = "switch", rt_spec = "node_1a4f19fed9e8" *)
module switch_node_1a4f19fed9e8();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "spine_rack", rt_spec = "templates/spine_rack" *)
module template_spine_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "spine", rt_count = "null" *)
  switch_node_1a4f19fed9e8 n0_spine();
endmodule

(* rt_kind = "rack", rt_spec = "node_720cbe118b7f" *)
module rack_node_720cbe118b7f();
  (* rt_role = "template" *)
  template_compute_rack contents();
endmodule

(* rt_kind = "row", rt_spec = "node_370ca4e416f1" *)
module row_node_370ca4e416f1 #(
    parameter COUNT_0 = 4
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

(* rt_kind = "plane", rt_spec = "node_e306266601d5" *)
module plane_node_e306266601d5 #(
    parameter COUNT_0 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_ec15b4795190" *)
module plane_node_ec15b4795190 #(
    parameter COUNT_0 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_1f59ebf716de n0_LEAF_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_4b29d7b67fd3" *)
module row_node_4b29d7b67fd3();
  (* rt_role = "node", rt_order = 0, rt_name = "LEAF_PLANE_0", rt_count = "null" *)
  plane_node_e306266601d5 n0_LEAF_PLANE_0();
  (* rt_role = "node", rt_order = 1, rt_name = "LEAF_PLANE_1", rt_count = "null" *)
  plane_node_ec15b4795190 n1_LEAF_PLANE_1();
endmodule

(* rt_kind = "rack", rt_spec = "node_e74789dd08ea" *)
module rack_node_e74789dd08ea();
  (* rt_role = "template" *)
  template_spine_rack contents();
endmodule

(* rt_kind = "row", rt_spec = "node_841293702144" *)
module row_node_841293702144 #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_8f0814e5916e" *)
module plane_node_8f0814e5916e();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_841293702144 n0_SPINE_ROW();
endmodule

(* rt_kind = "row", rt_spec = "node_a8b2e7d12f9f" *)
module row_node_a8b2e7d12f9f #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "SPINE_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_e74789dd08ea n0_SPINE_RACK_();
  end
endmodule

(* rt_kind = "plane", rt_spec = "node_10398059a494" *)
module plane_node_10398059a494();
  (* rt_role = "node", rt_order = 0, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_a8b2e7d12f9f n0_SPINE_ROW();
endmodule

(* rt_kind = "hall", rt_spec = "node_7fc1e30bf272" *)
module hall_node_7fc1e30bf272 #(
    parameter COUNT_0 = 1
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "ROW_{i}", rt_count = "integer", rt_index = i *)
    row_node_370ca4e416f1 n0_ROW_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "LEAF_ROW", rt_count = "null" *)
  row_node_4b29d7b67fd3 n1_LEAF_ROW();
  (* rt_role = "node", rt_order = 2, rt_name = "PLANE_0", rt_count = "null" *)
  plane_node_8f0814e5916e n2_PLANE_0();
  (* rt_role = "node", rt_order = 3, rt_name = "PLANE_1", rt_count = "null" *)
  plane_node_10398059a494 n3_PLANE_1();
endmodule

(* rt_kind = "datacenter", rt_spec = "node_15b550474235" *)
module datacenter_node_15b550474235();
  (* rt_role = "node", rt_order = 0, rt_name = "HALL", rt_count = "null" *)
  hall_node_7fc1e30bf272 n0_HALL();
endmodule

(* rt_role = "design" *)
module design();
  (* rt_role = "node", rt_order = 0, rt_name = "DC", rt_count = "null" *)
  datacenter_node_15b550474235 n0_DC();
  (* rt_role = "definition" *)
  template_compute_rack definition_0();
  (* rt_role = "definition" *)
  template_leaf_rack definition_1();
  (* rt_role = "definition" *)
  template_spine_rack definition_2();
endmodule
