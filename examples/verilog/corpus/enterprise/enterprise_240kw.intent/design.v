// RackTwin module experiment: composition is elaborated by Yosys.
// Hardware facts: specifications.json; physical policies: constraints.json.
// rt_wiring_rule delegates physical wiring to the existing engine.

(* rt_kind = "compute", rt_spec = "node_b1b611e205da" *)
module compute_node_b1b611e205da();
endmodule

(* rt_kind = "patch_panel", rt_spec = "node_373124af8805" *)
module patch_panel_node_373124af8805();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "compute_rack", rt_spec = "templates/compute_rack" *)
module template_compute_rack #(
    parameter COUNT_0 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "server_1u_s0_{i}", rt_count = "integer", rt_index = i *)
    compute_node_b1b611e205da n0_server_1u_s0_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_373124af8805 n1_pp1();
endmodule

(* rt_kind = "patch_panel", rt_spec = "node_e45401d08bfe" *)
module patch_panel_node_e45401d08bfe();
endmodule

(* rt_kind = "switch", rt_spec = "node_38af4ffcceb2" *)
module switch_node_38af4ffcceb2();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "leaf_rack", rt_spec = "templates/leaf_rack" *)
module template_leaf_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_e45401d08bfe n0_pp1();
  (* rt_role = "node", rt_order = 1, rt_name = "leaf", rt_count = "null" *)
  switch_node_38af4ffcceb2 n1_leaf();
endmodule

(* rt_kind = "switch", rt_spec = "node_d16ec4a7404c" *)
module switch_node_d16ec4a7404c();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "spine_rack", rt_spec = "templates/spine_rack" *)
module template_spine_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "spine", rt_count = "null" *)
  switch_node_d16ec4a7404c n0_spine();
endmodule

(* rt_kind = "rack", rt_spec = "node_720cbe118b7f" *)
module rack_node_720cbe118b7f();
  (* rt_role = "template" *)
  template_compute_rack contents();
endmodule

(* rt_kind = "rack", rt_spec = "node_0987f1e54995" *)
module rack_node_0987f1e54995();
  (* rt_role = "template" *)
  template_leaf_rack contents();
endmodule

(* rt_kind = "row", rt_spec = "node_ccac00bb8954" *)
module row_node_ccac00bb8954 #(
    parameter COUNT_0 = 10,
    parameter COUNT_1 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  for (i = 0; i < COUNT_1; i = i + 1) begin : repeat_1
    (* rt_role = "node", rt_order = 1, rt_name = "LEAF_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_0987f1e54995 n1_LEAF_RACK_();
  end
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

(* rt_kind = "hall", rt_spec = "node_17d2ae11893a" *)
module hall_node_17d2ae11893a #(
    parameter COUNT_0 = 2
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "ROW_{i}", rt_count = "integer", rt_index = i *)
    row_node_ccac00bb8954 n0_ROW_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "SPINE_ROW", rt_count = "null" *)
  row_node_841293702144 n1_SPINE_ROW();
endmodule

(* rt_kind = "datacenter", rt_spec = "node_125e97eac268" *)
module datacenter_node_125e97eac268();
  (* rt_role = "node", rt_order = 0, rt_name = "HALL", rt_count = "null" *)
  hall_node_17d2ae11893a n0_HALL();
endmodule

(* rt_role = "design" *)
module design();
  (* rt_role = "node", rt_order = 0, rt_name = "DC", rt_count = "null" *)
  datacenter_node_125e97eac268 n0_DC();
  (* rt_role = "definition" *)
  template_compute_rack definition_0();
  (* rt_role = "definition" *)
  template_leaf_rack definition_1();
  (* rt_role = "definition" *)
  template_spine_rack definition_2();
endmodule
