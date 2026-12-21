// RackTwin module experiment: composition is elaborated by Yosys.
// Hardware facts: specifications.json; physical policies: constraints.json.
// rt_wiring_rule delegates physical wiring to the existing engine.

(* rt_kind = "compute", rt_spec = "node_1dc478b3d8d7" *)
module compute_node_1dc478b3d8d7();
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
    compute_node_1dc478b3d8d7 n0_node();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_836fcbcce55f n1_pp1();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "compute_rack_partial_4", rt_spec = "templates/compute_rack_partial_4" *)
module template_compute_rack_partial_4 #(
    parameter COUNT_0 = 4
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "node{i}", rt_count = "integer", rt_index = i *)
    compute_node_1dc478b3d8d7 n0_node();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_836fcbcce55f n1_pp1();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "compute_rack_partial_5", rt_spec = "templates/compute_rack_partial_5" *)
module template_compute_rack_partial_5 #(
    parameter COUNT_0 = 5
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "node{i}", rt_count = "integer", rt_index = i *)
    compute_node_1dc478b3d8d7 n0_node();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_836fcbcce55f n1_pp1();
endmodule

(* rt_kind = "switch", rt_spec = "node_55656835f42a" *)
module switch_node_55656835f42a();
endmodule

(* rt_kind = "patch_panel", rt_spec = "node_d3964e2ccd09" *)
module patch_panel_node_d3964e2ccd09();
endmodule

(* rt_role = "definition", rt_collection = "templates", rt_key = "group_switch_rack", rt_spec = "templates/group_switch_rack" *)
module template_group_switch_rack();
  (* rt_role = "node", rt_order = 0, rt_name = "group", rt_count = "null" *)
  switch_node_55656835f42a n0_group();
  (* rt_role = "node", rt_order = 1, rt_name = "pp1", rt_count = "null" *)
  patch_panel_node_d3964e2ccd09 n1_pp1();
endmodule

(* blackbox *) module rt_wiring_rule(); endmodule

(* rt_kind = "rack", rt_spec = "node_720cbe118b7f" *)
module rack_node_720cbe118b7f();
  (* rt_role = "template" *)
  template_compute_rack contents();
endmodule

(* rt_kind = "rack", rt_spec = "node_25f7153316d7" *)
module rack_node_25f7153316d7();
  (* rt_role = "template" *)
  template_compute_rack_partial_5 contents();
endmodule

(* rt_kind = "rack", rt_spec = "node_bcf7ffcf316d" *)
module rack_node_bcf7ffcf316d();
  (* rt_role = "template" *)
  template_group_switch_rack contents();
endmodule

(* rt_kind = "row", rt_spec = "node_0be1e3705d03" *)
module row_node_0be1e3705d03 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_25f7153316d7 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_349a5d414a76" *)
module row_node_349a5d414a76 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_25f7153316d7 n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "rack", rt_spec = "node_ee174a13ab2d" *)
module rack_node_ee174a13ab2d();
  (* rt_role = "template" *)
  template_compute_rack_partial_4 contents();
endmodule

(* rt_kind = "row", rt_spec = "node_b0b2e6061ed6" *)
module row_node_b0b2e6061ed6 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_ee174a13ab2d n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_a66ef5bc3c91" *)
module row_node_a66ef5bc3c91 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_ee174a13ab2d n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_8e64d8fafc37" *)
module row_node_8e64d8fafc37 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_ee174a13ab2d n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_590c81871aed" *)
module row_node_590c81871aed #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_ee174a13ab2d n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_cc44c59cfcc2" *)
module row_node_cc44c59cfcc2 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_ee174a13ab2d n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_ee659b2c8b16" *)
module row_node_ee659b2c8b16 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_ee174a13ab2d n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_fca8375e27e1" *)
module row_node_fca8375e27e1 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_ee174a13ab2d n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_c2ff86a74a7f" *)
module row_node_c2ff86a74a7f #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_ee174a13ab2d n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_539920060b7b" *)
module row_node_539920060b7b #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_ee174a13ab2d n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_b984a825277f" *)
module row_node_b984a825277f #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_ee174a13ab2d n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_caf2368aab23" *)
module row_node_caf2368aab23 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_ee174a13ab2d n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_fc7f63f3e65a" *)
module row_node_fc7f63f3e65a #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_ee174a13ab2d n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_3ca0e5a3e7d5" *)
module row_node_3ca0e5a3e7d5 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_ee174a13ab2d n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_41614a75df49" *)
module row_node_41614a75df49 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_ee174a13ab2d n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_7fbe2bbdf7ed" *)
module row_node_7fbe2bbdf7ed #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_ee174a13ab2d n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_b15586541a74" *)
module row_node_b15586541a74 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_ee174a13ab2d n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_5135fb674a14" *)
module row_node_5135fb674a14 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_ee174a13ab2d n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_cb2fc981c6a1" *)
module row_node_cb2fc981c6a1 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_ee174a13ab2d n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_862b236ddaef" *)
module row_node_862b236ddaef #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_ee174a13ab2d n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_05e86c67dd75" *)
module row_node_05e86c67dd75 #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_ee174a13ab2d n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_95f3317860cf" *)
module row_node_95f3317860cf #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_ee174a13ab2d n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "row", rt_spec = "node_889f7b77baeb" *)
module row_node_889f7b77baeb #(
    parameter COUNT_0 = 15,
    parameter COUNT_2 = 32
)();
  genvar i;
  for (i = 0; i < COUNT_0; i = i + 1) begin : repeat_0
    (* rt_role = "node", rt_order = 0, rt_name = "RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_720cbe118b7f n0_RACK_();
  end
  (* rt_role = "node", rt_order = 1, rt_name = "RACK_15", rt_count = "null" *)
  rack_node_ee174a13ab2d n1_RACK_15();
  for (i = 0; i < COUNT_2; i = i + 1) begin : repeat_2
    (* rt_role = "node", rt_order = 2, rt_name = "SWITCH_RACK_{i}", rt_count = "integer", rt_index = i *)
    rack_node_bcf7ffcf316d n2_SWITCH_RACK_();
  end
endmodule

(* rt_kind = "hall", rt_spec = "node_ce4c88d51fe1" *)
module hall_node_ce4c88d51fe1();
  (* rt_role = "node", rt_order = 0, rt_name = "GROUP_0", rt_count = "null" *)
  row_node_0be1e3705d03 n0_GROUP_0();
  (* rt_role = "node", rt_order = 1, rt_name = "GROUP_1", rt_count = "null" *)
  row_node_349a5d414a76 n1_GROUP_1();
  (* rt_role = "node", rt_order = 2, rt_name = "GROUP_2", rt_count = "null" *)
  row_node_b0b2e6061ed6 n2_GROUP_2();
  (* rt_role = "node", rt_order = 3, rt_name = "GROUP_3", rt_count = "null" *)
  row_node_a66ef5bc3c91 n3_GROUP_3();
  (* rt_role = "node", rt_order = 4, rt_name = "GROUP_4", rt_count = "null" *)
  row_node_8e64d8fafc37 n4_GROUP_4();
  (* rt_role = "node", rt_order = 5, rt_name = "GROUP_5", rt_count = "null" *)
  row_node_590c81871aed n5_GROUP_5();
  (* rt_role = "node", rt_order = 6, rt_name = "GROUP_6", rt_count = "null" *)
  row_node_cc44c59cfcc2 n6_GROUP_6();
  (* rt_role = "node", rt_order = 7, rt_name = "GROUP_7", rt_count = "null" *)
  row_node_ee659b2c8b16 n7_GROUP_7();
  (* rt_role = "node", rt_order = 8, rt_name = "GROUP_8", rt_count = "null" *)
  row_node_fca8375e27e1 n8_GROUP_8();
  (* rt_role = "node", rt_order = 9, rt_name = "GROUP_9", rt_count = "null" *)
  row_node_c2ff86a74a7f n9_GROUP_9();
  (* rt_role = "node", rt_order = 10, rt_name = "GROUP_10", rt_count = "null" *)
  row_node_539920060b7b n10_GROUP_10();
  (* rt_role = "node", rt_order = 11, rt_name = "GROUP_11", rt_count = "null" *)
  row_node_b984a825277f n11_GROUP_11();
  (* rt_role = "node", rt_order = 12, rt_name = "GROUP_12", rt_count = "null" *)
  row_node_caf2368aab23 n12_GROUP_12();
  (* rt_role = "node", rt_order = 13, rt_name = "GROUP_13", rt_count = "null" *)
  row_node_fc7f63f3e65a n13_GROUP_13();
  (* rt_role = "node", rt_order = 14, rt_name = "GROUP_14", rt_count = "null" *)
  row_node_3ca0e5a3e7d5 n14_GROUP_14();
  (* rt_role = "node", rt_order = 15, rt_name = "GROUP_15", rt_count = "null" *)
  row_node_41614a75df49 n15_GROUP_15();
  (* rt_role = "node", rt_order = 16, rt_name = "GROUP_16", rt_count = "null" *)
  row_node_7fbe2bbdf7ed n16_GROUP_16();
  (* rt_role = "node", rt_order = 17, rt_name = "GROUP_17", rt_count = "null" *)
  row_node_b15586541a74 n17_GROUP_17();
  (* rt_role = "node", rt_order = 18, rt_name = "GROUP_18", rt_count = "null" *)
  row_node_5135fb674a14 n18_GROUP_18();
  (* rt_role = "node", rt_order = 19, rt_name = "GROUP_19", rt_count = "null" *)
  row_node_cb2fc981c6a1 n19_GROUP_19();
  (* rt_role = "node", rt_order = 20, rt_name = "GROUP_20", rt_count = "null" *)
  row_node_862b236ddaef n20_GROUP_20();
  (* rt_role = "node", rt_order = 21, rt_name = "GROUP_21", rt_count = "null" *)
  row_node_05e86c67dd75 n21_GROUP_21();
  (* rt_role = "node", rt_order = 22, rt_name = "GROUP_22", rt_count = "null" *)
  row_node_95f3317860cf n22_GROUP_22();
  (* rt_role = "node", rt_order = 23, rt_name = "GROUP_23", rt_count = "null" *)
  row_node_889f7b77baeb n23_GROUP_23();
endmodule

(* rt_kind = "datacenter", rt_spec = "node_b2b94b8af347" *)
module datacenter_node_b2b94b8af347();
  (* rt_role = "node", rt_order = 0, rt_name = "HALL", rt_count = "null" *)
  hall_node_ce4c88d51fe1 n0_HALL();
endmodule

(* rt_role = "design" *)
module design();
  (* rt_role = "node", rt_order = 0, rt_name = "DC", rt_count = "null" *)
  datacenter_node_b2b94b8af347 n0_DC();
  (* rt_role = "definition" *)
  template_compute_rack definition_0();
  (* rt_role = "definition" *)
  template_compute_rack_partial_4 definition_1();
  (* rt_role = "definition" *)
  template_compute_rack_partial_5 definition_2();
  (* rt_role = "definition" *)
  template_group_switch_rack definition_3();
  (* rt_role = "connection", rt_spec = "connection_0", rt_order = 0, rt_name = "intra-group-mesh", rt_pattern = "full_mesh", rt_from = "DC/HALL/GROUP_*/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_*/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_0();
  (* rt_role = "connection", rt_spec = "connection_1", rt_order = 1, rt_name = "inter-group-0-1", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_1();
  (* rt_role = "connection", rt_spec = "connection_2", rt_order = 2, rt_name = "inter-group-0-2", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_2();
  (* rt_role = "connection", rt_spec = "connection_3", rt_order = 3, rt_name = "inter-group-0-3", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_3();
  (* rt_role = "connection", rt_spec = "connection_4", rt_order = 4, rt_name = "inter-group-0-4", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_4();
  (* rt_role = "connection", rt_spec = "connection_5", rt_order = 5, rt_name = "inter-group-0-5", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_5();
  (* rt_role = "connection", rt_spec = "connection_6", rt_order = 6, rt_name = "inter-group-0-6", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_6();
  (* rt_role = "connection", rt_spec = "connection_7", rt_order = 7, rt_name = "inter-group-0-7", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_7();
  (* rt_role = "connection", rt_spec = "connection_8", rt_order = 8, rt_name = "inter-group-0-8", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_8();
  (* rt_role = "connection", rt_spec = "connection_9", rt_order = 9, rt_name = "inter-group-0-9", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_9();
  (* rt_role = "connection", rt_spec = "connection_10", rt_order = 10, rt_name = "inter-group-0-10", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_10();
  (* rt_role = "connection", rt_spec = "connection_11", rt_order = 11, rt_name = "inter-group-0-11", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_11();
  (* rt_role = "connection", rt_spec = "connection_12", rt_order = 12, rt_name = "inter-group-0-12", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_12();
  (* rt_role = "connection", rt_spec = "connection_13", rt_order = 13, rt_name = "inter-group-0-13", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_13();
  (* rt_role = "connection", rt_spec = "connection_14", rt_order = 14, rt_name = "inter-group-0-14", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_14();
  (* rt_role = "connection", rt_spec = "connection_15", rt_order = 15, rt_name = "inter-group-0-15", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_15();
  (* rt_role = "connection", rt_spec = "connection_16", rt_order = 16, rt_name = "inter-group-0-16", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_16();
  (* rt_role = "connection", rt_spec = "connection_17", rt_order = 17, rt_name = "inter-group-0-17", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_17();
  (* rt_role = "connection", rt_spec = "connection_18", rt_order = 18, rt_name = "inter-group-0-18", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_18();
  (* rt_role = "connection", rt_spec = "connection_19", rt_order = 19, rt_name = "inter-group-0-19", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_19();
  (* rt_role = "connection", rt_spec = "connection_20", rt_order = 20, rt_name = "inter-group-0-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_20();
  (* rt_role = "connection", rt_spec = "connection_21", rt_order = 21, rt_name = "inter-group-0-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_21();
  (* rt_role = "connection", rt_spec = "connection_22", rt_order = 22, rt_name = "inter-group-0-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_22();
  (* rt_role = "connection", rt_spec = "connection_23", rt_order = 23, rt_name = "inter-group-0-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_0/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_23();
  (* rt_role = "connection", rt_spec = "connection_24", rt_order = 24, rt_name = "inter-group-1-2", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_24();
  (* rt_role = "connection", rt_spec = "connection_25", rt_order = 25, rt_name = "inter-group-1-3", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_25();
  (* rt_role = "connection", rt_spec = "connection_26", rt_order = 26, rt_name = "inter-group-1-4", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_26();
  (* rt_role = "connection", rt_spec = "connection_27", rt_order = 27, rt_name = "inter-group-1-5", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_27();
  (* rt_role = "connection", rt_spec = "connection_28", rt_order = 28, rt_name = "inter-group-1-6", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_28();
  (* rt_role = "connection", rt_spec = "connection_29", rt_order = 29, rt_name = "inter-group-1-7", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_29();
  (* rt_role = "connection", rt_spec = "connection_30", rt_order = 30, rt_name = "inter-group-1-8", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_30();
  (* rt_role = "connection", rt_spec = "connection_31", rt_order = 31, rt_name = "inter-group-1-9", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_31();
  (* rt_role = "connection", rt_spec = "connection_32", rt_order = 32, rt_name = "inter-group-1-10", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_32();
  (* rt_role = "connection", rt_spec = "connection_33", rt_order = 33, rt_name = "inter-group-1-11", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_33();
  (* rt_role = "connection", rt_spec = "connection_34", rt_order = 34, rt_name = "inter-group-1-12", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_34();
  (* rt_role = "connection", rt_spec = "connection_35", rt_order = 35, rt_name = "inter-group-1-13", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_35();
  (* rt_role = "connection", rt_spec = "connection_36", rt_order = 36, rt_name = "inter-group-1-14", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_36();
  (* rt_role = "connection", rt_spec = "connection_37", rt_order = 37, rt_name = "inter-group-1-15", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_37();
  (* rt_role = "connection", rt_spec = "connection_38", rt_order = 38, rt_name = "inter-group-1-16", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_38();
  (* rt_role = "connection", rt_spec = "connection_39", rt_order = 39, rt_name = "inter-group-1-17", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_39();
  (* rt_role = "connection", rt_spec = "connection_40", rt_order = 40, rt_name = "inter-group-1-18", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_40();
  (* rt_role = "connection", rt_spec = "connection_41", rt_order = 41, rt_name = "inter-group-1-19", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_41();
  (* rt_role = "connection", rt_spec = "connection_42", rt_order = 42, rt_name = "inter-group-1-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_42();
  (* rt_role = "connection", rt_spec = "connection_43", rt_order = 43, rt_name = "inter-group-1-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_43();
  (* rt_role = "connection", rt_spec = "connection_44", rt_order = 44, rt_name = "inter-group-1-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_44();
  (* rt_role = "connection", rt_spec = "connection_45", rt_order = 45, rt_name = "inter-group-1-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_1/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_45();
  (* rt_role = "connection", rt_spec = "connection_46", rt_order = 46, rt_name = "inter-group-2-3", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_46();
  (* rt_role = "connection", rt_spec = "connection_47", rt_order = 47, rt_name = "inter-group-2-4", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_47();
  (* rt_role = "connection", rt_spec = "connection_48", rt_order = 48, rt_name = "inter-group-2-5", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_48();
  (* rt_role = "connection", rt_spec = "connection_49", rt_order = 49, rt_name = "inter-group-2-6", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_49();
  (* rt_role = "connection", rt_spec = "connection_50", rt_order = 50, rt_name = "inter-group-2-7", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_50();
  (* rt_role = "connection", rt_spec = "connection_51", rt_order = 51, rt_name = "inter-group-2-8", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_51();
  (* rt_role = "connection", rt_spec = "connection_52", rt_order = 52, rt_name = "inter-group-2-9", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_52();
  (* rt_role = "connection", rt_spec = "connection_53", rt_order = 53, rt_name = "inter-group-2-10", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_53();
  (* rt_role = "connection", rt_spec = "connection_54", rt_order = 54, rt_name = "inter-group-2-11", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_54();
  (* rt_role = "connection", rt_spec = "connection_55", rt_order = 55, rt_name = "inter-group-2-12", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_55();
  (* rt_role = "connection", rt_spec = "connection_56", rt_order = 56, rt_name = "inter-group-2-13", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_56();
  (* rt_role = "connection", rt_spec = "connection_57", rt_order = 57, rt_name = "inter-group-2-14", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_57();
  (* rt_role = "connection", rt_spec = "connection_58", rt_order = 58, rt_name = "inter-group-2-15", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_58();
  (* rt_role = "connection", rt_spec = "connection_59", rt_order = 59, rt_name = "inter-group-2-16", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_59();
  (* rt_role = "connection", rt_spec = "connection_60", rt_order = 60, rt_name = "inter-group-2-17", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_60();
  (* rt_role = "connection", rt_spec = "connection_61", rt_order = 61, rt_name = "inter-group-2-18", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_61();
  (* rt_role = "connection", rt_spec = "connection_62", rt_order = 62, rt_name = "inter-group-2-19", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_62();
  (* rt_role = "connection", rt_spec = "connection_63", rt_order = 63, rt_name = "inter-group-2-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_63();
  (* rt_role = "connection", rt_spec = "connection_64", rt_order = 64, rt_name = "inter-group-2-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_64();
  (* rt_role = "connection", rt_spec = "connection_65", rt_order = 65, rt_name = "inter-group-2-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_65();
  (* rt_role = "connection", rt_spec = "connection_66", rt_order = 66, rt_name = "inter-group-2-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_2/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_66();
  (* rt_role = "connection", rt_spec = "connection_67", rt_order = 67, rt_name = "inter-group-3-4", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_67();
  (* rt_role = "connection", rt_spec = "connection_68", rt_order = 68, rt_name = "inter-group-3-5", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_68();
  (* rt_role = "connection", rt_spec = "connection_69", rt_order = 69, rt_name = "inter-group-3-6", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_69();
  (* rt_role = "connection", rt_spec = "connection_70", rt_order = 70, rt_name = "inter-group-3-7", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_70();
  (* rt_role = "connection", rt_spec = "connection_71", rt_order = 71, rt_name = "inter-group-3-8", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_71();
  (* rt_role = "connection", rt_spec = "connection_72", rt_order = 72, rt_name = "inter-group-3-9", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_72();
  (* rt_role = "connection", rt_spec = "connection_73", rt_order = 73, rt_name = "inter-group-3-10", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_73();
  (* rt_role = "connection", rt_spec = "connection_74", rt_order = 74, rt_name = "inter-group-3-11", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_74();
  (* rt_role = "connection", rt_spec = "connection_75", rt_order = 75, rt_name = "inter-group-3-12", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_75();
  (* rt_role = "connection", rt_spec = "connection_76", rt_order = 76, rt_name = "inter-group-3-13", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_76();
  (* rt_role = "connection", rt_spec = "connection_77", rt_order = 77, rt_name = "inter-group-3-14", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_77();
  (* rt_role = "connection", rt_spec = "connection_78", rt_order = 78, rt_name = "inter-group-3-15", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_78();
  (* rt_role = "connection", rt_spec = "connection_79", rt_order = 79, rt_name = "inter-group-3-16", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_79();
  (* rt_role = "connection", rt_spec = "connection_80", rt_order = 80, rt_name = "inter-group-3-17", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_80();
  (* rt_role = "connection", rt_spec = "connection_81", rt_order = 81, rt_name = "inter-group-3-18", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_81();
  (* rt_role = "connection", rt_spec = "connection_82", rt_order = 82, rt_name = "inter-group-3-19", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_82();
  (* rt_role = "connection", rt_spec = "connection_83", rt_order = 83, rt_name = "inter-group-3-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_83();
  (* rt_role = "connection", rt_spec = "connection_84", rt_order = 84, rt_name = "inter-group-3-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_84();
  (* rt_role = "connection", rt_spec = "connection_85", rt_order = 85, rt_name = "inter-group-3-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_85();
  (* rt_role = "connection", rt_spec = "connection_86", rt_order = 86, rt_name = "inter-group-3-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_3/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_86();
  (* rt_role = "connection", rt_spec = "connection_87", rt_order = 87, rt_name = "inter-group-4-5", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_87();
  (* rt_role = "connection", rt_spec = "connection_88", rt_order = 88, rt_name = "inter-group-4-6", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_88();
  (* rt_role = "connection", rt_spec = "connection_89", rt_order = 89, rt_name = "inter-group-4-7", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_89();
  (* rt_role = "connection", rt_spec = "connection_90", rt_order = 90, rt_name = "inter-group-4-8", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_90();
  (* rt_role = "connection", rt_spec = "connection_91", rt_order = 91, rt_name = "inter-group-4-9", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_91();
  (* rt_role = "connection", rt_spec = "connection_92", rt_order = 92, rt_name = "inter-group-4-10", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_92();
  (* rt_role = "connection", rt_spec = "connection_93", rt_order = 93, rt_name = "inter-group-4-11", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_93();
  (* rt_role = "connection", rt_spec = "connection_94", rt_order = 94, rt_name = "inter-group-4-12", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_94();
  (* rt_role = "connection", rt_spec = "connection_95", rt_order = 95, rt_name = "inter-group-4-13", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_95();
  (* rt_role = "connection", rt_spec = "connection_96", rt_order = 96, rt_name = "inter-group-4-14", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_96();
  (* rt_role = "connection", rt_spec = "connection_97", rt_order = 97, rt_name = "inter-group-4-15", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_97();
  (* rt_role = "connection", rt_spec = "connection_98", rt_order = 98, rt_name = "inter-group-4-16", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_98();
  (* rt_role = "connection", rt_spec = "connection_99", rt_order = 99, rt_name = "inter-group-4-17", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_99();
  (* rt_role = "connection", rt_spec = "connection_100", rt_order = 100, rt_name = "inter-group-4-18", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_100();
  (* rt_role = "connection", rt_spec = "connection_101", rt_order = 101, rt_name = "inter-group-4-19", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_101();
  (* rt_role = "connection", rt_spec = "connection_102", rt_order = 102, rt_name = "inter-group-4-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_102();
  (* rt_role = "connection", rt_spec = "connection_103", rt_order = 103, rt_name = "inter-group-4-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_103();
  (* rt_role = "connection", rt_spec = "connection_104", rt_order = 104, rt_name = "inter-group-4-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_104();
  (* rt_role = "connection", rt_spec = "connection_105", rt_order = 105, rt_name = "inter-group-4-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_4/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_105();
  (* rt_role = "connection", rt_spec = "connection_106", rt_order = 106, rt_name = "inter-group-5-6", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_106();
  (* rt_role = "connection", rt_spec = "connection_107", rt_order = 107, rt_name = "inter-group-5-7", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_107();
  (* rt_role = "connection", rt_spec = "connection_108", rt_order = 108, rt_name = "inter-group-5-8", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_108();
  (* rt_role = "connection", rt_spec = "connection_109", rt_order = 109, rt_name = "inter-group-5-9", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_109();
  (* rt_role = "connection", rt_spec = "connection_110", rt_order = 110, rt_name = "inter-group-5-10", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_110();
  (* rt_role = "connection", rt_spec = "connection_111", rt_order = 111, rt_name = "inter-group-5-11", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_111();
  (* rt_role = "connection", rt_spec = "connection_112", rt_order = 112, rt_name = "inter-group-5-12", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_112();
  (* rt_role = "connection", rt_spec = "connection_113", rt_order = 113, rt_name = "inter-group-5-13", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_113();
  (* rt_role = "connection", rt_spec = "connection_114", rt_order = 114, rt_name = "inter-group-5-14", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_114();
  (* rt_role = "connection", rt_spec = "connection_115", rt_order = 115, rt_name = "inter-group-5-15", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_115();
  (* rt_role = "connection", rt_spec = "connection_116", rt_order = 116, rt_name = "inter-group-5-16", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_116();
  (* rt_role = "connection", rt_spec = "connection_117", rt_order = 117, rt_name = "inter-group-5-17", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_117();
  (* rt_role = "connection", rt_spec = "connection_118", rt_order = 118, rt_name = "inter-group-5-18", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_118();
  (* rt_role = "connection", rt_spec = "connection_119", rt_order = 119, rt_name = "inter-group-5-19", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_119();
  (* rt_role = "connection", rt_spec = "connection_120", rt_order = 120, rt_name = "inter-group-5-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_120();
  (* rt_role = "connection", rt_spec = "connection_121", rt_order = 121, rt_name = "inter-group-5-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_121();
  (* rt_role = "connection", rt_spec = "connection_122", rt_order = 122, rt_name = "inter-group-5-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_122();
  (* rt_role = "connection", rt_spec = "connection_123", rt_order = 123, rt_name = "inter-group-5-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_5/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_123();
  (* rt_role = "connection", rt_spec = "connection_124", rt_order = 124, rt_name = "inter-group-6-7", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_124();
  (* rt_role = "connection", rt_spec = "connection_125", rt_order = 125, rt_name = "inter-group-6-8", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_125();
  (* rt_role = "connection", rt_spec = "connection_126", rt_order = 126, rt_name = "inter-group-6-9", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_126();
  (* rt_role = "connection", rt_spec = "connection_127", rt_order = 127, rt_name = "inter-group-6-10", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_127();
  (* rt_role = "connection", rt_spec = "connection_128", rt_order = 128, rt_name = "inter-group-6-11", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_128();
  (* rt_role = "connection", rt_spec = "connection_129", rt_order = 129, rt_name = "inter-group-6-12", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_129();
  (* rt_role = "connection", rt_spec = "connection_130", rt_order = 130, rt_name = "inter-group-6-13", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_130();
  (* rt_role = "connection", rt_spec = "connection_131", rt_order = 131, rt_name = "inter-group-6-14", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_131();
  (* rt_role = "connection", rt_spec = "connection_132", rt_order = 132, rt_name = "inter-group-6-15", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_132();
  (* rt_role = "connection", rt_spec = "connection_133", rt_order = 133, rt_name = "inter-group-6-16", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_133();
  (* rt_role = "connection", rt_spec = "connection_134", rt_order = 134, rt_name = "inter-group-6-17", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_134();
  (* rt_role = "connection", rt_spec = "connection_135", rt_order = 135, rt_name = "inter-group-6-18", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_135();
  (* rt_role = "connection", rt_spec = "connection_136", rt_order = 136, rt_name = "inter-group-6-19", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_136();
  (* rt_role = "connection", rt_spec = "connection_137", rt_order = 137, rt_name = "inter-group-6-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_137();
  (* rt_role = "connection", rt_spec = "connection_138", rt_order = 138, rt_name = "inter-group-6-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_138();
  (* rt_role = "connection", rt_spec = "connection_139", rt_order = 139, rt_name = "inter-group-6-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_139();
  (* rt_role = "connection", rt_spec = "connection_140", rt_order = 140, rt_name = "inter-group-6-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_6/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_140();
  (* rt_role = "connection", rt_spec = "connection_141", rt_order = 141, rt_name = "inter-group-7-8", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_141();
  (* rt_role = "connection", rt_spec = "connection_142", rt_order = 142, rt_name = "inter-group-7-9", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_142();
  (* rt_role = "connection", rt_spec = "connection_143", rt_order = 143, rt_name = "inter-group-7-10", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_143();
  (* rt_role = "connection", rt_spec = "connection_144", rt_order = 144, rt_name = "inter-group-7-11", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_144();
  (* rt_role = "connection", rt_spec = "connection_145", rt_order = 145, rt_name = "inter-group-7-12", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_145();
  (* rt_role = "connection", rt_spec = "connection_146", rt_order = 146, rt_name = "inter-group-7-13", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_146();
  (* rt_role = "connection", rt_spec = "connection_147", rt_order = 147, rt_name = "inter-group-7-14", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_147();
  (* rt_role = "connection", rt_spec = "connection_148", rt_order = 148, rt_name = "inter-group-7-15", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_148();
  (* rt_role = "connection", rt_spec = "connection_149", rt_order = 149, rt_name = "inter-group-7-16", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_149();
  (* rt_role = "connection", rt_spec = "connection_150", rt_order = 150, rt_name = "inter-group-7-17", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_150();
  (* rt_role = "connection", rt_spec = "connection_151", rt_order = 151, rt_name = "inter-group-7-18", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_151();
  (* rt_role = "connection", rt_spec = "connection_152", rt_order = 152, rt_name = "inter-group-7-19", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_152();
  (* rt_role = "connection", rt_spec = "connection_153", rt_order = 153, rt_name = "inter-group-7-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_153();
  (* rt_role = "connection", rt_spec = "connection_154", rt_order = 154, rt_name = "inter-group-7-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_154();
  (* rt_role = "connection", rt_spec = "connection_155", rt_order = 155, rt_name = "inter-group-7-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_155();
  (* rt_role = "connection", rt_spec = "connection_156", rt_order = 156, rt_name = "inter-group-7-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_7/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_156();
  (* rt_role = "connection", rt_spec = "connection_157", rt_order = 157, rt_name = "inter-group-8-9", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_157();
  (* rt_role = "connection", rt_spec = "connection_158", rt_order = 158, rt_name = "inter-group-8-10", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_158();
  (* rt_role = "connection", rt_spec = "connection_159", rt_order = 159, rt_name = "inter-group-8-11", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_159();
  (* rt_role = "connection", rt_spec = "connection_160", rt_order = 160, rt_name = "inter-group-8-12", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_160();
  (* rt_role = "connection", rt_spec = "connection_161", rt_order = 161, rt_name = "inter-group-8-13", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_161();
  (* rt_role = "connection", rt_spec = "connection_162", rt_order = 162, rt_name = "inter-group-8-14", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_162();
  (* rt_role = "connection", rt_spec = "connection_163", rt_order = 163, rt_name = "inter-group-8-15", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_163();
  (* rt_role = "connection", rt_spec = "connection_164", rt_order = 164, rt_name = "inter-group-8-16", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_164();
  (* rt_role = "connection", rt_spec = "connection_165", rt_order = 165, rt_name = "inter-group-8-17", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_165();
  (* rt_role = "connection", rt_spec = "connection_166", rt_order = 166, rt_name = "inter-group-8-18", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_166();
  (* rt_role = "connection", rt_spec = "connection_167", rt_order = 167, rt_name = "inter-group-8-19", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_167();
  (* rt_role = "connection", rt_spec = "connection_168", rt_order = 168, rt_name = "inter-group-8-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_168();
  (* rt_role = "connection", rt_spec = "connection_169", rt_order = 169, rt_name = "inter-group-8-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_169();
  (* rt_role = "connection", rt_spec = "connection_170", rt_order = 170, rt_name = "inter-group-8-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_170();
  (* rt_role = "connection", rt_spec = "connection_171", rt_order = 171, rt_name = "inter-group-8-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_8/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_171();
  (* rt_role = "connection", rt_spec = "connection_172", rt_order = 172, rt_name = "inter-group-9-10", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_172();
  (* rt_role = "connection", rt_spec = "connection_173", rt_order = 173, rt_name = "inter-group-9-11", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_173();
  (* rt_role = "connection", rt_spec = "connection_174", rt_order = 174, rt_name = "inter-group-9-12", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_174();
  (* rt_role = "connection", rt_spec = "connection_175", rt_order = 175, rt_name = "inter-group-9-13", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_175();
  (* rt_role = "connection", rt_spec = "connection_176", rt_order = 176, rt_name = "inter-group-9-14", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_176();
  (* rt_role = "connection", rt_spec = "connection_177", rt_order = 177, rt_name = "inter-group-9-15", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_177();
  (* rt_role = "connection", rt_spec = "connection_178", rt_order = 178, rt_name = "inter-group-9-16", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_178();
  (* rt_role = "connection", rt_spec = "connection_179", rt_order = 179, rt_name = "inter-group-9-17", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_179();
  (* rt_role = "connection", rt_spec = "connection_180", rt_order = 180, rt_name = "inter-group-9-18", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_180();
  (* rt_role = "connection", rt_spec = "connection_181", rt_order = 181, rt_name = "inter-group-9-19", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_181();
  (* rt_role = "connection", rt_spec = "connection_182", rt_order = 182, rt_name = "inter-group-9-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_182();
  (* rt_role = "connection", rt_spec = "connection_183", rt_order = 183, rt_name = "inter-group-9-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_183();
  (* rt_role = "connection", rt_spec = "connection_184", rt_order = 184, rt_name = "inter-group-9-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_184();
  (* rt_role = "connection", rt_spec = "connection_185", rt_order = 185, rt_name = "inter-group-9-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_9/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_185();
  (* rt_role = "connection", rt_spec = "connection_186", rt_order = 186, rt_name = "inter-group-10-11", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_186();
  (* rt_role = "connection", rt_spec = "connection_187", rt_order = 187, rt_name = "inter-group-10-12", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_187();
  (* rt_role = "connection", rt_spec = "connection_188", rt_order = 188, rt_name = "inter-group-10-13", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_188();
  (* rt_role = "connection", rt_spec = "connection_189", rt_order = 189, rt_name = "inter-group-10-14", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_189();
  (* rt_role = "connection", rt_spec = "connection_190", rt_order = 190, rt_name = "inter-group-10-15", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_190();
  (* rt_role = "connection", rt_spec = "connection_191", rt_order = 191, rt_name = "inter-group-10-16", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_191();
  (* rt_role = "connection", rt_spec = "connection_192", rt_order = 192, rt_name = "inter-group-10-17", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_192();
  (* rt_role = "connection", rt_spec = "connection_193", rt_order = 193, rt_name = "inter-group-10-18", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_193();
  (* rt_role = "connection", rt_spec = "connection_194", rt_order = 194, rt_name = "inter-group-10-19", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_194();
  (* rt_role = "connection", rt_spec = "connection_195", rt_order = 195, rt_name = "inter-group-10-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_195();
  (* rt_role = "connection", rt_spec = "connection_196", rt_order = 196, rt_name = "inter-group-10-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_196();
  (* rt_role = "connection", rt_spec = "connection_197", rt_order = 197, rt_name = "inter-group-10-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_197();
  (* rt_role = "connection", rt_spec = "connection_198", rt_order = 198, rt_name = "inter-group-10-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_10/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_198();
  (* rt_role = "connection", rt_spec = "connection_199", rt_order = 199, rt_name = "inter-group-11-12", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_199();
  (* rt_role = "connection", rt_spec = "connection_200", rt_order = 200, rt_name = "inter-group-11-13", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_200();
  (* rt_role = "connection", rt_spec = "connection_201", rt_order = 201, rt_name = "inter-group-11-14", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_201();
  (* rt_role = "connection", rt_spec = "connection_202", rt_order = 202, rt_name = "inter-group-11-15", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_202();
  (* rt_role = "connection", rt_spec = "connection_203", rt_order = 203, rt_name = "inter-group-11-16", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_203();
  (* rt_role = "connection", rt_spec = "connection_204", rt_order = 204, rt_name = "inter-group-11-17", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_204();
  (* rt_role = "connection", rt_spec = "connection_205", rt_order = 205, rt_name = "inter-group-11-18", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_205();
  (* rt_role = "connection", rt_spec = "connection_206", rt_order = 206, rt_name = "inter-group-11-19", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_206();
  (* rt_role = "connection", rt_spec = "connection_207", rt_order = 207, rt_name = "inter-group-11-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_207();
  (* rt_role = "connection", rt_spec = "connection_208", rt_order = 208, rt_name = "inter-group-11-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_208();
  (* rt_role = "connection", rt_spec = "connection_209", rt_order = 209, rt_name = "inter-group-11-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_209();
  (* rt_role = "connection", rt_spec = "connection_210", rt_order = 210, rt_name = "inter-group-11-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_11/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_210();
  (* rt_role = "connection", rt_spec = "connection_211", rt_order = 211, rt_name = "inter-group-12-13", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_211();
  (* rt_role = "connection", rt_spec = "connection_212", rt_order = 212, rt_name = "inter-group-12-14", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_212();
  (* rt_role = "connection", rt_spec = "connection_213", rt_order = 213, rt_name = "inter-group-12-15", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_213();
  (* rt_role = "connection", rt_spec = "connection_214", rt_order = 214, rt_name = "inter-group-12-16", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_214();
  (* rt_role = "connection", rt_spec = "connection_215", rt_order = 215, rt_name = "inter-group-12-17", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_215();
  (* rt_role = "connection", rt_spec = "connection_216", rt_order = 216, rt_name = "inter-group-12-18", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_216();
  (* rt_role = "connection", rt_spec = "connection_217", rt_order = 217, rt_name = "inter-group-12-19", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_217();
  (* rt_role = "connection", rt_spec = "connection_218", rt_order = 218, rt_name = "inter-group-12-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_218();
  (* rt_role = "connection", rt_spec = "connection_219", rt_order = 219, rt_name = "inter-group-12-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_219();
  (* rt_role = "connection", rt_spec = "connection_220", rt_order = 220, rt_name = "inter-group-12-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_220();
  (* rt_role = "connection", rt_spec = "connection_221", rt_order = 221, rt_name = "inter-group-12-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_12/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_221();
  (* rt_role = "connection", rt_spec = "connection_222", rt_order = 222, rt_name = "inter-group-13-14", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_222();
  (* rt_role = "connection", rt_spec = "connection_223", rt_order = 223, rt_name = "inter-group-13-15", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_223();
  (* rt_role = "connection", rt_spec = "connection_224", rt_order = 224, rt_name = "inter-group-13-16", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_224();
  (* rt_role = "connection", rt_spec = "connection_225", rt_order = 225, rt_name = "inter-group-13-17", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_225();
  (* rt_role = "connection", rt_spec = "connection_226", rt_order = 226, rt_name = "inter-group-13-18", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_226();
  (* rt_role = "connection", rt_spec = "connection_227", rt_order = 227, rt_name = "inter-group-13-19", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_227();
  (* rt_role = "connection", rt_spec = "connection_228", rt_order = 228, rt_name = "inter-group-13-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_228();
  (* rt_role = "connection", rt_spec = "connection_229", rt_order = 229, rt_name = "inter-group-13-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_229();
  (* rt_role = "connection", rt_spec = "connection_230", rt_order = 230, rt_name = "inter-group-13-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_230();
  (* rt_role = "connection", rt_spec = "connection_231", rt_order = 231, rt_name = "inter-group-13-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_13/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_231();
  (* rt_role = "connection", rt_spec = "connection_232", rt_order = 232, rt_name = "inter-group-14-15", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_232();
  (* rt_role = "connection", rt_spec = "connection_233", rt_order = 233, rt_name = "inter-group-14-16", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_233();
  (* rt_role = "connection", rt_spec = "connection_234", rt_order = 234, rt_name = "inter-group-14-17", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_234();
  (* rt_role = "connection", rt_spec = "connection_235", rt_order = 235, rt_name = "inter-group-14-18", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_235();
  (* rt_role = "connection", rt_spec = "connection_236", rt_order = 236, rt_name = "inter-group-14-19", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_236();
  (* rt_role = "connection", rt_spec = "connection_237", rt_order = 237, rt_name = "inter-group-14-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_237();
  (* rt_role = "connection", rt_spec = "connection_238", rt_order = 238, rt_name = "inter-group-14-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_238();
  (* rt_role = "connection", rt_spec = "connection_239", rt_order = 239, rt_name = "inter-group-14-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_239();
  (* rt_role = "connection", rt_spec = "connection_240", rt_order = 240, rt_name = "inter-group-14-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_14/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_240();
  (* rt_role = "connection", rt_spec = "connection_241", rt_order = 241, rt_name = "inter-group-15-16", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_241();
  (* rt_role = "connection", rt_spec = "connection_242", rt_order = 242, rt_name = "inter-group-15-17", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_242();
  (* rt_role = "connection", rt_spec = "connection_243", rt_order = 243, rt_name = "inter-group-15-18", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_243();
  (* rt_role = "connection", rt_spec = "connection_244", rt_order = 244, rt_name = "inter-group-15-19", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_244();
  (* rt_role = "connection", rt_spec = "connection_245", rt_order = 245, rt_name = "inter-group-15-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_245();
  (* rt_role = "connection", rt_spec = "connection_246", rt_order = 246, rt_name = "inter-group-15-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_246();
  (* rt_role = "connection", rt_spec = "connection_247", rt_order = 247, rt_name = "inter-group-15-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_247();
  (* rt_role = "connection", rt_spec = "connection_248", rt_order = 248, rt_name = "inter-group-15-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_15/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_248();
  (* rt_role = "connection", rt_spec = "connection_249", rt_order = 249, rt_name = "inter-group-16-17", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_249();
  (* rt_role = "connection", rt_spec = "connection_250", rt_order = 250, rt_name = "inter-group-16-18", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_250();
  (* rt_role = "connection", rt_spec = "connection_251", rt_order = 251, rt_name = "inter-group-16-19", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_251();
  (* rt_role = "connection", rt_spec = "connection_252", rt_order = 252, rt_name = "inter-group-16-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_252();
  (* rt_role = "connection", rt_spec = "connection_253", rt_order = 253, rt_name = "inter-group-16-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_253();
  (* rt_role = "connection", rt_spec = "connection_254", rt_order = 254, rt_name = "inter-group-16-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_254();
  (* rt_role = "connection", rt_spec = "connection_255", rt_order = 255, rt_name = "inter-group-16-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_16/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_255();
  (* rt_role = "connection", rt_spec = "connection_256", rt_order = 256, rt_name = "inter-group-17-18", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_256();
  (* rt_role = "connection", rt_spec = "connection_257", rt_order = 257, rt_name = "inter-group-17-19", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_257();
  (* rt_role = "connection", rt_spec = "connection_258", rt_order = 258, rt_name = "inter-group-17-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_258();
  (* rt_role = "connection", rt_spec = "connection_259", rt_order = 259, rt_name = "inter-group-17-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_259();
  (* rt_role = "connection", rt_spec = "connection_260", rt_order = 260, rt_name = "inter-group-17-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_260();
  (* rt_role = "connection", rt_spec = "connection_261", rt_order = 261, rt_name = "inter-group-17-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_17/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_261();
  (* rt_role = "connection", rt_spec = "connection_262", rt_order = 262, rt_name = "inter-group-18-19", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_262();
  (* rt_role = "connection", rt_spec = "connection_263", rt_order = 263, rt_name = "inter-group-18-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_263();
  (* rt_role = "connection", rt_spec = "connection_264", rt_order = 264, rt_name = "inter-group-18-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_264();
  (* rt_role = "connection", rt_spec = "connection_265", rt_order = 265, rt_name = "inter-group-18-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_265();
  (* rt_role = "connection", rt_spec = "connection_266", rt_order = 266, rt_name = "inter-group-18-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_18/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_266();
  (* rt_role = "connection", rt_spec = "connection_267", rt_order = 267, rt_name = "inter-group-19-20", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_267();
  (* rt_role = "connection", rt_spec = "connection_268", rt_order = 268, rt_name = "inter-group-19-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_268();
  (* rt_role = "connection", rt_spec = "connection_269", rt_order = 269, rt_name = "inter-group-19-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_269();
  (* rt_role = "connection", rt_spec = "connection_270", rt_order = 270, rt_name = "inter-group-19-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_19/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_270();
  (* rt_role = "connection", rt_spec = "connection_271", rt_order = 271, rt_name = "inter-group-20-21", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_271();
  (* rt_role = "connection", rt_spec = "connection_272", rt_order = 272, rt_name = "inter-group-20-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_272();
  (* rt_role = "connection", rt_spec = "connection_273", rt_order = 273, rt_name = "inter-group-20-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_20/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_273();
  (* rt_role = "connection", rt_spec = "connection_274", rt_order = 274, rt_name = "inter-group-21-22", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_274();
  (* rt_role = "connection", rt_spec = "connection_275", rt_order = 275, rt_name = "inter-group-21-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_21/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_275();
  (* rt_role = "connection", rt_spec = "connection_276", rt_order = 276, rt_name = "inter-group-22-23", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_22/SWITCH_RACK_*/*.switch", rt_to = "DC/HALL/GROUP_23/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_276();
  (* rt_role = "connection", rt_spec = "connection_277", rt_order = 277, rt_name = "endpoint-to-group", rt_pattern = "round_robin", rt_from = "DC/HALL/GROUP_*/RACK_*/*.compute", rt_to = "DC/HALL/GROUP_*/SWITCH_RACK_*/*.switch" *)
  rt_wiring_rule wiring_277();
endmodule
